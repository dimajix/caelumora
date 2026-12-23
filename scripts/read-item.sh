#!/bin/sh
# Prints an item of a Rust file whole, its doc comment and attributes included, each line with its
# number, as `scripts/rust-items.awk` finds it: by its name, its path (`Type::method`) or the end of
# its path, an `impl` block by its own name (`impl Type`, `impl std::fmt::Display for Type`).
# Every item so named is printed, after `file:first-last`; where there is none, the script fails.
#
#   read-item.sh file.rs item
set -eu

[ $# -eq 2 ] || { echo "usage: read-item.sh file.rs item" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd -P)
symbols=$(mktemp)
trap 'rm -f "$symbols"' EXIT
rust-analyzer symbols < "$1" > "$symbols"
LC_ALL=C awk -f "$here/prose.awk" -f "$here/rust-items.awk" -v file="$1" -v item="$2" \
    "$symbols" "$1"
