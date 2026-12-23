# 718 — An agent finds its way by reading the code

**Status:** done
**Type:** feature
**Priority:** medium
**Area:** Maintenance
**Summary:** An agent starting a session reads about 70,000 tokens before it works, most of them a list of issue titles, and then finds where a concept lives, what a word means and why it is so by reading the code, because no document maps modules, terms and decisions to the code.

## The problem

The maintainer knows where to look, what the project's words mean and how the whole fits; an
agent works this out again in every session. The documents explain what holds and why, but not
where something lies or what it is called:

- **The code is read more than the documents.** In the 25 sessions recorded until 2026-12-23
  about 2,900 of the shell calls read code (`sed -n`, `cat`, `head`) and about 930 read documents;
  about 1,000 searched the code and 270 the documents.
- **The reading that is required is mostly a list.** Step 1 of the workflow (AGENTS.md) asks for
  CODING-GUIDELINES.md, PATTERNS.md and `issues/INDEX.md`, besides AGENTS.md and ARCHITECTURE.md:
  together about 94 KB of rulebook and 190 KB (about 47,000 tokens) of issue titles, of which a
  work needs a few lines.
- **The documents of a subject cannot be read whole.** `docs/` holds about 1.13 MB; CHANNELS.md
  has 158 KB, AGENT-TURN.md and PERMISSION-CHECKS.md about 100 KB each. Issue
  [313](313-docs-too-detailed.md) brought `docs/` down to 359 KB on 2026-10-11; it has grown
  back to three times that.
- **Indexes kept by hand drift.** AGENT-STATES.md (31 KB) is linked from AGENT-TURN.md alone: the
  table of documents in AGENTS.md and the list in ARCHITECTURE.md both miss it. The two say the
  same and are kept apart.

What an agent lacks at the start is the map from the code's parts to a sentence each, the words
of the project with their types, and the way from a module to the decisions about it.

## Why it matters

Orientation is spent again in every session, and the same thoughts are thought again: an agent
that does not find a decision repeats an approach already rejected. The cost grows with the code
(770 Rust files, 274,000 lines).

## Considerations

**A module map, generated.** The rule exists already: a module is described by the first
sentence of its module docs (AGENTS.md, *One owner per concern*), and 763 of the 770 Rust files
have them. A script writes one line per module, path and first sentence, by crate; the
pre-commit hook keeps it in step, as `scripts/crate-graph.sh` keeps the graph in CRATES.md. A
prototype gives 696 lines and 155 KB: too much to read whole, readable by crate and searchable.
It also shows where the rule is kept loosely: some first sentences run over several lines. Issue
313 left inventories of code to the issue that made them, or to a generator.

**The decisions of a module.** Comments name no issue (issue
[699](699-comments-say-what-holds.md)); the history does, by the commit subjects (`Issue 264:
…`). The map may take, for each module, the issues of the commits that changed it, from `git
log`: derived, never out of date. Whether it does, and how many it names for a module changed by
hundreds of commits, is decided with the map.

**No index of symbols.** A list of where each type lies says what a search (the language server's
`workspaceSymbol`) finds at once, goes out of date with every move and adds no meaning.

**A glossary.** The words of the project (a delegate, a door, a reach, a follower, an outbox, a
situation) with one line each, their types and the section that describes them. The vocabulary
is a decision and is written by hand; a script checks that every type and anchor it names
exists. It also shows a second word for one concept (*Names follow concepts*).

**One list of documents.** The table in AGENTS.md and the list in ARCHITECTURE.md are merged
into one, and a check finds every document of `docs/` in it.

**`issues/INDEX.md` searched, not read.** The issue covering a work is mostly named by the
request or the branch; otherwise a search of INDEX.md by the terms and the area of the work
finds it, and the module map names the issues of the modules touched. Reading 717 titles finds
an issue worded differently no more reliably than the search does. The same holds when an issue
is opened (`issues/README.md`, *Creating a new issue*).

**The large documents.** That CHANNELS.md, AGENT-TURN.md and PERMISSION-CHECKS.md grew back is
a subject of its own: why the rule of 313 did not hold, and whether they are split or reworked.
It is not decided here.

**Searching the code.** In the sessions recorded until 2026-12-23 the shell read a range of a
file (`sed -n`) about 14,600 times, mostly after a `grep -n` for the line; it searched for a
definition about 5,900 times, for uses about 2,200 and for `impl` blocks about 500. The language
server (rust-analyzer, through the agent's LSP tool) answers definitions, uses, implementations
and callers exactly; it was used 8 times. What it does not answer is the project's own: the items
of a file with their first sentences, one item with its doc comment, one section of a document,
the issues of a module from the history. `rust-analyzer symbols` cuts a file into its items
exactly and needs no index, so small scripts can answer these. Wrappers around `grep` for single
patterns are a second way to what `grep` does.

**The rulebook's budget.** The map and the glossary are looked up, not read before every work:
they are no part of the rulebook. What the rulebook gains is the pointer to them in AGENTS.md.

## Steps

1. Step 1 of the workflow and `issues/README.md` search `issues/INDEX.md` instead of reading it.
2. The module map, generated and checked by the pre-commit hook. Its first sentences are
   sharpened by [699](699-comments-say-what-holds.md).
3. One list of documents, checked.
4. The glossary, checked.
5. A rule that definitions, uses, implementations and callers are found through the language
   server, and text by `grep`.
6. Scripts for what the language server does not answer, their interfaces put before the
   maintainer first: the items of a file with their first sentences, one item, one section of a
   document, the issues of a module.
7. A script that rewraps a paragraph, a list item or a comment by the rules, and refuses what it
   cannot rewrap safely, so that its result is read only where it reports. Done before steps 5 and
   6: every change to a document needs it.
8. Every script named by what it does, verb first: `gen-` for what writes a generated file,
   `check-` for what fails where a rule is broken, `list-` for what lists and never fails.

## Done when

- No document asks an agent to read `issues/INDEX.md` whole.
- The module map is generated from the module docs and kept in step by the pre-commit hook;
  AGENTS.md points to it.
- One section of AGENTS.md lists the documents, and a check refuses a document missing from it.
- The glossary names the project's words with their types and sections, and a check refuses a
  type or anchor that does not exist.
- AGENTS.md says which questions the language server answers, and the scripts of step 6 answer
  the others.
- A block of prose is rewrapped by a script that changes nothing but its line breaks, tested by
  cases of its own.
- A script's name says what it does.

## History

- **2026-12-23** — Opened from a discussion with the maintainer on how agents find their way.
- **2026-12-23** — Step 1: step 1 of the workflow (AGENTS.md) and *Creating a new issue*
  (`issues/README.md`) search `issues/INDEX.md` by the terms and area of the work instead of
  reading it.
- **2026-12-23** — Step 2: `scripts/module-map.sh` writes `docs/MODULES.md`, the module map,
  from the module docs of the 713 Rust files of the crates (174 KB; the kernel's section about
  37 KB); the pre-commit hook generates it from the staged files, as it does INDEX.md. AGENTS.md,
  CODING-GUIDELINES.md (*Module docs*) and ARCHITECTURE.md point to it. Not done in this step: the
  first sentences are not sharpened (183 run over 250 characters, many still carry issue numbers);
  the maintainer decided that [699](699-comments-say-what-holds.md) sharpens them with the
  comments. And a module's issues are not taken from the history into the map, since the hook
  cannot know the subject of the commit it runs for.
- **2026-12-23** — Steps 5 and 6 added, decided with the maintainer: the language server for
  what it answers, scripts for the rest (*Searching the code*). Step 2's sharpening of the first
  sentences moved to 699.
- **2026-12-23** — Step 3: the section *Documentation* of AGENTS.md is the one list of the
  documents; it gains AGENT-STATES.md, which it missed, and ARCHITECTURE.md drops its list
  *Documents*, which missed AGENT-STATES.md and PLUGINS.md, for a pointer to it.
  `scripts/documents.sh`, run by the pre-commit hook, finds a document of `docs/` the section
  does not link and a link there to a document that does not exist. ARCHITECTURE.md names the
  module map under *Crates*.
- **2026-12-23** — Asked for by the maintainer: CODING-GUIDELINES.md (*Module docs*) says that the
  first sentence is searched in the module map, so it stands alone, says the concept in the
  documents' words, names the main type and fits in two lines of `//!`; a module without such a
  sentence gets it when its content changes anyway.
- **2026-12-23** — Step 4: `docs/GLOSSARY.md`, 100 words in six subjects, drafted from the
  documents and accepted by the maintainer as it stands; it serves too to find concepts that may
  be one. `scripts/glossary.sh`, run by the pre-commit hook, finds a type or a section it names
  that does not exist. AGENTS.md points to it under *Documentation* and in *Concepts need a
  reason*: a new concept gets its entry.
- **2026-12-23** — From the glossary, decided by the maintainer: the microkernel's `Circle`, how
  far code is trusted, is renamed `Trust`, so that "circle" names a thread's alone. Where the
  history a participant may read begins (`HistoryStart`) is no longer called their "view" of it,
  in the code's comments and the documents: a view is a read-only view of state. It is not called
  a range either, which is a participant's attendance in a thread. Service, plugin, library and
  system service go to epic [692](692-epic-a-service-architecture.md) as its step 8.
- **2026-12-23** — Step 7, brought forward: `scripts/rewrap.sh` rewraps the blocks of the lines it
  is given, in Markdown and in the comments of Rust and TypeScript. How a line is read - its comment
  marker, indentation, list marker and kind - is `scripts/prose.awk`, which the check of
  `scripts/wrapping.sh`, now `scripts/wrapping.awk`, reads lines by as well. That changes the check
  where the two read otherwise before: a list marker may be `1)`, and needs text after it; only a
  heading proper, `#` and a space, is exempt from the length, not every line beginning with `#`; a
  field line may hold spaces (`**Depends on:**`) but is none in a list item; the reference of a link
  and the row under a table's header without a leading `|` are exempt. On the files the check covers
  it finds what it found before. Before it writes, the rewrap checks that the words stay the same
  and in order, that the file read again holds each block as lines going on with its first and every
  other line as it held it, that nothing outside the blocks changes, and that the lines keep the
  rules of the check. What it cannot rewrap safely it refuses and reports. Two reviews found inputs
  that passed silently and read otherwise - a lone `=` or `_ _ _` on a line of its own, `//`
  becoming `///`, setext headings, indented code, tables, link references, HTML blocks, JSDoc tags,
  tabs, carriage returns, a new hard break, a missing final newline -; each is a case now, of 23 in
  `scripts/tests/rewrap/`, run by `scripts/tests/rewrap.sh` and by the pre-commit hook when the
  scripts change. Code in a string that begins with a comment marker, and code commented out, are
  read as comments, as the maintainer decided: the lines given are those a change edited.
- **2026-12-23** — Step 5: AGENTS.md, *Documentation*, says that a symbol of the Rust code, its
  definition, uses, implementations and callers, and what a file holds are found by the language
  server (the `LSP` tool), and text by `grep`. Tried on `HistoryStart` and
  `HistoryAccess::start_in`: `workspaceSymbol`, `goToDefinition`, `findReferences`,
  `goToImplementation`, `incomingCalls` and `documentSymbol` answer at once. In an earlier session
  the server answered nothing for about a minute after the start, while it indexed; the rule has an
  empty answer asked again. `documentSymbol` gives the items of a file with their signatures and
  lines, not their first sentences, so step 6 keeps the items with their first sentences and drops
  the outline. TypeScript has no server. The IDE's `get_symbol_info` is no longer named beside the
  tool. The rule names the plugin that provides the server,
  `rust-analyzer-lsp@claude-plugins-official` with `rust-analyzer` on the `PATH`, and the reviewer
  is given the tool.
- **2026-12-23** — Step 6: four scripts answer what the language server does not, each named by its
  verb, as AGENTS.md now has it for a script that does something, beside a check named by what it
  checks. `scripts/list-items.sh file.rs` lists the items of a Rust file with the line of their name
  and the first sentence of their doc comment, and `scripts/read-item.sh file.rs item` prints one
  item whole, found by its name, its path or an `impl` block's label; both read
  `rust-analyzer symbols`, which needs no index, through `scripts/rust-items.awk`.
  `scripts/read-section.sh file.md heading` prints a section of a document, found by its heading's
  text, its anchor or a part of its text if only one heading holds it.
  `scripts/find-issues.sh path…` lists the issues the commits that changed the files name, with
  their status and title. The first sentence of a doc comment is found as the module map finds it:
  the rule moved from `scripts/module-map.sh` to `scripts/prose.awk` (`first_sentence`), and the map
  is the same. Their cases are in `scripts/tests/reading/`, run by `scripts/tests/reading.sh`; the
  pre-commit hook now runs every test of `scripts/tests/` whenever a file of `scripts/` is part of a
  commit. After the review: the test of the scripts leaves the index of a commit made by
  `git commit -a` alone, which its repository of cases wrote before; a file without items lists
  none; an `impl` for a reference or for `dyn Trait + '_` gives its items the path of the type it
  refers to, or of the trait. The anchor of a heading is derived in one place, `anchor` of
  `scripts/prose.awk`, and `scripts/glossary.sh` reads headings and code blocks as `read-section.sh`
  does; until then it kept a closing `#` and read a fence only of backticks at the start of a line.
  The rule of the language server no longer names `documentSymbol`, which `list-items.sh` replaces,
  and the reviewer may run the scripts that read the code. Two links of the documents, found by
  running `read-section.sh` over every link, led to no section: CODING-GUIDELINES.md to `#logging`
  of CONFIGURATION.md, which has none, and STORAGE.md to the transcript as a chain of AGENT-TURN.md,
  a tree since issue 602. A second review found code spans read in two ways and paired by line: one
  reading of a code span, `span_at` of `scripts/prose.awk` (CommonMark: a run of backticks up to the
  next run of as many), serves `first_sentence` and `unbroken`, and a line whose spans do not all
  close in it keeps its spaces, so that a span broken across lines hides no place to break; headings
  are read by `read_heading`, which strips the closing `#`s once, for `glossary.sh` and
  `read-section.sh` alike. Code spans are not broken, which CODING-GUIDELINES.md now says beside
  links. STORAGE.md says that a transcript tells the head of every thread.
- **2026-12-23** — Step 8, added by the maintainer after step 6: every script is named by what it
  does, verb first. The generators are `scripts/gen-module-map.sh`, `scripts/gen-crate-graph.sh`,
  `issues/gen-index.sh` (was `issues/generate.sh`) and `licenses/gen-licenses.py` (was
  `licenses/generate.py`), which the review found among the generators. The checks are
  `scripts/check-…` (wrapping, code-width, comment-issues, documents, glossary, import-blocks,
  library-deps, member-visibility, rules-size, tuple-bindings, public-api). `scripts/type-size.sh`
  and `scripts/outdated.sh`, which never fail, are `scripts/list-large-types.sh` and
  `scripts/list-outdated.sh`. The scripts that read and `rewrap.sh` kept their names, and so did the
  files that scripts only load, `scripts/crates.sh` and the awk files. AGENTS.md has one rule for it
  in place of a verb for scripts that do something beside a check named by what it checks; tests and
  the files scripts only load are named by their subject. The marks of the generated parts of
  CRATES.md are renamed with their script. Issues and `work/` keep the old names; INDEX.md quotes
  them from the issues.
- **2026-12-23** — Done: every step is made, and each condition of *Done when* holds.
