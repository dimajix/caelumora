"""Aufrufstellen öffentlicher Methoden in Flowman (namensbasiert, nur Produktivcode).

Gegenstück zu callsites.py: Definitionen sind nicht private/protected `def`s in Klassen,
Traits und Objekten; ein Aufruf ist `.name` (Scala ruft parameterlose Methoden ohne Klammern)."""
import os, re, sys, collections, json
ROOT = sys.argv[1]
SKIP = ('/target', '/spark-2', '/spark-3.0', '/spark-3.1', '/spark-3.2', '/spark-3.3', '/spark-3.4')
prod, test = {}, {}
for d, _, fs in os.walk(ROOT):
    if any(x in d for x in SKIP): continue
    for f in fs:
        if f.endswith('.scala'):
            p = os.path.join(d, f)
            (test if '/test/' in p else prod)[p] = open(p, encoding='utf-8').read()
defs = []
for p, t in prod.items():
    owner = None
    for line in t.split('\n'):
        m = re.match(r'(final |sealed |abstract |case |private |implicit )*(class|trait|object)\s+(\w+)', line)
        if m: owner = m.group(3); continue
        m = re.match(r'    (override\s+|final\s+)*def\s+(\w+)', line)
        if m and owner and m.group(2) not in ('apply', 'unapply', 'toString', 'equals', 'hashCode'):
            if not m.group(1):  # overrides are trait contracts, counted at the trait
                defs.append((owner, m.group(2), p))
ndefs = collections.Counter(d[1] for d in defs)
def calls(name, corpus):
    pat = re.compile(r'\.%s\b' % re.escape(name))
    return sum(len(pat.findall(t)) for t in corpus.values())
rows = [dict(owner=o, name=n, path=p.replace(ROOT + '/', ''), ndefs=ndefs[n],
             prod=calls(n, prod), test=calls(n, test)) for o, n, p in defs]
json.dump(rows, open(sys.argv[2], 'w'), indent=0)
