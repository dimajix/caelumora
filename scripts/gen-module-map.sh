#!/bin/sh
# Writes docs/MODULES.md, the module map: every Rust file of the crates, under its crate, with the
# first sentence of its module docs, which names the module's one responsibility
# (docs/CODING-GUIDELINES.md, "Comments and documentation"). The map is generated and never edited
# by hand.
#
#   gen-module-map.sh [--check] [directory]
#
# The Rust files are those of the directories `caelumora-*` that git tracks, read from the
# directory, by default the root of the repository; the pre-commit hook in .githooks passes a copy
# of them as they are staged. A file that cannot be read fails the run. The map is always written
# to docs/MODULES.md of the repository. With --check nothing is written: the script fails if the
# map is not what it would write.
#
# The first sentence is taken from the first paragraph of the `//!` lines, joined, as
# `scripts/prose.awk` finds it (`first_sentence`). A file without module docs has an empty line. A
# `|` is written `\|`, so that the table holds. A crate is named by its directory, the one that
# holds its `src/` or `tests/`, as `caelumora-skills/service` for a crate of a subject cut by its
# boundaries.
set -eu

check=
if [ "${1:-}" = --check ]; then
    check=1
    shift
fi
root=$(git rev-parse --show-toplevel)
src=$(cd "${1:-$root}" && pwd)
cd "$root"
map=docs/MODULES.md
parts=$(mktemp -d)
trap 'rm -rf "$parts"' EXIT

git ls-files -- 'caelumora-*/*.rs' > "$parts/files"
cat > "$parts/sentences.awk" <<'EOF'
FNR == 1 { if (file != "") emit(); file = FILENAME; text = ""; state = "before" }
state == "after" { next }
/^\/\/!/ {
    line = $0
    sub(/^\/\/! ?/, "", line)
    if (line == "") {
        if (text != "") state = "after"
        next
    }
    text = text == "" ? line : text " " line
    state = "inside"
    next
}
state == "inside" { state = "after" }
END { if (file != "") emit() }
function emit(    sentence) {
    sentence = first_sentence(text)
    gsub(/\|/, "\\|", sentence)
    print file "\t" sentence
}
EOF
(cd "$src" && xargs awk -f "$root/scripts/prose.awk" -f "$parts/sentences.awk" < "$parts/files") \
    > "$parts/sentences"
awk -F '\t' '
    FNR == NR { sentence[$1] = $2; next }
    BEGIN {
        print "# Modules"
        print ""
        print "The module map: every Rust file of the crates, under its crate, with the first" \
            " sentence of its"
        print "module docs, which names the module'"'"'s one responsibility. It is generated" \
            " from the module docs"
        print "by `scripts/gen-module-map.sh` and never edited by hand: change the" \
            " module docs, and the pre-commit"
        print "hook (`.githooks/pre-commit`) or a run of the script brings it up to date. What" \
            " each crate holds"
        print "is in [ARCHITECTURE.md](ARCHITECTURE.md#crates). A file whose line is empty has" \
            " no module docs."
        print "`scripts/gen-module-map.sh --check` fails if this file is not up to date."
    }
    {
        crate = $1
        if (match(crate, /\/(src|tests|benches|examples)\//)) crate = substr(crate, 1, RSTART - 1)
        else sub(/\/[^\/]*$/, "", crate)
        if (crate != current) {
            current = crate
            print ""
            print "## " crate
            print ""
            print "| File | Responsibility |"
            print "|---|---|"
        }
        print "| `" $1 "` | " sentence[$1] " |"
    }
' "$parts/sentences" "$parts/files" > "$parts/map"

if [ -n "$check" ]; then
    if ! cmp -s "$parts/map" "$map"; then
        echo "gen-module-map.sh: $map is not up to date; run scripts/gen-module-map.sh" >&2
        exit 1
    fi
else
    cp "$parts/map" "$map"
fi
