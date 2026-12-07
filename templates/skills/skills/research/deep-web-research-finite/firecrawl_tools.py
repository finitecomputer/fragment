#!/usr/bin/env python3
"""Zero-dependency Firecrawl v2 helper for deep web and primary-source research."""
from __future__ import annotations

import argparse
import json
import mimetypes
import os
import pathlib
import sys
import time
import urllib.error
import urllib.request
import uuid
from typing import Any

API_BASE = "https://api.firecrawl.dev"
USER_AGENT = "finite-deep-web-research-finite/1.0"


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
    status, body = api_request(
        "POST",
        "/v2/scrape",
        payload,
        extra_headers={"x-request-id": request_id},
        timeout=120,
    )
    emit({"requestId": request_id, "status": status, "response": body}, status)


def cmd_map(args: argparse.Namespace) -> None:
    payload = build_map_payload(args.url, args.search, args.limit)
    status, body = api_request("POST", "/v2/map", payload)
    emit(body, status)


def cmd_batch_scrape(args: argparse.Namespace) -> None:
    urls = args.urls[: args.max_pages]
    if not urls:
        print("At least one URL is required", file=sys.stderr)
        raise SystemExit(2)
    payload: dict[str, Any] = {"urls": urls, "formats": ["markdown"]}
    status, start = api_request("POST", "/v2/batch/scrape", payload)
    if status >= 400 or not start.get("id"):
        emit(start, status if status >= 400 else 500)
        return

    job_id = start["id"]
    deadline = time.monotonic() + args.poll_timeout
    last_body: dict[str, Any] = start
    while time.monotonic() < deadline:
        poll_status, body = api_request("GET", f"/v2/batch/scrape/{job_id}")
        last_body = body
        if poll_status >= 400:
            emit(body, poll_status)
            return
        state = str(body.get("status", "")).lower()
        if state in {"completed", "failed", "cancelled"}:
            emit(body, 200 if state == "completed" else 500)
            return
        time.sleep(args.poll_interval)

    emit({"error": "batch-scrape poll timed out", "id": job_id, "last": last_body}, 504)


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


def build_multipart_parse_body(
    filename: str,
    file_bytes: bytes,
    content_type: str,
    options: dict[str, Any],
    boundary: str,
) -> bytes:
    """Build a multipart/form-data body for Firecrawl POST /v2/parse."""
    safe_name = filename.replace('"', "").replace("\r", "").replace("\n", "")
    options_bytes = json.dumps(options).encode("utf-8")
    parts = [
        f"--{boundary}\r\n".encode("utf-8"),
        f'Content-Disposition: form-data; name="file"; filename="{safe_name}"\r\n'.encode("utf-8"),
        f"Content-Type: {content_type}\r\n\r\n".encode("utf-8"),
        file_bytes,
        b"\r\n",
        f"--{boundary}\r\n".encode("utf-8"),
        b'Content-Disposition: form-data; name="options"\r\n',
        b"Content-Type: application/json\r\n\r\n",
        options_bytes,
        b"\r\n",
        f"--{boundary}--\r\n".encode("utf-8"),
    ]
    return b"".join(parts)


def api_request_raw(
    method: str,
    path: str,
    data: bytes,
    content_type: str,
    timeout: int = 180,
) -> tuple[int, dict[str, Any]]:
    headers = {
        "Authorization": f"Bearer {api_key()}",
        "Accept": "application/json",
        "Content-Type": content_type,
        "User-Agent": USER_AGENT,
    }
    req = urllib.request.Request(f"{API_BASE}{path}", data=data, headers=headers, method=method)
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


def cmd_parse_pdf(args: argparse.Namespace) -> None:
    path = pathlib.Path(args.file)
    if not path.is_file():
        print(f"File not found: {path}", file=sys.stderr)
        raise SystemExit(2)
    file_bytes = path.read_bytes()
    content_type = mimetypes.guess_type(path.name)[0] or "application/pdf"
    options: dict[str, Any] = {"formats": args.formats or ["markdown"]}
    boundary = f"----FiniteFirecrawlParse{uuid.uuid4().hex}"
    body_bytes = build_multipart_parse_body(path.name, file_bytes, content_type, options, boundary)
    status, body = api_request_raw(
        "POST",
        "/v2/parse",
        body_bytes,
        content_type=f"multipart/form-data; boundary={boundary}",
        timeout=args.timeout,
    )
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

    p = sub.add_parser("parse-pdf", help="OCR a scanned/image-only PDF or document via POST /v2/parse (1 credit/page)")
    p.add_argument("file", help="Path to local scanned PDF or image-only document")
    p.add_argument("--formats", nargs="+", default=["markdown"], help="Output formats (default: markdown)")
    p.add_argument("--timeout", type=int, default=180, help="Request timeout in seconds (default: 180)")
    p.set_defaults(func=cmd_parse_pdf)

    return parser


def main(argv: list[str] | None = None) -> None:
    parser = build_parser()
    args = parser.parse_args(argv)
    args.func(args)


if __name__ == "__main__":
    main()
