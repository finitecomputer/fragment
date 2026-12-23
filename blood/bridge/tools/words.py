#!/usr/bin/env python3
"""words.py RUST BLOOD…: the fixed words of RUST's string literals that no
BLOOD file has (in code or in a comment). The drafter lower-cases a local
const inside strings too ("2.4 GB" became "2.4 gb"), and joins or cuts lines."""
import re, sys
rust = open(sys.argv[1]).read()
blood = "\n".join(open(p).read() for p in sys.argv[2:])
def bare(s): return re.sub(r"\s+", " ", re.sub(r"\\n|\\t|\\r|\\0", " ", s).replace("\\", ""))
B = bare(blood); B2 = B.replace(" ", "")
def literals(s):
    i, n, out = 0, len(s), []
    while i < n:
        if s.startswith("//", i):
            i = s.find("\n", i); i = n if i < 0 else i; continue
        if s.startswith("/*", i): i = s.index("*/", i) + 2; continue
        m = re.match(r'b?r(#*)"', s[i:]) if (i == 0 or not (s[i-1].isalnum() or s[i-1] == "_")) else None
        if m:
            end = '"' + m.group(1); a = i + m.end(); b = s.index(end, a); out.append((s.count("\n", 0, i) + 1, s[a:b])); i = b + len(end); continue
        if s[i] == "'":
            m = re.match(r"'(\\.[^']*|[^\\'])'", s[i:]); i += m.end() if m else 1; continue
        if s[i] == '"':
            j = i + 1
            while s[j] != '"': j += 2 if s[j] == "\\" else 1
            out.append((s.count("\n", 0, i) + 1, re.sub(r"\\\n\s*", "", s[i+1:j]))); i = j + 1; continue
        i += 1
    return out
bad = 0
for line, lit in literals(rust):
    for part in re.split(r"\{[^{}\"]*\}", lit):
        p = bare(part.replace("{{", "{").replace("}}", "}")).strip()
        if len(re.sub(r"[^A-Za-z]", "", p)) < 2: continue
        if p in B or p.replace(" ", "") in B2: continue
        bad += 1; print(f"{sys.argv[1].split('/')[-1]}:{line}: {p[:160]!r}")
print(bad, "missing")
