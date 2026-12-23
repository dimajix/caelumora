#!/bin/sh
# Tests `scripts/rewrap.sh` by the cases in `scripts/tests/rewrap/`: each `<case>.<ext>.in` is
# rewrapped at the lines of `<case>.args`, and must come out as `<case>.<ext>.out`, or unchanged
# where there is none, and report the lines of `<case>.report`, `FILE` for its path, failing where
# there is one and silent where there is none. The cases end in `.in` and `.out`, so that the
# checks of the repository's code and documents pass them by. Silent where every case passes, it
# prints what a case did otherwise, and fails.
#
#   scripts/tests/rewrap.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd -P)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0

for input in "$here"/rewrap/*.in; do
    name=$(basename "$input" .in)
    case=$here/rewrap/${name%.*}
    file=$work/$name
    cp "$input" "$file"
    status=0
    "$here/../rewrap.sh" "$file" $(cat "$case.args") 2>"$work/report" || status=$?
    sed "s|^$file:|FILE:|" "$work/report" >"$work/reported"
    expected=$input
    if [ -f "${input%.in}.out" ]; then expected=${input%.in}.out; fi
    if ! cmp -s "$expected" "$file"; then
        echo "$name: rewrapped otherwise than ${expected##*/}:" >&2
        diff "$expected" "$file" >&2 || true
        failed=1
    fi
    if [ -f "$case.report" ]; then
        if [ "$status" -ne 1 ] || ! cmp -s "$case.report" "$work/reported"; then
            echo "$name: exit $status, reported otherwise than ${case##*/}.report:" >&2
            diff "$case.report" "$work/reported" >&2 || true
            failed=1
        fi
    elif [ "$status" -ne 0 ] || [ -s "$work/reported" ]; then
        echo "$name: exit $status, reported:" >&2
        cat "$work/reported" >&2
        failed=1
    fi
done

exit "$failed"
