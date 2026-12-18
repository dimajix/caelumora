#!/bin/sh
# Finds a crate of the prototype that links a crate it may not: the compile-time half of the reach,
# the trust boundary between the circles. The program gives every crate its circle - Microkernel,
# Platform, Agent -, in one list of the workspace (`[workspace.metadata.reach.circles]`), as it
# lists the plugins with theirs as it builds the microkernel: no crate names its own. A crate in no
# circle has a kind instead (`[workspace.metadata.reach.kinds]`): the program, which links every
# crate, or a library. A crate of a circle is linked by its own circle; one that other circles
# link too - the microkernel, a subject's domain crate - says which in its own manifest
# (`[package.metadata.reach] link`), and a library must. Such a crate links only what every circle
# on its list may link. The roles within a circle are no matter of linking: the wiring holds them.
# Only the normal dependencies on crates of this workspace count, and only the direct ones: a crate
# can name only what it depends on itself. Every crate found is named on stderr, with what it
# links, and the script fails if there is one; so does a crate given neither a circle nor a kind,
# and a library that says nobody links it.
#
#   check-reach.sh
set -eu

cd "$(dirname "$0")"
found=$(cargo metadata --format-version 1 --no-deps --offline | jq -r '
    (.packages | map({key: .name, value: .}) | from_entries) as $by
    | ([.metadata.reach.circles, .metadata.reach.kinds | to_entries[]
        | .key as $place | .value[] | {key: ., value: $place}] | from_entries) as $places
    # The circles that may link a crate: those its manifest lists, else its own.
    | def linkers($name):
        $by[$name].metadata.reach.link
        // (if $places[$name] == "Library" then null else [$places[$name]] end);
    .packages[] as $p
    | ($places[$p.name] // "none") as $place
    | if $place == "none" then "\($p.name) is given neither a circle nor a kind"
      elif $place == "Library" and $p.metadata.reach.link == null then
        "\($p.name) is a library that says nobody links it"
      else empty end,
    ( select($place != "Program" and $place != "none")
    | linkers($p.name) as $as
    | select($as != null)
    | $p.dependencies[]
    | select(.kind == null and .path != null)
    | . as $d
    | select(($places[$d.name] // "none") != "none")
    | (linkers($d.name) // []) as $linkers
    | select(($as - $linkers) != [])
    | (if $linkers == [] then "nobody" else ($linkers | join(", ")) end) as $who
    | "\($p.name) (\($as | join(", "))) links \($d.name), which \($who) links")')

if [ -n "$found" ]; then
    printf '%s\n' "$found" | sed 's/^/check-reach.sh: /' >&2
    exit 1
fi
