# The rules of docs/CODING-GUIDELINES.md, "Comments and documentation", that a line of prose is
# broken within `max` characters and begins with no dash that goes on with the sentence before -
# loaded with `awk -f` after `scripts/prose.awk`, in the C locale (`LC_ALL=C`). The first file is
# the list of what is checked, `file:line` for one line and `file:*` for a whole file; the files
# follow. Every line found is printed as `file:line: 112 characters` or `file:line: begins with a
# dash`, and awk fails if there is one. In the C locale every awk counts bytes: each UTF-8 sequence
# is replaced by one character before anything is counted, so that lengths and positions are
# characters.

FILENAME == ARGV[1] { checked[$0] = 1; next }
FNR == 1 {
    fence = 0
    prior = prior_comment = ""
    kind = FILENAME ~ /\.rs$/ ? "rs" : FILENAME ~ /\.tsx?$/ ? "ts" : "md"
}
{
    line = $0
    sub(/\r$/, "", line)
    gsub(/[\300-\367][\200-\277]*/, "x", line)
    if (!read_line(line, kind)) { prior = prior_comment = ""; next }

    # What a line begins with that is no place to break: its indentation, a comment marker, a list
    # marker. Where its list marker and its prose begin is counted from the comment marker.
    mark = length(P_marker)
    comment = P_comment
    indent = P_indent
    lead = mark + P_indent + P_item
    text = P_text
    raw = substr(line, mark + P_indent + 1)
    dash = raw ~ /^-/ && raw !~ /^-+[ \t]*$/

    # Code blocks and the line before are followed through the whole file, also where only some
    # lines are checked.
    if (P_kind == "a fence") { fence = !fence; prior = prior_comment = ""; next }
    before = prior
    before_comment = prior_comment
    before_column = prior_column
    prior = fence ? "" : text
    prior_comment = comment
    prior_column = lead - mark
    if (!((FILENAME ":*") in checked) && !((FILENAME ":" FNR) in checked)) next
    if (fence) next

    # A dash where the prose of the line before begins goes on with its sentence: to rustdoc and to
    # Markdown, it begins a list. A dash left of it is the next item of the list the line before is
    # in.
    if (dash && comment == before_comment && indent == before_column && goes_on(before)) {
        printf "%s:%d: begins with a dash\n", FILENAME, FNR
        found = 1
    }

    if (P_kind ~ /^a (heading|table row|field line|link reference)$/) next
    if (length(line) <= max) next

    # A link and a code span are not broken: the spaces in them are no place to break.
    line = unbroken(line)

    # A line is too long only if it could be broken: at a space after its lead that leaves at most
    # max characters before it.
    for (i = lead + 1; i <= max + 1; i++) {
        if (substr(line, i, 1) == " ") {
            printf "%s:%d: %d characters\n", FILENAME, FNR, length(line)
            found = 1
            next
        }
    }
}
END { exit found }
