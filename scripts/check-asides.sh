#!/bin/sh
# Finds the dashes set off by spaces, and the em and en dashes, that a change brings into prose
# (docs/CODING-GUIDELINES.md, "Comments and documentation"): a sentence says one statement, main
# clause first, with no aside between dashes. It checks the lines added against `HEAD`, or with
# `--cached` those staged, in the files git tracks whose prose the rules cover (`covered` of
# `scripts/prose.awk`), but for the issues: their form sets an entry of History apart by a dash
# (issues/README.md), and their prose holds 9,492 lines with a dash. Lines are read as
# `scripts/prose.awk` reads them.
#
# A dash set off by spaces stands between two, or after one and before a comma, a semicolon, a
# colon or the end of the line; two hyphens count as one. An em or an en dash counts wherever it
# stands. A dash in a code span or a link counts for nothing, and so does one in a line that holds
# no paragraph's prose (a heading, a table row, a line of a code block; `kind_of`).
#
# Only a dash the change brings counts. A dash's key is the dash with up to two words on each side
# of it on its line. The lines the change removes are joined into one text, without their comment
# markers. A dash whose key is in that text, word for word, was there before: its paragraph broken
# anew, its line moved, a word renamed away from it. Prints `file:line: text` for each line with a
# dash brought, and fails if there is one.
#
#   check-asides.sh [--cached]
set -eu

top=$(git rev-parse --show-toplevel)
cd "$top"
parts=$(mktemp -d)
trap 'rm -rf "$parts"' EXIT

# The lines added, as `file:line`, and the text of the lines removed, as one line. A line of a hunk
# is told from a header by the hunk's lengths, and a name is read unquoted.
cat >"$parts/diff.awk" <<'PROGRAM'
old + new == 0 && /^\+\+\+ / {
    file = substr($0, 7)
    sub(/\t$/, "", file)
    next
}
old + new == 0 && /^@@ / {
    old = length_of($2)
    new = length_of($3)
    line = substr($3, 2) + 0
    next
}
old > 0 && /^-/ {
    old--
    text = substr($0, 2)
    sub(/^[ \t]*(\/\/[\/!]?|#|\/?\*\*?)?[ \t]*/, "", text)
    removed = removed " " text
    next
}
new > 0 && /^\+/ {
    new--
    if (covered(file) && file !~ /^issues\//) print file ":" line >added
    line++
}
END {
    gsub(/[ \t]+/, " ", removed)
    print removed " " >gone
}

# The number of lines of a side of a hunk's header, `-12,3` or `+12`: 1 where it names none.
function length_of(side,    parts) {
    return split(side, parts, ",") > 1 ? parts[2] + 0 : 1
}
PROGRAM
git -c core.quotePath=false diff ${1:-HEAD} -U0 --no-color --src-prefix=a/ --dst-prefix=b/ \
    | LC_ALL=C awk -f scripts/prose.awk -f "$parts/diff.awk" -v added="$parts/added" \
        -v gone="$parts/removed"
[ -s "$parts/added" ] || exit 0

# The files are read as the change has them: staged, or in the working tree.
sed 's/:[^:]*$//' "$parts/added" | sort -u >"$parts/files"
prefix=
if [ "${1:-}" = --cached ]; then
    prefix=$parts/staged/
    git checkout-index --prefix="$prefix" --stdin <"$parts/files"
fi

cat >"$parts/asides.awk" <<'PROGRAM'
FILENAME == ARGV[1] { removed = $0; next }
FILENAME == ARGV[2] { added[$0] = 1; next }
FNR == 1 {
    file = substr(FILENAME, length(prefix) + 1)
    kind = file_kind(file)
    fence = 0
}
{
    if (!read_line($0, kind)) next
    if (P_kind == "a fence") { fence = !fence; next }
    if (fence || P_kind != "" || !((file ":" FNR) in added)) next
    if (brings_dash(P_text)) {
        printf "%s:%d: %s\n", file, FNR, P_text
        found = 1
    }
}
END { exit found }

# `s` with every character of its code spans and links replaced by `\001`, as long as `s`.
function masked(s,    out, spans, i, j, n) {
    out = ""
    spans = spans_closed(s)
    for (i = 1; i <= length(s); i += n) {
        n = unbreakable_at(s, i, spans)
        if (n) {
            for (j = 0; j < n; j++) out = out "\001"
        } else {
            n = 1
            out = out substr(s, i, 1)
        }
    }
    return out
}

# Whether `text`, the prose of an added line, holds a dash whose key the removed text does not hold.
function brings_dash(text,    m, i, size, before, after, start, end, key) {
    m = masked(text)
    for (i = 1; i <= length(m); i++) {
        size = 0
        if (substr(m, i, 3) ~ /^\342\200[\223\224]$/) {
            size = 3
        } else if (substr(m, i, 1) == "-" && substr(m, i - 1, 1) == " ") {
            size = substr(m, i + 1, 1) == "-" ? 2 : 1
            if (substr(m, i + size, 1) !~ /^([ ,;:]|)$/) size = 0
        }
        if (!size) continue
        before = substr(text, 1, i - 1)
        after = substr(text, i + size)
        start = match(before, /([^ ]+ +)?[^ ]* *$/) ? RSTART : i
        end = match(after, /^ *[^ ]*( +[^ ]+)?/) ? RLENGTH : 0
        key = substr(text, start, i + size - start + end)
        gsub(/[ \t]+/, " ", key)
        if (!index(removed, " " key " ")) return 1
        i += size - 1
    }
    return 0
}
PROGRAM
# The paths are passed whole: split at line ends alone, and never expanded.
set -f
IFS='
'
set -- $(sed "s|^|$prefix|" "$parts/files")
LC_ALL=C awk -f scripts/prose.awk -f "$parts/asides.awk" -v prefix="$prefix" "$parts/removed" \
    "$parts/added" "$@"
