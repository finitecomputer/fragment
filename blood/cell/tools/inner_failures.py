"""Where a Blood `X catch {…}` also takes a failure that a `?` INSIDE X raises (`try X` does not: tested).
Rust's `f(g()?).map_err(…)` / `.ok()` lets g's own failure leave the function. python3 cell/tools/inner_failures.py FILE…"""
import re, sys
def blank(s):
    # strings and comments to spaces, `$`{…} holes too (kept simple: a hole's code is looked at as text)
    out=[]; i=0; n=len(s)
    while i<n:
        if s.startswith('//',i):
            j=s.find('\n',i); j=n if j<0 else j; out.append(' '*(j-i)); i=j; continue
        m=re.match(r'r(#+)"',s[i:])
        if m and (i==0 or not s[i-1].isalnum()):
            end='"'+m.group(1); j=s.find(end,i+len(m.group(0))); j=j+len(end)
            out.append(re.sub(r'[^\n]',' ',s[i:j])); i=j; continue
        if s[i]=='"':
            j=i+1; depth=0
            while j<n:
                if s[j]=='\\': j+=2; continue
                if s.startswith('${',j): depth+=1; j+=2; continue
                if depth and s[j]=='{': depth+=1
                if depth and s[j]=='}': depth-=1
                elif not depth and s[j]=='"': break
                j+=1
            out.append(re.sub(r'[^\n]','_',s[i:j+1])); i=j+1; continue
        if s[i]=="'" and re.match(r"'(\\.|[^\\])'",s[i:]):
            k=len(re.match(r"'(\\.|[^\\])'",s[i:]).group(0)); out.append('_'*k); i+=k; continue
        out.append(s[i]); i+=1
    return ''.join(out)
O,C='([{',')]}'
def inner(x):
    """`?` at depth ≥ 1 of x, that is no `??`; whether it is in a brace"""
    d=[]; hits=[]
    i=0
    while i<len(x):
        c=x[i]
        if c in O: d.append(c)
        elif c in C and d: d.pop()
        elif c=='?':
            if x[i:i+2]=='??': i+=2; continue
            if d: hits.append('{' in d)
        i+=1
    return hits
for f in sys.argv[1:]:
    s=open(f).read(); b=blank(s); line=lambda i: b.count('\n',0,i)+1
    for m in re.finditer(r'\bcatch\b',b):
        j=m.start(); d=0; i=j-1
        while i>=0:
            c=b[i]
            if c in C: d+=1
            elif c in O:
                if d==0: break
                d-=1
            elif d==0 and c in ',\n;=' and not (c=='=' and b[i+1:i+2]=='=') : break
            i-=1
        x=b[i+1:j]
        h=inner(x)
        if h: print(f"{f}:{line(m.start())}: catch{' (in a closure)' if all(h) else ''}: "+' '.join(s[i+1:j].split())[:230])
