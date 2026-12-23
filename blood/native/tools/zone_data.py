"""Writes native/zone_data.blood from an unpacked jiff-tzdb crate:
python3 native/tools/zone_data.py ~/…/jiff-tzdb-0.1.9 (the version Cargo.lock
names; its data is the IANA Time Zone Database's, public domain).
"""
import base64, os, re, sys

crate = sys.argv[1]
names = open(os.path.join(crate, "tzname.rs")).read()
version = re.search(r'VERSION.*r"(\w+)"', names).group(1)
rows = re.findall(r'\(r"([^"]+)", (\d+)\.\.(\d+)\)', names)
data = open(os.path.join(crate, "concatenated-zoneinfo.dat"), "rb").read()
lines = [base64.b64encode(data[i:i + 3072]).decode() for i in range(0, len(data), 3072)]
with open(os.path.join(os.path.dirname(__file__), "..", "zone_data.blood"), "w") as out:
    out.write(f"""/// Written by tools/zone_data.py from {os.path.basename(os.path.normpath(crate))}. Do not edit.
/// The IANA Time Zone Database {version} (public domain): {len(rows)} names, and the
/// {len(data)} bytes their TZif files share.
namespace zone

/// A name, and where its file begins and ends, a line each.
priv const NAMES: str = r##"
{chr(10).join(" ".join(r) for r in rows)}
"##

/// The files in base64, {3072} bytes of them a line.
priv const FILES: str = r##"{chr(10).join(lines)}
"##
""")
