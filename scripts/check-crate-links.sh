#!/bin/sh
# Finds a crate that links one it may not, by its trust in `scripts/crates.sh`, against the rules of
# docs/CRATES.md and of docs/ARCHITECTURE.md, "The kernel decides, the agent side asks": a crate of
# the agent side links `caelumora-api`, the domain, the microkernel, a subject's domain,
# `caelumora-rest-api` and other crates of its side, never `caelumora-kernel`, `caelumora-security`
# or `caelumora-store`; a crate of the platform links no crate of the agent side; the domain links
# no crate of Caelumora but the factory, `caelumora-api` none but the domain and the factory,
# `caelumora-microkernel` none but the factory, the domain of a subject (`caelumora-skills/domain`)
# none but the domain, `caelumora-api`, `caelumora-rest-api` and the factory, and
# `caelumora-factory` and `caelumora-commons`, which know no subject, none at all. No rule counts a
# link to `caelumora-commons`, which every crate may link. Only normal dependencies count
# (`cargo tree -e normal`): the tests of the agent side may build the kernel's world. Every crate
# found is named on stderr, with what it links, and the script fails if there is one, or if
# `cargo tree` fails.
#
#   check-crate-links.sh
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
            echo "check-crate-links.sh: $what depends on $crate" >&2
            failed=1
        fi
    done
}

# Names on stderr `crate` if it links a crate of Caelumora but itself and those `allowed`, a pattern
# of `grep` that `beyond` names in the message.
links_only() {
    crate=$1
    allowed=$2
    beyond=$3
    found=$(dependencies -p "$crate") || exit 1
    if printf '%s\n' "$found" | grep -vx "$crate${allowed:+\\|$allowed}" \
        | grep -q '^caelumora-'; then
        echo "check-crate-links.sh: $crate depends on a crate of Caelumora$beyond" >&2
        failed=1
    fi
}

# Names on stderr each crate of `agent_side` that `found`, the dependencies of `crate`, a crate of
# the platform, holds.
refuse_agent_side() {
    crate=$1
    found=$2
    for agent in $agent_side; do
        if printf '%s\n' "$found" | grep -qx "$agent"; then
            side="$agent of the agent side"
            echo "check-crate-links.sh: $crate of the platform depends on $side" >&2
            failed=1
        fi
    done
}

failed=0
for crate in $agent_side; do
    found=$(dependencies -p "$crate") || exit 1
    refuse "$crate" "$found"
done
for crate in $platform; do
    found=$(dependencies -p "$crate") || exit 1
    refuse_agent_side "$crate" "$found"
done
links_only caelumora-domain caelumora-factory ' but the factory'
links_only caelumora-api 'caelumora-domain\|caelumora-factory' ' but the domain and the factory'
links_only caelumora-microkernel caelumora-factory ' but the factory'
links_only caelumora-factory '' ''
for directory in caelumora-*/domain; do
    crate=$(sed -n 's/^name = "\(.*\)"$/\1/p' "$directory/Cargo.toml" | head -n 1)
    allowed='caelumora-domain\|caelumora-api\|caelumora-rest-api\|caelumora-factory'
    links_only "$crate" "$allowed" ' but the domain, the API, the REST API and the factory'
done
links_only "$commons" '' ''
exit $failed
