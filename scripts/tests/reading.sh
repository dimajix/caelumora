#!/bin/sh
# Tests the scripts that read code, documents and history for an agent (`list-items.sh`,
# `read-item.sh`, `read-section.sh`, `find-issues.sh`) by the cases in `scripts/tests/reading/`.
# Each `<case>.case` holds a command line in its first line and the output it must give, stdout
# and stderr, then `exit` and its status. It runs in a directory that holds the inputs
# (`<input>.in`, without `.in`) and a repository whose history names issues, for `find-issues.sh`.
# The inputs end in `.in`, so that the checks of the repository's code and documents pass them by.
# Silent where every case passes, it prints what a case did otherwise, and fails. It needs
# `rust-analyzer` on the `PATH`, and leaves the repository it runs in alone, also from a hook.
#
#   scripts/tests/reading.sh
set -eu
unset $(git rev-parse --local-env-vars)

here=$(cd "$(dirname "$0")" && pwd -P)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for input in "$here"/reading/*.in; do
    cp "$input" "$work/$(basename "$input" .in)"
done

# The repository: issue 5 done, 7 open, 9 without a file; a.rs, renamed c.rs, and b.rs changed by
# commits that name them, and by one that names none.
(
    cd "$work"
    git init -q
    git config user.name test
    git config user.email test@example.com
    mkdir issues
    printf '# 5 — Five\n\n**Status:** done\n' > issues/5-five.md
    printf '# 7 — Seven\n\n**Status:** open\n' > issues/7-seven.md
    git add issues
    git commit -q -m 'The issues'
    change() { echo "$2" >> "$1"; git add "$1"; git commit -q -m "$3"; }
    change a.rs 1 'Issue 5: the first'
    change a.rs 2 'Issue 5, step 2: the second'
    change a.rs 3 'Something else'
    change b.rs 1 'Issue 9: of b'
    git mv a.rs c.rs
    git commit -q -m 'Issue 7: a.rs is c.rs'
    change c.rs 4 'Issue 7: more of c'
    change b.rs 2 'Issue 7: and b'
)

failed=0
for case in "$here"/reading/*.case; do
    eval "set -- $(head -1 "$case")"
    script=$1
    shift
    status=0
    (cd "$work" && "$here/../$script" "$@") > "$work/output" 2>&1 || status=$?
    echo "exit $status" >> "$work/output"
    if ! tail -n +2 "$case" | cmp -s - "$work/output"; then
        echo "$(basename "$case"): output otherwise than expected:" >&2
        tail -n +2 "$case" | diff - "$work/output" >&2 || true
        failed=1
    fi
done
exit "$failed"
