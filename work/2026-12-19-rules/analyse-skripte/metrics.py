import os, re, sys, statistics, collections
import sys
FLOWMAN, CAELUMORA = sys.argv[1], sys.argv[2]  # roots of the two projects
def files(root, ext, test):
    out=[]
    for d,_,fs in os.walk(root):
        if '/target' in d or '/work' in d or 'node_modules' in d or '/.claude' in d: continue
        for f in fs:
            if f.endswith(ext):
                p=os.path.join(d,f)
                ist = ('/test/' in p or '/tests/' in p or 'channel_tests' in p or f.endswith('_test.rs') or f=='tests.rs' or f.endswith('Test.scala') or 'testing' in p or 'suite.rs' in f)
                if ist==test: out.append(p)
    return out
def stats(name, fl, lang):
    lens=[]; code=0; doc=0; com=0; blank=0; longl=0; total=0; issues=0; linelens=[]
    for p in fl:
        try: L=open(p,encoding='utf-8').read().split('\n')
        except: continue
        # rust: strip inline test module
        if lang=='rs':
            for i,l in enumerate(L):
                if l.startswith('#[cfg(test)]') and i+1<len(L) and L[i+1].startswith('mod tests'):
                    L=L[:i]; break
        lens.append(len(L))
        inblock=False
        for l in L:
            s=l.strip(); total+=1
            if lang=='scala' and s.startswith('*') and inblock: doc+=1;
            if not s: blank+=1; continue
            if lang=='rs':
                if s.startswith('///') or s.startswith('//!'): doc+=1
                elif s.startswith('//'): com+=1
                else: code+=1; linelens.append(len(l))
            else:
                if s.startswith('/**'): doc+=1; inblock=not s.endswith('*/'); continue
                if inblock:
                    if s.endswith('*/'): inblock=False
                    if not s.startswith('*'): doc+=1
                    continue
                if s.startswith('/*'): 
                    com+=1; inblock = not s.endswith('*/'); continue
                if s.startswith('//'): com+=1
                else: code+=1; linelens.append(len(l))
            if len(l)>100: longl+=1
            issues+=len(re.findall(r'issues? \d+', l))
    lens.sort()
    print(f"== {name}: files={len(fl)} lines={sum(lens)} median_file={lens[len(lens)//2]} p90_file={lens[int(len(lens)*.9)]} max={lens[-1]}")
    print(f"   code={code} doc={doc} comment={com} blank={blank} (doc+comment)/code={((doc+com)/code):.2f} doc/code={doc/code:.2f}")
    linelens.sort()
    print(f"   code line len median={linelens[len(linelens)//2]} p95={linelens[int(len(linelens)*.95)]} >100chars={longl/total*100:.1f}%  issue-refs={issues}")
F=FLOWMAN; C=CAELUMORA
stats('flowman main scala', files(F,'.scala',False),'scala')
stats('flowman test scala', files(F,'.scala',True),'scala')
stats('caelumora main rs', files(C,'.rs',False),'rs')
stats('caelumora test rs', files(C,'.rs',True),'rs')
