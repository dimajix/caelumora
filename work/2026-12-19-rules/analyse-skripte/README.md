# Analysis scripts

The measurements behind the style comparison and the inventory of concepts, kept as they were run.
The scripts that compare both projects take the roots of Flowman and Caelumora
(`python3 -I names2.py <flowman> <caelumora>`); those on Caelumora alone take its root.
`callsites.py` writes JSON that `families.py`, `families2.py` and `forwarders.py` read.
`distant-callers.py` (2026-12-20) lists the methods of issue 706; its docstring says how to run it.

Size of the rulebook, in tokens estimated as characters / 4:

    for f in AGENTS.md docs/CODING-GUIDELINES.md docs/PATTERNS.md .claude/agents/reviewer.md; do
        echo "$f $(( $(wc -c < $f) / 4 ))"; done
