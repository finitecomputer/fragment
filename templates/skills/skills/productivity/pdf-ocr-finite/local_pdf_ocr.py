#!/usr/bin/env python3
"""100% local, zero-network PDF text + Tesseract OCR extractor for Fragment agents."""

from __future__ import annotations

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import os
import pathlib
import shutil
import subprocess
import sys
import time
import unicodedata

import pymupdf

MAX_AUTO_WORKERS = 2  # Matches production container 2 vCPU / 6 GiB RAM budget.
MAX_WORKERS = 4
MIN_DPI = 72
MAX_DPI = 400
# Exact Debian Trixie pins (identical on amd64 and arm64 in the pinned Hermes image).
TESSERACT_OCR_PKG = "tesseract-ocr=5.5.0-1+b1"
TESSERACT_ENG_PKG = "tesseract-ocr-eng=1:4.1.0-2"


def fold(text: str) -> str:
    text = text.replace("ø", "o").replace("Ø", "O")
    nfkd = unicodedata.normalize("NFKD", text)
    return "".join(ch for ch in nfkd if not unicodedata.combining(ch)).lower()


def parse_page_spec(spec: str | None, total_pages: int) -> list[int]:
    """Parse 1-based inclusive page spec like '1-5,8,12-15' into 0-based indices."""
    if not spec:
        return list(range(total_pages))
    indices: list[int] = []
    seen: set[int] = set()
    for part in spec.split(","):
        part = part.strip()
        if not part:
            continue
        if "-" in part:
            lo_s, hi_s = part.split("-", 1)
            lo = max(1, int(lo_s.strip()))
            hi = min(total_pages, int(hi_s.strip()))
            rng = range(lo - 1, hi)
        else:
            p = int(part)
            if p < 1 or p > total_pages:
                continue
            rng = range(p - 1, p)
        for idx in rng:
            if idx not in seen:
                seen.add(idx)
                indices.append(idx)
    return indices


def _page_has_large_image(page: pymupdf.Page, area_ratio: float = 0.40) -> bool:
    """Detect mixed-content pages (e.g. a scanned exhibit with a digital header/Bates stamp)."""
    page_area = float(page.rect.get_area())
    if page_area <= 0:
        return False
    for info in page.get_image_info(xrefs=False):
        bbox = info.get("bbox")
        if not bbox or len(bbox) != 4:
            continue
        w = max(0.0, float(bbox[2]) - float(bbox[0]))
        h = max(0.0, float(bbox[3]) - float(bbox[1]))
        if (w * h) / page_area >= area_ratio:
            return True
    return False


def _norm_line(line: str) -> str:
    return " ".join(fold(line).split())


def _merge_text_and_ocr(existing_text: str, ocr_text: str) -> tuple[str, str]:
    """Combine selectable text and OCR text by occurrence count.

    Each selectable line cancels at most one matching OCR line; repeated OCR lines
    not present in the selectable text (e.g. duplicate receipt line items) are preserved.
    """
    if not existing_text:
        return "ocr", ocr_text
    if not ocr_text:
        return "text", existing_text

    remaining = Counter(
        norm for line in existing_text.splitlines() if (norm := _norm_line(line))
    )

    extra_lines: list[str] = []
    for raw_line in ocr_text.splitlines():
        norm = _norm_line(raw_line)
        if not norm:
            continue
        if remaining[norm] > 0:
            remaining[norm] -= 1
            continue
        extra_lines.append(raw_line.strip())

    if not extra_lines:
        return "text", existing_text
    return "mixed", f"{existing_text}\n\n" + "\n".join(extra_lines)


def _ocr_png_item(
    item: tuple[int, str, bytes, str, str, int],
) -> tuple[int, str, str]:
    """Run Tesseract on pre-rendered PNG bytes (never touches PyMuPDF across threads)."""
    idx, existing_text, png_bytes, tesseract_bin, lang, psm = item
    env = os.environ.copy()
    env["OMP_THREAD_LIMIT"] = "1"
    proc = subprocess.run(
        [tesseract_bin, "stdin", "stdout", "-l", lang, "--psm", str(psm)],
        input=png_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
        check=False,
    )
    if proc.returncode != 0:
        err = proc.stderr.decode("utf-8", errors="replace").strip()
        raise RuntimeError(f"tesseract failed on page {idx + 1}: {err or proc.returncode}")
    ocr_text = proc.stdout.decode("utf-8", errors="replace").strip()
    mode, merged = _merge_text_and_ocr(existing_text, ocr_text)
    return (idx + 1, mode, merged)


def _ensure_tesseract() -> str:
    """Return path to `tesseract`, installing it on demand (~5s) on a fresh container."""
    tesseract_bin = shutil.which("tesseract")
    if tesseract_bin:
        return tesseract_bin

    cmd = [
        "apt-get",
        "install",
        "-y",
        "--no-install-recommends",
        TESSERACT_OCR_PKG,
        TESSERACT_ENG_PKG,
    ]
    if os.geteuid() != 0 and shutil.which("sudo"):
        cmd = ["sudo", "-n", "DEBIAN_FRONTEND=noninteractive", *cmd]

    env = os.environ.copy()
    env["DEBIAN_FRONTEND"] = "noninteractive"
    print(f"Installing {TESSERACT_OCR_PKG} and {TESSERACT_ENG_PKG} on demand...", file=sys.stderr)
    proc = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, env=env, check=False)
    tesseract_bin = shutil.which("tesseract")
    if proc.returncode != 0 or not tesseract_bin:
        err = proc.stderr.decode("utf-8", errors="replace").strip()
        raise FileNotFoundError(
            "tesseract is not installed and automatic install failed"
            + (f": {err}" if err else "")
            + f". Install manually with: sudo apt-get install -y --no-install-recommends {TESSERACT_OCR_PKG} {TESSERACT_ENG_PKG}"
        )
    return tesseract_bin


def extract_pdf(
    pdf_path: pathlib.Path,
    pages_spec: str | None = None,
    dpi: int = 220,
    min_text_chars: int = 40,
    force_ocr: bool = False,
    workers: int = 0,
    lang: str = "eng",
    psm: int = 3,
) -> tuple[list[tuple[int, str, str]], float]:
    """Return list of (1-based page_num, mode['text'|'ocr'|'mixed'], text) and elapsed seconds."""
    t0 = time.perf_counter()
    dpi = max(MIN_DPI, min(MAX_DPI, dpi))
    doc = pymupdf.open(pdf_path)
    text_results: dict[int, tuple[int, str, str]] = {}
    ocr_jobs: list[tuple[int, str, bytes]] = []
    try:
        if doc.needs_pass:
            raise PermissionError(
                f"{pdf_path.name} is password-protected; unlock it first before running local OCR."
            )
        indices = parse_page_spec(pages_spec, len(doc))
        # PyMuPDF is not thread-safe: keep all PDF reading and rasterization on the main thread.
        for idx in indices:
            page = doc[idx]
            text = "" if force_ocr else page.get_text("text").strip()
            # Always OCR large embedded images regardless of selectable caption/note length.
            needs_ocr = force_ocr or len(text) < min_text_chars or _page_has_large_image(page)
            if not needs_ocr:
                text_results[idx] = (idx + 1, "text", text)
            else:
                pix = page.get_pixmap(dpi=dpi, alpha=False)
                ocr_jobs.append((idx, "" if force_ocr else text, pix.tobytes("png")))
    finally:
        doc.close()

    ocr_results: dict[int, tuple[int, str, str]] = {}
    if ocr_jobs:
        tesseract_bin = _ensure_tesseract()
        if workers <= 0:
            n_workers = min(MAX_AUTO_WORKERS, len(ocr_jobs)) if len(ocr_jobs) >= 2 else 1
        else:
            n_workers = max(1, min(MAX_WORKERS, workers, len(ocr_jobs)))

        payloads = [(idx, txt, png, tesseract_bin, lang, psm) for idx, txt, png in ocr_jobs]
        if n_workers == 1:
            for item in map(_ocr_png_item, payloads):
                ocr_results[item[0] - 1] = item
        else:
            with ThreadPoolExecutor(max_workers=n_workers) as ex:
                for item in ex.map(_ocr_png_item, payloads):
                    ocr_results[item[0] - 1] = item

    results = [text_results[i] if i in text_results else ocr_results[i] for i in indices]
    return results, time.perf_counter() - t0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Fast 100% private local PDF text + Tesseract OCR extractor."
    )
    parser.add_argument("pdf", help="Path to local PDF file")
    parser.add_argument("--pages", default=None, help="Optional 1-based page range, e.g. 1-5,10")
    parser.add_argument("--dpi", type=int, default=220, help="Raster DPI for OCR pages (default: 220, clamped 72-400)")
    parser.add_argument("--workers", type=int, default=0, help="OCR worker threads (default: auto up to 2; max 4)")
    parser.add_argument("--lang", default="eng", help="Tesseract language pack (default: eng)")
    parser.add_argument("--psm", type=int, default=3, help="Tesseract page segmentation mode (default: 3; use 6 for dense tables)")
    parser.add_argument("--force-ocr", action="store_true", help="Run OCR on every selected page even if a text layer exists")
    parser.add_argument("--search", action="append", default=[], help="Filter output to pages matching any term (repeatable)")
    parser.add_argument("--out", default=None, help="Write full markdown output to this file path")
    parser.add_argument("--max-chars", type=int, default=45000, help="Stdout cap in chars (default: 45000; 0 = unlimited)")
    args = parser.parse_args(argv)

    pdf_path = pathlib.Path(args.pdf)
    if not pdf_path.is_file():
        print(f"File not found: {pdf_path}", file=sys.stderr)
        return 2

    try:
        pages, elapsed = extract_pdf(
            pdf_path,
            pages_spec=args.pages,
            dpi=args.dpi,
            force_ocr=args.force_ocr,
            workers=args.workers,
            lang=args.lang,
            psm=args.psm,
        )
    except PermissionError as exc:
        print(str(exc), file=sys.stderr)
        return 3
    except (FileNotFoundError, RuntimeError) as exc:
        print(str(exc), file=sys.stderr)
        return 2

    ocr_count = sum(1 for _, mode, _ in pages if mode in ("ocr", "mixed"))
    text_count = len(pages) - ocr_count

    terms = [fold(t) for t in args.search if t.strip()]
    sections: list[str] = []
    for pnum, mode, content in pages:
        if terms:
            folded = fold(content)
            if not any(t in folded for t in terms):
                continue
        sections.append(f"## Page {pnum} ({mode})\n\n{content or '(no text detected)'}")

    header = (
        f"# Local OCR Output: {pdf_path.name}\n"
        f"Pages processed: {len(pages)} ({text_count} text, {ocr_count} local OCR) in {elapsed:.2f}s (local Tesseract OCR, $0)\n"
    )
    if terms:
        header += f"Matched pages for {args.search}: {len(sections)}/{len(pages)}\n"

    full_md = header + "\n" + ("\n\n".join(sections) if sections else "(no matching pages)") + "\n"

    if args.out:
        out_path = pathlib.Path(args.out)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(full_md, encoding="utf-8")
        print(f"Wrote {len(full_md)} chars to {out_path} ({len(pages)} pages, {ocr_count} OCR, {elapsed:.2f}s)")
        return 0

    if args.max_chars > 0 and len(full_md) > args.max_chars:
        print(full_md[: args.max_chars])
        print(f"\n... [truncated at {args.max_chars} chars of {len(full_md)}; re-run with --pages or --search or --out]", file=sys.stderr)
    else:
        print(full_md, end="")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
