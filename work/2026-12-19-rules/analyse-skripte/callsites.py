"""Aufrufstellen öffentlicher Methoden in Caelumora (namensbasiert, nur Produktivcode).

Ausgabe je Methode: Typ, Name, Zahl der Definitionen dieses Namens, Aufrufe im Produktivcode,
Aufrufe in Tests. Ein Name, der mehrfach definiert ist, wird als mehrdeutig markiert."""
import os, re, sys, collections, json
ROOT = sys.argv[1] if len(sys.argv) > 1 else '/opt/kaya/style/caelumora-2'
def is_test(p):
    return any(x in p for x in ('/tests/', 'channel_tests', '/testing', 'suite.rs')) or p.endswith('/tests.rs')
prod, test = {}, {}
for d, _, fs in os.walk(ROOT):
    if any(x in d for x in ('/target', '/work', '/.claude', 'node_modules')): continue
    for f in fs:
        if not f.endswith('.rs'): continue
        p = os.path.join(d, f); t = open(p, encoding='utf-8').read()
        m = re.search(r'^#\[cfg\(test\)\]\n(pub(\(\w+\))? )?mod tests', t, re.M)
        if is_test(p): test[p] = t
        else:
            prod[p] = t[:m.start()] if m else t
            if m: test[p + '#tests'] = t[m.start():]
defs = []  # (owner, name, file, vis)
for p, t in prod.items():
    owner = None
    for line in t.split('\n'):
        m = re.match(r'(impl(<[^>]*>)?\s+((\w+)(<[^>]*>)?\s+for\s+)?(dyn\s+)?(\w+)(<[^>]*>)?\s*(where.*)?\{?$)|((pub(\([\w:]+\))?\s+)?trait\s+(\w+))', line)
        if m and not line.startswith(' '):
            owner = m.group(13) or m.group(7)
            trait_impl = bool(m.group(3))
            in_trait = bool(m.group(13))
            continue
        if line.startswith('}'): owner = None; continue
        m = re.match(r'    (pub(\([\w:]+\))?\s+)?(async\s+)?(const\s+)?fn\s+(\w+)', line)
        if m and owner and not trait_impl:
            vis = m.group(1) or ('trait' if in_trait else 'private')
            if vis == 'private': continue
            defs.append((owner, m.group(5), p.replace(ROOT + '/', ''), vis.strip()))
ndefs = collections.Counter(d[1] for d in defs)
def calls(name, corpus):
    pat = re.compile(r'(\.|::)%s\s*(::<[^>]*>)?\s*\(' % re.escape(name))
    return sum(len(pat.findall(t)) for t in corpus.values())
rows = []
for owner, name, path, vis in defs:
    rows.append(dict(owner=owner, name=name, path=path, vis=vis, ndefs=ndefs[name],
                     prod=calls(name, prod), test=calls(name, test)))
json.dump(rows, open(sys.argv[2] if len(sys.argv) > 2 else 'callsites.json', 'w'), indent=0)
