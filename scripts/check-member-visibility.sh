#!/bin/sh
# Finds methods and fields that a change gives a reach of their own (CODING-GUIDELINES.md,
# "Visibility"): a member of a type is `pub`, its type's interface, or private, and the type
# decides how far it reaches. Checks the Rust lines added against `HEAD`, or with `--cached` those
# staged; members written before are left alone. A member is a line one level inside an `impl` or
# a `struct`, as rustfmt indents it. Prints `file:line: text` for each and fails if there is one.
#
#   check-member-visibility.sh [--cached]
set -eu

cd "$(git rev-parse --show-toplevel)"
base=${1:-HEAD}
found=0
# A renamed file is compared by both its paths, so that only the lines changed in it are added.
for paths in $(git diff "$base" -M --name-status --diff-filter=AMR -- '*.rs' |
        awk '{ print ($1 ~ /^R/) ? $2 ":" $3 : $2 }'); do
    file=${paths#*:}
    added=$(git diff "$base" -M -U0 --no-color -- "${paths%%:*}" "$file" | LC_ALL=C awk '
        /^@@/ {
            split($3, a, ","); start = substr(a[1], 2) + 0; count = (2 in a) ? a[2] + 0 : 1
            for (i = 0; i < count; i++) printf "%d ", start + i
        }
    ')
    [ -n "$added" ] || continue
    if [ "$base" = --cached ]; then
        content() { git show ":$file"; }
    else
        content() { cat "$file"; }
    fi
    content | LC_ALL=C awk -v file="$file" -v added="$added" '
        BEGIN { n = split(added, a, " "); for (i = 1; i <= n; i++) wanted[a[i]] = 1 }
        {
            match($0, /^ */); indent = RLENGTH; text = substr($0, indent + 1)
            if (text ~ /^\}/) { open[indent] = ""; next }
            if (text ~ /^(pub(\([^)]*\))? )?(unsafe )?impl[ <]/) { open[indent] = "member"; next }
            if (text ~ /^(pub(\([^)]*\))? )?struct [A-Za-z_][A-Za-z0-9_]*.*[{(]$/) {
                open[indent] = "member"; next
            }
            if (text ~ /[{(]$/ && text != "{") open[indent] = "other"
            if (FNR in wanted && open[indent - 4] == "member" &&
                    text ~ /^pub\((crate|super|self|in [^)]*)\) /) {
                printf "%s:%d: %s\n", file, FNR, text
                found = 1
            }
        }
        END { exit found }
    ' || found=1
done
exit $found
