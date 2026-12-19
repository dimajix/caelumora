"""Traits nach dem Grund ihrer Existenz: Grenze zwischen Crates (in einem Crate definiert, in
einem anderen implementiert), Naht für Tests (auch in Testcode implementiert), Erweiterungspunkt
(mehrere Implementierungen im Produktivcode) oder sonstiges (eine Implementierung, im selben Crate)."""
import os, re, sys, collections
ROOT = sys.argv[1]
def is_test(p): return any(x in p for x in ('/tests/', 'channel_tests', '/testing', 'suite.rs')) or p.endswith('/tests.rs')
files = []
for d, _, fs in os.walk(ROOT):
    if any(x in d for x in ('/target', '/work', '/.claude')): continue
    for f in fs:
        if f.endswith('.rs'):
            p = os.path.join(d, f); t = open(p, encoding='utf-8').read()
            m = re.search(r'^#\[cfg\(test\)\]\n(pub(\(\w+\))? )?mod tests', t, re.M)
            crate = p.replace(ROOT + '/', '').split('/')[0]
            if is_test(p): files.append((crate, True, t))
            else:
                files.append((crate, False, t[:m.start()] if m else t))
                if m: files.append((crate, True, t[m.start():]))
traits = {}
for crate, test, t in files:
    if test: continue
    for m in re.finditer(r'^\s*(pub(\([\w:]+\))?\s+)?trait\s+(\w+)', t, re.M): traits[m.group(3)] = crate
out = collections.defaultdict(list)
for name, crate in traits.items():
    prod_crates = []; test_impls = 0
    for c, test, t in files:
        n = len(re.findall(r'\bimpl\b[^{;]*\b%s\b[^{;]*\bfor\b' % name, t))
        if test: test_impls += n
        else: prod_crates += [c] * n
    if len(prod_crates) >= 2 and len(set(prod_crates)) >= 1 and len(prod_crates) > 1: k = 'Erweiterungspunkt (>=2 Impl.)'
    elif prod_crates and prod_crates[0] != crate: k = 'Grenze zwischen Crates'
    elif test_impls: k = 'Naht für Tests'
    elif not prod_crates: k = 'ohne Implementierung (Blanket/generisch)'
    else: k = 'eine Implementierung im selben Crate'
    out[k].append(name)
for k, v in sorted(out.items(), key=lambda x: -len(x[1])): print('%-42s %3d  %s' % (k, len(v), ', '.join(sorted(v))))
