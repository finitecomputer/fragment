# copies.py DIR...: names bound to a COPY (an `is`/let-else pattern, xs[i], find, get, last) that are then changed.
# LOST: nothing reads the name after its last change, so the change goes nowhere. used: it is read after (look at it).
import re,sys,os
MUT=r'push|push_char|insert|remove|clear|retain|pop|truncate|extend|append_\w+|append|sort\w*|dedup|drain\w*|reverse|edit|swap\w*|resize'
def blocks(L):
    # top-level items: from a line at column 0 opening `{` to the `}` at column 0
    s=None
    for i,l in enumerate(L):
        if s is None and re.match(r'(@\w+.*\s)?(pub |priv )?(fn|test|impl)\b',l): s=i
        if s is not None and (l.startswith('}') or (i==s and l.rstrip().endswith('}'))):
            yield s,i; s=None
def scan(p):
    L=open(p).read().split('\n')
    for a,b in blocks(L):
        for i in range(a,b+1):
            l=re.sub(r'//.*','',L[i]); names=[]
            for m in re.finditer(r'\bis \.\w+(\([^()]*(?:\([^()]*\)[^()]*)*\)|\s*\{[^}]*\})',l):
                names+= [(n,'is') for n in re.findall(r'\b([a-z_]\w*)\b(?!\s*[:(.])',m.group(1))]
            m=re.match(r'\s*let \.\w+\s*[({](.*)[)}] = ',l)
            if m: names+=[(n,'let-else') for n in re.findall(r'\b([a-z_]\w*)\b',m.group(1))]
            m=re.match(r'\s*let (\w+)(?:: [^=]+)? = (.+?)$',l)
            if m and '.clone()' not in m.group(2) and '.to_owned()' not in m.group(2):
                e=m.group(2).strip()
                if re.search(r'^[\w.]+\[[^\]]*\](\.\w+)*$',e) and not re.search(r'\.\.',e): names.append((m.group(1),'index'))
                elif re.search(r'\.(find|get|last|first)\(|\bseq\.(find|last|find_map)\(',e) : names.append((m.group(1),'found'))
            m=re.match(r'\s*for (\w+) in (.*)\{',l)
            if m and re.search(r'\.(filter|map|clone|keep)\(|seq\.(keep|map)\(',m.group(2)): names.append((m.group(1),'for over a copy'))
            for n,how in names:
                if n in('true','false','_','move','mut'): continue
                ind=len(L[i])-len(L[i].lstrip()); end=b
                # scope: an `is` in an if: to the matching close; else rest of the item until dedent
                for j in range(i+1,b+1):
                    if L[j].strip() and len(L[j])-len(L[j].lstrip())<ind+(1 if how in('is','for over a copy') else 0): end=j; break
                last=None; muts=[]
                for j in range(i if how=='is' else i+1,end+1):
                    t=re.sub(r'//.*','',L[j]); t2=re.sub(r'"(?:[^"\\$]|\\.)*"','""',t)
                    if j>i and re.search(r'\blet \(?[^=]*\b%s\b[^=]* = '%n,t2): break
                    if (how in('is','let-else') and re.search(r'(?:^\s*|[{;]\s*|=> )%s\s*([-+|&*^]?=)(?![=>])'%n,t2)) or re.search(r'(?<![\w.])%s((\.\w+)|(\[[^\]]*\]))+\s*([-+|&*^]?=)(?!=)'%n,t2) or re.search(r'(?<![\w.])%s(\.\w+)*\.(%s)\('%(n,MUT),t2) or re.search(r'\bmut %s\b'%n,t2):
                        muts.append(j); last=j
                if not muts: continue
                rest='\n'.join(re.sub(r'//.*','',x) for x in L[last+1:end+1])
                used=bool(re.search(r'(?<![\w.])%s\b'%n,rest))
                print(('used' if used else 'LOST'),f'{p}:{i+1}',how,n,'| changed at',muts[0]+1,'|',L[muts[0]].strip()[:110])
for d in sys.argv[1:]:
    if d.endswith('.blood'): scan(d); continue
    for r,_,fs in os.walk(d):
        if '.blood/' in r+'/': continue
        for f in sorted(fs):
            if f.endswith('.blood') and 'embeds' not in f: scan(os.path.join(r,f))
