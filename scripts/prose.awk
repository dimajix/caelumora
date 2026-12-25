# How prose is read, in a Markdown document or in a comment of code, by the rules of
# docs/CODING-GUIDELINES.md, "Comments and documentation": a line, a code span, the first sentence
# of a text, the first paragraph of a Rust file's module docs, a heading and its anchor. It is
# loaded with `awk -f` beside a program and defines functions only. A comment's lines are read as
# Markdown.

# Whether the rules of prose cover the file at `path`, relative to the top of the repository: the
# Markdown documents of `docs/`, `issues/` and `.claude/agents/`, AGENTS.md, and the files of code
# whose comments `read_line` reads, but for the TypeScript outside the web UI's sources.
function covered(path) {
    if (path ~ /^(docs|issues|\.claude\/agents)\/.*\.md$/ || path == "AGENTS.md") return 1
    if (file_kind(path) == "ts") return path ~ /^caelumora-web-ui\/src\//
    return file_kind(path) ~ /^(rs|sh)$/
}

# The kind of the file at `path`, as `read_line` reads its lines: "md" for a Markdown document, "rs"
# for Rust, "ts" for TypeScript, "sh" for a file whose comments begin with `#` (a shell or awk
# script, TOML, a hook of `.githooks/`); "" for any other.
function file_kind(path) {
    if (path ~ /\.md$/) return "md"
    if (path ~ /\.rs$/) return "rs"
    if (path ~ /\.tsx?$/) return "ts"
    if (path ~ /\.(sh|awk|toml)$/ || path ~ /(^|\/)\.githooks\/[^\/]+$/) return "sh"
    return ""
}

# Reads `l`, a line of a file of `kind` (`file_kind`), and returns whether it can hold prose: any
# line of a document, the line of a comment in code. It sets `P_marker`, what the line begins with
# before its prose (its indentation and comment marker, nothing in a document), `P_comment`, the
# marker alone (`*` for every line of a TypeScript block comment), `P_indent`, the columns of space
# after the marker, `P_item`, the columns of a list marker and the space after it (0 for none),
# `P_text`, what follows, and `P_kind`, what the line is if it is no line of a paragraph
# (`kind_of`), else "".
function read_line(l, kind,    rest) {
    P_marker = P_comment = P_text = P_kind = ""
    P_indent = P_item = 0
    if (kind == "") return 0
    if (kind == "rs" && !match(l, /^[ \t]*\/\/[\/!]?/)) return 0
    if (kind == "ts" && !match(l, /^[ \t]*(\/\/|\/\*\*?|\*)/)) return 0
    if (kind == "sh" && (!match(l, /^[ \t]*#/) || l ~ /^#!/)) return 0
    if (kind != "md") {
        P_marker = substr(l, 1, RLENGTH)
        P_comment = P_marker
        gsub(/[ \t]/, "", P_comment)
        sub(/^\/\*\*?$/, "*", P_comment)
    }
    rest = substr(l, length(P_marker) + 1)
    match(rest, /^[ \t]*/)
    P_indent = RLENGTH
    P_text = substr(rest, RLENGTH + 1)
    if (match(P_text, /^([*+-]|[0-9]+[.)])[ \t]+[^ \t]/)) {
        P_item = RLENGTH - 1
        P_text = substr(P_text, P_item + 1)
    }
    P_kind = kind_of(P_text, kind)
    if (P_item > 0 && P_kind == "a field line") P_kind = ""
    if (substr(rest, 1, P_indent) ~ /\t/) P_kind = "indented by a tab"
    if (P_marker != "" && rest != "" && P_indent == 0) P_kind = "a comment marker without a space"
    if (kind == "ts" && P_marker ~ /\/\*/) P_kind = "the opening of a block comment"
    if (kind == "ts" && P_comment == "*" && rest ~ /^\//) P_kind = "the end of a block comment"
    return 1
}

# What a line whose prose begins with `text` is if it is no line of a paragraph: a code block's
# fence, a heading, a table row, a field line of an issue, a quote, a tag, a rule or a heading's
# underline, a link's reference, a tag of a TypeScript comment (`@param`); "" for a line of a
# paragraph. A field line is one of the fields of issues/README.md, and one only outside a list
# item (`read_line`); a paragraph that begins with another title in bold is a paragraph. A line
# indented by a tab, whose columns Markdown counts otherwise, is none of a paragraph either.
function kind_of(text, kind) {
    if (text ~ /^(```|~~~)/) return "a fence"
    if (text ~ /^#+([ \t]|$)/) return "a heading"
    if (text ~ /^\|/ || text ~ /\|/ && text ~ /^:?-+:?[ \t]*(\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$/)
        return "a table row"
    if (text ~ /^\*\*(Status|Type|Priority|Area|Epic|Summary):\*\*/) return "a field line"
    if (text ~ /^>/) return "a quote"
    if (text ~ /^</) return "a tag"
    if (text ~ /^(=+|-+|(\*[ \t]*){3,}|(_[ \t]*){3,}|(-[ \t]*){3,})[ \t]*$/)
        return "a rule or an underline"
    if (text ~ /^\[[^]]+\]:([ \t]|$)/) return "a link reference"
    if (kind == "ts" && text ~ /^@/) return "a tag of the comment"
    return ""
}

# Whether `text`, the prose of a line, ends in the middle of a sentence: it is no heading or table
# row, and does not end a sentence, introduce a list or end a title in bold.
function goes_on(text) {
    return text !~ /^($|#|\|)/ && text !~ /([.:?!]|\*\*)[ \t]*$/
}

# The length of the run of backticks that begins at `i` of `s`, with the code span it opens: up to
# the next run of as many (CommonMark); 0 where none begins, or the one there is escaped by `\`. It
# sets `P_span`, whether the run opens a span; one that opens none is backticks as they are.
function span_at(s, i,    run, rest, passed) {
    if (substr(s, i, 1) != "`" || (i > 1 && substr(s, i - 1, 1) == "\\")) return 0
    match(substr(s, i), /^`+/)
    run = RLENGTH
    rest = substr(s, i + run)
    passed = run
    while (match(rest, /`+/)) {
        passed += RSTART - 1 + RLENGTH
        if (RLENGTH == run) {
            P_span = 1
            return passed
        }
        rest = substr(rest, RSTART + RLENGTH)
    }
    P_span = 0
    return run
}

# Whether every run of backticks in `s` opens a code span or closes one: a line that a span
# begins or ends outside of has its spans told apart by the lines around it.
function spans_closed(s,    i, n) {
    for (i = 1; i <= length(s); i += n) {
        n = span_at(s, i)
        if (!n) n = 1
        else if (!P_span) return 0
    }
    return 1
}

# The length of what begins at `i` of `s` and is not broken: a code span where `spans`, whether
# all of them close in `s` (`spans_closed`), or a link; 0 where neither does.
function unbreakable_at(s, i, spans,    n) {
    n = spans ? span_at(s, i) : 0
    if (!n && substr(s, i, 1) == "[" && match(substr(s, i), /^\[[^]]*\]\([^)]*\)/)) n = RLENGTH
    return n
}

# `s` with the spaces in its links, and in its code spans where all of them close in `s`, replaced
# by `\001`: neither is broken.
function unbroken(s,    joined, part, spans, i, n) {
    spans = spans_closed(s)
    joined = ""
    for (i = 1; i <= length(s); i += n) {
        n = unbreakable_at(s, i, spans)
        if (!n) {
            n = 1
            joined = joined substr(s, i, 1)
            continue
        }
        part = substr(s, i, n)
        gsub(/ /, "\001", part)
        joined = joined part
    }
    return joined
}

# Starts reading a Rust file for the first paragraph of its module docs (`read_module_docs`).
function begin_module_docs() {
    P_docs = ""
    P_docs_lines = P_docs_done = 0
}

# Reads `l`, line `n` of a Rust file, for the first paragraph of its module docs: the first run of
# `//!` lines that hold text, the lines before it passed over. The lines are read in order from the
# file's first, after `begin_module_docs`. It sets:
#
# - `P_docs`, the paragraph's text as far as read, its lines joined by a space.
# - `P_docs_lines`, how many lines it has.
# - `P_docs_line[i]`, the number of its line `i`.
# - `P_docs_end[i]`, the length of `P_docs` up to the end of line `i`.
# - `P_docs_done`, once the paragraph has ended.
function read_module_docs(l, n,    text) {
    if (P_docs_done) return
    if (l !~ /^\/\/!/) {
        if (P_docs != "") P_docs_done = 1
        return
    }
    text = l
    sub(/^\/\/! ?/, "", text)
    if (text == "") {
        if (P_docs != "") P_docs_done = 1
        return
    }
    P_docs = P_docs == "" ? text : P_docs " " text
    P_docs_line[++P_docs_lines] = n
    P_docs_end[P_docs_lines] = length(P_docs)
}

# The first sentence of `text`: up to the first full stop outside code spans that ends it or is
# followed by a space, but for `e.g.` and `i.e.`; all of `text` if there is none.
function first_sentence(text,    i, n, len) {
    len = length(text)
    for (i = 1; i <= len; i += n) {
        n = span_at(text, i)
        if (n) continue
        n = 1
        if (substr(text, i, 1) == "." && (i == len || substr(text, i + 1, 1) == " ") \
            && substr(text, i - 3, 4) != "e.g." && substr(text, i - 3, 4) != "i.e.") {
            return substr(text, 1, i)
        }
    }
    return text
}

# Reads `l`, a line of a document, and returns the level of the heading it is, 0 if it is none: a
# heading of `#`s, at most three spaces in, outside a code block. It sets `P_title`, the heading's
# text without its opening and closing `#`s, and keeps in `P_fenced` whether the lines read are in a
# code block. Underlined headings are none.
function read_heading(l,    level) {
    read_line(l, "md")
    if (P_kind == "a fence" && P_indent < 4) {
        P_fenced = !P_fenced
        return 0
    }
    if (P_fenced || P_kind != "a heading" || P_indent > 3 || P_item) return 0
    match(P_text, /^#+/)
    level = RLENGTH
    P_title = substr(P_text, level + 1)
    sub(/^[ \t]+/, "", P_title)
    if (P_title ~ /^#+[ \t]*$/) P_title = ""
    sub(/[ \t]+#+[ \t]*$/, "", P_title)
    sub(/[ \t]+$/, "", P_title)
    return level
}

# The anchor of a heading whose title is `text` (`P_title`), as a link names it: the text in lower
# case, without what is no letter, digit, space, `-` or `_` of ASCII, its spaces `-`.
function anchor(text) {
    text = tolower(text)
    gsub(/[^a-z0-9 _-]/, "", text)
    gsub(/ /, "-", text)
    return text
}
