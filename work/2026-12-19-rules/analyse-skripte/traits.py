import os, re, statistics
import sys
FLOWMAN, CAELUMORA = sys.argv[1], sys.argv[2]  # roots of the two projects
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'names2.py')).read().split('def camel')[0])
def blocks(name, root, ext, pat, member):
    res=[]
    for p in files(root, ext):
        L=open(p,encoding='utf-8').read().split('\n')
        for i,l in enumerate(L):
            m=re.match(pat,l)
            if not m or not l.rstrip().endswith('{'): continue
            ind=len(l)-len(l.lstrip()); n=0; k=i+1
            while k<len(L):
                s=L[k]
                if s.strip().startswith('}') and len(s)-len(s.lstrip())==ind: break
                if re.match(r'\s{%d}%s'%(ind+4, member), s): n+=1
                k+=1
            res.append((n,m.group(m.lastindex),p.split('/')[-1]))
    ns=sorted(r[0] for r in res)
    print(f"{name}: count={len(res)} methods median={ns[len(ns)//2]} mean={statistics.mean(ns):.1f} p90={ns[int(len(ns)*.9)]} max={ns[-1]} ; >=10: {sum(1 for x in ns if x>=10)}")
    print("   widest:", sorted(res,reverse=True)[:8])
blocks('flowman traits+abstract classes',FLOWMAN,'.scala', r'\s*(sealed\s+)?(trait|abstract class)\s+(\w+)', r'(override\s+|protected\s+|final\s+)*def\s')
blocks('caelumora traits',CAELUMORA,'.rs', r'\s*(pub(\(\w+\))?\s+)?trait\s+(\w+)', r'(async\s+)?fn\s')
