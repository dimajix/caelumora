#!/bin/sh
# Finds a library that links what decides, against the rule of docs/ARCHITECTURE.md, "The kernel
# decides, the agent side asks" (issues 516, 517): a library - whole, or the library side of a crate
# that stands on both levels, built with its feature `library` alone - links `caelumora-api`, the
# domain, the microkernel and other libraries, never `caelumora-kernel`, `caelumora-security` or
# `caelumora-store`; the domain links no crate of Caelumora but the factory, `caelumora-api` none
# but the domain and the factory, and `caelumora-microkernel`, `caelumora-factory` and
# `caelumora-commons`, which know no subject, none at all. No rule counts a link to
# `caelumora-commons`, which every crate may link. Only normal dependencies count (`cargo tree -e
# normal`): a library's tests may build the kernel's world. Every crate found is named on stderr,
# with what it links, and the script fails if there is one, or if `cargo tree` fails.
#
#   check-library-deps.sh
set -eu

cd "$(git rev-parse --show-toplevel)"
. scripts/crates.sh
forbidden='caelumora-kernel caelumora-security caelumora-store'

# The names of the crates `cargo tree` finds under the package it is given, but `commons`: `$@` its
# arguments. It fails if `cargo tree` fails. Its callers run it on the left of `||`, where `set -e`
# does not hold, and end the script themselves.
dependencies() {
    tree=$(cargo tree --quiet -e normal --prefix none --format '{p}' "$@") || return 1
    printf '%s\n' "$tree" | cut -d' ' -f1 | grep -vx "$commons" | sort -u
}

# Names on stderr each crate of `forbidden` that `found`, the dependencies of `what`, holds.
refuse() {
    what=$1
    found=$2
    for crate in $forbidden; do
        if printf '%s\n' "$found" | grep -qx "$crate"; then
            echo "check-library-deps.sh: $what depends on $crate" >&2
            failed=1
        fi
    done
}

failed=0
for library in $libraries; do
    found=$(dependencies -p "$library") || exit 1
    refuse "$library" "$found"
done
for crate in $both_levels; do
    found=$(dependencies -p "$crate" --no-default-features --features library) || exit 1
    refuse "the library side of $crate" "$found"
done
found=$(dependencies -p caelumora-domain) || exit 1
if printf '%s\n' "$found" | grep -vx 'caelumora-domain\|caelumora-factory' \
    | grep -q '^caelumora-'; then
    echo "check-library-deps.sh: caelumora-domain depends on a crate of Caelumora" \
        "but the factory" >&2
    failed=1
fi
allowed='caelumora-api\|caelumora-domain\|caelumora-factory'
found=$(dependencies -p caelumora-api) || exit 1
if printf '%s\n' "$found" | grep -vx "$allowed" | grep -q '^caelumora-'; then
    echo "check-library-deps.sh: caelumora-api depends on a crate of Caelumora but the domain" \
        "and the factory" >&2
    failed=1
fi
for crate in caelumora-microkernel caelumora-factory "$commons"; do
    found=$(dependencies -p "$crate") || exit 1
    if printf '%s\n' "$found" | grep -vx "$crate" | grep -q '^caelumora-'; then
        echo "check-library-deps.sh: $crate depends on a crate of Caelumora" >&2
        failed=1
    fi
done
exit $failed
