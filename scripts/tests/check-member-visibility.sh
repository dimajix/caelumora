#!/bin/sh
# Tests `scripts/check-member-visibility.sh` in a repository of its own. A method or a field a
# change adds with a reach of its own fails (`pub(crate)`, `pub(super)`, `pub(in …)`): in an `impl`
# and in a `struct`, in a file added, also one whose name holds an umlaut or a space or reads as a
# pattern, and in a file moved and edited. Passes: a member that is `pub` or private, an item with a
# reach of its own outside a type, a function inside a method, a member written before where another
# line of its file changes, and a file moved whole, also where git is not set to find moves, and a
# line of a file after one that leaves an `impl` open. With `--cached` the staged file counts, not
# the working tree. A name git quotes fails with 2. Silent where every case passes, it prints what a
# case did otherwise, and fails.
#
#   scripts/tests/check-member-visibility.sh
set -eu
unset $(git rev-parse --local-env-vars)

here=$(cd "$(dirname "$0")/.." && pwd -P)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0
cd "$work"
git init -q
git config user.name test
git config user.email test@example.invalid
git config core.hooksPath /dev/null
git config commit.gpgsign false
mkdir scripts src
cp "$here/check-member-visibility.sh" "$here/diff.awk" "$here/diff.sh" scripts/
printf 'struct A {\n    pub(crate) old: u8,\n}\n\nimpl A {\n    fn f() {}\n}\n' >src/a.rs
git add -A
git commit -q -m start

# Runs the case `name`: the shell commands `$2`, run on the commit, then the check with `$3`
# (`--cached`, `-` for none), must report `$4`, or nothing where it is empty.
run() {
    name=$1
    git reset -q --hard
    git clean -qfd
    sh -c "$2"
    status=0
    if [ "$3" = - ]; then
        sh scripts/check-member-visibility.sh >reported 2>&1 || status=$?
    else
        sh scripts/check-member-visibility.sh "$3" >reported 2>&1 || status=$?
    fi
    expected=0
    [ -z "$4" ] || expected=1
    if [ "$status" -ne "$expected" ] || [ "$(cat reported)" != "$4" ]; then
        printf '%s: exit %s, reported otherwise than "%s":\n' "$name" "$status" "$4" >&2
        cat reported >&2
        failed=1
    fi
}
# The commands that add the line `$1` to the methods of `A`.
method() { printf "sed -i 's/^    fn f() {}\$/    fn f() {}\\\\n%s/' src/a.rs" "$1"; }

run "a method of its own reach" "$(method '    pub(crate) fn g() {}')" - \
    "src/a.rs:7: pub(crate) fn g() {}"
run "a method for the parent" "$(method '    pub(super) fn g() {}')" - \
    "src/a.rs:7: pub(super) fn g() {}"
run "a method for a path" "$(method '    pub(in crate::x) fn g() {}')" - \
    "src/a.rs:7: pub(in crate::x) fn g() {}"
run "a field" "sed -i 's/^    pub(crate) old: u8,/&\n    pub(crate) new: u8,/' src/a.rs" - \
    "src/a.rs:3: pub(crate) new: u8,"
run "a public method" "$(method '    pub fn g() {}')" - ""
run "a private method" "$(method '    fn g() {}')" - ""
run "an item outside a type" "printf '\npub(crate) fn h() {}\n' >>src/a.rs" - ""
run "a function inside a method" \
    "sed -i 's/^    fn f() {}\$/    fn f() {\n        pub(crate) fn g() {}\n    }/' src/a.rs" - ""
run "a member written before" "sed -i 's/fn f() {}/fn f() -> u8 { 0 }/' src/a.rs" - ""
impl_b="printf 'impl B {\n    pub(crate) fn g() {}\n}\n'"
run "a file added" "$impl_b >src/b.rs && git add src/b.rs" - "src/b.rs:2: pub(crate) fn g() {}"
run "a name with an umlaut" "$impl_b >src/ä.rs && git add src/ä.rs" - \
    "src/ä.rs:2: pub(crate) fn g() {}"
run "a name with a space" "$impl_b >'src/b c.rs' && git add -A" - \
    "src/b c.rs:2: pub(crate) fn g() {}"
run "a name that reads as a pattern" "$impl_b >'src/[ab].rs' && git add -A" - \
    "src/[ab].rs:2: pub(crate) fn g() {}"
run "a file moved whole" "git mv src/a.rs src/c.rs" - ""
run "a file moved whole, git not set to find moves" \
    "git config diff.renames false && git mv src/a.rs src/c.rs" - ""
git config --unset diff.renames
alone="printf 'impl B {\n' >src/b.rs && printf '    pub(crate) fn g() {}\n' >src/c.rs"
run "a file read alone" "$alone && git add src" - ""
moved="git mv src/a.rs src/c.rs && $(method '    pub(crate) fn g() {}' | sed 's/a\.rs/c.rs/')"
run "a file moved and edited" "$moved" - "src/c.rs:7: pub(crate) fn g() {}"
staged="$(method '    pub(crate) fn g() {}') && git add -A"
run "staged, a plain working tree" "$staged && git show HEAD:src/a.rs >src/a.rs" --cached \
    "src/a.rs:7: pub(crate) fn g() {}"
run "changed, not staged" "$(method '    pub(crate) fn g() {}')" --cached ""
git reset -q --hard
git clean -qfd
printf 'fn q() {}\n' >'src/q"x.rs'
git add -A
status=0
sh scripts/check-member-visibility.sh >reported 2>&1 || status=$?
if [ "$status" -ne 2 ] || ! grep -q 'git quotes the name' reported; then
    echo "a name git quotes: exit $status, reported:" >&2
    cat reported >&2
    failed=1
fi
exit "$failed"
