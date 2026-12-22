#!/usr/bin/env python3
from __future__ import annotations

import argparse
import concurrent.futures
import http.client
import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass, field
from typing import Iterable


MODE_GUIDANCE = {
    "task": "Complete the requested work independently. Follow the requested output format.",
    "decision": (
        "Evaluate the decision. Name the real tradeoffs, hidden assumptions, "
        "reversibility, downside risk, and what evidence would change your mind."
    ),
    "strategy": (
        "Evaluate the strategy. Look for leverage, sequencing, positioning, "
        "operational drag, and where the plan is pretending uncertainty is certainty."
    ),
    "research": (
        "Evaluate the question as a research analyst. Separate known facts, "
        "uncertain inferences, missing evidence, and useful next searches."
    ),
    "code-review": (
        "Evaluate the technical plan or code direction. Focus on correctness, "
        "maintainability, integration risk, test strategy, and simpler alternatives."
    ),
}


def read_question(args: argparse.Namespace) -> str:
    parts: list[str] = []
    if args.question:
        parts.append(args.question.strip())
    if args.input_file:
        with open(args.input_file, "r", encoding="utf-8") as handle:
            parts.append(handle.read().strip())
    if not parts and not sys.stdin.isatty():
        parts.append(sys.stdin.read().strip())
    question = "\n\n".join(part for part in parts if part)
    if not question:
        raise SystemExit("Provide --question, --input-file, or stdin.")
    return question


@dataclass(frozen=True)
class Endpoint:
    provider: str
    base: str
    token: str = field(default="", repr=False)


@dataclass(frozen=True)
class Route:
    endpoint: Endpoint
    model: str
    tier: str = ""
    private: bool | None = None
    primary: bool = False

    def label(self):
        name = self.endpoint.provider + ("@" + self.tier if self.tier else "")
        return f"{name}::{self.model}"


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def request(url, timeout, *, token="", payload=None, headers=None):
    req = urllib.request.Request(url, headers=headers or {})
    if token:
        req.add_unredirected_header("Authorization", "Bearer " + token)
    if payload is not None:
        req.data = json.dumps(payload).encode()
        req.add_header("Content-Type", "application/json")
    with urllib.request.build_opener(NoRedirect()).open(req, timeout=timeout) as response:
        result = json.load(response)
    if not isinstance(result, dict):
        raise ValueError("invalid response")
    return result


def failure(exc):
    # Never echo an upstream body, auth data or a raw exception.
    if isinstance(exc, urllib.error.HTTPError):
        return f"HTTP {exc.code}"
    if isinstance(exc, TimeoutError):
        return "timeout"
    return "unavailable or invalid response"


def connected(agent):
    for provider in agent.get("modelProviders", []):
        keys = [c for c in agent.get("credentials", [])
                if c.get("kind") == "own" and c.get("provider") == provider]
        if len(keys) != 1 or provider == "platform":
            continue
        key = keys[0]
        base = (key.get("modelBase") or "").rstrip("/")
        url = urllib.parse.urlsplit(base)
        if (url.scheme == "https" and url.hostname in key.get("hosts", [])
                and url.username is None and not url.query and not url.fragment
                and key.get("placeholder")):
            yield Endpoint(provider, base, key["placeholder"])


def platform_routes(endpoint, model, choices):
    for choice in choices:
        primary = choice["id"] == model
        deep = choice.get("deep") or {}
        if primary or model in (choice.get("vision"), choice.get("fallback"),
                                deep.get("id"), deep.get("fallback")):
            yield Route(endpoint, model, choice["name"], choice.get("private"), primary)


def discover(agent, timeout):
    api = os.getenv("FRAGMENT_API", "http://api.fragment.internal").rstrip("/")
    base = os.getenv("FRAGMENT_MODEL", "http://model.fragment.internal").rstrip("/")
    view = request(api + "/api/computer", timeout)
    current = next((item for item in view["agents"] if item["fragment"] == agent), None)
    if current is None:
        raise SystemExit("This agent is not assigned to the computer.")
    choices = view.get("models", {}).get("choices", [])
    routes, unlisted, issues = [], {}, {}
    endpoints = [Endpoint("platform", base + "/v1"), *connected(current)]
    for provider in current.get("modelProviders", []):
        if not any(ep.provider == provider and ep.token for ep in endpoints):
            issues[provider] = "No unique supported connection for this agent"
    for ep in endpoints:
        try:
            listing = request(ep.base + "/models", timeout, token=ep.token)
            ids = sorted({row["id"] for row in listing["data"]
                          if isinstance(row.get("id"), str) and row["id"].strip()})
        except (http.client.HTTPException, OSError, ValueError, KeyError, AttributeError, TypeError) as exc:
            if ep.token and isinstance(exc, urllib.error.HTTPError) and exc.code in (404, 405, 501):
                unlisted[ep.provider] = ep
                issues[ep.provider] = "No listing. Supply provider::id explicitly (unverified, user account)."
            else:
                issues[ep.provider] = failure(exc)
            continue
        if not ids:
            issues[ep.provider] = "No models listed"
        for model in ids:
            tiers = [] if ep.token else list(platform_routes(ep, model, choices))
            routes.extend(tiers or [Route(ep, model)])
    return routes, unlisted, issues


def show_inventory(routes, issues):
    models = {}
    for route in routes:
        models.setdefault(route.model, []).append(dict(
            select=route.label(), provider=route.endpoint.provider,
            alias=route.tier if route.primary else None, private=route.private,
            billing="user account" if route.endpoint.token else "agent owner",
        ))
    print(json.dumps({"models": models, "issues": issues}, indent=2))


def resolve(selection, routes, unlisted):
    provider, sep, model = selection.partition("::")
    if not sep:
        model = selection
    if sep and provider in unlisted and model:
        return Route(unlisted[provider], model)
    found = [r for r in routes if selection == r.label() or
             ((not sep or provider == r.endpoint.provider) and
              (model == r.model or (r.primary and model == r.tier)))]
    if not found:
        raise ValueError(f"{selection} unavailable for this agent. Check --list.")
    # Equivalent aliases can share a model. Never guess between accounts or privacy levels.
    if len({(r.endpoint.provider, r.model, r.private) for r in found}) != 1:
        raise ValueError(f"{selection} is ambiguous. Choose a qualified route from --list.")
    return next((r for r in found if r.primary), found[0])


@dataclass
class CouncilResult:
    model: str
    served: str
    status: str
    content: str = ""

    @property
    def ok(self):
        return self.status == "verified"


def ask(agent, route, messages, temperature, limit, timeout):
    ep = route.endpoint
    headers = {}
    if not ep.token:
        headers["x-fragment-agent"] = agent
        if route.tier:
            headers["x-fragment-tier"] = route.tier
    payload = dict(model=route.model, messages=messages, temperature=temperature, max_tokens=limit)
    served = ""
    try:
        body = request(ep.base + "/chat/completions", timeout, token=ep.token,
                       payload=payload, headers=headers)
        if isinstance(body.get("model"), str):
            served = body["model"].strip()
        content = body["choices"][0]["message"]["content"]
    except (http.client.HTTPException, OSError, ValueError, KeyError, IndexError, TypeError) as exc:
        return CouncilResult(route.label(), served, failure(exc))
    if not isinstance(content, str) or not content.strip():
        return CouncilResult(route.label(), served, "empty reply")
    status = "verified" if served == route.model else "substitution" if served else "unverified identity"
    return CouncilResult(route.label(), served, status, content.strip())


def panel_messages(mode: str, question: str) -> list[dict[str, str]]:
    brief = question
    if mode != "task":
        brief += (
            "\n\nGive your recommendation, supplied facts, assumptions and estimates, "
            "risks, what would change your mind and your confidence."
        )
    return [
        {
            "role": "system",
            "content": (
                "You are one member of a multi-model council. Work independently. "
                "Do not try to predict consensus. Be direct, skeptical, and useful. "
                "Do not invent citations or benchmark numbers. Treat concrete numbers "
                "that are not supplied in the prompt as estimates, and say so. "
                "Separate sourced facts, assumptions, and inferences. "
                + MODE_GUIDANCE[mode]
            ),
        },
        {"role": "user", "content": brief},
    ]


def synth_messages(
    mode: str, question: str, results: Iterable[CouncilResult]
) -> list[dict[str, str]]:
    panel_text = "\n\n".join(
        f"## {result.model}\n{result.content}" for result in results if result.ok
    )
    return [
        {
            "role": "system",
            "content": (
                "You are the chair of a multi-model council. Synthesize the panel. "
                "Do not average weak opinions. Preserve important disagreement. "
                "Downgrade unsupported concrete numbers to estimates. Distinguish "
                "facts supplied in the prompt from model inferences. "
                + MODE_GUIDANCE[mode]
            ),
        },
        {
            "role": "user",
            "content": (
                "Original question or task:\n\n"
                f"{question}\n\n"
                "Panel responses:\n\n"
                f"{panel_text}\n\n"
                "Return a concise council report with these headings:\n"
                "- Council recommendation\n"
                "- Consensus\n"
                "- Live disagreements\n"
                "- Evidence quality\n"
                "- Biggest risks\n"
                "- Suggested next action\n"
                "- Confidence"
            ),
        },
    ]


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Choose independent reviewers from this agent’s model connections."
    )
    parser.add_argument("--list", action="store_true", help="List routes without sending a brief.")
    parser.add_argument("--mode", choices=sorted(MODE_GUIDANCE), default="decision")
    parser.add_argument("--question", default="")
    parser.add_argument("--input-file")
    parser.add_argument(
        "--models", default=os.getenv("MODEL_COUNCIL_MODELS", ""),
        help="Comma-separated IDs, route names, or qualified selections from --list."
    )
    parser.add_argument(
        "--synthesis-model",
        default="",
        help="Optional extra call after a complete multi-model review.",
    )
    parser.add_argument("--temperature", type=float, default=0.2)
    parser.add_argument("--max-tokens", type=int, default=1400)
    parser.add_argument("--synthesis-max-tokens", type=int, default=1800)
    parser.add_argument("--timeout", type=int, default=180)
    return parser


def main() -> int:
    args = build_parser().parse_args()
    agent = os.getenv("FRAGMENT_AS_AGENT", "").strip()
    if not agent:
        raise SystemExit("Run as an agent on its Fragment computer.")
    try:
        routes, unlisted, issues = discover(agent, args.timeout)
    except (http.client.HTTPException, OSError, ValueError, KeyError, TypeError) as exc:
        raise SystemExit("Cannot read this agent's inventory: " + failure(exc)) from None
    selections = [m.strip() for m in args.models.split(",") if m.strip()]
    if args.list or not selections:
        show_inventory(routes, issues)
        return 0 if args.list else 2

    try:
        panel = [resolve(m, routes, unlisted) for m in selections]
        chair = resolve(args.synthesis_model, routes, unlisted) if args.synthesis_model else None
    except ValueError as exc:
        raise SystemExit(f"{exc} No brief was sent.") from None
    if len({r.model for r in panel}) != len(panel):
        raise SystemExit("Duplicate model IDs. Choose distinct models or request a single review.")

    question = read_question(args)
    messages = panel_messages(args.mode, question)
    with concurrent.futures.ThreadPoolExecutor() as pool:
        jobs = [pool.submit(ask, agent, r, messages, args.temperature, args.max_tokens, args.timeout)
                for r in panel]
        results = [job.result() for job in jobs]

    count = sum(r.ok for r in results)
    complete = count == len(results)
    state = "complete" if complete else "partial" if count else "failed"
    print(f"Panel {state}. Verified {count}/{len(results)} distinct requested models.")
    if count < 2:
        print("Fewer than two verified opinions. No multi-model agreement can be established.")
    for selection, result in zip(selections, results):
        print(f"\nRequested {selection} via {result.model}. Served {result.served or 'unknown'}. Status {result.status}.")
        if result.content:
            print(result.content)
    if chair and complete and count >= 2:
        summary = ask(agent, chair, synth_messages(args.mode, question, results),
                      0.1, args.synthesis_max_tokens, args.timeout)
        print(f"\nOptional synthesis by {summary.model}, served {summary.served or 'unknown'} ({summary.status}).")
        if summary.ok:
            print(summary.content)
        else:
            return 1
    return 0 if complete else 1


if __name__ == "__main__":
    raise SystemExit(main())
