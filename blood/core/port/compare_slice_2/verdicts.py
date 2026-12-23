import os,re,sys,glob
S=os.path.dirname(os.path.abspath(__file__))
# cases where one side answers and the other refuses, or both refuse for another reason
for f in sorted(glob.glob(S+'/diff/*.txt')):
    t=open(f).read(); tag=os.path.basename(f)[:-4]
    if not t: continue
    n={'one refuses':[], 'both refuse':0, 'both answer':[]}
    for x in ('\n'+t).split('\n== ')[1:]:
        h,rest=x.split('\n-- rust\n',1); r,b=rest.split('\n-- blood\n',1); b=b.rstrip('\n'); r=r.rstrip('\n')
        R=r[:2] in('E ','D ','M '); B=b[:2] in('E ','D ','M ')
        if R and B: n['both refuse']+=1
        elif R!=B: n['one refuses'].append((h,r,b))
        else: n['both answer'].append((h,r,b))
    print(tag,{k:(v if isinstance(v,int) else len(v)) for k,v in n.items()})
    for h,r,b in n['one refuses'][:6]+n['both answer'][:3]: print('   ',h.replace('\n',' ')[:330],'\n      R',r[:160].replace('\n','|'),'\n      B',b[:160].replace('\n','|'))
