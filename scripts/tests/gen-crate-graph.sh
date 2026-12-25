#!/bin/sh
# Tests `scripts/gen-crate-graph.sh` against a `cargo` of its own, whose metadata holds the domain,
# the kernel and a backend of the stores, which both link the domain, `commons` and a program, and
# lists of its own (`CRATES`): a crate in no list, one in two and one listed that is no crate of the
# graph each fail the run with their line, and with every crate listed once the platform's box
# draws the arrow that all its crates have, which none of the boxes within it draws again. Silent
# where it passes, it prints what the script did otherwise, and fails.
#
#   scripts/tests/gen-crate-graph.sh
set -eu

script=$(cd "$(dirname "$0")/.." && pwd -P)/gen-crate-graph.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cat >"$work/cargo" <<'EOF'
#!/bin/sh
cat <<'METADATA'
{"packages": [
  {"name": "caelumora-domain", "targets": [{"kind": ["lib"]}], "features": {},
   "dependencies": []},
  {"name": "caelumora-kernel", "targets": [{"kind": ["lib"]}], "features": {},
   "dependencies": [{"name": "caelumora-domain", "kind": null, "optional": false}]},
  {"name": "caelumora-store-json", "targets": [{"kind": ["lib"]}], "features": {},
   "dependencies": [{"name": "caelumora-domain", "kind": null, "optional": false}]},
  {"name": "caelumora-commons", "targets": [{"kind": ["lib"]}], "features": {},
   "dependencies": []},
  {"name": "caelumora-app", "targets": [{"kind": ["bin"]}], "features": {},
   "dependencies": [{"name": "caelumora-kernel", "kind": null, "optional": false,
     "uses_default_features": true, "features": []}]}
]}
METADATA
EOF
chmod +x "$work/cargo"
printf '# Crates\n\n<!-- gen-crate-graph.sh: graph -->\n<!-- gen-crate-graph.sh: end -->\n' \
    >"$work/CRATES.md"
printf '<!-- gen-crate-graph.sh: programs -->\n<!-- gen-crate-graph.sh: end -->\n' \
    >>"$work/CRATES.md"

# Writes the lists, the platform's services `$1` and its backends `$2`, the libraries `$3`.
lists() {
    cat >"$work/crates.sh" <<EOF
microkernel=''
platform_services='$1'
platform_backends='$2'
platform_components=''
platform_routes=''
platform_libraries=''
agent_side=''
outside=''
libraries='$3'
commons='caelumora-commons'
EOF
}

# Fails unless the script run on the lists ended with the status `$1`, as `$2` says, and its report
# holds the line `$3`, where one is given.
expect() {
    status=0
    PATH="$work:$PATH" CRATES="$work/crates.sh" "$script" "$work/CRATES.md" \
        >"$work/reported" 2>&1 || status=$?
    if [ "$status" -ne "$1" ] || { [ -n "${3-}" ] && ! grep -qxF "$3" "$work/reported"; }; then
        echo "$2: the script ended with $status, reported:" >&2
        cat "$work/reported" >&2
        exit 1
    fi
}

refused="gen-crate-graph.sh: $work/crates.sh:"
lists caelumora-kernel '' caelumora-domain
expect 1 "a crate in no list" "$refused caelumora-store-json is in no list"
lists caelumora-kernel 'caelumora-store-json caelumora-kernel' caelumora-domain
expect 1 "a crate in two lists" "$refused caelumora-kernel is in 2 lists"
lists 'caelumora-kernel caelumora-app' caelumora-store-json caelumora-domain
expect 1 "a program listed" "$refused caelumora-app is no crate of the graph"
lists caelumora-kernel caelumora-store-json caelumora-domain
expect 0 "every crate listed once"
if ! grep -qxF "    platform --> domain" "$work/CRATES.md" \
    || grep -qE '^    (services|backends) --> ' "$work/CRATES.md"; then
    echo "the arrow of every crate of the platform: not drawn from the platform's box alone" >&2
    cat "$work/CRATES.md" >&2
    exit 1
fi
