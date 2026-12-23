# edge.py BIN OUT: what a bridge says to bad settings, and what its screen's port answers, byte for byte.
import subprocess,sys,os,socket,time,re,json,tempfile
bin,out=sys.argv[1],sys.argv[2]; res=[]
d=tempfile.mkdtemp()
def run(args,env,wait=1.2):
    e={'PATH':os.environ['PATH'],'HOME':d,**env}
    p=subprocess.Popen([bin]+args,env=e,cwd=d,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
    try: o,x=p.communicate(timeout=wait); c=p.returncode
    except subprocess.TimeoutExpired: p.terminate(); o,x=p.communicate(timeout=8); c='ran, then %s'%p.returncode
    n=lambda b:re.sub(r'"at":\d+','"at":T',b.decode('utf8','replace')).replace(d,'DIR')
    n2=lambda s:'\n'.join(sorted(l for l in s.splitlines() if c==2 or not re.search('notices|computer.unread|reach|view',l)))
    res.append(repr((args,{k:v.replace(d,'DIR') for k,v in env.items()},c,n(o),n2(n(x)))))
base={'FRAGMENT_API':'http://127.0.0.1:9','BRIDGE_RUNTIME':'script','BRIDGE_STATE_DIR':d+'/s','BRIDGE_MEDIA_DIR':d+'/m','BRIDGE_HOLD':d+'/h','BRIDGE_HELD':d+'/hd','BRIDGE_SAVING':d+'/sv','BRIDGE_RESTORED':d+'/r'}
for a in (['version'],['nonsense'],['version','x'],[''],['pin-check'],['--help']): run(a,{})
run(['run'],{}); run([],{}); run(['run'],{'FRAGMENT_API':''}); run(['run'],{'FRAGMENT_API':'  '}); run(['run'],{'FRAGMENT_API':'nope'}); run(['run'],{'FRAGMENT_API':'https://x'})
for k,v in [('BRIDGE_RUNTIME','wat'),('BRIDGE_RUNTIME','Script'),('BRIDGE_SCRIPT_PACE_MS','x'),('BRIDGE_SCRIPT_PACE_MS','+5'),('BRIDGE_SCRIPT_PACE_MS','-5'),('BRIDGE_SCRIPT_PACE_MS',' 5'),('BRIDGE_SCRIPT_PACE_MS',''),('BRIDGE_SCRIPT_PACE_MS','99999999999999999999'),('BRIDGE_SCRIPT_PACE_MS','5.0'),
  ('BRIDGE_RUNTIME','relay'),('BRIDGE_SCREEN_LISTEN','x'),('BRIDGE_SCREEN_LISTEN','127.0.0.1'),('BRIDGE_SCREEN_LISTEN','localhost:80'),('BRIDGE_HELD_LEAVE_OUT',' '.join('p%d'%i for i in range(400))),('BRIDGE_HELD_LEAVE_OUT','../x'),('BRIDGE_HELD_LEAVE_OUT','a b/*'),('BRIDGE_SIMPLEX_BIN','rel'),('BRIDGE_CLAUDE_BIN','rel'),('BRIDGE_CODEX_BIN','/x')]:
    run(['run'],{**base,k:v})
run(['run'],{**base,'BRIDGE_SCREEN_LISTEN':'127.0.0.1:0','BRIDGE_SCREEN_RFB':'x'})
run(['run'],{**base,'BRIDGE_SIMPLEX_BIN':'/x','BRIDGE_SIMPLEX_DIR':'rel'})
run(['run'],{**base,'BRIDGE_RUNTIME':'relay','BRIDGE_RELAY_SECRET_FILE':d+'/none'})
open(d+'/empty','w').write(' \n'); run(['run'],{**base,'BRIDGE_RUNTIME':'relay','BRIDGE_RELAY_SECRET_FILE':d+'/empty'})
run(['run'],{**base,'BRIDGE_RUNTIME':'relay','BRIDGE_RELAY_SECRET_FILE':d+'/empty','BRIDGE_RELAY_LISTEN':'zz'})
for u,v in [('1000:1000','x'),('x','x'),('1000','x'),('1:-1','x'),('a:1','x'),(':','x')]: run(['run'],{**base,'BRIDGE_CLAUDE_BIN':'/x','BRIDGE_CLAUDE_USER':u})
run(['run'],{**base,'BRIDGE_CLAUDE_BIN':'/x','BRIDGE_CLAUDE_IDLE_MS':'q'})
s=socket.socket(); s.bind(('127.0.0.1',0)); port=s.getsockname()[1]; s.listen(1)
run(['run'],{**base,'BRIDGE_SCREEN_LISTEN':'127.0.0.1:%d'%port}); res[-1]=res[-1].replace(str(port),'PORT'); s.close()
# the screen's port
page=d+'/page'; os.makedirs(page+'/vendor'); 
for f,b in {'index.html':'<p>x</p>','a.js':'1','a.mjs':'1','a.css':'x','a.svg':'<svg/>','a.png':'p','a.woff2':'w','a.txt':'t','noext':'n','vendor/b.js':'2','UP.HTML':'u'}.items(): open(page+'/'+f,'w').write(b)
json.dump({'agents':['juniper--k3x9']},open(d+'/agents.json','w')); json.dump({'screens':[]},open(d+'/screens.json','w'))
p=subprocess.Popen([bin,'run'],env={'PATH':os.environ['PATH'],**base,'BRIDGE_AGENTS_FILE':d+'/agents.json','BRIDGE_SCREENS_FILE':d+'/screens.json','BRIDGE_SCREEN_LISTEN':'127.0.0.1:%d'%port,'BRIDGE_SCREEN_DIR':page},stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
def ask(raw,wait=9):
    for _ in range(100):
        try: c=socket.create_connection(('127.0.0.1',port)); break
        except OSError: time.sleep(.05)
    c.settimeout(wait); c.sendall(raw); got=b''
    try:
        while True:
            x=c.recv(65536)
            if not x: break
            got+=x
            if b'\r\n\r\n' in got and b'connection: close' not in raw.lower(): break
    except OSError as e: got+=b'<<'+str(type(e).__name__).encode()+b'>>'
    c.close(); h,_,b=got.partition(b'\r\n\r\n'); L=h.decode('latin1').split('\r\n')
    L=[L[0]]+sorted(re.sub(r'(?i)^date: .*','date: D',x) for x in L[1:]); res.append(repr((raw[:200],L,b[:400],len(b))).replace(str(port),'PORT'))
H=b'host: 127.0.0.1\r\nconnection: close\r\n'
for path in ['/','/index.html','/a.js','/a.mjs','/a.css','/a.svg','/a.png','/a.woff2','/a.txt','/noext','/vendor/b.js','/vendor','/vendor/','/UP.HTML','/nope','/../agents.json','/%2e%2e/agents.json','/./a.js','/vendor/../a.js','/vendor/./b.js','//a.js','/a.js?x=1','/a.js/','/answer/','/answer','/answer/x','/control','/control?viewer=a&agent=juniper--k3x9','/websockify?viewer=a&agent=juniper--k3x9','/control?viewer=a&agent=juniper--k3x9&x=1','/control?viewer=a%41&agent=juniper--k3x9','/control?viewer=&agent=juniper--k3x9','/control?viewer=a&agent=oak--k3x9','/computer/simplex','/simplex','/simplex/x','/health']:
    for m in ['GET','HEAD','POST','PUT']: ask(('%s %s HTTP/1.1\r\n'%(m,path)).encode()+H+(b'content-length: 0\r\n' if m in('POST','PUT') else b'')+b'\r\n')
def post(path,h,b): ask(('POST %s HTTP/1.1\r\n'%path).encode()+H+h+b'content-length: %d\r\n\r\n'%len(b)+b)
J=b'content-type: application/json\r\n'; A='/answer?agent=juniper--k3x9'
ok=json.dumps({'turn':'t','prompt':'p','option':'o','value':'v'}).encode()
for h,b in [(J,ok),(b'',ok),(b'content-type: text/plain\r\n',ok),(b'content-type: application/json; charset=utf-8\r\n',ok),(b'content-type: APPLICATION/JSON\r\n',ok),(J+b'sec-fetch-site: cross-site\r\n',ok),(J+b'sec-fetch-site: none\r\n',ok),(J+b'sec-fetch-site: same-origin\r\n',ok),(J,b''),(J,b'{}'),(J,b'[]'),(J,b'{"turn":1}'),(J,b'x'*20000),(J,json.dumps({'turn':'t'*257,'prompt':'p','option':'o','value':'v'}).encode()),(J,json.dumps({'turn':'t','prompt':'p','option':'o','value':''}).encode())]: post(A,h,b)
post('/answer',J,ok); post('/answer?agent=oak--k3x9',J,ok); post('/answer?agent=Bad',J,ok)
W=b'connection: upgrade\r\nupgrade: websocket\r\nsec-websocket-version: 13\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\nhost: 127.0.0.1\r\n'
for path in ['/control?viewer=a&agent=juniper--k3x9','/websockify?viewer=a&agent=juniper--k3x9','/control?viewer=a','/control?viewer=a&agent=oak--k3x9']:
    for h in [b'',b'origin: http://x\r\n',b'sec-fetch-site: same-origin\r\n']: ask(b'GET '+path.encode()+b' HTTP/1.1\r\n'+W+h+b'\r\n',4)
ask(b'GET /control?viewer=a&agent=juniper--k3x9 HTTP/1.1\r\n'+W.replace(b'13',b'8')+b'\r\n',4)
ask(b'NOPE\r\n\r\n',4); ask(b'GET / HTTP/1.0\r\n\r\n',4)
p.terminate(); res.append('ended %s'%p.wait(9))
open(out,'w').write('\n'.join(res)+'\n')
