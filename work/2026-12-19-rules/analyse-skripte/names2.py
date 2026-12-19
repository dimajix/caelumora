import os, re, collections, statistics
import sys
FLOWMAN, CAELUMORA = sys.argv[1], sys.argv[2]  # roots of the two projects
def is_test(p):
    return any(x in p for x in ('/test/','/tests/','channel_tests','/testing','suite.rs')) or p.endswith('/tests.rs') or p.endswith('Test.scala')
def files(root, ext):
    for d,_,fs in os.walk(root):
        if any(x in d for x in ('/target','/work','/.claude','/spark-2','/spark-3.0','/spark-3.1','/spark-3.2','/spark-3.3','/spark-3.4')): continue
        for f in fs:
            p=os.path.join(d,f)
            if f.endswith(ext) and not is_test(p): yield p
def camel(n): return re.findall(r'[A-Z]+(?=[A-Z][a-z])|[A-Z]?[a-z0-9]+|[A-Z]+', n)
def analyse(name, root, ext):
    boolp=[]; types=[]; kinds=collections.Counter(); fns=[]; fnlens=[]; params=[]
    for p in files(root, ext):
        L=open(p,encoding='utf-8').read().split('\n')
        if ext=='.rs':
            for i,l in enumerate(L):
                if l.startswith('#[cfg(test)]') and i+1<len(L) and re.match(r'(pub(\(\w+\))? )?mod tests', L[i+1]): L=L[:i]; break
        for i,l in enumerate(L):
            if ext=='.rs':
                m=re.match(r'\s*(pub(\([a-z]+\))?\s+)?(struct|enum|trait|type)\s+([A-Z]\w*)', l)
                if m: types.append(m.group(4)); kinds[m.group(3)]+=1
                m=re.match(r'(\s*)(pub(\([a-z]+\))?\s+)?(async\s+)?(const\s+)?fn\s+(\w+)', l)
            else:
                m=re.match(r'\s*(final\s+|sealed\s+|abstract\s+|private\s+|implicit\s+)*(case\s+)?(class|trait|object)\s+([A-Z]\w*)', l)
                if m: types.append(m.group(4)); kinds[(m.group(2) or '')+m.group(3)]+=1
                m=re.match(r'(\s*)((override|private|protected|final|implicit|private\[\w+\]|protected\[\w+\])\s+)*()()def\s+(\w+)', l)
            if m:
                ind=len(m.group(1)); fn=m.group(6); fns.append(fn)
                # signature until { or =
                sig=''; j=i
                while j<len(L) and j<i+30:
                    sig+=L[j]
                    if (ext=='.rs' and ('{' in L[j] or L[j].rstrip().endswith(';'))) or (ext=='.scala' and ('=' in L[j] or L[j].strip()=='' )): break
                    j+=1
                ps=re.search(r'\((.*?)\)\s*(->|:|=|\{|where|$)', sig)
                if ps:
                    s=ps.group(1).replace('&self','').replace('&mut self','').replace('self','').strip(', ')
                    boolp.append(len(re.findall(r':\s*(bool|Boolean)\b', s)));params.append(0 if not s.strip() else s.count(',')+1 - (1 if s.rstrip().endswith(',') else 0))
                # body length
                if ext=='.rs' and not L[j].rstrip().endswith(';') or ext=='.scala' and L[j].rstrip().endswith('{'):
                    k=j+1
                    while k<len(L):
                        s=L[k]
                        if s.strip() and (len(s)-len(s.lstrip()))<=ind and s.strip().startswith('}'): break
                        if s.strip() and (len(s)-len(s.lstrip()))<ind: break
                        k+=1
                    fnlens.append(k-i+1)
                else: fnlens.append(j-i+1)
    suf=collections.Counter(camel(t)[-1] for t in types if camel(t))
    tw=[len(camel(t)) for t in types]
    if ext=='.rs': fw=[len([x for x in f.split('_') if x]) for f in fns]
    else: fw=[len(camel(f)) for f in fns]
    first=collections.Counter((f.split('_')[0] if ext=='.rs' else camel(f)[0].lower()) for f in fns if f)
    fnlens.sort()
    print(f"== {name}: types={len(types)} {dict(kinds)}")
    print(f"   type name words mean={statistics.mean(tw):.2f}  chars mean={statistics.mean(map(len,types)):.1f}")
    print(f"   fns={len(fns)} fn name words mean={statistics.mean(fw):.2f} chars mean={statistics.mean(map(len,fns)):.1f}")
    print(f"   fn length median={fnlens[len(fnlens)//2]} p90={fnlens[int(len(fnlens)*.9)]} p99={fnlens[int(len(fnlens)*.99)]}")
    print(f"   params mean={statistics.mean(params):.2f} >=4: {sum(1 for x in params if x>=4)/len(params)*100:.1f}%")
    print(f"   fns with bool params: {sum(1 for b in boolp if b)/len(boolp)*100:.1f}%  with >=2 bool params: {sum(1 for b in boolp if b>=2)}  max bools in one fn: {max(boolp)}");print("   type suffixes:", suf.most_common(30))
    print("   fn first words:", first.most_common(30))
analyse('flowman', FLOWMAN, '.scala')
analyse('caelumora', CAELUMORA, '.rs')
