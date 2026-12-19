"""Traits in Caelumora: Crate, Zahl der Implementierungen und der Stellen, die den Namen nennen."""
import os, re, collections, sys
ROOT = sys.argv[1] if len(sys.argv) > 1 else '/opt/kaya/style/caelumora-2'
def is_test(p):
    return any(x in p for x in ('/tests/', 'channel_tests', '/testing', 'suite.rs')) or p.endswith('/tests.rs')
src = {}
for d, _, fs in os.walk(ROOT):
    if any(x in d for x in ('/target', '/work', '/.claude', 'node_modules')): continue
    for f in fs:
        if f.endswith('.rs'):
            p = os.path.join(d, f)
            t = open(p, encoding='utf-8').read()
            m = re.search(r'^#\[cfg\(test\)\]\n(pub(\(\w+\))? )?mod tests', t, re.M)
            src[p] = (t[:m.start()] if m else t, is_test(p))
traits = {}
for p, (t, test) in src.items():
    if test: continue
    for m in re.finditer(r'^\s*(pub(\([\w:]+\))?\s+)?trait\s+(\w+)', t, re.M):
        traits[m.group(3)] = p.replace(ROOT + '/', '').split('/')[0]
rows = []
for name, crate in traits.items():
    impls = uses = 0
    for p, (t, test) in src.items():
        if test: continue
        impls += len(re.findall(r'\bimpl\b[^{;]*\b%s\b[^{;]*\bfor\b' % name, t))
        uses += len(re.findall(r'\b%s\b' % name, t))
    rows.append((crate, name, impls, uses))
for r in sorted(rows): print('%-28s %-32s impls=%-3d mentions=%d' % r)
