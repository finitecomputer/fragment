# strings.py: lines that begin inside a string in the Rust, and are in the Blood with other leading spaces
# (the drafter took 4 off inside `mod tests`): FILE:LINE of the Blood, had, wants. --fix FILE... puts them right.
import re,sys,os,glob
R='../crates/core/src'
def lines(t,rust):
    out=[];i=0;n=0;st=None;was=None;nl=0
    while i<len(t):
        c=t[i]
        if was and not st and out and out[-1][0]==n: out[-1]=(n,t[nl:i-(1 if was[0]=='s' else len(was[1]))])   # only what is in the string
        was=st
        if c=='\n': nl=i+1
        if c=='\n':
            n+=1
            if st: out.append((n,t[i+1:(t.find('\n',i+1)+1 or len(t)+1)-1]))
        elif st:
            if st[0]=='s':
                if c=='\\':
                    if t[i+1:i+2]=='\n': # a joined line: its spaces are no text
                        n+=1; i+=1
                    i+=1; continue_=True
                elif c=='"': st=None
            elif t.startswith(st[1],i): i+=len(st[1])-1; st=None
        else:
            m=re.match(r'b?r(#*)"',t[i:]) if c in 'rb' and not re.match(r'\w',t[i-1:i] or ' ') else None
            if t.startswith('//',i): i=(t.find('\n',i)+1 or len(t)+1)-2
            elif m: st=('r','"'+m.group(1)); i+=len(m.group(0))-1
            elif c=='"': st=('s',)
            elif c=="'":
                m=re.match(r"'(\\.[^']*|[^'\\])'",t[i:])
                if m: i+=len(m.group(0))-1
        i+=1
    return out
fix='--fix' in sys.argv; only=set(a for a in sys.argv[1:] if a!='--fix'); tot=0
rs={}
for r,_,fs in os.walk(R):
    for f in fs:
        if f.endswith('.rs'): rs[os.path.relpath(os.path.join(r,f),R)[:-3]]=lines(open(os.path.join(r,f)).read(),True)
want={}
for k,v in rs.items():
    for _,l in v:
        if l.strip(): want.setdefault(l.strip(),set()).add(l)
for r,_,fs in os.walk('core'):
    for f in sorted(fs):
        p=os.path.join(r,f)
        if not f.endswith('.blood') or 'embeds' in f or (only and p not in only): continue
        t=open(p).read(); L=t.split('\n'); ch=0
        for n,l in lines(t,False):
            w=want.get(l.strip())
            if l.strip() not in ('','}','{') and w and l not in w:
                x=sorted(w); tot+=1; ch+=1
                if fix and len(x)==1: L[n]=x[0]+L[n][len(l):]
                elif not fix and ch<=2: print(f'{p}:{n+1} has {len(l)-len(l.lstrip())} spaces, wants {[len(y)-len(y.lstrip()) for y in x]} | {l.strip()[:70]}')
        if ch and not fix: print('  ',p,ch,'lines')
        if ch and fix: open(p,'w').write('\n'.join(L)); print(p,ch)
print(tot)
