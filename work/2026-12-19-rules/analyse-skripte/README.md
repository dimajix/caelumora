# Analysis scripts

The measurements behind the style comparison and the inventory of concepts, kept as they were run.
The scripts that compare both projects take the roots of Flowman and Caelumora
(`python3 -I names2.py <flowman> <caelumora>`); those on Caelumora alone take its root.
`callsites.py` writes JSON that `families.py`, `families2.py` and `forwarders.py` read.

Size of the rulebook, in tokens estimated as characters / 4:

    for f in AGENTS.md docs/CODING-GUIDELINES.md docs/PATTERNS.md .claude/agents/reviewer.md; do
        echo "$f $(( $(wc -c < $f) / 4 ))"; done
