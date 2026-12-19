"""Methodenfamilien: Namen eines Typs, die denselben Stamm (erstes Wort) teilen.

Rust kennt keine Überladung, Scala schon; für Scala werden daher auch Überladungen gezählt
(derselbe Name mehrfach an einem Typ). Liest die JSON-Dateien von callsites*.py."""
import json, re, sys, collections
def stem(n):
    w = re.findall(r'[a-z0-9]+|[A-Z][a-z0-9]*', n)
    return w[0].lower() if w else n
for f in sys.argv[1:]:
    R = json.load(open(f))
    by = collections.defaultdict(list)
    for r in R: by[(r['path'], r['owner'])].append(r['name'])
    fam = []; overl = 0
    for k, names in by.items():
        c = collections.Counter(names); overl += sum(v - 1 for v in c.values())
        g = collections.defaultdict(set)
        for n in c: g[stem(n)].add(n)
        for s, ns in g.items():
            if len(ns) >= 3 and s not in ('new', 'with', 'is', 'to', 'from', 'of', 'set', 'get', 'has', 'may', 'require'):
                fam.append((len(ns), k[1], sorted(ns)))
    print('== %s: types=%d families(>=3 variants)=%d overloads=%d' % (f, len(by), len(fam), overl))
    for n, o, ns in sorted(fam, reverse=True)[:14]: print('   %-18s %s' % (o, ', '.join(ns)))
