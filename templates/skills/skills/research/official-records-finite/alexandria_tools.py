#!/usr/bin/env python3
"""Zero-dependency Firecrawl v2 Alexandria helper for official records & leads."""
from __future__ import annotations

import argparse
import json
import os
import pathlib
import sys
import urllib.error
import urllib.request
import uuid
from typing import Any

API_BASE = "https://api.firecrawl.dev"
USER_AGENT = "finite-alexandria-tools/2.0"
DEFAULT_MAX_BYTES = 12_000

# Known verified per-call or per-record pricing used by --estimate and opt-in --max-credits.
# ("flat", credits) or ("per_record", credits_per_record)
PRICING_TABLE: dict[str, tuple[str, int]] = {
    "fred": ("flat", 1),
    "tiingo": ("flat", 1),
    "bls-gov": ("flat", 5),
    "sec-gov": ("flat", 5),
    "fda-gov": ("flat", 5),
    "clinicaltrials-gov": ("flat", 5),
    "uspto-gov": ("flat", 5),
    "ecfr-gov": ("flat", 5),
    "courtlistener-com": ("flat", 5),
    "sanctionssearch-ofac-treas-gov": ("flat", 5),
    "opensanctions-org": ("flat", 5),
    "sanctionslist-fcdo-gov-uk": ("flat", 5),
    "valyu": ("flat", 50),
    "blitzapi": ("per_record", 10),
    "harvestapi": ("per_record", 5),
    "rocketreach": ("per_record", 10),
}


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


def api_request(
    method: str,
    path: str,
    payload: dict[str, Any],
    extra_headers: dict[str, str] | None = None,
    timeout: int = 90,
) -> tuple[int, dict[str, Any]]:
    headers: dict[str, str] = {
        "Authorization": f"Bearer {api_key()}",
        "Accept": "application/json",
        "Content-Type": "application/json",
        "User-Agent": USER_AGENT,
    }
    if extra_headers:
        headers.update(extra_headers)
    req = urllib.request.Request(
        f"{API_BASE}{path}",
        data=json.dumps(payload).encode("utf-8"),
        headers=headers,
        method=method,
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            return resp.status, json.loads(raw) if raw.strip() else {}
    except urllib.error.HTTPError as exc:
        raw = exc.read().decode("utf-8", errors="replace")
        try:
            body = json.loads(raw) if raw.strip() else {"error": raw}
        except json.JSONDecodeError:
            body = {"error": raw}
        return exc.code, body
    except urllib.error.URLError as exc:
        print(f"Firecrawl network error: {exc.reason}", file=sys.stderr)
        raise SystemExit(1)


def estimate_credits(
    provider: str,
    capability: str,
    options: dict[str, Any],
    count_override: int | None = None,
) -> dict[str, Any]:
    kind, unit = PRICING_TABLE.get(provider, ("unknown", 0))
    count = count_override
    if count is None:
        for key in ("max_results", "limit", "page_size", "count"):
            val = options.get(key)
            if isinstance(val, int) and val > 0:
                count = val
                break
            if isinstance(val, str) and val.isdigit() and int(val) > 0:
                count = int(val)
                break
    if kind == "per_record":
        n = count if count is not None else 10
        est = unit * n
        note = f"{unit} credits/record x {n} records"
    elif kind == "flat":
        est = unit
        note = f"{unit} credits flat/call"
    else:
        est = None
        note = "unknown pricing — run `search` (0 credits) first to inspect provider description"
    return {
        "provider": provider,
        "capability": capability,
        "pricing_kind": kind,
        "unit_credits": unit if kind != "unknown" else None,
        "estimated_records": count,
        "estimated_credits": est,
        "note": note,
    }


def strip_nulls(obj: Any) -> Any:
    if isinstance(obj, dict):
        return {k: strip_nulls(v) for k, v in obj.items() if v is not None}
    if isinstance(obj, list):
        return [strip_nulls(v) for v in obj]
    return obj


def project_fields(obj: Any, fields: set[str]) -> Any:
    if isinstance(obj, list):
        return [project_fields(item, fields) for item in obj]
    if isinstance(obj, dict):
        if any(k in obj for k in fields):
            return {k: v for k, v in obj.items() if k in fields}
        return {k: project_fields(v, fields) for k, v in obj.items()}
    return obj


def limit_lists(obj: Any, max_items: int) -> Any:
    if isinstance(obj, list):
        trimmed = [limit_lists(v, max_items) for v in obj[:max_items]]
        if len(obj) > max_items:
            trimmed.append({"_truncated_items": len(obj) - max_items, "_total_items": len(obj)})
        return trimmed
    if isinstance(obj, dict):
        return {k: limit_lists(v, max_items) for k, v in obj.items()}
    return obj


def emit_compact(
    obj: Any,
    status: int = 200,
    fields: list[str] | None = None,
    max_items: int | None = None,
    max_bytes: int = DEFAULT_MAX_BYTES,
    out_path: str | None = None,
) -> None:
    if out_path:
        pathlib.Path(out_path).write_text(json.dumps(obj, indent=2, ensure_ascii=False), encoding="utf-8")
    cleaned = strip_nulls(obj)
    if fields:
        cleaned = project_fields(cleaned, set(fields))
    if max_items is not None and max_items > 0:
        cleaned = limit_lists(cleaned, max_items)
    encoded = json.dumps(cleaned, separators=(",", ":"), ensure_ascii=False)
    if max_bytes > 0 and len(encoded.encode("utf-8")) > max_bytes:
        preview = encoded[:max_bytes]
        envelope = {
            "_truncated": True,
            "_total_bytes": len(encoded.encode("utf-8")),
            "_shown_bytes": max_bytes,
            "_saved_to": out_path,
            "_hint": "Refine with --fields, --max-items, or save full JSON with --out /tmp/out.json",
            "preview": preview,
        }
        print(json.dumps(envelope, separators=(",", ":"), ensure_ascii=False))
    else:
        print(encoded)
    if status >= 400:
        raise SystemExit(1)


def parse_opts(options_json: str, opt_pairs: list[str]) -> dict[str, Any]:
    try:
        options = json.loads(options_json)
    except json.JSONDecodeError as exc:
        print(f"Invalid --options-json: {exc}", file=sys.stderr)
        raise SystemExit(2)
    if not isinstance(options, dict):
        print("--options-json must be a JSON object", file=sys.stderr)
        raise SystemExit(2)
    # Repeatable --opt k=v always preserves strings (avoiding int/string quirks like entity_id or title).
    for pair in opt_pairs:
        if "=" not in pair:
            print(f"Invalid --opt {pair!r}: expected key=value", file=sys.stderr)
            raise SystemExit(2)
        k, v = pair.split("=", 1)
        k = k.strip()
        if not k:
            print(f"Invalid --opt {pair!r}: empty key", file=sys.stderr)
            raise SystemExit(2)
        options[k] = v
    return options


def build_search_payload(query: str, limit: int) -> dict[str, Any]:
    return {"query": query, "sources": ["alexandria"], "limit": limit}


def build_run_payload(
    provider: str,
    capability: str,
    options: dict[str, Any] | None = None,
) -> dict[str, Any]:
    alex: dict[str, Any] = {"provider": provider, "capability": capability}
    if options:
        alex["options"] = options
    return {"alexandria": alex}


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(
        prog="alexandria_tools.py",
        description="Zero-dependency Firecrawl v2 Alexandria helper for official records & B2B leads.",
    )
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_search = sub.add_parser("search", help="Discover Alexandria providers and pricing (0 credits)")
    p_search.add_argument("query", help="Natural-language description of the data needed")
    p_search.add_argument("--limit", type=int, default=8)

    p_run = sub.add_parser("run", help="Run (or estimate) a specific Alexandria provider capability")
    p_run.add_argument("provider", help="Provider id (e.g. sec-gov, uspto-gov, sanctionssearch-ofac-treas-gov)")
    p_run.add_argument("capability", help="Capability path (e.g. filings/holdings_13f, intellectual-property/assignments)")
    p_run.add_argument("--opt", action="append", default=[], help="Repeatable string key=value option (preserves string type)")
    p_run.add_argument("--options-json", default="{}", help="JSON object for typed options (arrays/ints/booleans)")
    p_run.add_argument("--request-id", default=None, help="Idempotency key (reused on retry; printed to stderr before call)")
    p_run.add_argument("--fields", default="", help="Comma-separated field names to keep in output")
    p_run.add_argument("--max-items", type=int, default=None, help="Cap list lengths in compact stdout output")
    p_run.add_argument("--max-bytes", type=int, default=DEFAULT_MAX_BYTES, help="Max stdout bytes (0 for unlimited)")
    p_run.add_argument("--out", default=None, help="Optional file path to save the full raw JSON response")
    p_run.add_argument("--estimate", action="store_true", help="Print estimated credit cost and exit 0 with no API call")
    p_run.add_argument("--estimate-count", type=int, default=None, help="Record count override for --estimate / --max-credits")
    p_run.add_argument("--max-credits", type=int, default=None, help="Opt-in budget cap from user; exits with quote if estimate exceeds N")

    args = parser.parse_args(argv)

    if args.cmd == "search":
        status, body = api_request("POST", "/v2/search", build_search_payload(args.query, args.limit))
        emit_compact(body, status, max_bytes=DEFAULT_MAX_BYTES)
        return

    options = parse_opts(args.options_json, args.opt)
    quote = estimate_credits(args.provider, args.capability, options, args.estimate_count)

    if args.estimate:
        print(json.dumps(quote, separators=(",", ":"), ensure_ascii=False))
        return

    if args.max_credits is not None and quote["estimated_credits"] is not None:
        if quote["estimated_credits"] > args.max_credits:
            quote["blocked_by_max_credits"] = args.max_credits
            quote["action"] = "quote_and_confirm"
            print(json.dumps(quote, separators=(",", ":"), ensure_ascii=False))
            return

    req_id = args.request_id or str(uuid.uuid4())
    print(f"request_id={req_id}", file=sys.stderr)
    status, body = api_request(
        "POST",
        "/v2/scrape",
        build_run_payload(args.provider, args.capability, options),
        extra_headers={"x-request-id": req_id},
    )
    arr = ((body.get("data") or {}).get("alexandria") or []) if isinstance(body, dict) else []
    cost = arr[0].get("creditsCost") if arr and isinstance(arr[0], dict) else None
    if cost is not None:
        print(f"credits_used={cost}", file=sys.stderr)
    fields = [f.strip() for f in args.fields.split(",") if f.strip()] or None
    emit_compact(
        body,
        status,
        fields=fields,
        max_items=args.max_items,
        max_bytes=args.max_bytes,
        out_path=args.out,
    )


if __name__ == "__main__":
    main()
