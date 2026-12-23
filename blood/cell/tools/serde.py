"""serde.py RUST.rs X.blood: the types both files name whose fields, order, names
or serde attributes differ (a type whose Json is written by hand is only named).
Read each beside the Rust: silence is no proof of a derived impl by hand."""

import re,sys
def strip(s,c): return re.sub(r'^\s*(///|//!|//).*\n','',re.sub(r'(?<!:)//(?!/).*','',s) if c else s,flags=re.M)
r=strip(open(sys.argv[1]).read(),0); b=strip(open(sys.argv[2]).read(),0)
r=r.split('#[cfg(test)]')[0]
def items(s,lang):
    out={}
    for m in re.finditer(r'((?:^[ ]*[#@][^\n]*\n)*)^(?:pub(?:\([a-z]+\))? |priv )?(struct|enum) (\w+)(<[^>]*>)?\s*(\{|\(|;)',s,re.M):
        i=m.end()-1
        if s[i]==';': out[m.group(3)]=(m.group(1),'');continue
        o=s[i]; c={'{':'}','(':')'}[o]; d=0; j=i
        while True:
            if s[j]==o:d+=1
            elif s[j]==c:
                d-=1
                if d==0:break
            j+=1
        out[m.group(3)]=(m.group(1),s[i+1:j])
    return out
R,B=items(r,'r'),items(b,'b')
def norm(t):
    t=t.replace('pub(super) ','').replace('pub(crate) ','').replace('pub(in crate) ','').replace('pub ','').replace('priv ','')
    t=re.sub(r'\bString\b|&\'\w+ str\b|&str\b','str',t); t=re.sub(r"<'\w+>|'\w+ ",'',t)
    t=re.sub(r'\b(crate|fragment_core|fragment_proto|super|self|fragment)(::|\.)','',t); t=t.replace('::','.')
    t=re.sub(r'\b[a-z_]+\.(?=[A-Za-z])','',t)
    t=re.sub(r'\busize\b','u64',t).replace('&','').replace('Value','Value')
    return re.sub(r'\s+',' ',t).strip().rstrip(',')

def key(a,rust):
    """what a serde / Json attribute says, as a set"""
    out=set()
    if rust:
        m=re.search(r'serde\((.*)\)\]?$',a.strip()); 
        if not m: return out
        a=m.group(1)
        skip='skip_serializing_if' in a
        for k in re.split(r',\s*(?![^(]*\))',a):
            k=k.strip()
            if k.startswith('skip_serializing_if'):
                out.add('omit'); continue
            if k=='default': out.add('default'); continue
            m=re.match(r'(\w+)\s*=\s*"(.*)"',k)
            out.add('%s=%s'%(m.group(1),m.group(2)) if m else k)
        if 'omit' in out: out.discard('default')
    else:
        m=re.search(r'Json\((.*)\)',a.strip())
        if not m: return out
        for k in re.split(r',\s*(?![^(]*\))',m.group(1)):
            k=k.strip()
            if ':' not in k: out.add(k); continue
            n,v=[x.strip() for x in k.split(':',1)]
            if n=='omit_empty': out.add('omit'); continue
            out.add(n if v=='true' else '%s=%s'%(n,v.strip('"')))
        if 'omit' in out: out.discard('default')
    return out
def fields(body,rust):
    """name -> (type, attrs)"""
    out={}; at=set(); d=0
    body=re.sub(r'\{([^{}]*)\}',lambda m:'{'+' '.join(m.group(1).split())+'}',body) # a variant's fields on one line
    for l in body.split('\n'):
        l=l.strip().rstrip(',')
        if not l: continue
        if l[0] in '#@': at|=key(l,rust); continue
        l=norm(l); 
        m=re.match(r'(\w+)\s*(?::\s*(.*)|(.*))$',l)
        if not m: out[l]=('',at); at=set(); continue
        out[m.group(1)]=((m.group(2) or m.group(3) or '').strip(),at); at=set()
    return out
def ty(t):
    t=t.replace('BTreeMap','Map').replace('HashMap','Map').replace('BTreeSet','Set').replace('HashSet','Set').replace('Box<','<').replace('v0: ','').replace('Rc<','<').replace('RefCell','').replace('Cell','')
    return re.sub(r'[\s,<>{}]','',t)
quiet='--all' not in sys.argv
for n in R:
    if n not in B:
        if 'erialize' in R[n][0]: print(' ONLY RUST',n)
        continue
    x,y=R[n],B[n]
    rx=set(); 
    for l in x[0].split('\n'): rx|=key(l,True)
    by=set()
    for l in y[0].split('\n'): by|=key(l,False)
    rf,bf=fields(x[1],True),fields(y[1],False)
    ser='erialize' in x[0]
    if not ser: continue
    said=[]
    if list(rf)!=list(bf) and [k for k in rf]!=[k for k in bf] and not (len(rf)==1 and 'transparent' in rx): said.append(('order/names',[k for k in rf if k not in bf],[k for k in bf if k not in rf], 'order' if sorted(rf)==sorted(bf) else ''))
    byhand='derive' not in y[0] or 'Json' not in re.sub(r'std\.Json\(','',y[0])
    if byhand: said.append('by hand')
    elif rx!=by: said.append(('attrs',sorted(rx-by),sorted(by-rx)))
    for k in rf:
        if k in bf:
            if ty(rf[k][0])!=ty(bf[k][0]): said.append((k,rf[k][0],bf[k][0]))
            if rf[k][1]!=bf[k][1] and not byhand: said.append((k,sorted(rf[k][1]),sorted(bf[k][1])))
    if said: print(' ',n,said)
