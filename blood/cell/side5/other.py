# the differences of a scenario's output that are not serde's words alone
import re,sys
t=open(sys.argv[1]).read().split('\n'); out=[]; i=0; words=0; other=[]
serde=re.compile(r'at line \d+ column \d+|the JSON ends early')
while i<len(t):
    if t[i].startswith('DIFFERS'):
        j=i+1
        while j<len(t) and (t[j].startswith('  rust ') or t[j].startswith('  blood')): j+=1
        k=j
        if k<len(t) and t[k].startswith('X '): k+=3
        block='\n'.join(t[i:k])
        if serde.search(block): words+=1
        else: other.append(block)
        i=max(k,i+1)
    else: i+=1
print(words,"serde's words;",len(other),'other'); print('\n--\n'.join(o[:1500] for o in other))
