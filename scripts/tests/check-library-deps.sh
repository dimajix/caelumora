#!/bin/sh
# Tests `scripts/check-library-deps.sh` against a `cargo` that fails: the check fails too, and does
# not pass on the empty lists a failed `cargo tree` leaves. Silent where it passes, it prints what
# the check did otherwise, and fails.
#
#   scripts/tests/check-library-deps.sh
set -eu

check=$(cd "$(dirname "$0")/.." && pwd -P)/check-library-deps.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
printf '#!/bin/sh\necho "cargo fails" >&2\nexit 1\n' >"$work/cargo"
chmod +x "$work/cargo"
status=0
PATH="$work:$PATH" "$check" >"$work/reported" 2>&1 || status=$?
if [ "$status" -eq 0 ]; then
    echo "a failing cargo tree: the check passed, reported:" >&2
    cat "$work/reported" >&2
    exit 1
fi
