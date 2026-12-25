#!/bin/sh
# Finds methods and fields that a change gives a reach of their own (CODING-GUIDELINES.md,
# "Visibility"): a member of a type is `pub`, its type's interface, or private, and the type decides
# how far it reaches. Checks the Rust lines added against `HEAD`, or with `--cached` those staged;
# members written before are left alone, also in a file moved. A member is a line one level inside
# an `impl` or a `struct`, as rustfmt indents it. The diff is the one `scripts/diff.sh` writes, read
# as `scripts/diff.awk` reads it. Prints `file:line: text` for each and fails if there is one.
#
#   check-member-visibility.sh [--cached]
set -eu

cd "$(git rev-parse --show-toplevel)"
parts=$(mktemp -d)
trap 'rm -rf "$parts"' EXIT

# The lines added, as `file:line`; a file moved is compared with its old self.
cat >"$parts/added.awk" <<'PROGRAM'
{ if (read_diff_line($0) == "added") print D_file ":" D_line }
END { exit D_failed ? 2 : 0 }
PROGRAM
. scripts/diff.sh
write_diff "$parts/diff" "${1:-HEAD}" -M -- '*.rs'
LC_ALL=C awk -f scripts/diff.awk -f "$parts/added.awk" "$parts/diff" >"$parts/added"
[ -s "$parts/added" ] || exit 0

# The files are read as the change has them: staged, or in the working tree.
sed 's/:[^:]*$//' "$parts/added" | LC_ALL=C sort -u >"$parts/files"
prefix=
if [ "${1:-}" = --cached ]; then
    prefix=$parts/staged/
    git checkout-index --prefix="$prefix" --stdin <"$parts/files"
fi

# The members of every file with a line added: the first input is the list of those lines.
cat >"$parts/members.awk" <<'PROGRAM'
FILENAME == ARGV[1] { wanted[$0] = 1; next }
FNR == 1 {
    file = substr(FILENAME, length(prefix) + 1)
    split("", open)
}
{
    match($0, /^ */); indent = RLENGTH; text = substr($0, indent + 1)
    if (text ~ /^\}/) { open[indent] = ""; next }
    if (text ~ /^(pub(\([^)]*\))? )?(unsafe )?impl[ <]/) { open[indent] = "member"; next }
    if (text ~ /^(pub(\([^)]*\))? )?struct [A-Za-z_][A-Za-z0-9_]*.*[{(]$/) {
        open[indent] = "member"; next
    }
    if (text ~ /[{(]$/ && text != "{") open[indent] = "other"
    if ((file ":" FNR) in wanted && open[indent - 4] == "member" &&
            text ~ /^pub\((crate|super|self|in [^)]*)\) /) {
        printf "%s:%d: %s\n", file, FNR, text
        found = 1
    }
}
END { exit found }
PROGRAM
# The paths are passed whole: split at line ends alone, and never expanded.
set -f
IFS='
'
set -- $(sed "s|^|$prefix|" "$parts/files")
LC_ALL=C awk -v prefix="$prefix" -f "$parts/members.awk" "$parts/added" "$@"
