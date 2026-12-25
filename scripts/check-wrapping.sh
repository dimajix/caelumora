#!/bin/sh
# Finds lines of prose wrapped against the rules of docs/CODING-GUIDELINES.md, "Comments and
# documentation": longer than 100 characters, or beginning with a dash that goes on with the
# sentence of the line before.
#
#   check-wrapping.sh [file...]
#
# It checks the files the rules cover - the Markdown documents in docs/, issues/ and
# .claude/agents/, AGENTS.md, and the comments of Rust files and of the web UI's TypeScript -, and
# names on stderr a file it is given that the rules do not cover. Without files, it checks what is
# changed against HEAD: the lines added or changed, and untracked files whole. With files, it checks
# them whole.
#
# In a Markdown document every line counts; in a Rust file only comments (`//`, `///`, `//!`),
# since rustfmt lays out the code and `scripts/check-code-width.sh` checks what it leaves as
# written; and in TypeScript only comments too (`//`, and `/**`, `/*` and `*` of a block).
# Characters are counted, not bytes. Lines are read as `scripts/prose.awk` reads them. A line is not
# too long where it may not be wrapped: a heading, a table row, a line in a code block, a field line
# of an issue (`**Summary:**`) outside a list item, the reference of a link, and a line that has no
# space to break at within its first 100 characters outside a link or a code span - neither is
# broken, a link not even in its text. A line that begins with a dash - `- `, or `-,` and `--all` as
# much, but for a line of dashes alone - goes on with the sentence of the line before where that
# line belongs to the same comment, its prose begins where the dash stands - after the list marker,
# if it is a list item -, is no heading or table row, and does not end in `.`, `:`, `?`, `!` or
# `**`; otherwise the dash begins a list item. Every line found is printed as
# `file:line: 112 characters` or `file:line: begins with a dash`, and the script fails if there is
# one.
set -eu

max=100
top=$(cd "$(git rev-parse --show-toplevel)" && pwd -P)
checked=$(mktemp)
trap 'rm -f "$checked"' EXIT

# Whether the rules cover `path`, relative to the top of the repository.
is_covered() {
    case "$1" in
        *.rs | caelumora-web-ui/src/*.ts | caelumora-web-ui/src/*.tsx) return 0 ;;
        docs/*.md | issues/*.md | .claude/agents/*.md | AGENTS.md) return 0 ;;
        *) return 1 ;;
    esac
}

# The entries `file:…` read whose file the rules cover.
covered_only() {
    while IFS= read -r entry; do
        if is_covered "${entry%:*}"; then echo "$entry"; fi
    done
}

# What is checked: `file:line` for one line, `file:*` for a whole file.
if [ $# -eq 0 ]; then
    cd "$top"
    git diff -U0 --no-color HEAD -- '*.md' '*.rs' '*.ts' '*.tsx' | awk '
        /^\+\+\+ / { file = substr($0, 7); if ($2 == "/dev/null") file = ""; next }
        /^@@/ && file != "" {
            match($0, /\+[0-9]+(,[0-9]+)?/)
            n = split(substr($0, RSTART + 1, RLENGTH - 1), range, ",")
            count = n > 1 ? range[2] : 1
            for (i = 0; i < count; i++) print file ":" range[1] + i
        }' | covered_only >"$checked"
    git ls-files --others --exclude-standard -- '*.md' '*.rs' '*.ts' '*.tsx' | sed 's/$/:*/' \
        | covered_only >>"$checked"
else
    for file in "$@"; do
        dir=$(cd "$(dirname "$file")" && pwd -P)
        relative=${dir#"$top"}/$(basename "$file")
        if is_covered "${relative#/}"; then
            echo "$file:*"
        else
            echo "check-wrapping.sh: $file is not covered by the wrapping rules" >&2
        fi
    done >"$checked"
fi
[ -s "$checked" ] || exit 0
set -- $(sed 's/:[^:]*$//' "$checked" | sort -u)

LC_ALL=C awk -v max="$max" -f "$top/scripts/prose.awk" -f "$top/scripts/wrapping.awk" \
    "$checked" "$@"
