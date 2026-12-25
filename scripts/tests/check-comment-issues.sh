#!/bin/sh
# Tests `scripts/check-comment-issues.sh` in a repository of its own: a comment with an issue number
# moved to another file, also with another indentation, passes; a number newly written fails, so
# does a copy of a moved comment beyond what was removed, and a number that begins a newly written
# line after a moved one ending in "issue", also where git is set to write no prefixes in its diffs,
# after an added line that begins with `++`, and in a file whose name holds a space. A number that
# begins the first comment of the next file passes, and a name git quotes fails with 2. Silent where
# every case passes, it prints what a case did otherwise, and fails.
#
#   scripts/tests/check-comment-issues.sh
set -eu

here=$(cd "$(dirname "$0")/.." && pwd -P)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0
# A commit's hook runs it with the variables of the repository it commits to.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES
cd "$work"
git init -q
git config user.name test
git config user.email test@example.invalid
git config core.hooksPath /dev/null
git config commit.gpgsign false
mkdir scripts
cp "$here/check-comment-issues.sh" "$here/diff.awk" "$here/diff.sh" scripts/
check=scripts/check-comment-issues.sh
printf 'fn a() {}\n// Kept as it is (issue 7).\n// What it waits for, as asked in\n// issue\n' >a.rs
printf 'fn b() {}\n' >b.rs
git add a.rs b.rs
git commit -q -m start

# Runs the case `name`: `b.rs` and `a.rs` as the functions `$2` and `$3` print them, checked
# against the commit, must report the lines `$4`, `FILE` for nothing, or nothing at all.
run() {
    name=$1
    git checkout -q -- a.rs b.rs
    "$2" >b.rs
    "$3" >a.rs
    status=0
    "$check" >reported 2>&1 || status=$?
    if [ -z "$4" ]; then
        if [ "$status" -ne 0 ] || [ -s reported ]; then
            echo "$name: exit $status, reported:" >&2
            cat reported >&2
            failed=1
        fi
    elif [ "$status" -ne 1 ] || [ "$(cat reported)" != "$4" ]; then
        echo "$name: exit $status, reported otherwise than \"$4\":" >&2
        cat reported >&2
        failed=1
    fi
}

a_left() { printf 'fn a() {}\n'; }
a_kept() { git show HEAD:a.rs; }
b_moved() { printf 'fn b() {\n    // Kept as it is (issue 7).\n}\n'; }
b_new() { printf 'fn b() {}\n// Written now (issue 8).\n'; }
b_copied() { printf 'fn b() {}\n// Kept as it is (issue 7).\n'; }
b_moved_twice() { printf 'fn b() {}\n// Kept as it is (issue 7).\n// Kept as it is (issue 7).\n'; }
b_split() { printf 'fn b() {}\n// What it waits for, as asked in\n// issue\n// 12, and more.\n'; }
b_plus() { printf 'fn b() {}\n++ x\n// Written now (issue 8).\n'; }
a_ending_in_issue() { printf 'fn a() {}\n// as asked in issue\n'; }
b_numbered() { printf 'fn b() {}\n// x\n// 3 holds.\n'; }

run "a pure move" b_moved a_left ""
run "a new number" b_new a_kept "b.rs:2: // Written now (issue 8)."
run "a copy" b_copied a_kept "b.rs:2: // Kept as it is (issue 7)."
run "a copy beside the move" b_moved_twice a_left "b.rs:3: // Kept as it is (issue 7)."
run "a number after a moved issue" b_split a_left "b.rs:4: // 12, and more."
run "a new number after a line beginning with ++" b_plus a_kept "b.rs:3: // Written now (issue 8)."
run "a number in the next file" b_numbered a_ending_in_issue ""
git config diff.noprefix true
run "a new number, git set to write no prefixes" b_new a_kept "b.rs:2: // Written now (issue 8)."
git config --unset diff.noprefix
git checkout -q -- a.rs b.rs
printf '// Written now (issue 8).\n' >'c d.rs'
git add 'c d.rs'
status=0
"$check" >reported 2>&1 || status=$?
if [ "$status" -ne 1 ] || [ "$(cat reported)" != "c d.rs:1: // Written now (issue 8)." ]; then
    echo "a new number in a file whose name holds a space: exit $status, reported:" >&2
    cat reported >&2
    failed=1
fi
printf '// Written now.\n' >'q"x.rs'
git add 'q"x.rs'
status=0
"$check" >reported 2>&1 || status=$?
if [ "$status" -ne 2 ] || ! grep -q 'git quotes the name' reported; then
    echo "a name git quotes: exit $status, reported:" >&2
    cat reported >&2
    failed=1
fi
exit "$failed"
