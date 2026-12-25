#!/bin/sh
# Writes the generated parts of docs/CRATES.md from the manifests of the workspace, as
# `cargo metadata` reports them: the graph - the normal dependencies between its crates, as a
# Mermaid flowchart - and the table of the programs. Each lies between its mark and the mark
# `<!-- gen-crate-graph.sh: end -->`, the graph after `<!-- gen-crate-graph.sh: graph -->`, the
# table after `<!-- gen-crate-graph.sh: programs -->`, and is never edited by hand; the prose
# around them is.
#
#   gen-crate-graph.sh [--check] [document]
#
# The programs, the crates with a binary, and `commons` of `scripts/crates.sh`, which every crate
# may link, are left out of the graph, as their arrows would reach every crate. The table names what
# each program depends on directly, said against the graph, and where it takes a crate with other
# features than its default ones, or only with a feature of its own. Every other crate is drawn
# where `scripts/crates.sh` says it lies: in the microkernel, in the box of a trust, the platform's
# with a box within it for what its crates bring (services, backends, components, routes and its
# libraries), in outside's wire, or among the libraries beside them. An arrow from a box stands for
# the arrows from each crate in it, drawn so where every one of them has it, and from the platform's
# box rather than a box within it where all of the platform's crates have it. An optional dependency
# is dashed and named by the feature that brings it. The arrows are written in the order of their
# names, the crates in a box in that of `scripts/crates.sh`. A crate in no list or in two, or one
# listed that is no crate of the graph, fails the run.
#
# The lists are read from the file `CRATES` names, by default `scripts/crates.sh`, for the tests.
# The document is read from `document`, by default docs/CRATES.md, which is written; the pre-commit
# hook in .githooks passes a copy of the document as it is staged. With --check nothing is written:
# the script fails if the document is not what it would write. A mark missing, given twice or not
# ended fails the run. It needs `jq`.
set -eu

cd "$(git rev-parse --show-toplevel)"
crates="${CRATES:-scripts/crates.sh}"
. "$crates"
check=
if [ "${1:-}" = --check ]; then
    check=1
    shift
fi
document="${1:-docs/CRATES.md}"

metadata=$(cargo metadata --format-version 1 --no-deps)
groups=$(jq -n --arg microkernel "$microkernel" --arg services "$platform_services" \
    --arg backends "$platform_backends" --arg components "$platform_components" \
    --arg routes "$platform_routes" --arg platform_libraries "$platform_libraries" \
    --arg agent_side "$agent_side" --arg outside "$outside" --arg libraries "$libraries" '
    def crates: [splits("[[:space:]]+") | select(. != "")];
    def within($parent): map(. + {parent: $parent});
    ([
        {id: "services", title: "Services", members: ($services | crates)},
        {id: "backends", title: "Backends", members: ($backends | crates)},
        {id: "components", title: "Components", members: ($components | crates)},
        {id: "routes", title: "Routes", members: ($routes | crates)},
        {id: "platform_libraries", title: "Libraries", members: ($platform_libraries | crates)}
    ] | within("platform")) as $platform
    | [
        {id: "the_microkernel", title: "The microkernel", members: ($microkernel | crates)},
        {id: "platform", title: "The platform", boxes: true,
            members: ([$platform[].members[]])}
      ] + $platform + [
        {id: "agent_side", title: "The agent side", members: ($agent_side | crates)},
        {id: "outside", title: "Outside", members: ($outside | crates)},
        {id: "libraries", title: "Libraries", members: ($libraries | crates)}
      ]')

# What both parts read of the metadata: the programs, and the crates of the graph with their names.
common='
    [.packages[] | select(any(.targets[].kind[]; . == "bin")) | .name] as $programs
    | ([.packages[] | select(.name | IN($programs[], $commons) | not)] | sort_by(.name)) as $crates
    | [$crates[].name] as $names
'

# Every crate of the workspace but the programs and `commons` lies in exactly one list of
# `scripts/crates.sh` that is drawn as a box, and each listed crate is one of the graph: a crate
# left out, listed twice, or listed but a program or none of the workspace fails the run.
unlisted=$(printf '%s' "$metadata" | jq -r --arg commons "$commons" --argjson groups "$groups" \
    "$common"'
    | [$groups[] | select(has("boxes") | not) | .members[]] as $listed
    | ($names[] | . as $n | [$listed[] | select(. == $n)] | length
        | if . == 0 then "\($n) is in no list" elif . > 1 then "\($n) is in \(.) lists"
          else empty end),
      ($listed | unique[] | select(IN($names[]) | not) | "\(.) is no crate of the graph"),
      (if any(.packages[].name; . == $commons) then empty
       else "\($commons) is no crate of the workspace" end)
')
if [ -n "$unlisted" ]; then
    printf '%s\n' "$unlisted" | sed "s|^|gen-crate-graph.sh: $crates: |" >&2
    exit 1
fi

graph=$(printf '%s' "$metadata" | jq -r --arg commons "$commons" --argjson groups "$groups" \
    "$common"'
    | def node: sub("^caelumora-"; "") | gsub("-"; "_");
    [$crates[] | . as $crate | .dependencies[]
        | select(.kind == null and (.name | IN($names[]))) | . as $dependency
        | {
            from: $crate.name,
            to: .name,
            feature: (if .optional then
                    ([$crate.features | to_entries[]
                        | select(any(.value[]; . == "dep:" + $dependency.name)) | .key] | first)
                    // ($dependency.rename // $dependency.name)
                else null end)
        }] | unique as $edges
    | ($groups | map(select(.members | length > 0))) as $groups
    | [$groups[] | .id as $id | .members as $members | .parent as $parent
        | [$edges[] | select((.from | IN($members[])) and (.to | IN($members[]) | not))]
        | group_by([.to, .feature])[]
        | select(length == ($members | length))
        | {from: [$id], to: .[0].to, feature: .[0].feature, members: $members, parent: $parent}]
        as $every
    | [$every[] | . as $box | select($box.parent == null or (any($every[]; .from[0] == $box.parent
        and .to == $box.to and .feature == $box.feature) | not))] as $boxed
    | [$edges[] | . as $edge
        | select(any($boxed[]; . as $box | $box.to == $edge.to and $box.feature == $edge.feature
            and ($edge.from | IN($box.members[]))) | not)] as $loose
    | [$groups[].id] as $box_ids
    | ($box_ids + $names) as $order
    | def position: . as $n | $order | index($n);
      def place: (.from[0] | if IN($box_ids[]) then . else (. as $c
        | first($groups[] | select((has("boxes") | not) and (.members | index($c))) | .id))
        end | position);
      ([$loose | group_by([.to, .feature])[]
        | {from: map(.from), to: .[0].to, feature: .[0].feature}] + $boxed) as $arrows
    | "```mermaid",
      "flowchart TD",
      ($groups[] | select(.parent == null) | . as $group
        | "    subgraph \(.id)[\"\(.title)\"]",
          (if has("boxes") then
              ($groups[] | select(.parent == $group.id)
                  | "        subgraph \(.id)[\"\(.title)\"]",
                    (.members[] | "            \(node)[\"\(.)\"]"), "        end")
           else (.members[] | "        \(node)[\"\(.)\"]") end),
          "    end", ""),
      ($arrows | sort_by([place, (.to | position), .feature // ""])[]
        | (.from | map(if IN($box_ids[]) then . else node end) | join(" & ")) as $from
        | (.to | node) as $to
        | if .feature == null then "    \($from) --> \($to)"
          else "    \($from) -. \"\(.feature)\" .-> \($to)" end),
      "```"
')

programs=$(printf '%s' "$metadata" | jq -r --arg commons "$commons" "$common"'
    | def words: if length < 2 then join("") else (.[:-1] | join(", ")) + " and " + .[-1] end;
      def code: map("`" + . + "`");
      def taken: (if .uses_default_features | not then
              if (.features | length) > 0 then
                  " with " + (.features | sort | code | words) + " alone"
              else " without features" end
          elif (.features | length) > 0 then
              " with " + (.features | sort | code | words) + " beside its default features"
          else "" end)
          + (if .optional then " if its feature `" + (.rename // .name) + "` is on" else "" end);
    "| Program | Depends on |", "|---|---|",
    (.packages | sort_by(.name)[] | select(.name | IN($programs[])) | . as $program
    | [.dependencies[] | select(.kind == null and (.name | IN($names[])))] as $direct
    | [$names[] | select(IN($direct[].name) | not)] as $missing
    | [$direct[] | {name, taken: taken} | select(.taken != "")]
        | group_by(.taken) | map((map(.name) | sort | code | words) + .[0].taken) as $taken
    | "| `\($program.name)` | every crate of the graph"
      + (if ($missing | length) > 0 then " but " + ($missing | code | words) else "" end)
      + ($taken | map("; " + .) | join(""))
      + " |")
')

written=$(mktemp -d)
trap 'rm -rf "$written"' EXIT
printf '%s\n' "$graph" > "$written/graph"
printf '%s\n' "$programs" > "$written/programs"
awk -v parts="$written" '
    function fail(message) {
        print "gen-crate-graph.sh: " FILENAME ": " message > "/dev/stderr"
        failed = 1
        exit 1
    }
    /^<!-- gen-crate-graph\.sh: [a-z]+ -->$/ {
        part = $0
        sub(/^<!-- gen-crate-graph\.sh: /, "", part)
        sub(/ -->$/, "", part)
        if (part == "end") {
            if (inside == "") fail("line " NR ": an end without a mark before it")
            inside = ""
            print
            next
        }
        if (part != "graph" && part != "programs") fail("line " NR ": the unknown mark " part)
        if (inside != "") fail("line " NR ": " part " begins before " inside " ends")
        if (seen[part]++) fail("line " NR ": " part " a second time")
        print
        while ((getline line < (parts "/" part)) > 0) print line
        close(parts "/" part)
        inside = part
        next
    }
    inside == "" { print }
    END {
        if (failed) exit 1
        if (inside != "") fail(inside " has no end")
        if (!("graph" in seen)) fail("no mark graph")
        if (!("programs" in seen)) fail("no mark programs")
    }
' "$document" > "$written/document"

if [ -n "$check" ]; then
    if ! cmp -s "$written/document" "$document"; then
        echo "gen-crate-graph.sh: docs/CRATES.md is not up to date;" \
            "run scripts/gen-crate-graph.sh" >&2
        exit 1
    fi
else
    cp "$written/document" "$document"
fi
