import os, re
import sys
FLOWMAN, CAELUMORA = sys.argv[1], sys.argv[2]  # roots of the two projects
def count(root, ext, test_pred, strip_inline):
    main=test=0
    for d,_,fs in os.walk(root):
        if any(x in d for x in ('/target','/work','/.claude','/spark-2','/spark-3.0','/spark-3.1','/spark-3.2','/spark-3.3','/spark-3.4')): continue
        for f in fs:
            if not f.endswith(ext): continue
            p=os.path.join(d,f); L=open(p,encoding='utf-8').read().split('\n')
            code=lambda ls: sum(1 for l in ls if l.strip() and not l.strip().startswith(('//','*','/*')))
            if test_pred(p): test+=code(L); continue
            if strip_inline:
                for i,l in enumerate(L):
                    if l.startswith('#[cfg(test)]') and i+1<len(L) and re.match(r'(pub(\(\w+\))? )?mod tests', L[i+1]):
                        test+=code(L[i:]); L=L[:i]; break
            main+=code(L)
    print(root, 'main code', main, 'test code', test, 'ratio %.2f'%(test/main))
isT=lambda p: any(x in p for x in ('/test/','/tests/','channel_tests','/testing','suite.rs')) or p.endswith('/tests.rs') or p.endswith('Test.scala')
count(FLOWMAN,'.scala',isT,False)
count(CAELUMORA,'.rs',isT,True)
