#!/bin/sh
# Finds module docs whose first sentence takes more than two lines of `//!`, in the Rust files of
# the crates that git tracks (docs/CODING-GUIDELINES.md, "Comments and documentation"): the sentence
# is the module's line in docs/MODULES.md. It checks the files whose first paragraph of module docs
# differs from the one in `HEAD`, as they are in the working tree, or with `--cached` as they are
# staged. A file added is checked if it has module docs. A file moved (`-M`) is compared with what
# it was, so that one only moved is not checked. The paragraph and its first sentence are read as
# the module map reads them (`read_module_docs` and `first_sentence` of `scripts/prose.awk`). Prints
# `file:line: the first sentence takes 3 lines` for each, at the paragraph's first line, and fails
# if there is one, in the order the diff names the files.
#
#   check-module-docs.sh [--cached]
set -eu

top=$(git rev-parse --show-toplevel)
cd "$top"
parts=$(mktemp -d)
trap 'rm -rf "$parts"' EXIT

# The files a change adds, moves or changes, each as its path and the path it had in `HEAD`. The
# names are read separated by NUL, so that git neither quotes nor escapes them.
git diff ${1:+"$1"} HEAD -M -z --name-status --diff-filter=AMR -- 'caelumora-*/*.rs' \
    | tr '\0' '\n' | awk '
        status == "" { status = $0; next }
        status ~ /^R/ && was == "" { was = $0; next }
        {
            print $0 "\t" (status ~ /^R/ ? was : status ~ /^M/ ? $0 : "")
            status = was = ""
        }' >"$parts/files"
[ -s "$parts/files" ] || exit 0

# What each file was in `HEAD`, under `before/`, and what it is, under `after/`: staged, or in the
# working tree. A file added had nothing before. `arguments` lists both, each file's before its
# after.
while IFS="$(printf '\t')" read -r path was; do
    mkdir -p "$parts/before/$(dirname "$path")" "$parts/after/$(dirname "$path")"
    if [ -n "$was" ]; then
        git show "HEAD:$was" >"$parts/before/$path"
        echo "before/$path" >>"$parts/arguments"
    fi
    echo "after/$path" >>"$parts/arguments"
    if [ "${1:-}" = --cached ]; then
        git show ":$path" >"$parts/after/$path"
    else
        cp "$path" "$parts/after/$path"
    fi
done <"$parts/files"

cat >"$parts/check.awk" <<'PROGRAM'
FNR == 1 { if (path != "") read_up(); path = FILENAME; begin_module_docs() }
{ read_module_docs($0, FNR) }
END {
    if (path != "") read_up()
    for (i = 1; i <= count; i++) {
        path = order[i]
        if (after[path] == before[path] || lines[path] <= 2) continue
        printf "%s:%d: the first sentence takes %d lines\n", path, first[path], lines[path]
        found = 1
    }
    exit found
}

# Keeps of the file read, at `path`, its first paragraph, and of a file of `after/` also the line
# the paragraph begins at and how many of its lines the first sentence takes.
function read_up(    i, sentence, text) {
    text = P_docs
    for (i = 1; i <= P_docs_lines; i++) text = text "\n" P_docs_end[i]
    if (path ~ /^before\//) {
        before[substr(path, 8)] = text
        return
    }
    path = substr(path, 7)
    order[++count] = path
    after[path] = text
    sentence = length(first_sentence(P_docs))
    for (i = 1; i < P_docs_lines && P_docs_end[i] < sentence; i++) {}
    first[path] = P_docs_line[1]
    lines[path] = P_docs_lines ? i : 0
}
PROGRAM
# The paths are passed whole: split at line ends alone, and never expanded.
cd "$parts"
set -f
IFS='
'
set -- $(cat arguments)
LC_ALL=C awk -f "$top/scripts/prose.awk" -f check.awk "$@"
