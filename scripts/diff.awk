# How a diff of changed lines is read, as the checks of what a change adds read it. It is loaded
# with `awk -f` beside a program and defines functions only. The diff is the one `write_diff` of
# `scripts/diff.sh` writes.

# Reads `l`, the next line of the diff, and returns what it is: "added" or "removed" for a line of
# a hunk, "" for anything else. It sets `D_file`, the path of the file after the change ("" where
# the change deletes it), and `D_line`, the line of that file an added line is. A line of a hunk is
# told from a header by the hunk's lengths, so that an added line that begins with `++` is no
# header. A name that git quotes all the same, one holding `"`, `\` or a control character, cannot
# be read: it is reported on stderr, and `D_failed` is set.
function read_diff_line(l) {
    if (D_old + D_new == 0) {
        if (l ~ /^\+\+\+ /) {
            D_file = substr(l, 7)
            sub(/\t$/, "", D_file)
            if (l ~ /^\+\+\+ "/) {
                print "diff.awk: git quotes the name " substr(l, 5) ", which cannot be read" \
                    >"/dev/stderr"
                D_failed = 1
                D_file = ""
            }
            if (l ~ /^\+\+\+ \/dev\/null/) D_file = ""
        } else if (l ~ /^@@ /) {
            split(l, D_fields, " ")
            D_old = diff_length(D_fields[2])
            D_new = diff_length(D_fields[3])
            D_next = substr(D_fields[3], 2) + 0
        }
        return ""
    }
    if (l ~ /^-/) {
        D_old--
        return "removed"
    }
    if (l ~ /^\+/) {
        D_new--
        D_line = D_next++
        return "added"
    }
    return ""
}

# The number of lines of a side of a hunk's header, `-12,3` or `+12`: 1 where it names none.
function diff_length(side,    parts) {
    return split(side, parts, ",") > 1 ? parts[2] + 0 : 1
}
