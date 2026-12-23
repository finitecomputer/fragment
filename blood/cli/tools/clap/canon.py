import json,sys
inn,outt,dst,ns,name=sys.argv[1:6]
def q(s): return '"'+s.replace('\\','\\\\').replace('"','\\"').replace('$','$$').replace('\n','\\n')+'"'
L=[]
for a,o in zip(open(inn),open(outt)):
    a=json.loads(a)[1:]; o=json.loads(o)
    if 'err' in o: e={'text':o['err'],'fault':o['stderr']}
    else:
        m=o['ok']; path=[]
        while m['sub']: path.append(m['sub'][0]); m=m['sub'][1]
        g={}; root=o['ok']['args']
        for k,(src,raw,fl) in m['args'].items():
            if k in('host','json','verbose'): continue
            if raw==['false'] and 'Default' in src: continue
            g[k]=[] if fl is True else raw
        glob=lambda k:(root.get(k) if root.get(k) and 'Default' not in root[k][0] else None)
        e={'path':path,'given':g,'host':(glob('host') or [0,None])[1],'json':bool(glob('json')),'verbose':bool(glob('verbose'))}
    L.append(json.dumps({"line":a,"want":e},ensure_ascii=False,sort_keys=True))
open(dst,'w').write(f'namespace {ns}\n\npub const {name}: str = '+q('\n'.join(L))+'\n')
print(len(L))
