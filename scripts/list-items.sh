#!/bin/sh
# Lists the items of a Rust file, as `scripts/rust-items.awk` reads them: a line for each, with
# the line of its name, its kind and name, indented as it is nested, and the first sentence of its
# doc comment. The language server's outline (`documentSymbol`) has no doc comments.
#
#   list-items.sh file.rs
set -eu

[ $# -eq 1 ] || { echo "usage: list-items.sh file.rs" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd -P)
symbols=$(mktemp)
trap 'rm -f "$symbols"' EXIT
rust-analyzer symbols < "$1" > "$symbols"
LC_ALL=C awk -f "$here/prose.awk" -f "$here/rust-items.awk" -v file="$1" "$symbols" "$1"
