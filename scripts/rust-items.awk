# The items of a Rust file, listed or one of them read - loaded with `awk -f` after
# `scripts/prose.awk`, in the C locale, in which every awk counts bytes as `rust-analyzer` does.
# Its first file is what `rust-analyzer symbols` says of the Rust file, its second the Rust file;
# `file` is the Rust file's name as given. Without `item`, it prints a line for each item: the line
# of its name, its kind and name, indented as it is nested, and the first sentence of its doc
# comment (`first_sentence`). With `item`, it prints each item named so, its doc comment and
# attributes included, each line with its number, and fails if there is none. An item is named by
# its name, by its path or by the end of its path; an `impl` block itself by its own name, as
# `rust-analyzer` labels it (`impl Type`, `impl std::fmt::Display for Type`). An item's path is
# the items it is in and its name, joined by `::`, where an `impl` block stands for the type it is
# for. Variables are no items, nor is what a macro call holds; a doc comment is read of its `///`
# lines alone.

# The kinds of items as Rust writes them.
BEGIN {
    split("Function fn Method fn Struct struct Enum enum Trait trait Impl impl Module mod " \
        "Const const Static static TypeAlias type Field field Variant variant Macro macro " \
        "Union union", pairs, " ")
    for (k = 1; k in pairs; k += 2) spelled[pairs[k]] = pairs[k + 1]
}

# What `rust-analyzer symbols` says of a node: its parent, its label, where its name and its text
# lie, and its kind.
FILENAME == ARGV[1] {
    nodes++
    parent[nodes] = match($0, /parent: Some\([0-9]+\)/) \
        ? substr($0, RSTART + 13, RLENGTH - 14) + 1 : 0
    match($0, /label: ".*", navigation_range: /)
    label = substr($0, RSTART + 8, RLENGTH - 8 - length("\", navigation_range: "))
    gsub(/\\"/, "\"", label)
    gsub(/\\\\/, "\\", label)
    label_of[nodes] = label
    rest = substr($0, RSTART + RLENGTH)
    split(rest, ranges, /[^0-9]+/)
    name_at[nodes] = ranges[1]
    begins[nodes] = ranges[3]
    ends[nodes] = ranges[4]
    kind_of_node[nodes] = match(rest, /kind: SymbolKind\([A-Za-z]+\)/) \
        ? substr(rest, RSTART + 17, RLENGTH - 18) : "?"
    next
}

# The Rust file: its lines, and the offset each begins at.
{
    source[FNR] = $0
    offset[FNR] = size
    size += length($0) + 1
    lines = FNR
}

# The line that holds the byte at `at`.
function line_at(at,    low, high, middle) {
    low = 1
    high = lines
    while (low < high) {
        middle = int((low + high + 1) / 2)
        if (offset[middle] <= at) low = middle
        else high = middle - 1
    }
    return low
}

# The segment of the path that an `impl` block, labelled `label`, gives the items in it: the type
# it is for, without a reference, `dyn`, its bounds and its generic arguments.
function impl_segment(label) {
    sub(/^impl(<[^>]*>)? +/, "", label)
    sub(/^.* for +/, "", label)
    sub(/^&('[A-Za-z0-9_]+ +)?(mut +)?/, "", label)
    sub(/^dyn +/, "", label)
    sub(/ *\+.*$/, "", label)
    sub(/<.*$/, "", label)
    return label
}

# The first sentence of the doc comment that begins at line `from`, up to line `to`.
function doc_sentence(from, to,    n, text, l) {
    text = ""
    for (n = from; n < to; n++) {
        l = source[n]
        if (l ~ /^[ \t]*#\[/) continue
        if (l !~ /^[ \t]*\/\/\/( |$)/) break
        sub(/^[ \t]*\/\/\/ ?/, "", l)
        if (l == "") { if (text != "") break; else continue }
        text = text == "" ? l : text " " l
    }
    return first_sentence(text)
}

END {
    for (k = 1; k <= nodes; k++) {
        local[k] = kind_of_node[k] == "Local" || parent[k] && local[parent[k]]
        if (local[k]) continue
        depth[k] = parent[k] ? depth[parent[k]] + 1 : 0
        segment[k] = kind_of_node[k] == "Impl" ? impl_segment(label_of[k]) : label_of[k]
        path[k] = parent[k] && path[parent[k]] != "" ? path[parent[k]] "::" segment[k] : segment[k]
        named[k] = kind_of_node[k] == "Impl" ? label_of[k] \
            : parent[k] && path[parent[k]] != "" ? path[parent[k]] "::" label_of[k] : label_of[k]
        first[k] = line_at(begins[k])
        last[k] = line_at(ends[k] - 1)
        line[k] = line_at(name_at[k])
        kind[k] = kind_of_node[k] in spelled ? spelled[kind_of_node[k]] : tolower(kind_of_node[k])
    }
    if (item == "") {
        for (k = 1; k <= nodes; k++) {
            if (local[k]) continue
            name = kind[k] == "impl" ? substr(label_of[k], 6) : label_of[k]
            sentence = doc_sentence(first[k], line[k])
            indent = ""
            for (d = 0; d < depth[k]; d++) indent = indent "  "
            printf "%5d  %s%s %s%s\n", line[k], indent, kind[k], name, \
                sentence == "" ? "" : "  " sentence
        }
        exit 0
    }
    found = 0
    for (k = 1; k <= nodes; k++) {
        if (local[k]) continue
        if (named[k] != item && label_of[k] != item \
            && substr(named[k], length(named[k]) - length(item) - 1) != "::" item) continue
        if (found++) print ""
        printf "%s:%d-%d\n", file, first[k], last[k]
        for (n = first[k]; n <= last[k]; n++) printf "%6d\t%s\n", n, source[n]
    }
    if (!found) {
        printf "read-item.sh: no item %s in %s\n", item, file > "/dev/stderr"
        exit 1
    }
}
