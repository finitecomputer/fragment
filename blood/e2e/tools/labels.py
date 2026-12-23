#!/usr/bin/env python3
"""Compares every check's label (`s.ok`, `s.skip`, `s.section`) with the
Rust's, in order: from `blood/`, `python3 e2e/tools/labels.py`. Four files
differ in order alone, where a closure became a function of its own:
box_prices, chat_seed, jobs, public_inbox."""
import re,glob,os,sys
B=os.path.abspath(os.path.join(os.path.dirname(__file__),'..'))
R=os.path.join(B,'../../crates/e2e/src')
import collections
def get(s,rust):
    out=[]
    for m in re.finditer(r'(?<![\w.])(?:s|suite|me|self)\s*\.(ok|skip|section)\(\s*(&?format!\(\s*)?"((?:[^"\\]|\\.)*)"?',s):
        t=m.group(3)
        t=re.split(r'\{|\$',t)[0]
        t=re.sub(r'\\\n\s*','',t)
        out.append((m.group(1),re.sub(r'\\(.)',r'\1',t)[:50]))
    return out
tot=0;bad=0
for f in sorted(glob.glob(R+'/**/*.rs',recursive=True)):
    p=B+'/'+os.path.relpath(f,R)[:-3]+'.blood'
    if not os.path.exists(p): continue
    a=get(open(f).read(),1); extra=''
    if p.endswith('e2e/main.blood'): extra=''.join(open(B+'/suite'+x+'.blood').read() for x in ['','_node','_git','_cli'])
    for q in sorted(glob.glob(p[:-6]+'__*.blood')): extra+=open(q).read()
    b=get(open(p).read()+extra,0); tot+=len(a)
    if a!=b:
        ca,cb=collections.Counter(a),collections.Counter(b)
        print(os.path.relpath(p,B),len(a),len(b),'only rust',list((ca-cb).items())[:4],'only blood',list((cb-ca).items())[:4]); bad+=1
print(tot,'labels',bad,'files differ')
