#!/bin/sh
# Lists the types with more than about 25 methods (AGENTS.md, "A large type orchestrates its
# parts"): a pointer for the review, not a limit, so it never fails. Counts the methods of a type's
# inherent `impl` blocks in production code, over every Rust file; tests, `testing` modules and
# items guarded for tests are left out. Without arguments it lists the types an `impl` of which
# lies in a file changed against `HEAD`; with `--all`, every type over the threshold.
#
#   list-large-types.sh [--all]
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
    FNR == 1 { owner = ""; guarded = 0; attribute = 0; skip = 0 }
    # An item guarded for tests (`cfg(test)`, `cfg(any(test, ...))`) is left out with the
    # attributes after its guard, up to its end: a line ending in `;` or `{}`, or else the first
    # line at the start of a line that closes it, `}` or one ending in `;`.
    attribute { if (/^\)?\]$/) attribute = 0; next }
    skip { if (/^\}/ || /^[^ \t].*;$/) skip = 0; next }
    /^#\[cfg\((any\()?test[,)]/ { guarded = 1; next }
    guarded && /^#\[/ { if (!/\]$/) attribute = 1; next }
    guarded { guarded = 0; if (!/;$/ && !/\{\}$/) skip = 1; next }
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
