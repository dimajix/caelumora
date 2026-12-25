#!/bin/sh
# Finds issue numbers in the comments a change adds (CODING-GUIDELINES.md, "Comments and
# documentation"): comments say what holds, and history belongs to issues. Checks the Rust and
# TypeScript lines added against `HEAD`, or with `--cached` those staged; comments written before
# are left alone, and so is a line the change moves: an added line whose text, without its
# indentation, a removed line of the change had, as often as it was removed. A comment is `//` to
# the end of the line, and a `reason = "…"` of an attribute; a number that begins the comment of the
# line after one whose comment ends in "issue" counts too, after a moved line as well. Prints
# `file:line: text` for each and fails if there is one. The diff is the one `scripts/diff.sh`
# writes, read as `scripts/diff.awk` reads it.
#
#   check-comment-issues.sh [--cached]
set -eu

cd "$(git rev-parse --show-toplevel)"
parts=$(mktemp -d)
trap 'rm -rf "$parts"' EXIT
cat >"$parts/issues.awk" <<'PROGRAM'
# The text of a line of the diff, without its sign and its indentation.
function bare(diff_line,    text) {
    text = substr(diff_line, 2)
    sub(/^[ \t]+/, "", text)
    return text
}
# The lines added, kept for the end, when every line removed is known.
{
    kind = read_diff_line($0)
    if (kind == "removed") removed[bare($0)]++
    if (kind == "added") {
        files[++count] = D_file
        lines[count] = D_line
        added[count] = $0
    }
}
END {
    for (n = 1; n <= count; n++) {
        if (files[n] != file) split_at = 0
        file = files[n]
        line = lines[n]
        diff_line = added[n]
        text = substr(diff_line, 2)
        comment = ""
        if (match(text, /\/\/.*/)) comment = substr(text, RSTART)
        else if (match(text, /reason = ".*"/)) comment = substr(text, RSTART)
        moved = removed[bare(diff_line)] > 0
        if (moved) removed[bare(diff_line)]--
        body = comment
        sub(/^\/\/[\/!]?[ \t]*/, "", body)
        split_number = line == split_at && text ~ /^[ \t]*\/\// && body ~ /^[(\[]*[0-9]/
        if (!moved && (comment ~ /[Ii]ssues? \[?[0-9]/ || split_number)) {
            sub(/^[ \t]+/, "", text)
            printf "%s:%d: %s\n", file, line, text
            found = 1
        }
        if (comment ~ /(^|[^A-Za-z])[Ii]ssues?[ \t]*\(?$/) split_at = line + 1
    }
    exit D_failed ? 2 : found
}
PROGRAM
. scripts/diff.sh
write_diff "$parts/diff" "${1:-HEAD}" -- '*.rs' '*.ts' '*.tsx'
LC_ALL=C awk -f scripts/diff.awk -f "$parts/issues.awk" "$parts/diff"
