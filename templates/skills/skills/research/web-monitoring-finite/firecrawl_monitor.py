#!/usr/bin/env python3
"""Zero-dependency Firecrawl v2 monitor helper with local per-agent ID registry."""
from __future__ import annotations

import argparse
import datetime as dt
import difflib
import ipaddress
import json
import os
import pathlib
import sys
import urllib.error
import urllib.parse
import urllib.request
from typing import Any

API_BASE = "https://api.firecrawl.dev"
USER_AGENT = "finite-web-monitoring-finite/1.0"


def api_key() -> str:
    token = os.environ.get("FIRECRAWL_API_KEY", "").strip()
    if not token:
        print(
            "FIRECRAWL_API_KEY is not set: the operator Firecrawl credential is unavailable in this deployment",
            file=sys.stderr,
        )
        raise SystemExit(2)
    return token


def registry_path() -> pathlib.Path:
    explicit = os.environ.get("WEB_MONITORS_FILE", "").strip()
    if explicit:
        return pathlib.Path(explicit)
    agent = os.environ.get("FRAGMENT_AS_AGENT", "").strip()
    if agent:
        return pathlib.Path("/data/work") / agent / "web-monitors.json"
    return pathlib.Path.home() / ".local" / "share" / "web-monitors.json"


def load_registry() -> list[dict[str, Any]]:
    path = registry_path()
    if not path.is_file():
        return []
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        return data if isinstance(data, list) else []
    except (OSError, json.JSONDecodeError):
        return []


def save_registry(entries: list[dict[str, Any]]) -> None:
    path = registry_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(entries, indent=2) + "\n", encoding="utf-8")


def is_public_webhook_url(url: str) -> tuple[bool, str]:
    parsed = urllib.parse.urlparse(url.strip())
    if parsed.scheme != "https":
        return False, f"scheme must be https (got {parsed.scheme or 'none'})"
    host = (parsed.hostname or "").lower()
    if not host:
        return False, "missing hostname"
    if host == "localhost" or host.endswith(".localhost") or host.endswith(".local") or host.endswith(".test"):
        return False, f"local or test host {host!r} is not reachable by external webhooks"
    try:
        ip = ipaddress.ip_address(host)
        if ip.is_private or ip.is_loopback or ip.is_link_local or ip.is_reserved or ip.is_multicast:
            return False, f"non-public IP address {host!r} is not reachable by external webhooks"
    except ValueError:
        if "." not in host:
            return False, f"unqualified hostname {host!r} is not publicly reachable"
    return True, "public HTTPS host"


def api_request(
    method: str,
    path: str,
    payload: dict[str, Any] | None = None,
    timeout: int = 60,
) -> tuple[int, dict[str, Any]]:
    headers = {
        "Authorization": f"Bearer {api_key()}",
        "Accept": "application/json",
        "User-Agent": USER_AGENT,
    }
    data: bytes | None = None
    if payload is not None:
        data = json.dumps(payload).encode("utf-8")
        headers["Content-Type"] = "application/json"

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


def build_create_payload(
    url: str,
    goal: str,
    schedule: str,
    name: str | None = None,
    webhook_url: str | None = None,
    inbox_token: str | None = None,
    judge_enabled: bool = True,
) -> dict[str, Any]:
    monitor_name = name or f"Watch {urllib.parse.urlparse(url).netloc or url}"
    sched: dict[str, Any] = {"cron": schedule} if len(schedule.split()) == 5 and any(c in schedule for c in "*/0123456789") and not schedule.lower().startswith("every ") else {"text": schedule}
    payload: dict[str, Any] = {
        "name": monitor_name[:120],
        "schedule": sched,
        "targets": [{"type": "scrape", "urls": [url]}],
        "goal": goal,
        "judgeEnabled": judge_enabled,
    }
    if webhook_url:
        webhook: dict[str, Any] = {
            "url": webhook_url,
            "events": ["monitor.page"],
        }
        if inbox_token:
            webhook["headers"] = {"x-fragment-inbox-token": inbox_token}
        payload["webhook"] = webhook
    return payload


def cmd_webhook_check(args: argparse.Namespace) -> None:
    candidate = args.host or os.environ.get("FRAGMENT_INBOX_URL") or os.environ.get("FRAGMENT_HOST") or ""
    if not candidate:
        emit({"reachable": False, "url": None, "reason": "FRAGMENT_HOST / FRAGMENT_INBOX_URL not set"})
        return
    ok, reason = is_public_webhook_url(candidate)
    emit({"reachable": ok, "url": candidate, "reason": reason})


def cmd_create(args: argparse.Namespace) -> None:
    if args.webhook_url:
        ok, reason = is_public_webhook_url(args.webhook_url)
        if not ok:
            emit({"error": f"webhook_url is not publicly reachable: {reason}", "webhook_url": args.webhook_url}, 400)
            return
    payload = build_create_payload(
        url=args.url,
        goal=args.goal,
        schedule=args.schedule,
        name=args.name,
        webhook_url=args.webhook_url,
        inbox_token=args.inbox_token,
        judge_enabled=not args.no_judge,
    )
    status, body = api_request("POST", "/v2/monitor", payload)
    if status < 400:
        data = body.get("data") if isinstance(body.get("data"), dict) else body
        monitor_id = data.get("id")
        if monitor_id:
            entries = [e for e in load_registry() if e.get("id") != monitor_id]
            entries.append(
                {
                    "id": monitor_id,
                    "name": data.get("name") or payload["name"],
                    "url": args.url,
                    "goal": args.goal,
                    "schedule": data.get("schedule") or payload["schedule"],
                    "webhook_url": args.webhook_url,
                    "estimatedCreditsPerMonth": data.get("estimatedCreditsPerMonth"),
                    "createdAt": data.get("createdAt") or dt.datetime.now(dt.timezone.utc).isoformat(),
                }
            )
            save_registry(entries)
    emit(body, status)


def cmd_list(_args: argparse.Namespace) -> None:
    emit({"monitors": load_registry(), "registry": str(registry_path())})


def cmd_status(args: argparse.Namespace) -> None:
    status, monitor = api_request("GET", f"/v2/monitor/{urllib.parse.quote(args.id, safe='')}")
    if status >= 400:
        emit(monitor, status)
        return
    checks_status, checks = api_request("GET", f"/v2/monitor/{urllib.parse.quote(args.id, safe='')}/checks")
    emit({"monitor": monitor, "checksStatus": checks_status, "checks": checks})


def cmd_trigger(args: argparse.Namespace) -> None:
    status, body = api_request("POST", f"/v2/monitor/{urllib.parse.quote(args.id, safe='')}/trigger", {})
    emit(body, status)


def cmd_set_status(monitor_id: str, new_status: str) -> None:
    status, body = api_request("PATCH", f"/v2/monitor/{urllib.parse.quote(monitor_id, safe='')}", {"status": new_status})
    emit(body, status)


def cmd_delete(args: argparse.Namespace) -> None:
    status, body = api_request("DELETE", f"/v2/monitor/{urllib.parse.quote(args.id, safe='')}")
    if status < 400 or status == 404:
        entries = [e for e in load_registry() if e.get("id") != args.id]
        save_registry(entries)
    emit(body, status)


def cmd_diff(args: argparse.Namespace) -> None:
    s1, b1 = api_request("POST", "/v2/scrape", {"url": args.url_a, "formats": ["markdown"]}, timeout=90)
    if s1 >= 400:
        emit({"error": "failed to scrape url_a", "status": s1, "response": b1}, s1)
        return
    s2, b2 = api_request("POST", "/v2/scrape", {"url": args.url_b, "formats": ["markdown"]}, timeout=90)
    if s2 >= 400:
        emit({"error": "failed to scrape url_b", "status": s2, "response": b2}, s2)
        return
    md1 = ((b1.get("data") or {}).get("markdown") or "").splitlines()
    md2 = ((b2.get("data") or {}).get("markdown") or "").splitlines()
    diff_lines = list(difflib.unified_diff(md1, md2, fromfile=args.url_a, tofile=args.url_b, lineterm=""))
    emit({"changed": bool(diff_lines), "url_a": args.url_a, "url_b": args.url_b, "diff": "\n".join(diff_lines)})


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Firecrawl v2 change-driven monitor helper")
    sub = parser.add_subparsers(dest="command", required=True)

    p = sub.add_parser("webhook-check", help="Check whether this deployment exposes a public HTTPS webhook host")
    p.add_argument("--host", default=None, help="Optional URL to check instead of FRAGMENT_HOST")
    p.set_defaults(func=cmd_webhook_check)

    p = sub.add_parser("create", help="Create a change-driven Firecrawl /v2/monitor")
    p.add_argument("--url", required=True, help="Webpage URL to monitor")
    p.add_argument("--goal", required=True, help="Plain-English description of what changes matter")
    p.add_argument("--schedule", default="every 6 hours", help="Schedule text or 5-field cron (default: 'every 6 hours')")
    p.add_argument("--name", default=None, help="Optional monitor display name")
    p.add_argument("--webhook-url", default=None, help="Optional public HTTPS Fragment inbox URL")
    p.add_argument("--inbox-token", default=None, help="Optional x-fragment-inbox-token for the inbox URL")
    p.add_argument("--no-judge", action="store_true", help="Disable AI change judge")
    p.set_defaults(func=cmd_create)

    p = sub.add_parser("list", help="List this agent's locally tracked monitor IDs")
    p.set_defaults(func=cmd_list)

    p = sub.add_parser("status", help="Inspect one monitor and its recent checks by ID")
    p.add_argument("id", help="Monitor ID")
    p.set_defaults(func=cmd_status)

    p = sub.add_parser("trigger", help="Run an immediate check on one monitor by ID")
    p.add_argument("id", help="Monitor ID")
    p.set_defaults(func=cmd_trigger)

    p = sub.add_parser("pause", help="Pause a monitor by ID")
    p.add_argument("id", help="Monitor ID")
    p.set_defaults(func=lambda a: cmd_set_status(a.id, "paused"))

    p = sub.add_parser("resume", help="Resume a paused monitor by ID")
    p.add_argument("id", help="Monitor ID")
    p.set_defaults(func=lambda a: cmd_set_status(a.id, "active"))

    p = sub.add_parser("delete", help="Delete a monitor by ID")
    p.add_argument("id", help="Monitor ID")
    p.set_defaults(func=cmd_delete)

    p = sub.add_parser("diff", help="Compare two webpage URLs and emit a unified diff")
    p.add_argument("url_a", help="Earlier / baseline URL")
    p.add_argument("url_b", help="Updated / target URL")
    p.set_defaults(func=cmd_diff)

    return parser


def main(argv: list[str] | None = None) -> None:
    parser = build_parser()
    args = parser.parse_args(argv)
    args.func(args)


if __name__ == "__main__":
    main()
