"""Methodenfamilien nach ihrer Achse: Varianten eines Stamms an einem Typ, deren Rest ein Typname
des Projekts ist (Achse „Art“: `startJob`, `listMappings`), oder etwas anderes (Achse
„Situation“: `follow_deferred`, `announce_resting`). Argumente: callsites-JSON, Projektwurzel, Endung."""
import json, os, re, sys, collections
data, root, ext = sys.argv[1], sys.argv[2], sys.argv[3]
types = set()
for d, _, fs in os.walk(root):
    if '/target' in d or '/work' in d: continue
    for f in fs:
        if f.endswith(ext):
            for m in re.finditer(r'\b(struct|enum|trait|class|object)\s+([A-Z]\w*)', open(os.path.join(d, f), encoding='utf-8').read()):
                types.add(m.group(2).lower())
def words(n): return [w.lower() for w in re.findall(r'[a-z0-9]+|[A-Z][a-z0-9]*', n)]
def is_kind(rest):
    r = ''.join(rest)
    return bool(r) and (r in types or r.rstrip('s') in types or (r.endswith('ies') and r[:-3] + 'y' in types))
R = json.load(open(data)); by = collections.defaultdict(set)
for r in R: by[(r['path'], r['owner'])].add(r['name'])
kind = situ = 0; ex_k, ex_s = [], []
for (p, o), names in by.items():
    g = collections.defaultdict(list)
    for n in names: g[words(n)[0]].append(n)
    for s, ns in g.items():
        if len(ns) < 3: continue
        rests = [words(n)[1:] for n in ns if words(n)[1:]]
        share = sum(1 for r in rests if is_kind(r)) / max(len(rests), 1)
        if share >= 0.5: kind += 1; ex_k.append((o, sorted(ns)))
        else: situ += 1; ex_s.append((o, sorted(ns)))
print('%s: Familien >=3: Achse Art=%d, Achse Situation=%d' % (data, kind, situ))
for o, ns in ex_k[:6]: print('   Art       %-20s %s' % (o, ', '.join(ns[:7])))
for o, ns in ex_s[:10]: print('   Situation %-20s %s' % (o, ', '.join(ns[:7])))
