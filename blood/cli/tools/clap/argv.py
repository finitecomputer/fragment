import json,random,sys,os
S=os.environ['S']; n=int(sys.argv[1]); random.seed(int(sys.argv[2])); out=sys.argv[3]
spec=json.load(open(S+'/spec.json'))
cmds=[]
def w(c,p):
    cmds.append((c,p))
    for s in c['subs']:
        if s['name']!='help': w(s,p+[s['name']])
w(spec,[])
VAL=['x','todo','a,b','','5','-5','+7','0','99999999999999999999','4294967296','1.5','-1','nan','inf','1e3','.5','5.','abc=def','k=v','=','a b','--','-','help','list','members','hybrid','lexica','user','passwrd','dail','daily','nip98','0123456789abcdef0123456789abcdef','GITHUB_TOKEN','lower','ünï','-x','--json','add','9223372036854775808','18446744073709551615','18446744073709551616',"it's",'"q"','\n','1h30m',' 5','0x5','1_000','+','1e400','infinity','NaN','+.5','e5']
def typo(s):
    s=list(s); k=random.random()
    if not s: return 'q'
    i=random.randrange(len(s))
    if k<.3: s.pop(i)
    elif k<.6: s.insert(i,random.choice('abestr-'))
    elif k<.8 and len(s)>1:
        j=min(i+1,len(s)-1); s[i],s[j]=s[j],s[i]
    else: s[i]=random.choice('aeiorst')
    return ''.join(s)
def val(a):
    if a['possible'] and random.random()<.7: return random.choice(a['possible'])[0]
    if random.random()<.5: return random.choice(['x','5','todo','1'])
    return random.choice(VAL)
def one():
    c,p=random.choice(cmds); argv=[]
    if random.random()<.03: argv.append(random.choice(['--json','--verbose','--host=h','--host']))
    for x in p:
        argv.append(typo(x) if random.random()<.03 else x)
        if random.random()<.02: argv.append(random.choice(['--json','--verbose','--host','-h','--help','help','--version','-V']))
    args=[a for a in c['args'] if a['id'] not in('help','version')]
    dens=random.choice([.1,.3,.6]); parts=[]
    pos=[a for a in args if a['positional']]; opt=[a for a in args if not a['positional']]
    for a in opt:
        need=a['required']
        if random.random()<(.93 if need else dens*.6 if not a['global'] else .05):
            for _ in range(random.choice([1]*(3 if a['action']=='Append' else 12)+[2,3])):
                l=a['long']
                if a['aliases'] and random.random()<.5: l=a['aliases'][0]
                if random.random()<.03: l=typo(l)
                t=['--'+l]
                if a['action'] in('Set','Append'):
                    r=random.random()
                    if r<.25: t=['--'+l+'='+val(a)]
                    elif r<.95: t.append(val(a))
                elif random.random()<.03: t=['--'+l+'=x']
                parts.append(t)
    random.shuffle(parts)
    ps=[]
    for a in pos:
        if random.random()<(.93 if a['required'] else .5):
            k=1
            if a['num'] in('1..','1..=2'): k=random.choice([1,2,3])
            for _ in range(k): ps.append([val(a)])
    if random.random()<.04: ps.append([random.choice(VAL)])
    # interleave, positionals kept in order
    merged=parts+ps if random.random()<.3 else None
    if merged is None:
        merged=list(parts); at=0
        for x in ps:
            at=random.randint(at,len(merged)); merged.insert(at,x); at+=1
    for t in merged: argv+=t
    r=random.random()
    if r<.02: argv.insert(random.randint(0,len(argv)),'--')
    elif r<.05: argv.insert(random.randint(0,len(argv)),random.choice(['-h','--help','-V','--version','-x','--jsn','--unknown','--hos','help','-hx','--tempalte','--unknown=1','-','--agnt']))
    return argv
seen=set(); L=[]
if '--help' in sys.argv:
    for c,p in cmds:
        for f in (['-h'],['--help'],[]): L.append(p+f)
        if p: L.append(['help']+p)
        L.append(p+['nonsense'])
        L.append(p+['--nonsense'])
while len(L)<n: L.append(one())
with open(out,'w') as f:
    for a in L:
        k=json.dumps(['fragment']+a,ensure_ascii=False)
        if k not in seen: seen.add(k); f.write(k+'\n')
