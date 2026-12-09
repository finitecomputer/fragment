#!/usr/bin/env python3
"""Zero-dependency Firecrawl v2 helper for deep web and primary-source research."""
from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
import http.client
import json
import os
import sys
import urllib.error
import urllib.request
import uuid
from typing import Any

API_BASE = "https://api.firecrawl.dev"
USER_AGENT = "finite-deep-web-research-finite/1.0"


class TransportError(Exception):
    """Raised on network, timeout, HTTP transport, or truncated/malformed read failures."""


def api_key() -> str:
    # On a Fragment computer this holds the operator key placeholder; the
    # computer's egress swap injects the real credential to api.firecrawl.dev.
    token = os.environ.get("FIRECRAWL_API_KEY", "").strip()
    if not token:
        print(
            "FIRECRAWL_API_KEY is not set: the operator Firecrawl credential is unavailable in this deployment",
            file=sys.stderr,
        )
        raise SystemExit(2)
    return token


def _http_request(
    method: str,
    path: str,
    payload: dict[str, Any] | None = None,
    extra_headers: dict[str, str] | None = None,
    timeout: int = 90,
) -> tuple[int, dict[str, Any]]:
    headers: dict[str, str] = {
        "Authorization": f"Bearer {api_key()}",
        "Accept": "application/json",
        "User-Agent": USER_AGENT,
    }
    data: bytes | None = None
    if payload is not None:
        data = json.dumps(payload).encode("utf-8")
        headers["Content-Type"] = "application/json"
    if extra_headers:
        headers.update(extra_headers)

    req = urllib.request.Request(f"{API_BASE}{path}", data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            try:
                body = json.loads(raw) if raw.strip() else {}
            except json.JSONDecodeError as exc:
                raise TransportError(f"Malformed JSON response from Firecrawl: {exc}") from exc
            return resp.status, body
    except urllib.error.HTTPError as exc:
        try:
            raw = exc.read().decode("utf-8", errors="replace")
        except (OSError, http.client.HTTPException) as read_exc:
            raise TransportError(f"HTTP {exc.code} response read failed: {read_exc}") from read_exc
        try:
            body = json.loads(raw) if raw.strip() else {"error": raw}
        except json.JSONDecodeError:
            body = {"error": raw}
        return exc.code, body
    except urllib.error.URLError as exc:
        raise TransportError(f"Firecrawl network error: {exc.reason}") from exc
    except (TimeoutError, OSError, http.client.HTTPException) as exc:
        raise TransportError(f"Firecrawl transport/read error: {exc}") from exc


def api_request(
    method: str,
    path: str,
    payload: dict[str, Any] | None = None,
    extra_headers: dict[str, str] | None = None,
    timeout: int = 90,
) -> tuple[int, dict[str, Any]]:
    try:
        return _http_request(method, path, payload=payload, extra_headers=extra_headers, timeout=timeout)
    except TransportError as exc:
        print(str(exc), file=sys.stderr)
        raise SystemExit(1)


def emit(obj: Any, status: int = 200) -> None:
    print(json.dumps(obj, indent=2, ensure_ascii=False))
    if status >= 400:
        raise SystemExit(1)


def build_alexandria_search_payload(query: str, limit: int) -> dict[str, Any]:
    return {
        "query": query,
        "sources": ["alexandria"],
        "limit": limit,
    }


def build_alexandria_run_payload(
    provider: str,
    capability: str,
    options: dict[str, Any] | None = None,
) -> dict[str, Any]:
    alex: dict[str, Any] = {
        "provider": provider,
        "capability": capability,
    }
    if options:
        alex["options"] = options
    return {"alexandria": alex}


def build_map_payload(url: str, search: str | None, limit: int) -> dict[str, Any]:
    payload: dict[str, Any] = {"url": url, "limit": limit}
    if search:
        payload["search"] = search
    return payload


def build_scrape_payload(
    url: str,
    check_prompt_injection: bool = False,
    schema: dict[str, Any] | None = None,
    prompt: str | None = None,
) -> dict[str, Any]:
    if schema is not None:
        fmt: dict[str, Any] = {"type": "json", "schema": schema}
        if prompt:
            fmt["prompt"] = prompt
        formats: list[Any] = [fmt]
    else:
        formats = ["markdown"]
    payload: dict[str, Any] = {"url": url, "formats": formats}
    if check_prompt_injection:
        payload["checkPromptInjection"] = True
    return payload


def cmd_alexandria_search(args: argparse.Namespace) -> None:
    payload = build_alexandria_search_payload(args.query, args.limit)
    status, body = api_request("POST", "/v2/search", payload)
    emit(body, status)


def cmd_alexandria_run(args: argparse.Namespace) -> None:
    options = json.loads(args.options_json) if args.options_json else None
    if options is not None and not isinstance(options, dict):
        print("--options-json must decode to a JSON object", file=sys.stderr)
        raise SystemExit(2)
    payload = build_alexandria_run_payload(args.provider, args.capability, options)
    request_id = args.request_id or str(uuid.uuid4())
    try:
        status, body = _http_request(
            "POST",
            "/v2/scrape",
            payload,
            extra_headers={"x-request-id": request_id},
            timeout=120,
        )
    except TransportError as exc:
        print(
            f"{exc} (retry safely with the same --request-id {request_id})",
            file=sys.stderr,
        )
        emit(
            {
                "requestId": request_id,
                "status": 0,
                "error": str(exc),
                "retryWith": f"--request-id {request_id}",
            },
            500,
        )
        return
    emit({"requestId": request_id, "status": status, "response": body}, status)


def cmd_map(args: argparse.Namespace) -> None:
    payload = build_map_payload(args.url, args.search, args.limit)
    status, body = api_request("POST", "/v2/map", payload)
    emit(body, status)


def cmd_batch_scrape(args: argparse.Namespace) -> None:
    if not args.urls:
        print("At least one URL is required", file=sys.stderr)
        raise SystemExit(2)
    api_key()  # Fail fast once before spawning worker threads.
    urls = args.urls[: args.max_pages]
    skipped = args.urls[args.max_pages :]
    if skipped:
        print(
            f"Warning: --max-pages={args.max_pages} capped {len(args.urls)} URLs; "
            f"{len(skipped)} URL(s) skipped (raise --max-pages to include them).",
            file=sys.stderr,
        )

    def _scrape_one(url: str) -> dict[str, Any]:
        payload = build_scrape_payload(url)
        try:
            status, body = _http_request("POST", "/v2/scrape", payload, timeout=args.poll_timeout)
        except TransportError as exc:
            return {"url": url, "status": 0, "error": str(exc)}
        entry: dict[str, Any] = {"url": url, "status": status}
        if 200 <= status < 400 and isinstance(body, dict):
            entry["data"] = body.get("data", body)
        else:
            entry["error"] = body
        return entry

    workers = min(5, max(1, len(urls)))
    with ThreadPoolExecutor(max_workers=workers) as ex:
        results = list(ex.map(_scrape_one, urls))

    succeeded = [r for r in results if 200 <= r["status"] < 400]
    failed = [r for r in results if not (200 <= r["status"] < 400)]
    out: dict[str, Any] = {
        "success": len(failed) == 0,
        "completed": len(succeeded),
        "failed": len(failed),
        "total": len(urls),
        "data": [r["data"] for r in succeeded],
    }
    if failed:
        out["errors"] = [{"url": r["url"], "status": r["status"], "error": r["error"]} for r in failed]
        out["retryUrls"] = [r["url"] for r in failed]
    if skipped:
        out["skippedUrls"] = skipped
    emit(out, 200 if succeeded else 500)


def cmd_extract_json(args: argparse.Namespace) -> None:
    schema = json.loads(args.schema_json)
    if not isinstance(schema, dict):
        print("--schema-json must decode to a JSON Schema object", file=sys.stderr)
        raise SystemExit(2)
    payload = build_scrape_payload(
        args.url,
        check_prompt_injection=args.check_prompt_injection,
        schema=schema,
        prompt=args.prompt,
    )
    status, body = api_request("POST", "/v2/scrape", payload, timeout=120)
    if status == 403 and args.check_prompt_injection:
        emit({"blocked": True, "reason": "prompt_injection_detected", "status": 403, "response": body}, 403)
        return
    emit(body, status)


def cmd_scrape(args: argparse.Namespace) -> None:
    payload = build_scrape_payload(args.url, check_prompt_injection=args.check_prompt_injection)
    status, body = api_request("POST", "/v2/scrape", payload, timeout=120)
    if status == 403 and args.check_prompt_injection:
        emit({"blocked": True, "reason": "prompt_injection_detected", "status": 403, "response": body}, 403)
        return
    emit(body, status)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Firecrawl v2 helper for deep web research")
    sub = parser.add_subparsers(dest="command", required=True)

    p = sub.add_parser("alexandria-search", help="Discover Alexandria primary-source tools (0 credits)")
    p.add_argument("query", help="Search query describing the dataset or record needed")
    p.add_argument("--limit", type=int, default=5, help="Max results (default: 5)")
    p.set_defaults(func=cmd_alexandria_search)

    p = sub.add_parser("alexandria-run", help="Run an Alexandria provider capability via /v2/scrape")
    p.add_argument("provider", help="Alexandria provider id")
    p.add_argument("capability", help="Alexandria capability id")
    p.add_argument("--options-json", default=None, help="JSON object of capability options")
    p.add_argument("--request-id", default=None, help="Optional idempotency key (x-request-id)")
    p.set_defaults(func=cmd_alexandria_run)

    p = sub.add_parser("map", help="Discover URLs on a domain via /v2/map (1 credit)")
    p.add_argument("url", help="Base URL to map")
    p.add_argument("--search", default=None, help="Optional filter term")
    p.add_argument("--limit", type=int, default=30, help="Max URLs to return (default: 30)")
    p.set_defaults(func=cmd_map)

    p = sub.add_parser("batch-scrape", help="Scrape multiple targeted URLs in parallel")
    p.add_argument("urls", nargs="+", help="URLs to scrape")
    p.add_argument("--max-pages", type=int, default=20, help="Safety cap on URLs per call (default: 20)")
    p.add_argument("--poll-timeout", type=int, default=120, help="Max seconds to wait (default: 120)")
    p.add_argument("--poll-interval", type=float, default=2.0, help="Seconds between polls (default: 2.0)")
    p.set_defaults(func=cmd_batch_scrape)

    p = sub.add_parser("extract-json", help="Extract structured JSON matching a JSON Schema")
    p.add_argument("url", help="Target page URL")
    p.add_argument("--schema-json", required=True, help="JSON Schema string")
    p.add_argument("--prompt", default=None, help="Optional extraction prompt")
    p.add_argument("--check-prompt-injection", action="store_true", help="Enable prompt-injection guard (+4 credits)")
    p.set_defaults(func=cmd_extract_json)

    p = sub.add_parser("scrape", help="Scrape a single page to markdown (optionally with prompt-injection check)")
    p.add_argument("url", help="Target page URL")
    p.add_argument("--check-prompt-injection", action="store_true", help="Enable prompt-injection guard (+4 credits)")
    p.set_defaults(func=cmd_scrape)

    return parser


def main(argv: list[str] | None = None) -> None:
    parser = build_parser()
    args = parser.parse_args(argv)
    args.func(args)


if __name__ == "__main__":
    main()
