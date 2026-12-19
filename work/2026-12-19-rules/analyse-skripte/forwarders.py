"""Weiterreicher: Methoden, deren ganzer Körper eine Methode gleichen Namens an einem anderen
Objekt aufruft (`fn label(&self) { self.work.label() }`, `def cache = instanceProperties.cache`)."""
import os, re, sys
def walk(root, ext, skip):
    for d, _, fs in os.walk(root):
        if any(x in d for x in skip): continue
        for f in fs:
            if f.endswith(ext): yield os.path.join(d, f)
TEST = ('/test/', '/tests', 'channel_tests', '/testing', '/target', '/work', '/spark-2', '/spark-3.')
def rust(root):
    total = fwd = 0; owners = {}
    for p in walk(root, '.rs', TEST):
        t = open(p, encoding='utf-8').read()
        m = re.search(r'^#\[cfg\(test\)\]\n(pub(\(\w+\))? )?mod tests', t, re.M)
        t = t[:m.start()] if m else t
        for m in re.finditer(r'\n    (pub(\([\w:]+\))? )?(async )?fn (\w+)[^{;]*\{\n(.*?)\n    \}', t, re.S):
            total += 1
            body = m.group(5).strip()
            if '\n' not in body and re.fullmatch(r'(Arc::clone\(&)?self\.[\w.()]*?\b%s\b(\([^;]*\))?(\.await)?\)?' % m.group(4), body):
                fwd += 1; owners[p] = owners.get(p, 0) + 1
    return total, fwd, owners
def scala(root):
    total = fwd = 0; owners = {}
    for p in walk(root, '.scala', TEST):
        for line in open(p, encoding='utf-8'):
            m = re.match(r'    (override |final |protected |private )*def (\w+)[^=]*=\s*(.*)$', line)
            if not m: continue
            total += 1
            if re.fullmatch(r'[\w.]+\.%s(\(.*\))?\s*' % m.group(2), m.group(3)):
                fwd += 1; owners[p] = owners.get(p, 0) + 1
    return total, fwd, owners
for name, (t, f, o) in (('flowman', scala(sys.argv[1])), ('caelumora', rust(sys.argv[2]))):
    print('%-10s methods=%d forwarders=%d (%.1f%%)' % (name, t, f, f / t * 100))
    for p, n in sorted(o.items(), key=lambda x: -x[1])[:8]: print('   %3d  %s' % (n, p.split('/', 5)[-1]))
