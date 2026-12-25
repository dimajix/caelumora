#!/bin/sh
# Rewraps blocks of prose by the rules of docs/CODING-GUIDELINES.md, "Comments and documentation",
# in place, and refuses a block it cannot rewrap safely: silent, it changed nothing but the line
# breaks between the words of the blocks it was given, and each reads as it read before.
#
#   rewrap.sh file line...
#
# A block is the paragraph or the list item that holds the line, read as `scripts/prose.awk` reads a
# line: in a Markdown document, or in a comment of code (`file_kind`), whose lines share their
# marker and are read as Markdown. A list item is its marker's line and the lines indented to its
# text that follow it; a list nested in it is a block of its own. A dash that goes on with the
# sentence of the line before, as `scripts/check-wrapping.sh` finds it, and a number other than 1
# that continues no list (CommonMark) begin no item. The words of a block are filled into lines of
# at most 100 characters, a link or a code span never broken, a word that would begin something else
# at the beginning of a line kept from it by the word before.
#
# Before it writes, the script checks that the words of every block are the ones it read, in their
# order; that the file, read again, holds each block as lines that go on with its first, and every
# other line as it held it; that no line outside the blocks changed; and that the lines of the
# blocks keep the rules, by the check of `scripts/check-wrapping.sh`. Where a check fails, the
# block, or for the last three the file, is not written. A block it refuses is left as it is: one
# at a line that is no line of a paragraph (blank, code, a heading, a table row, a quote, ... -
# `kind_of`), in a code block, fenced or indented, or under a heading's underline; one with a line
# that ends in a hard break or is indented otherwise than the block's text; one whose words cannot
# be kept from beginning something else. A file with a carriage return is refused whole. Reported,
# and written, are a word longer than a line, put on a line of its own, and a line beginning with a
# dash joined to the sentence before it, which Markdown would read as a list. Each is printed as
# `file:line: reason`, and the script fails if there is one.
#
# A comment is known by its marker alone: a line of a string that begins with one, a raw string of
# Rust, a template of TypeScript or a here-document of a script, is read as a comment, and code
# commented out as prose. Neither is told apart; the lines given are the ones a change edited.
set -eu

[ $# -ge 2 ] || { echo "usage: rewrap.sh file line..." >&2; exit 2; }
file=$1
shift
here=$(cd "$(dirname "$0")" && pwd -P)
parts=$(mktemp -d)
trap 'rm -rf "$parts"' EXIT
echo 'BEGIN { print file_kind(path) }' >"$parts/kind.awk"
kind=$(awk -f "$here/prose.awk" -f "$parts/kind.awk" -v path="$file")
[ -n "$kind" ] || { echo "rewrap.sh: $file is of no kind whose prose is known" >&2; exit 2; }
[ -f "$file" ] || { echo "rewrap.sh: no file $file" >&2; exit 2; }
for target in "$@"; do
    case $target in
        '' | *[!0-9]*) echo "rewrap.sh: $target is no line number" >&2; exit 2 ;;
    esac
done
if grep -q "$(printf '\r')" "$file"; then
    echo "$file: holds carriage returns; nothing written" >&2
    exit 1
fi
# Named for its kind, which is the extension `file_kind` reads it by when the blocks are checked.
new=$parts/new.$kind
final=1
if [ -s "$file" ] && [ -n "$(tail -c 1 "$file")" ]; then final=0; fi

refused=0
LC_ALL=C awk -f "$here/prose.awk" -f "$here/rewrap.awk" -v kind="$kind" -v targets="$*" -v max=100 \
    -v final="$final" -v out="$new" -v blocks="$parts/blocks" "$file" || refused=1

[ -f "$new" ] || exit 1

# No line outside the blocks changed.
if ! awk -v blocks="$parts/blocks" '
    BEGIN {
        while ((getline b < blocks) > 0) {
            split(b, f, " ")
            for (i = f[1]; i <= f[2]; i++) old[i]
            for (i = f[3]; i <= f[4]; i++) young[i]
        }
    }
    FNR == 1 { part++ }
    part == 1 && !(FNR in old) { before[++o] = $0 }
    part == 2 && !(FNR in young) { after[++y] = $0 }
    END {
        if (o != y) exit 1
        for (i = 1; i <= o; i++) if (before[i] != after[i]) exit 1
    }
' "$file" "$new"; then
    echo "$file: a line outside the blocks would change; nothing written" >&2
    exit 1
fi

# The lines of the blocks keep the rules.
awk -v file="$new" '{ for (i = $3; i <= $4; i++) print file ":" i }' "$parts/blocks" \
    > "$parts/checked"
if [ -s "$parts/checked" ] && ! LC_ALL=C awk -v max=100 -f "$here/prose.awk" \
    -f "$here/wrapping.awk" "$parts/checked" "$new" > "$parts/found"; then
    sed "s|^$new:|$file:|; s|\$| after rewrapping; nothing written|" "$parts/found" >&2
    exit 1
fi

if ! cmp -s "$file" "$new"; then
    cat "$new" > "$file"
fi
exit "$refused"
