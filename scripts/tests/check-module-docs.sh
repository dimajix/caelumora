#!/bin/sh
# Tests `scripts/check-module-docs.sh` in a repository of its own. A first sentence in two lines
# passes, one in three fails: in a file added, also one whose name holds a space or an umlaut, and
# in one whose first paragraph a change edits, also by removing lines only, by editing a later
# sentence or by breaking its lines anew. The line reported is the paragraph's, and two files are
# reported in the diff's order. A file whose first paragraph the change leaves alone passes, with
# its sentence too long: its code or its second paragraph edited, the file moved, also where git is
# not set to find moves, or deleted; and so does a file without module docs, or whose module docs
# a change removes. With `--cached` the staged file counts, not the working tree, an added one and
# a changed one. Silent where every case passes, it prints what a case did otherwise, and fails.
#
#   scripts/tests/check-module-docs.sh
set -eu

check=$(cd "$(dirname "$0")/.." && pwd -P)/check-module-docs.sh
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
mkdir -p scripts caelumora-x/src
cp "$check" "$(dirname "$check")/prose.awk" scripts/

# Module docs whose first sentence takes three lines, and a second paragraph.
long() {
    printf '//! The first sentence, which goes on\n//! over a second line and\n//! a third.\n'
    printf '//! More.\n//!\n//! Details.\n\nfn a() {}\n'
}
# Module docs whose first sentence takes four lines.
four() {
    printf '//! A sentence\n//! of one,\n//! two, three\n//! and four lines.\n\nfn e() {}\n'
}
printf '//! The first sentence. More.\n\nfn b() {}\n' >caelumora-x/src/short.rs
long >caelumora-x/src/long.rs
four >caelumora-x/src/four.rs
printf '//! Short. More.\n//!\n' >caelumora-x/src/two.rs
long >>caelumora-x/src/two.rs
git config diff.renames true
git add .
git commit -q -m start

# Runs the case `name`: `$2` run on the tree the start committed, then the check run with `$3`
# (`--cached`, `-` for none), must report `$4`, or nothing where it is empty.
run() {
    name=$1
    git reset -q --hard
    git clean -qfd
    git config diff.renames true
    sh -c "$2"
    status=0
    if [ "$3" = - ]; then
        sh scripts/check-module-docs.sh >reported 2>&1 || status=$?
    else
        sh scripts/check-module-docs.sh "$3" >reported 2>&1 || status=$?
    fi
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

two='printf "//! A sentence that goes on\n//! over two lines. More.\n\nfn c() {}\n"'
three='printf "//! A sentence that goes on\n//! over a second line\n//! and a third.\n\nfn c() {}\n"'
added='git add caelumora-x/src/new.rs'
run "an added file in two lines" "$two >caelumora-x/src/new.rs && $added" - ""
run "an added file in three lines" "$three >caelumora-x/src/new.rs && $added" - \
    "caelumora-x/src/new.rs:1: the first sentence takes 3 lines"
run "code changed below" "printf 'fn d() {}\n' >>caelumora-x/src/long.rs" - ""
run "the second paragraph changed" "sed -i 's/Details/Other details/' caelumora-x/src/long.rs" - ""
run "the first paragraph changed" "sed -i 's/a third/a third one/' caelumora-x/src/long.rs" - \
    "caelumora-x/src/long.rs:1: the first sentence takes 3 lines"
made_long='s/The first sentence\./A sentence\n\/\/! of two\n\/\/! and three./'
run "a short one made long" "sed -i '$made_long' caelumora-x/src/short.rs" - \
    "caelumora-x/src/short.rs:1: the first sentence takes 3 lines"
run "staged short, worked on long" \
    "$two >caelumora-x/src/new.rs && $added && $three >caelumora-x/src/new.rs" \
    --cached ""
run "staged long" "$three >caelumora-x/src/new.rs && $added" --cached \
    "caelumora-x/src/new.rs:1: the first sentence takes 3 lines"
run "a line removed" "sed -i '/two, three/d' caelumora-x/src/four.rs" - \
    "caelumora-x/src/four.rs:1: the first sentence takes 3 lines"
run "the first paragraph removed" "sed -i '1,2d' caelumora-x/src/two.rs" - \
    "caelumora-x/src/two.rs:1: the first sentence takes 3 lines"
run "a file moved" "git mv caelumora-x/src/long.rs caelumora-x/src/moved.rs" - ""
run "a file moved, moves not found" \
    "git config diff.renames false && git mv caelumora-x/src/long.rs caelumora-x/src/moved.rs" - ""
run "a file moved and its first paragraph edited" \
    "git mv caelumora-x/src/long.rs caelumora-x/src/moved.rs && sed -i 's/a third/a third one/' caelumora-x/src/moved.rs" \
    - "caelumora-x/src/moved.rs:1: the first sentence takes 3 lines"
run "a file deleted" "git rm -q caelumora-x/src/long.rs" - ""
run "a name with a space" "mkdir -p 'caelumora-x/src/a b' && $three >'caelumora-x/src/a b/c.rs' && git add -A" - \
    "caelumora-x/src/a b/c.rs:1: the first sentence takes 3 lines"
run "a name with an umlaut" "$three >caelumora-x/src/ä.rs && git add -A" - \
    "caelumora-x/src/ä.rs:1: the first sentence takes 3 lines"
run "a later sentence edited" "sed -i 's/More\./More, still./' caelumora-x/src/long.rs" - \
    "caelumora-x/src/long.rs:1: the first sentence takes 3 lines"
run "the lines broken anew" "sed -i '1,2c //! A sentence of one,' caelumora-x/src/four.rs" - \
    "caelumora-x/src/four.rs:1: the first sentence takes 3 lines"
below='printf "// A header.\n\n//! A sentence\n//! of three\n//! lines.\n"'
run "module docs below the first line" "$below >caelumora-x/src/new.rs && $added" - \
    "caelumora-x/src/new.rs:3: the first sentence takes 3 lines"
both="sed -i 's/a third/a third one/' caelumora-x/src/long.rs && sed -i 's/four lines/four/' caelumora-x/src/four.rs"
run "two files" "$both" - \
    "$(printf 'caelumora-x/src/four.rs:1: the first sentence takes 4 lines\ncaelumora-x/src/long.rs:1: the first sentence takes 3 lines')"
# gawk walks the names of an array in another order than the diff names these files.
order="cp caelumora-x/src/four.rs caelumora-x/src/a.rs && cp caelumora-x/src/four.rs caelumora-x/src/e.rs"
order="$order && git add caelumora-x/src"
run "two files added, in the diff's order" "$order" - \
    "$(printf 'caelumora-x/src/a.rs:1: the first sentence takes 4 lines\ncaelumora-x/src/e.rs:1: the first sentence takes 4 lines')"
run "an added file without module docs" "printf 'fn f() {}\n' >caelumora-x/src/new.rs && $added" - ""
run "module docs removed" "sed -i '/^\/\/!/d' caelumora-x/src/long.rs" - ""
run "staged, a changed file" \
    "sed -i 's/a third/a third one/' caelumora-x/src/long.rs && git add -A && git show HEAD:caelumora-x/src/long.rs >caelumora-x/src/long.rs" \
    --cached "caelumora-x/src/long.rs:1: the first sentence takes 3 lines"
exit "$failed"
