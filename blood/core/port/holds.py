# holds.py PACKAGE: writes PACKAGE/holds_tests.blood, a test for each namespace that names its `const HOLDS_n: () = { assert … }`.
# Why: Rust looks at `const _: () = assert!(…)` as it compiles. Blood looks at a const only when something names it, so without this
# file a guard that does not hold is refused by nobody (neither check nor test). Run it again when a guard comes or goes.
import re,os,sys
pkg=sys.argv[1]; found={}
for r,ds,fs in os.walk(pkg):
    ds[:]=[d for d in ds if d!='.blood']
    for f in sorted(fs):
        if not f.endswith('.blood') or f=='holds_tests.blood': continue
        ns=None
        for l in open(os.path.join(r,f)):
            m=re.match(r'namespace ([\w.]+)',l)
            if m: ns=m.group(1)
            m=re.match(r'(?:priv |pub )?const (\w+): \(\) = ',l)
            if m: found.setdefault(ns,[]).append((os.path.relpath(os.path.join(r,f),pkg),m.group(1)))
out=['/// What the Rust asserts as it compiles (`const _: () = assert!(…)`) is a const\n/// here, `HOLDS_1` on, beside what it is about. Blood looks at a const only when\n/// something names it: these tests do, and are refused when one does not hold.\n/// Written by core/port/holds.py.']
n=0
for ns in sorted(found):
    names=[c for _,c in sorted(found[ns])]; n+=len(names)
    out.append(f'namespace {ns}\n\ntest "its limits hold together" {{\n'+''.join(f'    let _ = {c}\n' for c in names)+'}\n')
out[0:2]=[out[0]+'\n'+out[1]] if len(out)>1 else out
if n: open(os.path.join(pkg,'holds_tests.blood'),'w').write('\n'.join(out))
print(pkg,n,'guards in',len(found),'namespaces')
