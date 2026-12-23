# Rewraps the blocks of prose at the lines `targets` of the file it reads, of `kind`, by the rules
# that `scripts/rewrap.sh` states, within `max` characters - loaded with `awk -f` after
# `scripts/prose.awk`, in the C locale. It writes the file rewrapped to `out`, with a newline at its
# end if `final`, and to `blocks` a line for each block rewrapped: its first and last line in the
# file, and in `out`. Each block refused and each line reported is printed as `file:line: reason`,
# and awk fails if there is one.

# The length of `s` in characters: the bytes that continue a UTF-8 sequence are not counted.
function width(s) {
    gsub(/[\200-\277]/, "", s)
    return length(s)
}
function spaces(n,    s) {
    s = ""
    while (n-- > 0) s = s " "
    return s
}
function report(at, reason) {
    printf "%s:%d: %s\n", FILENAME, at, reason > "/dev/stderr"
    refused = 1
}
# Splits `text` into its words, a link or a code span one word with its spaces, into `word[1..]`;
# their count.
function words(text, word,    n, i) {
    text = unbroken(text)
    sub(/^ +/, "", text)
    sub(/ +$/, "", text)
    if (text == "") return 0
    n = split(text, word, / +/)
    for (i = 1; i <= n; i++) gsub(/\001/, " ", word[i])
    return n
}
# Whether a line whose prose begins with the word `w` might begin something else than a line of a
# paragraph: a dash, a list marker, a heading, a quote, a table, a tag, a rule or an underline, a
# fence, the reference of a link, a tag of a TypeScript comment.
function begins_other(w) {
    return w ~ /^(-|[<>|]|```|~~~)/ || w ~ /^([*+]|#+|=+|_{3,}|\*{3,}|[0-9]+[.)]|\[[^]]*\]:)$/ \
        || kind == "ts" && w ~ /^@/
}

# Reads the `n` lines of `L` as Markdown: for each line `i`, the run of lines of one comment marker
# it is in (`RUN`, 0 for code), the marker (`MARK`), the column its prose begins at after the
# marker (`AT`), how far it is indented after the marker (`IND`), its prose (`TEXT`), whether it is
# blank (`BLANK`) or begins a list item (`ITEM`), and what it is if no line of a paragraph
# (`OTHER`).
function classify(L, n, RUN, MARK, AT, IND, TEXT, BLANK, ITEM, OTHER,
                  i, run, last, fence, open, key, code, base, prose, b, front, html) {
    run = 0
    last = "\002"
    front = kind == "md" && L[1] == "---"
    for (i = 1; i <= n; i++) {
        # The front matter of a document, between the lines `---` it begins with.
        if (front) {
            RUN[i] = 0; MARK[i] = ""; AT[i] = IND[i] = 0; TEXT[i] = ""; BLANK[i] = 0; ITEM[i] = 0
            OTHER[i] = "the front matter"
            front = i == 1 || L[i] != "---"
            continue
        }
        if (!read_line(L[i], kind)) {
            RUN[i] = 0; MARK[i] = ""; AT[i] = IND[i] = 0; TEXT[i] = ""; BLANK[i] = 0; ITEM[i] = 0
            OTHER[i] = "code, no comment"
            last = "\002"
            continue
        }
        if (P_marker != last) {
            run++
            fence = html = 0
            code = -1
            for (key in open) delete open[key]
        }
        last = P_marker
        RUN[i] = run
        MARK[i] = P_marker
        IND[i] = P_indent
        AT[i] = P_indent + P_item
        TEXT[i] = P_text
        BLANK[i] = P_kind == "" && P_item == 0 && P_text ~ /^[ \t]*$/
        ITEM[i] = P_item > 0
        OTHER[i] = P_kind
        if (BLANK[i]) { html = 0; continue }
        if (OTHER[i] == "a fence") { fence = !fence; continue }
        if (fence) { OTHER[i] = "in a code block"; continue }
        # An HTML block runs from its tag to a blank line.
        if (html) { OTHER[i] = "in an HTML block"; continue }
        if (OTHER[i] == "a tag") { html = 1; continue }
        # Indented code: where no paragraph goes on, four columns past the text of the item it is
        # in.
        if (code >= 0 && P_indent >= code) { OTHER[i] = "in a code block"; continue }
        code = -1
        if (!(i > 1 && RUN[i - 1] == run && !BLANK[i - 1] && OTHER[i - 1] == "")) {
            base = 0
            for (key in open) if (open[key] <= P_indent && open[key] > base) base = open[key]
            if (P_indent >= base + 4) { code = base + 4; OTHER[i] = "in a code block"; continue }
        }
        # A line that goes on with the prose of the line before begins no item: a dash where that
        # prose begins, which goes on with its sentence, or a number other than 1 that continues
        # no list (CommonMark).
        prose = i > 1 && RUN[i - 1] == run && !BLANK[i - 1] && OTHER[i - 1] == ""
        b = substr(L[i], length(P_marker) + P_indent + 1)
        if (ITEM[i] && prose && (b ~ /^-/ && P_indent == AT[i - 1] && goes_on(TEXT[i - 1]) \
            || b ~ /^[0-9]/ && b !~ /^0*1[.)]/ && !(P_indent in open))) {
            ITEM[i] = 0
            AT[i] = P_indent
            TEXT[i] = b
        }
        # The lists open, by the indentation of their markers, each with the column of its text:
        # a line closes those indented as far as it is or further, an item opens its own.
        for (key in open) if (key + 0 >= P_indent) delete open[key]
        if (ITEM[i]) open[P_indent] = AT[i]
    }
}

{ line[NR] = $0 }

END {
    n = NR
    classify(line, n, run, mark, at, indent, text, blank, item, other)

    count = split(targets, target, / +/)
    for (k = 1; k <= count; k++) {
        t = target[k] + 0
        if (t < 1 || t > n) { report(t, "no such line"); continue }
        if (other[t] != "") { report(t, other[t]); continue }
        if (blank[t]) { report(t, "a blank line"); continue }
        # The block: from the item it is in or where its paragraph begins, to the next item or
        # where the paragraph ends.
        s = t
        while (!item[s] && s > 1 && run[s - 1] == run[t] && !blank[s - 1] && other[s - 1] == "")
            s--
        e = t
        while (e < n && run[e + 1] == run[t] && !blank[e + 1] && other[e + 1] == "" \
            && !item[e + 1]) e++
        if (s in begun) continue
        begun[s] = 1
        # A rule or an underline under the block, or the row under the header of a table.
        if (e < n && run[e + 1] == run[t] \
            && other[e + 1] ~ /^a (rule or an underline|table row)$/) {
            report(s, "followed by " other[e + 1])
            continue
        }
        bad = 0
        dashes = 0
        for (i = s; i <= e && !bad; i++) {
            if (i > s && indent[i] != at[s]) {
                report(i, "indented otherwise than the text of its block")
                bad = 1
            } else if (text[i] ~ /(  |\\)$/) {
                report(i, "ends in a hard break")
                bad = 1
            }
            if (i > s && text[i] ~ /^-/) dashes = 1
        }
        if (bad) continue
        # Its words, and the lines they are filled into: `made[j]`, the first word of line `j`.
        joined = text[s]
        for (i = s + 1; i <= e; i++) joined = joined " " text[i]
        m = words(joined, word)
        head = substr(line[s], 1, length(mark[s]) + at[s])
        next_head = mark[s] spaces(at[s])
        lines_made = 1
        made[1] = 1
        used = width(head) + width(word[1])
        ok = 1
        for (w = 2; w <= m && ok; w++) {
            if (used + 1 + width(word[w]) <= max) { used += 1 + width(word[w]); continue }
            cut = w
            while (begins_other(word[cut]) && cut > made[lines_made] + 1) cut--
            if (begins_other(word[cut])) { ok = 0; break }
            made[++lines_made] = cut
            used = width(next_head)
            for (v = cut; v <= w; v++) used += (v > cut) + width(word[v])
            if (used > max && w > cut) ok = 0
        }
        if (!ok) {
            report(s, "a line would begin with \"" word[cut] "\", which begins something else")
            continue
        }
        made[lines_made + 1] = m + 1
        # A line made that ends in a backslash would end in a hard break.
        for (j = 2; j <= lines_made; j++) if (word[made[j] - 1] ~ /\\$/) ok = 0
        if (!ok) { report(s, "a line would end in a backslash, a hard break"); continue }
        again = ""
        long = 0
        for (j = 1; j <= lines_made; j++) {
            l = j == 1 ? head : next_head
            for (v = made[j]; v < made[j + 1]; v++) l = l (v > made[j] ? " " : "") word[v]
            new[s, j] = l
            if (width(l) > max) long = 1
            again = again (j > 1 ? " " : "") substr(l, length(j == 1 ? head : next_head) + 1)
        }
        # The words of the lines made are those read, in their order.
        if (words(again, check) != m) { report(s, "its words would change"); continue }
        for (v = 1; v <= m && ok; v++) if (check[v] != word[v]) ok = 0
        if (!ok) { report(s, "its words would change"); continue }
        if (long) report(s, "a word longer than a line, put on a line of its own")
        if (dashes) report(s, "a line beginning with a dash joined to the sentence before it")
        end_of[s] = e
        made_of[s] = lines_made
    }

    # The file with the blocks rewrapped (`young`): for each of its lines, the line it was
    # (`from`, 0 for a line of a block after its first) and the first line of its block (`first`,
    # 0 for a line outside the blocks).
    y = 0
    for (i = 1; i <= n; i++) {
        if (i in end_of) {
            for (j = 1; j <= made_of[i]; j++) {
                young[++y] = new[i, j]
                from[y] = j == 1 ? i : 0
                first[y] = y - j + 1
            }
            i = end_of[i]
            continue
        }
        young[++y] = line[i]
        from[y] = i
        first[y] = 0
    }

    # Read again, each block holds lines that go on with its first, and every other line is read
    # as it was.
    classify(young, y, run2, mark2, at2, indent2, text2, blank2, item2, other2)
    for (i = 1; i <= y; i++) {
        if (from[i]) {
            o = from[i]
            if ((run2[i] != 0) != (run[o] != 0) || blank2[i] != blank[o] || item2[i] != item[o] \
                || other2[i] != other[o] || at2[i] != at[o]) {
                report(o, "the file would be read otherwise after rewrapping; nothing written")
                exit 1
            }
        } else {
            f = first[i]
            if (run2[i] != run2[f] || blank2[i] || item2[i] || other2[i] != "" \
                || indent2[i] != at2[f]) {
                report(from[f], "a line of the block would begin something else; nothing written")
                exit 1
            }
        }
    }

    printf "" > blocks
    for (i = 1; i <= y; i++) {
        printf "%s%s", young[i], (i < y || final ? "\n" : "") > out
        if (first[i] == i) {
            last_line = i
            while (last_line < y && first[last_line + 1] == i) last_line++
            printf "%d %d %d %d\n", from[i], end_of[from[i]], i, last_line > blocks
        }
    }
    if (y == 0) printf "" > out
    close(out)
    close(blocks)
    exit refused
}
