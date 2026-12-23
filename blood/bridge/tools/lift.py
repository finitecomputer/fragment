"""lift.py SPEC: closures bound with `let` become priv fns.
Each spec line: file | test or fn name (substring) | closure | new name | captures `a: T, b: U` or - | what follows the parameters, e.g. `-> str fails { X }`
Captures may end in `= p: T, q: U`, which replaces the closure's own parameters (to give them types).
A new name of `!` drops the closure's let and inlines nothing (just removes)."""
import re,sys
def match_brace(t,i):
    # i at '{'; returns index after the matching '}' (strings and chars aware)
    d=0;n=len(t)
    while i<n:
        c=t[i]
        if t.startswith('//',i):
            i=t.index('\n',i);continue
        if c=='"':
            if t.startswith('"""',i):
                i=t.index('"""',i+3)+3;continue
            i+=1
            while t[i]!='"':
                if t[i]=='\\': i+=2;continue
                if t.startswith('${',i): i=match_brace(t,i+1);continue
                i+=1
            i+=1;continue
        if t.startswith('r#"',i):
            i=t.index('"#',i)+2;continue
        if c=="'":
            m=re.match(r"'(\\.[^']*|[^'\\])'",t[i:])
            if m: i+=m.end();continue
        if c=='{': d+=1
        elif c=='}':
            d-=1
            if d==0: return i+1
        i+=1
    raise SystemExit('unbalanced')
for raw in (open(sys.argv[1]) if len(sys.argv)>1 else sys.stdin):
    raw=raw.rstrip('\n')
    if not raw.strip() or raw.startswith('#'): continue
    f,where,name,new,caps,sig=[x.strip() for x in raw.split('|',5)]
    given=None
    if '=' in caps: caps,given=[x.strip() for x in caps.split('=',1)]; caps=caps or '-'
    p='bridge/'+f+'.blood'; t=open(p).read()
    m=re.search(r'^(?:test "[^"\n]*'+re.escape(where)+r'[^"\n]*"|(?:priv |pub )?fn '+re.escape(where)+r'\b[^\n]*) ?\{?$',t,re.M)
    if not m:
        print('NO BLOCK',raw);continue
    b=t.index('{',m.end()-1); e=match_brace(t,b)
    block=t[b:e]
    k=re.search(r'\n( *)let '+re.escape(name)+r' = (\{)',block)
    if not k:
        print('NO LET',raw);continue
    s=k.start(2); q=match_brace(block,s)
    inner=block[s+1:q-1]
    # split the params from the body at the first top-level =>
    d=0;i=0
    while i<len(inner):
        c=inner[i]
        if c in '([{': d+=1
        elif c in ')]}': d-=1
        elif d==0 and inner.startswith('=>',i): break
        i+=1
    params=inner[:i].strip(); body=inner[i+2:]
    ind=len(k.group(1))
    if '\n' in body.strip('\n') or body.startswith('\n'):
        lines=body.strip('\n').rstrip().split('\n')
        if not body.startswith('\n'): lines[0]=' '*(ind+4)+lines[0].strip()
        lines=[l[ind:] if l[:ind].strip()=='' else l for l in lines]
        body='\n'.join(lines)
    else: body='    '+body.strip()
    if params.startswith('(') : params=re.sub(r'^\((.*)\)( *->.*)?$',r'\1',params)
    params=re.sub(r'\b(_)\b','_',params)
    if given is not None: params=given
    capl=[] if caps=='-' else [c.strip() for c in re.split(r',(?![^<(\[]*[>)\]])',caps)]
    capn=[('mut '+c.split(':')[0].replace('mut ','').strip()) if c.startswith('mut ') else c.split(':')[0].strip() for c in capl]
    fn=f"priv fn {new}({', '.join(capl+([params] if params else []))}) {sig} {{\n{body}\n}}\n\n".replace('  {',' {')
    rest=block[:k.start()]+block[q:]
    pre=', '.join(capn)
    def call(mm):
        after=rest[mm.end():mm.end()+1]
        return new+'('+pre+((', ' if after!=')' else '') if pre else '')
    rest=re.sub(r'(?<!\w)(?<!(?<!\.)\.)'+re.escape(name)+r'\(',call,rest)
    ps=[c.split(':')[0].replace('mut ','').replace('move ','').strip() for c in re.split(r',(?![^<(\[]*[>)\]])',params) if c.strip()]
    vs=['x','y','z'][:len(ps)]
    head='{ '+', '.join(vs)+' => ' if vs else '{ => '
    rest=re.sub(r'([(,] ?)'+re.escape(name)+r'(?=\))',lambda m:m.group(1)+head+new+'('+', '.join(capn+vs)+') }',rest)
    # above the block's doc comment
    top=m.start()
    while True:
        prev=t.rfind('\n',0,top-1)+1
        if t[prev:top].startswith('///'): top=prev
        else: break
    t=t[:top]+fn+t[top:b]+rest+t[e:]
    open(p,'w').write(t)
    left=re.findall(r'(?<!\w)(?<!(?<!\.)\.)'+re.escape(name)+r'(?![\w(:])',rest)
    if left and name!=new: print('still named',name,len(left),raw[:80])
