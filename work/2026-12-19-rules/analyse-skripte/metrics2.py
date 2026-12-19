import os, re, collections, statistics
import sys
FLOWMAN, CAELUMORA = sys.argv[1], sys.argv[2]  # roots of the two projects
def is_test(p):
    return any(x in p for x in ('/test/','/tests/','channel_tests','/testing','suite.rs')) or p.endswith('/tests.rs') or p.endswith('Test.scala')
def files(root, ext):
    for d,_,fs in os.walk(root):
        if any(x in d for x in ('/target','/work','/.claude','node_modules','/spark-2','/spark-3.0','/spark-3.1','/spark-3.2','/spark-3.3','/spark-3.4')): continue
        for f in fs:
            p=os.path.join(d,f)
            if f.endswith(ext) and not is_test(p): yield p
def strip_rust_tests(L):
    for i,l in enumerate(L):
        if l.startswith('#[cfg(test)]') and i+1<len(L) and re.match(r'(pub(\(\w+\))? )?mod tests', L[i+1]): return L[:i]
    return L
def doc(name, root, ext):
    code=docl=empty=0; files_n=0; lens=[]
    for p in files(root, ext):
        L=open(p,encoding='utf-8').read().split('\n'); files_n+=1
        if ext=='.rs': L=strip_rust_tests(L)
        else:
            # drop license header
            if L and L[0].startswith('/*') and any('License' in x for x in L[:16]):
                k=next(i for i,x in enumerate(L) if x.strip().endswith('*/')); L=L[k+1:]
        lens.append(len(L))
        inb=False
        for l in L:
            s=l.strip()
            if not s: continue
            if ext=='.rs':
                if s.startswith('///') or s.startswith('//!'):
                    t=s[3:].strip()
                    if t in ('','# Errors'): empty+=1
                    else: docl+=1
                elif s.startswith('//'): pass
                else: code+=1
            else:
                if inb or s.startswith('/*'):
                    inb = not s.endswith('*/')
                    t=s.lstrip('/*').rstrip('*/').strip()
                    if t=='' or re.fullmatch(r'@(return|param\s+\w+|throws\s*\w*)', t): empty+=1
                    else: docl+=1
                    continue
                if s.startswith('//'): continue
                code+=1
    lens.sort()
    print(f"{name}: files={files_n} median_file={lens[len(lens)//2]} p90={lens[int(len(lens)*.9)]}  code={code} doc_text={docl} doc_empty/markup={empty}  doc_text/code={docl/code:.2f}")
doc('flowman', FLOWMAN, '.scala')
doc('caelumora', CAELUMORA, '.rs')
