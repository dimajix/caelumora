#!/bin/sh
# Keeps the public API of the crates at the trust boundary in snapshots (CODING-GUIDELINES.md,
# "Visibility"): what the agent side is given is a list of grants, and a change of it shows in a
# commit as a change of the snapshot. `caelumora-api` is that crate, with `caelumora-factory`, whose
# items it re-exports, `caelumora-microkernel`, which every plugin of the agent side registers with,
# and the domain of each subject cut into a crate per boundary (`caelumora-skills/domain`), which
# both sides name. The snapshot of each is the `public-api.txt` of its directory, written by
# `cargo public-api`, which reads rustdoc's JSON and so needs a nightly toolchain beside the stable
# one. Without arguments the API of the working tree is compared with the snapshot as it is staged,
# and a difference is printed and fails; with `--update` the snapshot is written.
#
#   check-public-api.sh [--update]
set -eu

cd "$(git rev-parse --show-toplevel)"
directories=$(echo caelumora-api caelumora-factory caelumora-microkernel caelumora-*/domain)
if ! cargo public-api --version > /dev/null 2>&1 || ! rustup run nightly rustc --version \
    > /dev/null 2>&1; then
    echo "check-public-api.sh: needs cargo-public-api and a nightly toolchain:" >&2
    echo "    rustup toolchain install nightly --profile minimal" >&2
    echo "    cargo install --locked cargo-public-api" >&2
    exit 1
fi

failed=0
current=$(mktemp)
staged=$(mktemp)
trap 'rm -f "$current" "$staged"' EXIT
for directory in $directories; do
    crate=$(sed -n 's/^name = "\(.*\)"$/\1/p' "$directory/Cargo.toml" | head -n 1)
    snapshot=$directory/public-api.txt
    if ! cargo public-api -p "$crate" -sss --color never > "$current" 2> /dev/null; then
        echo "check-public-api.sh: cargo public-api failed for $crate; run it to see why" >&2
        exit 1
    fi
    if [ "${1:-}" = --update ]; then
        cp "$current" "$snapshot"
        continue
    fi
    git show ":$snapshot" > "$staged" 2> /dev/null || : > "$staged"
    if ! diff -u --label "$snapshot (staged)" --label "$crate (working tree)" "$staged" \
        "$current" >&2; then
        echo "check-public-api.sh: the public API of $crate changed; if that is meant, run" \
            "scripts/check-public-api.sh --update and stage $snapshot" >&2
        failed=1
    fi
done
exit $failed
