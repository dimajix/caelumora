#!/bin/sh
# Lists the types with more than about 25 methods (AGENTS.md, "A large type orchestrates its
# parts"): a pointer for the review, not a limit, so it never fails. Counts the methods of a type's
# inherent `impl` blocks in production code, over every Rust file; tests and `testing` modules are
# left out. Without arguments it lists the types an `impl` of which lies in a file changed against
# `HEAD`; with `--all`, every type over the threshold.
#
#   type-size.sh [--all]
set -eu

threshold=25
cd "$(git rev-parse --show-toplevel)"
if [ "${1:-}" = --all ]; then
    changed=
else
    changed=$(git diff HEAD --name-only -- '*.rs'; git ls-files --others --exclude-standard -- '*.rs')
fi
LC_ALL=C awk -v threshold="$threshold" -v changed="$changed" '
    BEGIN { n = split(changed, c, "\n"); for (i = 1; i <= n; i++) touched[c[i]] = 1 }
    FNR == 1 { owner = ""; skip = 0 }
    /^#\[cfg\(test\)\]/ { skip = 1 }
    skip { next }
    /^impl(<[^>]*>)? [A-Za-z_][A-Za-z0-9_]*(<[^>]*>)? *(where.*)?\{?$/ {
        owner = $0
        sub(/^impl(<[^>]*>)? /, "", owner); sub(/[<{ ].*/, "", owner)
        if (FILENAME in touched) shown[owner] = 1
        next
    }
    /^impl/ || /^\}/ { owner = ""; next }
    owner != "" && /^    (pub(\([a-z:]+\))? )?(const )?(async )?(unsafe )?fn / { count[owner]++ }
    END {
        for (t in count)
            if (count[t] > threshold && (changed == "" || t in shown))
                printf "%4d  %s\n", count[t], t
    }
' $(git ls-files -- '*.rs' | grep -v -e '/tests/' -e 'channel_tests/' -e 'testing' -e '^work/') |
    sort -rn
