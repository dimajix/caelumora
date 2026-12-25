#!/bin/sh
# Tests `scripts/diff.sh` and `scripts/diff.awk` on the diffs git writes in a repository of its own.
# A line of a hunk is told from a header also where an added line begins with `++`, and where git
# notes that a file ends without a newline. Lines are numbered right in two hunks, also where git is
# set to join hunks that lie close, and the diff is git's own where git is set to an external
# program. A name with a space or an umlaut is read as it is, also where git is set to write no
# prefixes, a file deleted has no name, and a name git quotes all the same is reported and fails.
# Where git fails, the diff fails too. Silent where every case passes, it prints what a case did
# otherwise, and fails.
#
#   scripts/tests/diff.sh
set -eu
unset $(git rev-parse --local-env-vars)

here=$(cd "$(dirname "$0")/.." && pwd -P)
. "$here/diff.sh"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0
mkdir "$work/repository"
cd "$work/repository"
git init -q
git config user.name test
git config user.email test@example.invalid
git config core.hooksPath /dev/null
git config commit.gpgsign false
printf 'one\ntwo\nthree\nfour\nfive\n' >a.md
printf 'gone\n' >gone.md
printf 'end' >end.md
git add -A
git commit -q -m start
cat >"$work/read.awk" <<'PROGRAM'
{
    kind = read_diff_line($0)
    if (kind == "added") print "added " D_file ":" D_line ": " substr($0, 2)
    if (kind == "removed") print "removed " D_file ": " substr($0, 2)
}
END { exit D_failed ? 2 : 0 }
PROGRAM

# Runs the case `name`: the shell commands `$2`, run on the commit and staged, must give a diff
# that reads as `$3`, with the exit status `$4`, 0 where it is left out.
run() {
    git reset -q --hard
    git clean -qfd
    git config --unset diff.noprefix || true
    git config --unset diff.interHunkContext || true
    git config --unset diff.external || true
    sh -c "$2"
    git add -A
    status=0
    write_diff "$work/diff" --cached
    LC_ALL=C awk -f "$here/diff.awk" -f "$work/read.awk" "$work/diff" >"$work/read" 2>&1 ||
        status=$?
    if [ "$status" -ne "${4:-0}" ] || [ "$(cat "$work/read")" != "$3" ]; then
        printf '%s: exit %s, read otherwise than:\n%s\nbut:\n' "$1" "$status" "$3" >&2
        cat "$work/read" >&2
        failed=1
    fi
}

run "a line that looks like a header" "printf '++ one\ntwo\nthree\nfour\nfive\n' >a.md" \
    "$(printf 'removed a.md: one\nadded a.md:1: ++ one')"
both="printf 'one\nnew\ntwo\nthree\nfour\nfive\nlast\n' >a.md"
run "two hunks" "$both" "$(printf 'added a.md:2: new\nadded a.md:7: last')"
run "two hunks joined" "git config diff.interHunkContext 9 && $both" \
    "$(printf 'added a.md:2: new\nadded a.md:7: last')"
run "an external program" "git config diff.external echo && $both" \
    "$(printf 'added a.md:2: new\nadded a.md:7: last')"
run "no newline at the end" "printf 'end\nmore' >end.md" \
    "$(printf 'removed end.md: end\nadded end.md:1: end\nadded end.md:2: more')"
run "a file deleted" "rm gone.md" "removed : gone"
run "a name with a space" "printf 'x\n' >'a b.md'" "added a b.md:1: x"
run "a name with an umlaut" "printf 'x\n' >ä.md" "added ä.md:1: x"
run "git set to write no prefixes" "git config diff.noprefix true && printf 'x\n' >'a b.md'" \
    "added a b.md:1: x"
quoted='diff.awk: git quotes the name "b/q\"x.md", which cannot be read'
run "a name git quotes" "printf 'x\n' >'q\"x.md'" "$(printf '%s\n' "$quoted" 'added :1: x')" 2
if (write_diff "$work/diff" no-such-revision) 2>/dev/null; then
    echo "a revision git does not know: the diff did not fail" >&2
    failed=1
fi
exit "$failed"
