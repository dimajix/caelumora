#!/bin/sh
# Finds issue numbers in the comments a change adds (CODING-GUIDELINES.md, "Comments and
# documentation"): comments say what holds, and history belongs to issues. Checks the Rust and
# TypeScript lines added against `HEAD`, or with `--cached` those staged; comments written before
# are left alone. A comment is `//` to the end of the line, and a `reason = "…"` of an attribute;
# a number that begins the comment of the line after one whose comment ends in "issue" counts too.
# Prints `file:line: text` for each and fails if there is one.
#
#   check-comment-issues.sh [--cached]
set -eu

cd "$(git rev-parse --show-toplevel)"
git diff ${1:-HEAD} -U0 --no-color -- '*.rs' '*.ts' '*.tsx' | LC_ALL=C awk '
    /^\+\+\+ / { file = substr($0, 7); split_at = 0; next }
    /^@@/ { split($3, a, ","); line = substr(a[1], 2) + 0; next }
    /^\+/ {
        text = substr($0, 2)
        comment = ""
        if (match(text, /\/\/.*/)) comment = substr(text, RSTART)
        else if (match(text, /reason = ".*"/)) comment = substr(text, RSTART)
        body = comment
        sub(/^\/\/[\/!]?[ \t]*/, "", body)
        split_number = line == split_at && text ~ /^[ \t]*\/\// && body ~ /^[(\[]*[0-9]/
        if (comment ~ /[Ii]ssues? \[?[0-9]/ || split_number) {
            sub(/^[ \t]+/, "", text)
            printf "%s:%d: %s\n", file, line, text
            found = 1
        }
        if (comment ~ /(^|[^A-Za-z])[Ii]ssues?[ \t]*\(?$/) split_at = line + 1
        line++
    }
    END { exit found }
'
