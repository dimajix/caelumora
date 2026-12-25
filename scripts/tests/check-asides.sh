#!/bin/sh
# Tests `scripts/check-asides.sh` in a repository of its own. A dash a change brings fails: one
# between spaces, two hyphens so, one before a comma, a semicolon or a colon, one ending a line, an
# em and an en dash; in a document, in a comment of Rust and of a script, in a file moved and
# edited, in a file whose name holds a space or an umlaut or reads as a pattern, after a line that
# begins with `++`, and in a line copied. Passes: a dash in a code span or a link, an em dash too,
# one in a code block, a table row or a heading, a list item, an option (`--all`), code outside
# comments, an issue; and a dash that was there before: its paragraph broken anew, also a comment's,
# its spaces changed, a word renamed away from it, also the third word before or after it, its line
# moved to another file, also out of a file deleted. A word renamed beside the dash brings it, also
# the second before or after, and so does a key that a longer word before or after it in the removed
# text holds. With `--cached` the staged file counts, not the working tree, and git set to write no
# prefixes changes nothing. A name git quotes fails with 2. Silent where every case passes, it
# prints what a case did otherwise, and fails.
#
#   scripts/tests/check-asides.sh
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
mkdir -p scripts docs src
cp "$here/check-asides.sh" "$here/prose.awk" "$here/diff.awk" "$here/diff.sh" scripts/
printf '# A document\n\nIt says what holds - as it was written before.\n' >docs/a.md
printf 'It says somewhat holds - as it was.\nIt says what holds - as itself.\n' >docs/b.md
printf '//! A module.\n\nfn a() {}\n' >src/a.rs
printf 'fn b() {\n    // Kept as it is - moved.\n}\n' >src/b.rs
printf '// One - kept.\n// Two - kept.\n' >src/old.rs
printf '// It holds -\n// as it was.\n' >src/joined.rs
printf 'It  holds  -  as  it  was.\n' >docs/spaced.md
git add .
git commit -q -m start

# Runs the case `name`: `$2` run on the tree the start committed, then the check run with `$3`
# (`--cached`, `-` for none), must report `$4`, or nothing where it is empty.
run() {
    name=$1
    git reset -q --hard
    git clean -qfd
    git config --unset diff.noprefix || true
    sh -c "$2"
    status=0
    if [ "$3" = - ]; then
        sh scripts/check-asides.sh >reported 2>&1 || status=$?
    else
        sh scripts/check-asides.sh "$3" >reported 2>&1 || status=$?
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

# A command that appends the line `$1` to the file `$2`, made with its directory where there is
# none.
add() { printf "mkdir -p \"\$(dirname '%s')\" && printf '%%s\\\\n' '%s' >>'%s'" "$2" "$1" "$2"; }

run "spaced dashes" "$(add 'A rule - one aside - holds.' docs/a.md)" - \
    "docs/a.md:4: A rule - one aside - holds."
run "a dash before a comma" "$(add 'It holds, as written -, and more.' docs/a.md)" - \
    "docs/a.md:4: It holds, as written -, and more."
run "a dash before a semicolon" "$(add 'It holds -; more.' docs/a.md)" - \
    "docs/a.md:4: It holds -; more."
run "a dash before a colon" "$(add 'It holds -: more.' docs/a.md)" - \
    "docs/a.md:4: It holds -: more."
run "a dash ending the line" "$(add 'It holds, as written -' docs/a.md)" - \
    "docs/a.md:4: It holds, as written -"
run "an em dash" "$(add 'It holds — as written.' docs/a.md)" - "docs/a.md:4: It holds — as written."
run "an en dash" "$(add 'Pages 1–5.' docs/a.md)" - "docs/a.md:4: Pages 1–5."
run "a comment of Rust" "$(add '// It holds - as written.' src/a.rs)" - \
    "src/a.rs:4: It holds - as written."
run "a comment of a script" "$(add '# It holds - as written.' scripts/x.sh) && git add -A" \
    --cached \
    "scripts/x.sh:1: It holds - as written."
run "a code span" "$(add 'It holds as `a - b` and `a — b` say.' docs/a.md)" - ""
run "a link" "$(add 'It holds as [a - b](b.md) and [a — b](c.md) say.' docs/a.md)" - ""
run "a table row" "$(add '| a - b | c |' docs/a.md)" - ""
run "a heading" "$(add '## A - B' docs/a.md)" - ""
run "a list item" "$(add '- It holds.' docs/a.md)" - ""
run "an option" "$(add 'It is run with --all.' docs/a.md)" - ""
run "code" "$(add 'fn c() -> i32 { 1 - 2 }' src/a.rs)" - ""
run "an issue" "$(add '- **2026-12-25** — It holds — as written.' issues/1-a.md) && git add -A" \
    --cached ""
run "two hyphens" "$(add 'It holds -- as written.' docs/a.md)" - \
    "docs/a.md:4: It holds -- as written."
run "a name with a space" "$(add 'It holds - as written.' 'docs/a b.md') && git add -A" - \
    "docs/a b.md:1: It holds - as written."
run "a name that reads as a pattern" \
    "$(add 'It holds - as written.' 'docs/[ab].md') && git add -A" - \
    "docs/[ab].md:1: It holds - as written."
run "a name with an umlaut" "$(add 'It holds - as written.' docs/ä.md) && git add -A" - \
    "docs/ä.md:1: It holds - as written."
run "after a line beginning with ++" \
    "$(add '++ It begins so.' docs/a.md) && $(add 'It holds - as written.' docs/a.md)" - \
    "docs/a.md:5: It holds - as written."
run "a key a longer word before holds" "sed -i '1s/somewhat/what/' docs/b.md" - \
    "docs/b.md:1: It says what holds - as it was."
run "a key a longer word after holds" "sed -i '2s/itself/it is/' docs/b.md" - \
    "docs/b.md:2: It says what holds - as it is."
run "a code block" "printf '\`\`\`\na - b\n\`\`\`\n' >>docs/a.md" - ""
run "a line copied" "$(add '// Kept as it is - moved.' src/a.rs)" - \
    "src/a.rs:4: Kept as it is - moved."
run "a line moved to another file" \
    "printf 'fn b() {}\n' >src/b.rs && $(add '// Kept as it is - moved.' src/a.rs)" - ""
deleted="git rm -q src/old.rs && $(add '// One - kept.' src/n1.rs)"
run "lines moved out of a file deleted" \
    "$deleted && $(add '// Two - kept.' src/n2.rs) && git add -A" - ""
run "a paragraph broken anew" \
    "printf '# A document\n\nIt says what holds -\nas it was written before.\n' >docs/a.md" - ""
run "a word renamed away from the dash" "sed -i 's/written before/written then/' docs/a.md" - ""
run "the third word before renamed" "sed -i 's/says what/tells what/' docs/a.md" - ""
run "the third word after renamed" "sed -i 's/as it was/as it is/' docs/a.md" - ""
run "the second word before renamed" "sed -i 's/what holds/which holds/' docs/a.md" - \
    "docs/a.md:3: It says which holds - as it was written before."
run "the second word after renamed" "sed -i 's/as it was/as one was/' docs/a.md" - \
    "docs/a.md:3: It says what holds - as one was written before."
run "its spaces changed" "sed -i 's/holds - as/holds  -  as/' docs/a.md" - ""
run "its spaces made single" "printf 'It holds - as it was.\n' >docs/spaced.md" - ""
run "comment lines joined" "printf '// It holds - as it was.\n' >src/joined.rs" - ""
run "a comment broken anew" \
    "printf 'fn b() {\n    // Kept as it\n    // is - moved.\n}\n' >src/b.rs" - ""
run "a word renamed beside the dash" "sed -i 's/what holds/what stands/' docs/a.md" - \
    "docs/a.md:3: It says what stands - as it was written before."
run "a file moved and edited" \
    "git mv src/a.rs src/c.rs && $(add '// It holds - as written.' src/c.rs)" - \
    "src/c.rs:4: It holds - as written."
run "git set to write no prefixes" \
    "git config diff.noprefix true && $(add 'It holds - as written.' docs/a.md)" - \
    "docs/a.md:4: It holds - as written."
staged="$(add 'It holds - as written.' docs/a.md) && git add -A"
run "staged, the working tree plain" "$staged && git show HEAD:docs/a.md >docs/a.md" --cached \
    "docs/a.md:4: It holds - as written."
git reset -q --hard
git clean -qfd
printf 'x\n' >'docs/q"x.md'
git add -A
status=0
sh scripts/check-asides.sh --cached >reported 2>&1 || status=$?
if [ "$status" -ne 2 ] || ! grep -q 'git quotes the name' reported; then
    echo "a name git quotes: exit $status, reported:" >&2
    cat reported >&2
    failed=1
fi
exit "$failed"
