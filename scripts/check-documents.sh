#!/bin/sh
# Finds the documents of docs/ that the section "Documentation" of AGENTS.md does not link, and the
# links there to a document of docs/ that does not exist (AGENTS.md, "Documentation"): that section
# is the one list of the documents, which says what each is read for.
#
#   check-documents.sh [--cached]
#
# Checks AGENTS.md and the documents of the working tree, or with `--cached` as they are staged.
# The documents are the Markdown files at the top of docs/: with `--cached` those of the index,
# otherwise those of the working tree that git does not ignore. The section runs from its heading
# to the next heading of its level. Every document found is printed as `docs/X.md: not linked from
# AGENTS.md` or `docs/X.md: linked from AGENTS.md, but missing`, and the script fails if there is
# one.
set -eu

cd "$(git rev-parse --show-toplevel)"
if [ "${1:-}" = --cached ]; then
    agents=$(git show :AGENTS.md)
    present=$(git ls-files -- ':(glob)docs/*.md' | sort -u)
else
    agents=$(cat AGENTS.md)
    present=$(git ls-files --cached --others --exclude-standard -- ':(glob)docs/*.md' \
        | while read -r document; do [ -f "$document" ] && echo "$document"; done | sort -u)
fi
linked=$(printf '%s\n' "$agents" | awk '
    /^## / { inside = $0 == "## Documentation" }
    inside {
        while (match($0, /\]\(docs\/[A-Za-z0-9_-]+\.md[)#]/)) {
            print substr($0, RSTART + 2, RLENGTH - 3)
            $0 = substr($0, RSTART + RLENGTH)
        }
    }
' | sort -u)

failed=0
for document in $(printf '%s\n' "$present" | grep -vxF -e "$linked"); do
    echo "$document: not linked from AGENTS.md" >&2
    failed=1
done
for document in $(printf '%s\n' "$linked" | grep -vxF -e "$present"); do
    echo "$document: linked from AGENTS.md, but missing" >&2
    failed=1
done
exit $failed
