#!/bin/sh
# Finds issue numbers in the comments a change adds (CODING-GUIDELINES.md, "Comments and
# documentation"): comments say what holds, and history belongs to issues. Checks the Rust and
# TypeScript lines added against `HEAD`, or with `--cached` those staged; comments written before
# are left alone, and so is a line the change moves: an added line whose text, without its
# indentation, a removed line of the change had, as often as it was removed. A comment is `//` to
# the end of the line, and a `reason = "…"` of an attribute; a number that begins the comment of
# the line after one whose comment ends in "issue" counts too, after a moved line as well. Prints
# `file:line: text` for each and fails if there is one.
#
#   check-comment-issues.sh [--cached]
set -eu

cd "$(git rev-parse --show-toplevel)"
git diff ${1:-HEAD} -U0 --no-color --src-prefix=a/ --dst-prefix=b/ -- '*.rs' '*.ts' '*.tsx' \
    | LC_ALL=C awk '
    # The text of a line of the diff, without its sign and its indentation.
    function bare(diff_line,    text) {
        text = substr(diff_line, 2)
        sub(/^[ \t]+/, "", text)
        return text
    }
    /^(\+\+\+|---) / { lines[++count] = $0; next }
    /^-/ { removed[bare($0)]++; next }
    { lines[++count] = $0 }
    END {
        for (n = 1; n <= count; n++) {
            diff_line = lines[n]
            if (diff_line ~ /^--- /) continue
            if (diff_line ~ /^\+\+\+ /) { file = substr(diff_line, 7); split_at = 0; continue }
            if (diff_line ~ /^@@/) {
                split(diff_line, fields, " ")
                split(fields[3], a, ",")
                line = substr(a[1], 2) + 0
                continue
            }
            if (diff_line !~ /^\+/) continue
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
            line++
        }
        exit found
    }
'
