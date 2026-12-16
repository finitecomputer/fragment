//! Helper contract tests for `pdf-ocr-finite/local_pdf_ocr.py` (PR #1799):
//! - Mixed pages with a large embedded scanned exhibit run OCR regardless of digital
//!   caption/note length (both below and above 300 selectable characters).
//! - Default extraction and `--search` both recover values present only in the scanned image.
//! - Combining selectable text and whole-page OCR preserves each visible line once (no duplicates).
#![cfg(unix)]

use std::process::Command;

const HELPER: &str = "../../templates/skills/skills/productivity/pdf-ocr-finite/local_pdf_ocr.py";

#[test]
fn local_pdf_ocr_recovers_mixed_page_images_above_and_below_300_chars_and_deduplicates_lines() {
    let script = r###"
import contextlib, importlib.util, io, pathlib, subprocess, sys, tempfile, types

# Stub pymupdf + tesseract so this test runs cleanly in stdlib-only CI runners.
class FakeRect:
    def __init__(self, area):
        self._area = area
    def get_area(self):
        return self._area

class FakePixmap:
    def __init__(self, tag):
        self._tag = tag.encode("utf-8")
    def tobytes(self, fmt="png"):
        return self._tag

class FakePage:
    def __init__(self, text, image_boxes, tag, page_area=1000.0):
        self._text = text
        self._boxes = image_boxes
        self._tag = tag
        self.rect = FakeRect(page_area)
    def get_text(self, mode="text"):
        return self._text
    def get_image_info(self, xrefs=False):
        return [{"bbox": b} for b in self._boxes]
    def get_pixmap(self, dpi=220, alpha=False):
        return FakePixmap(self._tag)

class FakeDoc:
    def __init__(self, pages, needs_pass=False):
        self._pages = pages
        self.needs_pass = needs_pass
    def __len__(self):
        return len(self._pages)
    def __getitem__(self, idx):
        return self._pages[idx]
    def close(self):
        pass

short_note = "Reimbursement cover note (short, <300 chars).\nSubmitted by Finance."
long_note = (
    "Reimbursement cover note with extensive digital audit commentary exceeding 300 characters. "
    "Department: Operations. Cost center: CC-4021. Approved by regional controller after reviewing "
    "vendor receipt attachments, travel justification, per-diem policy compliance, and quarterly "
    "budget variance reconciliation notes for FY2026 Q4 closeout.\n"
    "Submitted by Finance."
)
assert len(short_note) < 300 and len(long_note) > 300

# Page 1: mixed page (<300 chars selectable text) + large scanned receipt (60% area)
# Page 2: mixed page (>300 chars selectable text) + large scanned receipt (60% area)
# Page 3: short digital receipt (<40 chars) whose text is identical in text layer and OCR
# Page 4: shared selectable "Receipt" heading + two identical scanned charges ("Bus fare $2.50")
pages_fixture = [
    FakePage(short_note, [(0, 0, 30, 20)], "PAGE1_SCAN"),
    FakePage(long_note, [(0, 0, 30, 20)], "PAGE2_SCAN"),
    FakePage("Total due: $125.00", [], "PAGE3_SHORT_DIGITAL"),
    FakePage("Receipt\nApproved by regional controller.", [(0, 0, 30, 20)], "PAGE4_REPEATED_CHARGES"),
]

ocr_by_tag = {
    b"PAGE1_SCAN": short_note + "\nTotal due: $125.00\nReceipt ID: RCPT-SHORT-1",
    b"PAGE2_SCAN": long_note + "\nTotal due: $482.50\nReceipt ID: RCPT-LONG-2",
    b"PAGE3_SHORT_DIGITAL": "Total due: $125.00",
    b"PAGE4_REPEATED_CHARGES": "Receipt\nBus fare $2.50\nBus fare $2.50\nApproved by regional",
}

fake_pymupdf = types.ModuleType("pymupdf")
fake_pymupdf.Page = FakePage
fake_pymupdf.open = lambda path: FakeDoc(pages_fixture)
sys.modules["pymupdf"] = fake_pymupdf

spec = importlib.util.spec_from_file_location("local_pdf_ocr", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

mod.shutil.which = lambda name: "/usr/bin/tesseract" if name == "tesseract" else None
def fake_run(cmd, input=None, stdout=None, stderr=None, env=None, check=False):
    text = ocr_by_tag[input]
    return subprocess.CompletedProcess(cmd, 0, stdout=text.encode("utf-8"), stderr=b"")
mod.subprocess.run = fake_run

with tempfile.NamedTemporaryFile(suffix=".pdf") as tf:
    # 1. Default command must recover image-only totals on BOTH sides of 300 chars
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        rc = mod.main([tf.name])
    assert rc == 0, rc
    out = buf.getvalue()
    assert "Total due: $125.00" in out and "RCPT-SHORT-1" in out, out
    assert "Total due: $482.50" in out and "RCPT-LONG-2" in out, out
    assert "## Page 1 (mixed)" in out, out
    assert "## Page 2 (mixed)" in out, out

    # Deduplication check: page 3 short digital receipt must NOT print "Total due: $125.00" twice,
    # and page 1/2 notes must not duplicate "Submitted by Finance."
    page3_section = out.split("## Page 3", 1)[1].split("## Page 4", 1)[0]
    assert page3_section.count("Total due: $125.00") == 1, page3_section
    page2_section = out.split("## Page 2", 1)[1].split("## Page 3", 1)[0]
    assert page2_section.count("Submitted by Finance.") == 1, page2_section

    # Occurrence-based merge check: shared "Receipt" heading appears once, while BOTH identical
    # scanned "Bus fare $2.50" rows and distinct substring row "Approved by regional" are preserved.
    page4_section = out.split("## Page 4", 1)[1]
    assert page4_section.count("Receipt") == 1, page4_section
    assert page4_section.count("Bus fare $2.50") == 2, page4_section
    assert "Approved by regional" in page4_section, page4_section

    # 2. --search must recover the image-only value on the >300-char mixed page
    buf2 = io.StringIO()
    with contextlib.redirect_stdout(buf2):
        rc2 = mod.main([tf.name, "--search", "$482.50"])
    assert rc2 == 0, rc2
    out2 = buf2.getvalue()
    assert "Matched pages for ['$482.50']: 1/4" in out2, out2
    assert "## Page 2 (mixed)" in out2 and "RCPT-LONG-2" in out2, out2

    # 3. On-demand installer must use exact pinned Debian package versions
    install_cmds = []
    which_calls = {"n": 0}
    def fake_which(name):
        if name == "sudo":
            return "/usr/bin/sudo"
        if name == "tesseract":
            which_calls["n"] += 1
            return None if which_calls["n"] == 1 else "/usr/bin/tesseract"
        return None
    def fake_install_run(cmd, stdout=None, stderr=None, env=None, check=False):
        install_cmds.append(cmd)
        return subprocess.CompletedProcess(cmd, 0, stdout=b"", stderr=b"")
    mod.shutil.which = fake_which
    mod.subprocess.run = fake_install_run
    assert mod._ensure_tesseract() == "/usr/bin/tesseract"
    assert len(install_cmds) == 1
    assert mod.TESSERACT_OCR_PKG in install_cmds[0], install_cmds[0]
    assert mod.TESSERACT_ENG_PKG in install_cmds[0], install_cmds[0]
"###;

    let out = Command::new("python3")
        .args(["-I", "-B", "-c", script, HELPER])
        .output()
        .expect("python3 must run");
    assert!(
        out.status.success(),
        "python suite failed (status={:?})\nstdout:\n{}\nstderr:\n{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
