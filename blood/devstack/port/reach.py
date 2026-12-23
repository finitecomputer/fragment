"""Finds what `blood check` passes and `blood build` refuses ([lower], [access] malformed) in a `pub fn` no test reaches.

In a COPY of the checkout's blood/ (it writes into the files), it adds after each file's code a function per `pub fn` that
calls it with values never made (`base.broken`), and a program that names them all behind a condition that is never true:

    rsync -a --delete --exclude .blood blood/ COPY/ && cd COPY
    python3 .../reach.py . devstack,fakes [SKIP]
    blood build fragment.devstack.programs.reach.main -o /dev/null --dev

SKIP: a file of `package/file.blood:Name` lines to pass over. Generic functions are passed over and named. For another
package: put its linear types in LIN (freed after the call), and what its functions need in `needs` and the program's `provide`.
"""
import re,os,sys
root=sys.argv[1]; pkgs=sys.argv[2].split(","); skip=set(open(sys.argv[3]).read().split()) if len(sys.argv)>3 else set()
def split(s):
    out,d,c=[],0,""
    prev=""; bar=False
    for ch in s:
        if ch=="|": d+=-1 if bar else 1; bar=not bar
        if ch in "([{<": d+=1
        elif ch in ")]}": d-=1
        elif ch==">" and prev!="-": d-=1
        if ch=="," and d==0: out.append(c); c=""
        else: c+=ch
        prev=ch
    if c.strip(): out.append(c)
    return [x.strip() for x in out]
def close(s,i):
    d=0
    for k in range(i,len(s)):
        if s[k]=="(": d+=1
        elif s[k]==")":
            d-=1
            if d==0: return k
def val(t):
    t=t.strip()
    if t.startswith("[") and t.endswith("]") and ";" not in t: return f"[{val(t[1:-1])}]"
    m=re.match(r"\|([^|]*)\|\s*(?:->\s*(.*?))?(?:\s(?:from|needs|fails)\s.*)?$",t)
    if m:
        ps=split(m.group(1)); names=", ".join(("mut " if p.startswith("mut ") else "")+f"_a{i}" for i,p in enumerate(ps))
        return "{ "+(names+" " if ps else "")+f"=> base.broken<{m.group(2) or '()'}>(\"\") }}"
    if t.startswith("("):
        k=close(t,0); rest=t[k+1:].strip()
        if rest.startswith("->"):
            ps=split(t[1:k]); r=re.split(r"\s(?:needs|fails)\s",rest[2:])[0].strip()
            names=", ".join(("mut " if p.startswith("mut ") else "")+f"_a{i}" for i,p in enumerate(ps))
            return "{ "+(names+" " if ps else "")+f"=> base.broken<{r}>(\"\") }}"
        if k==len(t)-1: return "("+", ".join(val(p) for p in split(t[1:k]))+")"
    m=re.match(r"Option<(.*)>$",t)
    if m: return f"Option.Some({val(m.group(1))})" if "[" in m.group(1) or "->" in m.group(1) else f'base.broken<{t}>("")'
    return f'base.broken<{t}>("")'
LINF="CodeStorage Server Mailer Mover Observability Oidc OpenRouter PushService Slack Stripe Telegram Upstream WorkersAi WorkOs ".split()
LIN="Building Reading Stack NodeOptions Node OpenBao Renewer Macrofiche DroppingAtStart Held RunDir Termination PublicInbox".split()
def lin(t,p):
    b=t.strip().split(".")[-1]
    if p=="fakes": return b in LINF and "ergs" not in b
    return p=="devstack" and b in LIN and not t.strip().endswith("node.Node") and not (t.strip()=="Node" and FILE=="node.blood")
def free(t,v):
    return f"{v}.free(_st)" if t.strip().split(".")[-1]=="Node" else f"{v}.free()"
FILE=""
names=[]; n=0
for p in pkgs:
    for f in sorted(os.listdir(os.path.join(root,p))):
        if not f.endswith(".blood") or f.endswith("_tests.blood") or f in("package.blood",) or f.endswith("_embeds.blood"): continue
        path=os.path.join(root,p,f); s=open(path).read()
        s=s.split("\n// REACH\n")[0]
        ns=re.search(r"^namespace ([\w.]+)",s,re.M).group(1)
        out=[]; FILE=f
        for l in s.split("\n"):
            m=re.match(r"pub fn ([\w.]+)\(",l)
            if not m or "<" in l[:m.end()]: 
                if l.startswith("pub fn"): print("generic",f,l[:100])
                continue
            i=m.end()-1; k=close(l,i); ps=split(l[i+1:k]); tail=l[k+1:]
            n+=1; key=f"{p}/{f}:{m.group(1)}"
            if key in skip: continue
            args=[];lets=[];after=[]
            for j,a in enumerate(ps):
                a=re.sub(r"\s*=\s*[^>].*$","",a) if " = " in a else a
                if ":" not in a: print("odd",l[:200]); raise SystemExit
                nm,t=a.split(":",1); nm=nm.strip()
                if lin(t,p) and not nm.startswith("move "):
                    lets.append(f"    let v{j}: {t.strip()} = base.broken<{t.strip()}>(\"\")"); after.append("    "+free(t,f"v{j}")); args.append(("mut " if nm.startswith("mut ") else "")+f"v{j}")
                elif nm.startswith("mut "): lets.append(f"    let v{j}: {t.strip()} = {val(t)}"); args.append(f"mut v{j}")
                elif nm.startswith("move "): lets.append(f"    let v{j}: {t.strip()} = {val(t)}"); args.append(f"move v{j}")
                else: args.append(val(t))
            needs=re.search(r"needs (\{[^}]*\})",tail); needs=" needs { task.All, rusqlite.Raw }"
            call=f"{m.group(1)}({', '.join(args)})"
            ret=re.match(r"\s*->\s*(.*?)\s*(?:needs|fails|\{)",tail); ret=ret.group(1) if ret else "()"
            fl="fails" in tail
            if fl: call="try "+call
            tup=split(ret[1:-1]) if ret.startswith("(") else []
            if lin(ret,p): line=(f"    match move ({call}) {{ .Ok(r) => {free(ret,'r')}, .Err(_) => {{}} }}" if fl else f"    let r = {call}\n    {free(ret,'r')}")
            elif tup and lin(tup[0],p): line=f"    match move ({call}) {{ .Ok((r, _)) => {free(tup[0],'r')}, .Err(_) => {{}} }}"
            else: line=f"    let _ = {call}"
            if "_st)" in line+"".join(after): lets.insert(0,"    let _st: fragment.devstack.Stack = base.broken<fragment.devstack.Stack>(\"\")"); after.append("    _st.free()")
            r=f"reach_{n}"
            out.append(f"/// {key}\npub fn {r}(){needs} {{\n"+"\n".join(lets+[line]+after)+"\n}\n")
            names.append((ns,r,needs,key))
        open(path,"w").write(s+("\n// REACH\n"+"\n".join(out) if out else ""))
d=os.path.join(root,"devstack/programs/reach.blood")
if os.path.exists(os.path.join(root,"devstack/programs/child.blood")):
    body="\n".join(f"            {ns}.{r}() // {key}" for ns,r,_,key in names)
    open(d,"w").write(f"namespace fragment.devstack.programs.reach\n\npub fn main() {{\n    provide {{ task.Host, rusqlite.Raw }} {{\n        if os.env(\"NEVER_SET_BY_ANYONE\") is .Some(_) {{\n{body}\n        }}\n    }}\n}}\n")
print(n,"pub fns",len(names),"called")
