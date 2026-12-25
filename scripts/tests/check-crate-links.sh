#!/bin/sh
# Tests `scripts/check-crate-links.sh` against a `cargo` of its own: one that fails, which fails the
# check too, as it does not pass on the empty lists a failed `cargo tree` leaves; and one whose tree
# of each crate is that crate alone but for the one `LINKER` names, which links what `LINKS` names:
# the microkernel, the skills' domain and the memory's agent side pass with what they may link and
# fail with what decides, the memory's service passes with its domain and fails with its agent side,
# as the REST server, a frontend, fails with a crate of the agent side. Silent where it passes, it
# prints what the check did otherwise, and fails.
#
#   scripts/tests/check-crate-links.sh
set -eu

check=$(cd "$(dirname "$0")/.." && pwd -P)/check-crate-links.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Fails unless the check run with `cargo` of `$work` ended with the status `$1`, as `$2` says, and
# its report holds the line `$3`, where one is given.
expect() {
    status=0
    PATH="$work:$PATH" "$check" >"$work/reported" 2>&1 || status=$?
    if [ "$status" -ne "$1" ] || { [ -n "${3-}" ] && ! grep -qxF "$3" "$work/reported"; }; then
        echo "$2: the check ended with $status, reported:" >&2
        cat "$work/reported" >&2
        exit 1
    fi
}

printf '#!/bin/sh\necho "cargo fails" >&2\nexit 1\n' >"$work/cargo"
chmod +x "$work/cargo"
expect 1 "a failing cargo tree"

cat >"$work/cargo" <<'EOF'
#!/bin/sh
while [ $# -gt 0 ]; do
    if [ "$1" = -p ]; then
        crate=$2
    fi
    shift
done
echo "$crate v0.1.0"
if [ "$crate" = "$LINKER" ]; then
    for each in $LINKS; do
        echo "$each v0.1.0"
    done
fi
EOF
export LINKER=caelumora-microkernel LINKS=caelumora-factory
expect 0 "the microkernel linking the factory"
LINKS=caelumora-kernel
expect 1 "the microkernel linking the kernel" \
    "check-crate-links.sh: caelumora-microkernel depends on a crate of Caelumora but the factory"
LINKER=caelumora-skills-domain
LINKS="caelumora-domain caelumora-api caelumora-rest-api caelumora-factory"
expect 0 "a subject's domain linking the domain, the API, the REST API and the factory"
LINKS=caelumora-kernel
beyond="but the domain, the API, the REST API and the factory"
expect 1 "a subject's domain linking the kernel" \
    "check-crate-links.sh: caelumora-skills-domain depends on a crate of Caelumora $beyond"
LINKER=caelumora-memory-agent
LINKS="caelumora-memory-domain caelumora-domain caelumora-api caelumora-microkernel"
expect 0 "a crate of the agent side linking its domain, the domain, the API and the microkernel"
LINKS=caelumora-store
expect 1 "a crate of the agent side linking the store" \
    "check-crate-links.sh: caelumora-memory-agent depends on caelumora-store"
LINKER=caelumora-memory LINKS="caelumora-memory-domain caelumora-kernel"
expect 0 "a service of the platform linking its domain and the kernel"
LINKS=caelumora-memory-agent
side="caelumora-memory-agent of the agent side"
expect 1 "a service of the platform linking its agent side" \
    "check-crate-links.sh: caelumora-memory of the platform depends on $side"
LINKER=caelumora-rest-server LINKS=caelumora-agent-body
side="caelumora-agent-body of the agent side"
expect 1 "a frontend of the platform linking the agent side" \
    "check-crate-links.sh: caelumora-rest-server of the platform depends on $side"
