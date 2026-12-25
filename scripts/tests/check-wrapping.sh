#!/bin/sh
# Tests `scripts/check-wrapping.sh` in a repository of its own. A comment too long in a hook of
# `.githooks/` is reported, also where the hook is named from its directory, and so is a dash that
# goes on with the sentence before in a shell script. A file the rules do not cover is named on
# stderr, and nothing fails. Without files, a line changed in a document is reported, also where git
# is set to write no prefixes in its diffs, and in a file whose name holds a space; an untracked
# file whose name holds an umlaut or a quote is checked whole. A name git quotes in the diff fails
# with 2. Silent where every case passes, it prints what a case did otherwise, and fails.
#
#   scripts/tests/check-wrapping.sh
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
mkdir -p scripts docs .githooks
cp "$here/check-wrapping.sh" "$here/prose.awk" "$here/wrapping.awk" "$here/diff.awk" "$here/diff.sh" scripts/
long=$(printf 'word %.0s' $(seq 1 30))
printf '#!/bin/sh\n# %s\n' "$long" >.githooks/hook
printf '#!/bin/sh\n# A list of what it does goes on with\n# - a dash.\n' >scripts/x.sh
printf '# A document\n\nShort.\n' >docs/a.md
printf 'Not covered.\n' >README.md
git add .
git commit -q -m start

# Runs the case `name`: the check run in the directory `$2` with the arguments that follow it,
# must report on stdout the lines `$3` and exit as `$4`.
run() {
    name=$1
    dir=$2
    expected=$3
    want=$4
    shift 4
    status=0
    (cd "$dir" && sh "$work/scripts/check-wrapping.sh" "$@") >"$work/reported" 2>"$work/stderr" \
        || status=$?
    if [ "$status" -ne "$want" ] || [ "$(cat "$work/reported")" != "$expected" ]; then
        echo "$name: exit $status, reported otherwise than \"$expected\":" >&2
        cat "$work/reported" "$work/stderr" >&2
        failed=1
    fi
}

run "a hook" . ".githooks/hook:2: 152 characters" 1 .githooks/hook
run "a hook named from its directory" .githooks ".githooks/hook:2: 152 characters" 1 hook
run "a dash in a script" . "scripts/x.sh:3: begins with a dash" 1 scripts/x.sh
run "a file not covered" . "" 0 README.md
if ! grep -q "README.md is not covered" stderr; then
    echo "a file not covered: not named on stderr" >&2
    failed=1
fi
printf '%s\n' "$long" >>docs/a.md
run "a changed line" . "docs/a.md:4: 150 characters" 1
printf '# A document\n\n%s\n' "$long" >'docs/a b.md'
git add 'docs/a b.md'
run "a file whose name holds a space" . \
    "$(printf 'docs/a b.md:3: 150 characters\ndocs/a.md:4: 150 characters')" 1
printf '# A document\n\n%s\n' "$long" >docs/ä.md
run "an untracked file whose name holds an umlaut" . \
    "$(printf 'docs/a b.md:3: 150 characters\ndocs/a.md:4: 150 characters\ndocs/ä.md:3: 150 characters')" 1
rm docs/ä.md
printf '# A document\n\n%s\n' "$long" >'docs/u"v.md'
run "an untracked file whose name git quotes" . \
    "$(printf 'docs/a b.md:3: 150 characters\ndocs/a.md:4: 150 characters\ndocs/u"v.md:3: 150 characters')" 1
rm 'docs/u"v.md'
printf 'x\n' >'docs/q"x.md'
git add 'docs/q"x.md'
run "a name git quotes" . "" 2
git rm -q --cached 'docs/q"x.md'
rm 'docs/q"x.md'
git config diff.noprefix true
run "a changed line, git set to write no prefixes" . \
    "$(printf 'docs/a b.md:3: 150 characters\ndocs/a.md:4: 150 characters')" 1
exit "$failed"
