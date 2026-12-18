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


RECORD_BOUND_KEYS: tuple[str, ...] = ("max_results", "limit", "page_size", "count")


def _parse_positive_int(val: Any) -> int | None:
    if isinstance(val, bool):
        return None
    if isinstance(val, int):
        return val if val > 0 else None
    if isinstance(val, str) and val.isdigit():
        parsed = int(val)
        return parsed if parsed > 0 else None
    return None


def extract_outgoing_record_bound(options: dict[str, Any]) -> tuple[int | None, str | None]:
    """Extract an unambiguous positive record bound enforced by outgoing `options`.

    Returns `(bound, error_reason)` where `error_reason` is non-None if any bound key
    has an invalid value or multiple bound keys disagree.
    """
    found: dict[str, int] = {}
    for key in RECORD_BOUND_KEYS:
        if key not in options:
            continue
        parsed = _parse_positive_int(options[key])
        if parsed is None:
            return None, f"invalid_record_bound:{key}"
        found[key] = parsed
    if not found:
        return None, None
    values = set(found.values())
    if len(values) > 1:
        return None, f"conflicting_record_bounds:{','.join(f'{k}={v}' for k, v in found.items())}"
    return next(iter(values)), None


def estimate_credits(
    provider: str,
    capability: str,
    options: dict[str, Any],
    count_override: int | None = None,
) -> dict[str, Any]:
    kind, unit = PRICING_TABLE.get(provider, ("unknown", 0))
    outgoing_bound, bound_error = extract_outgoing_record_bound(options)
    count = count_override if count_override is not None else outgoing_bound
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
        "outgoing_record_bound": outgoing_bound,
        "outgoing_bound_error": bound_error,
        "estimated_records": count,
        "estimated_credits": est,
        "note": note,
    }


def check_max_credits(
    provider: str,
    capability: str,
    options: dict[str, Any],
    max_credits: int,
    count_override: int | None = None,
) -> tuple[bool, dict[str, Any]]:
    """Strictly validate a capped execution before touching transport.

    Requires:
      1. Non-negative max_credits and known provider pricing.
      2. For per-record providers, an explicit, unambiguous positive record bound in
         the outgoing `options` (never relying on defaults or `--estimate-count`).
      3. No conflicting `--estimate-count` that disagrees with the outgoing bound.
      4. Enforced worst-case credit cost <= max_credits.
    """
    quote = estimate_credits(provider, capability, options, count_override=None)
    kind = quote["pricing_kind"]
    unit = quote["unit_credits"]
    outgoing_bound = quote["outgoing_record_bound"]
    bound_error = quote["outgoing_bound_error"]

    def _block(reason: str, detail: str, enforced_credits: int | None = None) -> tuple[bool, dict[str, Any]]:
        blocked = dict(quote)
        blocked["estimated_credits"] = enforced_credits if enforced_credits is not None else quote["estimated_credits"]
        blocked["blocked_by_max_credits"] = max_credits
        blocked["block_reason"] = reason
        blocked["block_detail"] = detail
        blocked["action"] = "quote_and_confirm"
        return False, blocked

    if max_credits < 0:
        return _block("invalid_max_credits", "--max-credits must be >= 0")

    if kind == "unknown" or unit is None:
        return _block(
            "unknown_pricing",
            f"Provider {provider!r} has unknown pricing; --max-credits requires known pricing before calling.",
            enforced_credits=None,
        )

    if kind == "per_record":
        if bound_error is not None:
            return _block(
                bound_error.split(":", 1)[0],
                f"Outgoing options contain an invalid or conflicting record bound ({bound_error}).",
                enforced_credits=None,
            )
        if outgoing_bound is None:
            return _block(
                "unbounded_record_count",
                (
                    f"Per-record provider {provider!r} requires an explicit record bound in --options-json "
                    f"(one of {', '.join(RECORD_BOUND_KEYS)}) when using --max-credits."
                ),
                enforced_credits=None,
            )
        if count_override is not None and count_override != outgoing_bound:
            return _block(
                "conflicting_count_override",
                (
                    f"--estimate-count ({count_override}) conflicts with outgoing request record bound "
                    f"({outgoing_bound}); --estimate-count cannot override outgoing bounds under --max-credits."
                ),
                enforced_credits=unit * outgoing_bound,
            )
        enforced_credits = unit * outgoing_bound
        if enforced_credits > max_credits:
            return _block(
                "exceeds_max_credits",
                f"Enforced max cost ({enforced_credits} credits = {unit} x {outgoing_bound}) exceeds --max-credits {max_credits}.",
                enforced_credits=enforced_credits,
            )
        quote["estimated_records"] = outgoing_bound
        quote["estimated_credits"] = enforced_credits
        return True, quote

    # Flat-priced provider
    if unit > max_credits:
        return _block(
            "exceeds_max_credits",
            f"Flat cost ({unit} credits) exceeds --max-credits {max_credits}.",
            enforced_credits=unit,
        )
    return True, quote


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
        try:
            pathlib.Path(out_path).write_text(json.dumps(obj, indent=2, ensure_ascii=False), encoding="utf-8")
        except OSError:
            print("Could not save the result. Use stdout and avoid a second charge.", file=sys.stderr)
            out_path = None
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
    p_run.add_argument("--out", help="Save JSON after domain filtering, before compact formatting")
    p_run.add_argument("--company-domain", help="Keep only exact company_domain matches locally. All returned records cost credits.")
    p_run.add_argument("--estimate", action="store_true", help="Print estimated credit cost and exit 0 with no API call")
    p_run.add_argument("--estimate-count", type=int, default=None, help="Record count for --estimate (never lowers outgoing bounds under --max-credits)")
    p_run.add_argument("--max-credits", type=int, default=None, help="Strict budget cap; requires known pricing and an explicit outgoing record bound for per-record providers")

    args = parser.parse_args(argv)

    if args.cmd == "search":
        status, body = api_request("POST", "/v2/search", build_search_payload(args.query, args.limit))
        emit_compact(body, status, max_bytes=DEFAULT_MAX_BYTES)
        return

    options = parse_opts(args.options_json, args.opt)
    if args.company_domain is not None and not args.company_domain.strip():
        parser.error("--company-domain requires a nonempty domain")
    quote = estimate_credits(args.provider, args.capability, options, args.estimate_count)

    if args.estimate:
        if args.capability == "people/search":
            print("For an exact employer match use --company-domain DOMAIN on the bounded lookup.", file=sys.stderr)
        print(json.dumps(quote, separators=(",", ":"), ensure_ascii=False))
        return

    if args.max_credits is not None:
        allowed, checked = check_max_credits(
            args.provider,
            args.capability,
            options,
            args.max_credits,
            count_override=args.estimate_count,
        )
        if not allowed:
            print(checked["block_detail"], file=sys.stderr)
            print(json.dumps(checked, separators=(",", ":"), ensure_ascii=False))
            raise SystemExit(2)

    req_id = args.request_id or str(uuid.uuid4())
    print(f"request_id={req_id}", file=sys.stderr)
    status, body = api_request(
        "POST",
        "/v2/scrape",
        build_run_payload(args.provider, args.capability, options),
        extra_headers={"x-request-id": req_id},
    )
    data = body.get("data") if isinstance(body, dict) else None
    arr = data.get("alexandria") if isinstance(data, dict) else None
    if not isinstance(arr, list):
        arr = []
    costs = [item.get("creditsCost") if isinstance(item, dict) else None for item in arr]
    cost = data.get("creditsCost") if isinstance(data, dict) else None
    if cost is None and costs:
        if len(costs) == 1:
            cost = costs[0]
        elif all(isinstance(c, (int, float)) for c in costs):
            cost = sum(costs)
    if cost is not None:
        print(f"credits_used={cost}", file=sys.stderr)
        if args.max_credits is not None and isinstance(cost, (int, float)):
            print(f"remaining_from_cap={args.max_credits - cost}", file=sys.stderr)
    if args.company_domain is not None and status < 400:
        # Project only the records envelope. A provider may repeat raw hits in metadata.
        domain = args.company_domain.strip().casefold()
        if not arr or any(not isinstance(item, dict) or not isinstance(item.get("records"), list) for item in arr):
            raise SystemExit("No filterable records in response. Check the charge before any further lookup.")
        filtered = []
        for item in arr:
            records = item["records"]
            matches = [
                row for row in records
                if isinstance(row, dict) and isinstance(row.get("company_domain"), str)
                and row["company_domain"].casefold() == domain
            ]
            print(f"records_returned={len(records)} domain_matches={len(matches)}", file=sys.stderr)
            filtered.append({"creditsCost": item.get("creditsCost"), "records": matches})
        body = {"data": {"alexandria": filtered}}
    elif args.capability == "people/search" and status < 400:
        print("For an exact match, omit other people's IDs and details from the reply.", file=sys.stderr)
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
