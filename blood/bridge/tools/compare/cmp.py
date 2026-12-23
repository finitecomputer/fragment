import sys,re,json,os,collections
root=sys.argv[1]; a,b=sys.argv[2],sys.argv[3]
def rd(n,f): 
    try: return open(f'{root}/{n}/{f}','rb').read()
    except FileNotFoundError: return b''
def norm(t):
    t=re.sub(r'127\.0\.0\.1:\d+','HOST',t); t=re.sub(r'(?i)sec-websocket-key: \S+','sec-websocket-key: KEY',t)
    t=re.sub(r'"life":"[0-9a-f]{32}"','"life":"L"',t); t=re.sub(r'(?m)^[0-9a-f]{8} \{','SUM {',t); t=re.sub(r'"snapshot":"[0-9a-f]{64}"','"snapshot":"SHA"',t)
    t=re.sub(r'\b1[789]\d{8,11}\b','TS',t)
    return t
def heads(n):
    d=rd(n,'wire'); per=collections.OrderedDict()
    i=0
    for m in re.finditer(rb'\n@@(\d+) (\d+)\n',d): 
        c=int(m.group(1)); l=int(m.group(2)); per.setdefault(c,b''); per[c]+=d[m.end():m.end()+l]
    out=[]
    for c,x in per.items():
        while x:
            m=re.match(rb'(GET|POST|PUT|DELETE|HEAD) [^\r]*\r\n',x)
            if not m: break
            e=x.find(b'\r\n\r\n')
            if e<0: break
            h=x[:e].decode('latin1'); L=re.search(r'(?i)content-length: (\d+)',h); n2=int(L.group(1)) if L else 0
            body=x[e+4:e+4+n2]; out.append((norm(h),norm(body.decode('utf8','replace')))); x=x[e+4+n2:]
    return out
ha,hb=heads(a),heads(b)
print('requests on the wire',len(ha),len(hb))
def shape(h): 
    L=h[0].split('\r\n'); return (L[0],tuple(sorted(x.lower() if not x.lower().startswith('content-length') else 'content-length' for x in L[1:])))
sa,sb=set(map(shape,ha)),set(map(shape,hb))
for s in sorted(sa-sb): print(' only',a,s)
for s in sorted(sb-sa): print(' only',b,s)
order=lambda hs:set((h[0].split(' ')[0],tuple(x.split(':')[0] for x in h[0].split('\r\n')[1:])) for h in hs)
print(' header orders',a,sorted(order(ha))); print(' header orders',b,sorted(order(hb)))
ba,bb=set((h[0].split('\r\n')[0],h[1]) for h in ha if h[1]),set((h[0].split('\r\n')[0],h[1]) for h in hb if h[1])
print('bodies',len(ba),len(bb))
for s in sorted(ba-bb): print(' only',a,s[0][:90],s[1][:300])
for s in sorted(bb-ba): print(' only',b,s[0][:90],s[1][:300])
for f in ['records','drafts','held','order']:
    x,y=norm(rd(a,f).decode()).splitlines(),norm(rd(b,f).decode()).splitlines()
    print(f,len(x),len(y),'same' if x==y else 'same but the order' if sorted(x)==sorted(y) else 'DIFFER')
    if sorted(x)!=sorted(y):
        cx,cy=collections.Counter(x),collections.Counter(y)
        for k in list((cx-cy))[:8]: print('  only',a,k[:260])
        for k in list((cy-cx))[:8]: print('  only',b,k[:260])
for st in ['state-1-running','state-2-held','state-3-stopped','state-4-after']:
    fs=lambda n:sorted(os.path.relpath(os.path.join(r,f),f'{root}/{n}/{st}') for r,_,g in os.walk(f'{root}/{n}/{st}') for f in g)
    x,y=fs(a),fs(b); print(st,x if x==y else (x,y))
    for f in x:
        if f not in y: continue
        p,q=norm(rd(a,f'{st}/{f}').decode('utf8','replace')),norm(rd(b,f'{st}/{f}').decode('utf8','replace'))
        q2=lambda t:re.sub(r'"[0-9a-f]{64}"','"SHA"',t)
        print('  ',f,len(p),len(q),'same' if p==q else 'same but digests' if q2(p)==q2(q) else 'DIFFER')
        if q2(p)!=q2(q):
            i=next((i for i in range(min(len(p),len(q))) if p[i]!=q[i]),min(len(p),len(q))); print('     ',a,p[max(0,i-120):i+160]); print('     ',b,q[max(0,i-120):i+160])
def events(n,f):
    c=collections.Counter()
    for l in rd(n,f).decode().splitlines():
        try: o=json.loads(l)
        except Exception: c['RAW '+l[:100]]+=1; continue
        c[(o.get('event'),tuple(o))]+=1
    return c
for f in ['log','log2']:
    x,y=events(a,f),events(b,f)
    print(f,'events',sum(x.values()),sum(y.values()))
    for k in sorted(set(x)-set(y),key=str): print('  only',a,k,x[k])
    for k in sorted(set(y)-set(x),key=str): print('  only',b,k,y[k])
