# How the checks of what a change adds ask git for its diff. It is loaded with `.` and defines
# functions only.

# Writes to the file `$1` the diff that `git diff` with the arguments after it gives, as
# `scripts/diff.awk` reads it: no lines of context, the names unquoted and with their prefixes,
# whatever git is set to. Fails where git fails.
write_diff() {
    diff_file=$1
    shift
    git -c core.quotePath=false diff --no-ext-diff --inter-hunk-context=0 -U0 --no-color \
        --src-prefix=a/ --dst-prefix=b/ "$@" >"$diff_file"
}
