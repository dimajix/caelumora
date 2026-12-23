#!/bin/sh
# Finds the issues that made the files given what they are: the issues the subjects of the commits
# that changed them name first (`Issue 264: …`, `Issue 264, step 2: …`), a line for each, with
# its number, how many of these commits name it, its status and its title, the most named first.
# A single file is followed through its renames. An issue named whose file is gone has `?` for
# its status.
#
#   find-issues.sh path...
set -eu

[ $# -ge 1 ] || { echo "usage: find-issues.sh path..." >&2; exit 2; }
top=$(git rev-parse --show-toplevel)
follow=
if [ $# -eq 1 ] && [ -f "$1" ]; then follow=--follow; fi
git log $follow --format=%s -- "$@" | sed -n 's/^Issue \([0-9][0-9]*\)[:,].*/\1/p' \
    | sort | uniq -c | sort -k1,1nr -k2,2nr | while read -r commits issue; do
    status='?'
    title=
    for found in "$top"/issues/"$issue"-*.md; do
        if [ -f "$found" ]; then
            status=$(sed -n 's/^\*\*Status:\*\* //p' "$found" | head -1)
            title=$(sed -n '1s/^# [0-9]* — //p' "$found")
        fi
    done
    printf '%5s %4s  %-12s %s\n' "$issue" "$commits" "$status" "$title"
done
