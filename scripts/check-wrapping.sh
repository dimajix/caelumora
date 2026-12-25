#!/bin/sh
# Finds lines of prose wrapped against the rules of docs/CODING-GUIDELINES.md, "Comments and
# documentation": longer than 100 characters, or beginning with a dash that goes on with the
# sentence of the line before.
#
#   check-wrapping.sh [file...]
#
# It checks the files the rules cover (`covered` of `scripts/prose.awk`): the Markdown documents in
# docs/, issues/ and .claude/agents/, AGENTS.md, and the comments of code. A file it is given that
# the rules do not cover it names on stderr. Without files, it checks what is changed against HEAD:
# the lines added or changed, and untracked files whole. With files, it checks them whole. Which
# lines count:
#
# - In a Markdown document, every line.
# - In a Rust file, only comments (`//`, `///`, `//!`), since rustfmt lays out the code and
#   `scripts/check-code-width.sh` checks what it leaves as written.
# - In the web UI's TypeScript, only comments too (`//`, and `/**`, `/*` and `*` of a block).
# - In a file whose comments begin with `#` (a shell or awk script, TOML, a hook of `.githooks/`),
#   only the lines that begin with `#`, but for the line naming a script's interpreter (`#!`).
#
# Characters are counted, not bytes. Lines are read as `scripts/prose.awk` reads them, the diff as
# `scripts/diff.sh` writes it and `scripts/diff.awk` reads it. A line is not too long where it may
# not be wrapped: a heading, a table row, a line in a code block, a field line of an issue
# (`**Summary:**`) outside a list item, the reference of a link, and a line that has no space to
# break at within its first 100 characters outside a link or a code span. Neither a link nor a code
# span is broken, a link not even in its text. A line that begins with a dash (`- `, or `-,` and
# `--all` as much, but not a line of dashes alone) goes on with the sentence of the line before
# where that line belongs to the same comment, its prose begins where the dash stands (after the
# list marker, if it is a list item), is no heading or table row, and does not end in `.`, `:`, `?`,
# `!` or `**`; otherwise the dash begins a list item. Every line found is printed as
# `file:line: 112 characters` or `file:line: begins with a dash`, and the script fails if there is
# one.
set -eu

max=100
top=$(cd "$(git rev-parse --show-toplevel)" && pwd -P)
parts=$(mktemp -d)
trap 'rm -rf "$parts"' EXIT
checked=$parts/checked

# What is checked, by its path from the top of the repository: `file:line` for one line, `file:*`
# for a whole file, of the files the rules cover (`covered` of `scripts/prose.awk`). A file named
# that they do not cover is reported.
cat >"$parts/covered.awk" <<'PROGRAM'
{ path = $0; sub(/:[^:]*$/, "", path) }
covered(path) { print; next }
named { print "check-wrapping.sh: " path " is not covered by the wrapping rules" >"/dev/stderr" }
PROGRAM
if [ $# -eq 0 ]; then
    cd "$top"
    cat >"$parts/changed.awk" <<'PROGRAM'
{ if (read_diff_line($0) == "added") print D_file ":" D_line }
END { exit D_failed ? 2 : 0 }
PROGRAM
    . scripts/diff.sh
    write_diff "$parts/diff" HEAD
    LC_ALL=C awk -f scripts/diff.awk -f "$parts/changed.awk" "$parts/diff" >"$parts/changed"
    git ls-files -z --others --exclude-standard | tr '\0' '\n' | sed 's/$/:*/' >>"$parts/changed"
    LC_ALL=C awk -f scripts/prose.awk -f "$parts/covered.awk" "$parts/changed" >"$checked"
else
    for file in "$@"; do
        dir=$(cd "$(dirname "$file")" && pwd -P)
        relative=${dir#"$top"}/$(basename "$file")
        echo "${relative#/}:*"
    done | LC_ALL=C awk -f "$top/scripts/prose.awk" -f "$parts/covered.awk" -v named=1 >"$checked"
    cd "$top"
fi
[ -s "$checked" ] || exit 0
# The paths are passed whole: split at line ends alone, and never expanded.
set -f
IFS='
'
set -- $(sed 's/:[^:]*$//' "$checked" | sort -u)

LC_ALL=C awk -v max="$max" -f scripts/prose.awk -f scripts/wrapping.awk "$checked" "$@"
