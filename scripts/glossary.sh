#!/bin/sh
# Finds what docs/GLOSSARY.md names that does not exist: a type, or a path such as
# `ChannelLoop::delegate`, that the Rust code of the crates does not have, and a link to a document
# of docs/ or to a section of one that is not there. The glossary names the project's words with
# the types that carry them, and a name that no longer holds sends its reader nowhere.
#
#   glossary.sh [--cached]
#
# Checks the glossary, the documents and the code of the working tree, or with `--cached` as they
# are staged. The names are what stands in backticks in the column "Types" of its tables; each part
# of a path has to be a word of the code. Every row links at least one section in the column
# "Described in", as `X.md` or `X.md#anchor`: its document has to be one of docs/, and its anchor a
# heading of it, as a Markdown viewer makes the anchor of a heading: in lower case, without what is
# no ASCII letter, digit, space, `_` or `-`, its spaces written `-`. Every name and link found is
# printed as `docs/GLOSSARY.md: no type X`, `docs/GLOSSARY.md: no section X` or
# `docs/GLOSSARY.md: term X links no section`, and the script fails if there is one.
set -eu

cd "$(git rev-parse --show-toplevel)"
cached=
if [ "${1:-}" = --cached ]; then
    cached=--cached
fi
read_file() {
    if [ -n "$cached" ]; then git show ":$1"; else cat "$1"; fi
}
parts=$(mktemp -d)
trap 'rm -rf "$parts"' EXIT

read_file docs/GLOSSARY.md > "$parts/glossary"
awk -F '|' -v names="$parts/names" -v links="$parts/links" -v unlinked="$parts/unlinked" '
    /^\| / && $2 != " Term " {
        types = $4
        while (match(types, /`[^`]+`/)) {
            name = substr(types, RSTART + 1, RLENGTH - 2)
            types = substr(types, RSTART + RLENGTH)
            n = split(name, part, "::")
            for (i = 1; i <= n; i++) print name "\t" part[i] > names
        }
        described = $5
        term = $2
        gsub(/^ +| +$/, "", term)
        linked = 0
        while (match(described, /\]\([^)]*\)/)) {
            link = substr(described, RSTART + 2, RLENGTH - 3)
            described = substr(described, RSTART + RLENGTH)
            if (link !~ /^[A-Za-z0-9_-]+\.md(#.*)?$/) link = "?" link
            print link > links
            linked = 1
        }
        if (!linked) print "term " term " links no section" > unlinked
    }
' "$parts/glossary"
touch "$parts/names" "$parts/links" "$parts/unlinked"

git grep ${cached:---untracked} -ohE '[A-Za-z_][A-Za-z0-9_]*' -- 'caelumora-*/*.rs' \
    > "$parts/code" || true
sort -u "$parts/code" > "$parts/words"
if [ ! -s "$parts/words" ]; then
    echo "glossary.sh: no Rust code found" >&2
    exit 1
fi
failed=0
while read -r line; do
    echo "docs/GLOSSARY.md: $line" >&2
    failed=1
done < "$parts/unlinked"
for name in $(awk -F '\t' 'NR == FNR { known[$1]; next } !($2 in known) { print $1 }' \
    "$parts/words" "$parts/names" | sort -u); do
    echo "docs/GLOSSARY.md: no type $name" >&2
    failed=1
done

for link in $(sort -u "$parts/links"); do
    case "$link" in '?'*)
        echo "docs/GLOSSARY.md: no section ${link#?}" >&2
        failed=1
        continue
    esac
    document=docs/${link%%#*}
    anchor=
    case "$link" in *'#'*) anchor=${link#*#} ;; esac
    if [ -n "$cached" ]; then
        git cat-file -e ":$document" 2> /dev/null && present=1 || present=
    else
        [ -f "$document" ] && present=1 || present=
    fi
    if [ -z "$present" ]; then
        echo "docs/GLOSSARY.md: no section $link" >&2
        failed=1
        continue
    fi
    [ -z "$anchor" ] && continue
    if ! read_file "$document" | awk -v anchor="$anchor" '
        /^```/ { fenced = !fenced; next }
        !fenced && /^#+ / {
            heading = tolower($0)
            sub(/^#+ /, "", heading)
            gsub(/[^a-z0-9 _-]/, "", heading)
            gsub(/ /, "-", heading)
            if (heading == anchor) found = 1
        }
        END { exit !found }
    '; then
        echo "docs/GLOSSARY.md: no section $link" >&2
        failed=1
    fi
done
exit $failed
