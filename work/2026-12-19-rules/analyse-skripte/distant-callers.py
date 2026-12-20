"""Lists the `pub(crate)` methods that only one module elsewhere in their crate calls.

Run from Caelumora's root, given the output of `scripts/member-visibility.sh` against the empty tree:

    scripts/member-visibility.sh 4b825dc642cb6eb9a060e54bf8d69288fbee4904 > members.txt
    python3 -I distant-callers.py members.txt

Counts by name, over methods whose name is defined once in the workspace; tests left out.
"""
import re,subprocess,collections,os,sys
members=sys.argv[1]
fs=[f for f in subprocess.run(['git','ls-files','*.rs'],capture_output=True,text=True).stdout.split() if not f.startswith('work/')]
test=lambda f:'/tests/' in f or f.endswith('tests.rs') or 'testing' in f or 'channel_tests' in f
src={}
for f in fs:
    if test(f): continue
    s=open(f,encoding='utf-8').read(); c=s.find('#[cfg(test)]\nmod tests'); src[f]=s if c<0 else s[:c]
alldefs=collections.Counter()
for s in src.values():
    for m in re.finditer(r'\bfn\s+([a-z_][a-z0-9_]*)',s): alldefs[m.group(1)]+=1
mem=[]
for l in open(members,encoding='utf-8'):
    f,ln,t=l.split(':',2)
    if f.startswith('work/') or test(f) or f not in src: continue
    m=re.match(r'\s*pub\(crate\)\s+(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+([a-z_][a-z0-9_]*)',t)
    if m and alldefs[m.group(1)]==1: mem.append((m.group(1),f,int(ln)))
callre=re.compile(r'(?:\.|::)([a-z_][a-z0-9_]*)\s*(?:::<[^>]*>)?\(')
calls=collections.defaultdict(set)
names={n for n,_,_ in mem}
for f,s in src.items():
    for m in callre.finditer(s):
        if m.group(1) in names: calls[m.group(1)].add(f)
def modof(f):
    d,b=os.path.split(f); return d if b in('mod.rs','lib.rs') else os.path.join(d,b[:-3])
def near(f,g):
    a,b=modof(f),modof(g)
    pa=os.path.dirname(a)
    return b.startswith(a) or a.startswith(b) or os.path.dirname(b)==pa
rows=[]
for n,f,ln in mem:
    others=[g for g in calls[n] if g!=f and g.split('/')[0]==f.split('/')[0]]
    far=[g for g in others if not near(f,g)]
    if far and len(others)==1: rows.append((n,f,ln,far[0]))
print(len(mem),'pub(crate)-Methoden mit eindeutigem Namen;',len(rows),'davon nur von genau einem entfernten Modul aufgerufen')
for n,f,ln,g in sorted(rows,key=lambda r:(r[3],r[1])): print(f'| `{n}` | `{f}:{ln}` | `{g}` |')
