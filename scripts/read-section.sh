#!/bin/sh
# Prints a section of a Markdown document, from its heading to the next heading as high or higher,
# each line with its number. The section is named by its heading's text, in any case, or by its
# anchor (`#comments-and-documentation`), as a link names it (`anchor` of `scripts/prose.awk`).
# Every section so named is printed. Where none is, a section whose heading holds the text is
# printed if it is the only one; if there are several, their headings are listed with their lines,
# and the script fails, as it does where no heading holds the text. Headings are read by
# `read_heading` of `scripts/prose.awk`. A fence of four backticks is read as one of three, and the
# anchor of a heading that repeats another, with its `-1`, finds nothing: the headings of the
# documents need neither.
#
#   read-section.sh file.md heading
set -eu

[ $# -eq 2 ] || { echo "usage: read-section.sh file.md heading" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd -P)
program=$(mktemp)
trap 'rm -f "$program"' EXIT
cat > "$program" <<'EOF'
function print_section(k,    n) {
    if (printed++) print ""
    for (n = at[k]; n < ends[k]; n++) printf "%6d\t%s\n", n, source[n]
}
{
    source[NR] = $0
    if (!(heading = read_heading($0))) next
    count++
    level[count] = heading
    title[count] = P_title
    at[count] = NR
}
END {
    for (k = 1; k <= count; k++) {
        ends[k] = NR + 1
        for (j = k + 1; j <= count; j++) if (level[j] <= level[k]) { ends[k] = at[j]; break }
    }
    sought = want
    sub(/^#/, "", sought)
    for (k = 1; k <= count; k++) {
        if (tolower(title[k]) == tolower(want) || anchor(title[k]) == tolower(sought)) {
            print_section(k)
        }
    }
    if (printed) exit 0
    for (k = 1; k <= count; k++) if (index(tolower(title[k]), tolower(want))) holding[++held] = k
    if (held == 1) { print_section(holding[1]); exit 0 }
    if (held == 0) {
        printf "read-section.sh: no heading in %s holds %s\n", FILENAME, want > "/dev/stderr"
        exit 1
    }
    printf "read-section.sh: %d headings in %s hold %s:\n", held, FILENAME, want > "/dev/stderr"
    for (k = 1; k <= held; k++) {
        printf "%6d\t%s %s\n", at[holding[k]], substr("######", 1, level[holding[k]]), \
            title[holding[k]] > "/dev/stderr"
    }
    exit 1
}
EOF
LC_ALL=C awk -f "$here/prose.awk" -f "$program" -v want="$2" "$1"
