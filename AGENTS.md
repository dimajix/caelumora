# Agent Guidelines

The entry point for a coding agent: the goal, the principles of design, and how we work together.
How code is written is in [docs/CODING-GUIDELINES.md](docs/CODING-GUIDELINES.md); the patterns
the code is built by in [docs/PATTERNS.md](docs/PATTERNS.md).

## The goal

The code has the least complexity it can, and every change leaves it better. We minimise
complexity, not effort: the size of a diff or the time a solution takes is never the argument.
Say what a solution costs and choose it by what the code looks like afterwards. A change is done
when the code around it reads as if it had been designed with the change in mind.

## Documentation

Start with [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), the map, and
[docs/PATTERNS.md](docs/PATTERNS.md). Every module with its one responsibility is in
[docs/MODULES.md](docs/MODULES.md), generated: search it by the terms of the work, or read a crate's
section, before reading the code. The project's words, each with its types and section, are in
[docs/GLOSSARY.md](docs/GLOSSARY.md).

In the Rust code a symbol, its definition, uses, implementations and callers are found by the
language server (Claude Code: the `LSP` tool of the plugin
`rust-analyzer-lsp@claude-plugins-official`, with `rust-analyzer` on the `PATH`, by
`workspaceSymbol`, `goToDefinition`, `findReferences`, `goToImplementation`, `incomingCalls`); right
after a session starts it may still be indexing, and an empty answer is asked again. What the server
does not answer, scripts do: `scripts/list-items.sh file.rs` the items of a file with their first
sentences, `scripts/read-item.sh file.rs item` one item whole, `scripts/read-section.sh file.md
heading` one section of a document, `scripts/find-issues.sh path…` the issues that made the files
what they are. `grep` finds the rest of the text: documents, comments, strings and the TypeScript
code, which has no server.

Before changing something, read the document on its subject:

| When you work on ... | read |
|---|---|
| any code | [CODING-GUIDELINES.md](docs/CODING-GUIDELINES.md) |
| any design: a new type, a new interface, where something goes | [PATTERNS.md](docs/PATTERNS.md) |
| a dependency between crates, a new crate | [CRATES.md](docs/CRATES.md) |
| components, facets, `ComponentRegistry` | [COMPONENTS.md](docs/COMPONENTS.md) |
| plugins, what they register, how they answer the kernel | [PLUGINS.md](docs/PLUGINS.md) |
| tools, tool execution | [TOOLS.md](docs/TOOLS.md) |
| approvals, questions a tool asks a person | [APPROVALS.md](docs/APPROVALS.md) |
| user commands, commands of an agent | [COMMANDS.md](docs/COMMANDS.md) |
| the agent's cognitive cycle, `Turn`, transcript, prompt parts | [AGENT-TURN.md](docs/AGENT-TURN.md) |
| an agent's states and their transitions, `AgentMachine` | [AGENT-STATES.md](docs/AGENT-STATES.md) |
| notes, private notes, agent memory, reading other channels | [MEMORY.md](docs/MEMORY.md) |
| skills: the catalogue, loading and writing them | [SKILLS.md](docs/SKILLS.md) |
| sessions, channels, actors, participants, moderators | [CHANNELS.md](docs/CHANNELS.md) |
| projects, a session's project, where artifacts lie | [PROJECTS.md](docs/PROJECTS.md) |
| the event bus | [EVENTS.md](docs/EVENTS.md) |
| the REST API, login and tokens, server-sent event streams | [REST-SERVER.md](docs/REST-SERVER.md) |
| the web UI | [WEB-UI.md](docs/WEB-UI.md) |
| stores, controllers, persistence | [STORAGE.md](docs/STORAGE.md) |
| workspaces, their storages, processes run in them | [WORKSPACE.md](docs/WORKSPACE.md) |
| permissions, ownership, the views, users, authentication, secrets | [SECURITY.md](docs/SECURITY.md) |
| where a permission is checked, in whose name, by which concept | [PERMISSION-CHECKS.md](docs/PERMISSION-CHECKS.md) |
| confidentiality levels and labels | [CONFIDENTIALITY.md](docs/CONFIDENTIALITY.md) |
| `AppConfig` and its sections | [CONFIGURATION.md](docs/CONFIGURATION.md) |
| which settings suit which language model | [LLM-MODELS.md](docs/LLM-MODELS.md) |
| issues: their fields, keeping them, opening one | [issues/README.md](issues/README.md) |

Every document of `docs/` is linked in this section (`scripts/check-documents.sh`).

### Issues

Issues live in this repository: one file `issues/<number>-<slug>.md` each, with its fields, the
reasoning, the options weighed and the decision. [issues/INDEX.md](issues/INDEX.md) lists all,
[issues/OPEN.md](issues/OPEN.md) the open ones; `issues/gen-index.sh` makes both, never by hand.
Work on something an issue covers starts from its file: it records why an obvious approach was
rejected. The file is the one place of its status. A resolved issue's description is never
rewritten; what happened goes under `## History`. Numbers are never reused.

## Design principles

*   **The interface comes first.** A new type, trait or feature, and a change of a public interface,
    starts with the interface: the public methods, their signatures and a one-line doc comment each,
    put before the maintainer before any body is written. The interface states one concept,
    describable in one sentence without "and also". Many similar methods that differ in a kind, a
    flag or a fixed argument hide a generic method or a missing concept; groups of methods on fields
    or prefixes of their own belong to several types.
*   **Follow the pattern, or change it.** Find the closest thing the code already has, name it in
    the plan, and build the new thing the same way: construction, naming, configuration, errors,
    place. If the pattern does not fit, propose changing it for all its uses; never add a variant
    beside it. Two implementations of one thing that differ without a reason are aligned. A
    deliberate difference states its reason.
*   **Concepts need a reason.** A new concept protects something (a trust boundary, concurrency,
    persistence) or opens something (an extension point); otherwise it is a method or a value of
    an existing one. Before adding one, check in [GLOSSARY.md](docs/GLOSSARY.md) whether it
    exists or two existing ones merge; a new concept gets its entry there. A rule that needs an
    exception ("but …") signals a cut that is wrong: question the cut before writing the
    exception. Simpler means fewer: concepts, special cases (`if kind == …`), parameters passed on
    only to be passed on, ways of doing the same thing.
*   **Existing cuts are not fixed.** Which type or crate owns what, and what a concept is called,
    may be questioned whenever a simpler design shows. A change that fits only by bending the code
    gets the restructuring proposed first, as an architecture decision with its cost. Awkward glue
    (one object making another act for it, a parameter that works around missing ownership) means
    something sits on the wrong object.
*   **Names follow concepts.** One concept, one name: its type in the code, its word in the
    documents. A concept that exists only as a convention or a sequence of calls gets a name. The
    same name for the same concept in several modules is fine; one name for two concepts is not. A
    changed meaning renames everywhere, in the same change. What is measured on the scale of an
    existing concept takes its type (`Classification`, `Visibility`), not a new name. A new type
    name is a noun of a thing or a role (`ChannelView`, `Lifecycle`), not a participle or
    preposition; enum variants may name states (`Deleted`). Finding no name for a new concept means
    it is probably none. Fixed conventions: `…_id` for what identifies, `load_…` for loading,
    `…Provider` for a facet, `_named` and `_for` for finding (see CODING-GUIDELINES); a script by
    what it does, verb first (`read-item.sh`): `gen-` writes what is generated, `check-` fails where
    a rule is broken, `list-` lists and refuses nothing; a test or a file that scripts only load
    (`scripts/tests/rewrap.sh`, `prose.awk`) by its subject.
*   **Methods are generic, callers specialise.** A method says what it does to its concept, not
    what a caller needs it for. The owner offers what holds of its concept: rules, checks and
    derivations that must agree everywhere. The caller composes what only its case needs: a fixed
    argument, a choice, a mapping in front. A second caller with the same need makes the owner's
    method more general, never a second one. Similar things are made, configured and fail alike.
*   **Reachability is decided.** At a trust boundary (a runtime, the views, the API of a plugin, a
    library or the frontends) the API is the list of grants: each method one grant, nothing handed
    out that reaches past it. A layer that passes on a subset of another's methods draws that
    boundary; it does not repeat code. Inside a boundary a broad, stable API is fine. What can be
    derived from data already granted is derived by the domain, not granted again. Visible is only
    what is used from outside, decided by the type
    ([visibility](docs/CODING-GUIDELINES.md#visibility)).
*   **One owner per concern.** Every crate, module and type is described in one sentence; for a
    module, the first sentence of its module docs. A change whose description needs "and also"
    puts something on the wrong object. Data, rules and checks of one subject live in
    one place, not where their callers happen to be. Which crate owns what is in
    [ARCHITECTURE.md](docs/ARCHITECTURE.md#crates).
*   **A large type orchestrates its parts.** Groups of methods on data of their own are cut out as
    parts: each owns its data and offers the methods on it, even with one user. The orchestrator
    keeps what holds them together: it builds the parts, hands each what it needs and decides the
    order. A part is cut by its data, not its code: one that would need the orchestrator's other
    parts handed to every method stays in the orchestrator. The touchstone is the test: a part
    testable without its orchestrator is well cut, and is offered by a module of its own whose tests
    use what it offers. A type with more than about 25 methods is looked at
    (`scripts/list-large-types.sh`); a type whose methods all serve one concept stays. The number is
    a pointer, not a limit. Cutting a type is an architecture decision.
*   **Few generic types, not many helpers.** A type or trait needs a responsibility of its own;
    one that bundles parameters, wraps one call or serves one call site belongs to an existing
    type. A `…Spec` is no such bundle: it is the entity as asked for. Before adding a trait, a
    family of types, a parameter, a field or a facet, check whether an existing one generalises. A
    narrower interface already composed beats a more powerful one that needs wiring of its own.
*   **No repeated logic.** A rule, check, derivation or conversion that must agree everywhere (a
    second `match` over the same kinds, a check copied) lives in one place before its second use.
    Code of the same shape over different types (a loop, a sequence of calls) is moved only where
    the shared part is a concept of its own and its callers become simpler; otherwise the copies
    stay, aligned.
*   **Nothing without a user.** No parameter, option, method or trait without a caller today; a
    generic mechanism is welcome, a setting nobody sets is not. A test is no user: a public method
    only tests call either belongs to its concept's API (generic, what a reader of the type expects
    there) and stays, or moves to the type's testing block. Code a change leaves unused is deleted
    by it.
*   **Restructure, then extend, or rebuild.** A refactoring that prepares a feature is a step of
    its own, without behaviour changes. Code that no longer carries what is asked of it (every
    feature bends it, its faults follow from its shape) is rebuilt rather than renovated when a
    clear improvement is expected. A rebuild may change behaviour: it fixes the faults it finds, and
    a step may change what the rebuild's target changes. It is an architecture decision, may be
    prototyped in `work/`, and goes in reviewed steps, each naming the behaviour it changes and
    holding it by tests. No step rebuilds a fault for a later one to fix.

## Workflow

1.  **Read** [CODING-GUIDELINES.md](docs/CODING-GUIDELINES.md) in full, also when you think you
    know it; then [PATTERNS.md](docs/PATTERNS.md) and the documents on the subject. Search
    [issues/INDEX.md](issues/INDEX.md), never read whole, by the terms and area of the work for an
    issue covering it.
2.  **Analyse** where the requirement belongs. Find the closest pattern. If the change fits only
    by bending the code, the restructuring comes first. A narrow request that shows a general
    capability missing gets the general mechanism proposed, not a field for the one case.
3.  **Plan:** the PATTERNS entry each new piece follows (one that follows none is an architecture
    question), the interface of every new or changed public type, trait and method, the files and
    the tests. A plan that adds or changes a public interface or raises an architecture question
    goes before the maintainer; wait for the decision.
4.  **Implement** completely, tests included, with the [findings](#findings) around it handled;
    nothing else beside it.
5.  **Document:** the subject's document in `docs/`, ARCHITECTURE.md or README.md where a
    concept, a rule or how the parts fit changes; details go into doc comments
    ([What goes where](docs/CODING-GUIDELINES.md#what-goes-where)). Check every factual claim
    against the code or the data before writing it.
6.  **Self-review** the whole diff:
    *   Can it be simpler? Is every new type, trait, method and parameter needed?
    *   Where did complexity grow (a special case, a parameter passed through, a second way), and
        can it be taken back?
    *   Can every touched type and module still be described in one sentence?
    *   Does it follow the pattern and the interface agreed?
    *   Does it keep the [checklist](docs/CODING-GUIDELINES.md#rules-for-every-change), rule by
        rule?

    Then have it reviewed by an agent that has not seen the work (the `reviewer` agent,
    `.claude/agents/reviewer.md`), told the issue, the pattern and the interface agreed. What it
    finds in the change is fixed, unless it is an architecture question for the maintainer; what
    it finds around the change is handled as your own findings. Its questions are answered or
    passed on to the maintainer.
7.  **Verify:** all tests and `cargo clippy --workspace --all-targets` pass.
8.  **Record:** an issue the change resolves or advances gets its status updated and a dated
    entry under `## History`.
9.  **Report** and leave the change in the working tree: what it changes, what the self-review
    simplified and what not, what was fixed along the way, the findings left to the maintainer,
    stored data to delete. State exactly what was verified and what not (skipped database tests,
    untested targets, UI not checked in a browser). Wait for the review.

## Working together

### Decisions

Architecture questions are discussed before they are implemented: where a method lives, who owns a
responsibility, how context reaches the code, new types or layers, a new or changed public
interface. Lay out the options with their trade-offs, recommend one, and wait. Assess the
maintainer's proposals honestly, do not just accept them. Before proposing a design or a rename,
check the issues and the documents on its subject, SECURITY.md included, for decisions made; say
where a proposal conflicts with one. Where a rule stands in the way of a clean solution, name the
rule and the problem instead of bending the solution around it.

### Findings

What is not clean (too complex, on the wrong object, repeated, misnamed, a pattern kept in one place
and not another, a document that no longer holds) is fixed in the current work, by its size:

*   **A small fix** (a typo, a wrong sentence, a misleading local name) goes into the change.
*   **A refactoring around** (logic moved to one place, a method moved to its type, two
    implementations aligned) is a commit of its own on the work's branch, without behaviour
    changes, before the change that builds on it. A fault found there is fixed in a commit of its
    own, with a test.
*   **An architecture question or a larger subject** (a decision of the maintainer, a public
    interface the work does not otherwise touch, more diff than the work itself) goes into the
    summary under *Findings*: place (`file:line`), what is wrong, the refactoring proposed. The
    maintainer decides whether it becomes a step, an issue, or nothing.

In between, ask. The summary lists *Fixed along the way*.

A rare case that does harm is answered by sharpening a rule so that it cannot arise, not by a check
built around it; say how it arises and how likely it is. Where the rules still let a harmful case
through, they are questioned again. Rules are few, general and independent:
each says one thing. A rule is visible in the code as a check of its own, named for what it requires
(`require_…` where it refuses), on the type whose data it reads, its doc comment stating the rule
and why it holds.
Documenting a behaviour and holding it by a test is the answer only where no simpler rule prevents
the case and it does no harm.

### The rulebook

The rulebook is this file, CODING-GUIDELINES.md, PATTERNS.md, ARCHITECTURE.md and
`.claude/agents/reviewer.md`. It is read before every work, so every line costs every reader.

*   A correction of the maintainer that no document states becomes a rule, proposed in the same
    work for the document on its subject; never only in an agent's memory.
*   A new rule replaces, sharpens or merges an existing one where it can. The rulebook has a budget
    of 26,000 tokens (characters / 4), which `scripts/check-rules-size.sh` checks; a change that
    exceeds it removes as much as it adds.
*   A rule missed twice is checked by a tool (a lint, a test, a check of the pre-commit hook), not
    written more emphatically; propose the tool as a finding. A rule a tool checks is stated in one
    line, with the tool.
*   Rules are terse and follow the form of comments
    ([CODING-GUIDELINES](docs/CODING-GUIDELINES.md#comments-and-documentation)), without examples
    the code shows anyway. A rule that only a document states is moved, not
    dropped, when the document is shortened.

### Branches and commits

*   Every work has a branch from the current `main`, named after it, with the issue number if any
    (`issue-264-read-channel`); already on such a branch for the same work, keep it. Where the
    maintainer may expect work on `main`, confirm the target branch first. On `main` directly
    only: what the maintainer asks for there, and
    opening a new issue ([issues/README.md](issues/README.md#creating-a-new-issue)). Changing an
    existing issue belongs to the work on it.
*   Work of several steps is committed step by step: a step done and verified is reported, and
    committed only after the maintainer accepted it, one commit per step beside the refactorings
    along the way; then the next. Otherwise commit only when asked. Push only when asked, or a new
    issue.
*   A commit message: a short subject, a blank line, the body. A commit that belongs to an issue
    names it first (`Issue 264: …`), and so does every commit on a branch named after one, mostly
    the same (`.githooks/commit-msg`): the code names none, so the history does.
*   Use the remote's actual name (`git remote -v`; the maintainer's are `dimajix` and `github`). A
    pushed commit (`git branch -r --contains`) is not rewritten without approval.
*   When the work is done, ask whether to merge, and merge only after the maintainer agreed: `git
    fetch`, `git merge --ff-only @{upstream}` on `main`, then merge the branch. Resolve conflicts
    keeping both intents, or ask. After a resolved conflict, run the tests and clippy again.

### Larger work in a fork

A step that reads or changes many files may go to a fork of your conversation (Claude Code:
`Agent` with `subagent_type: "fork"`), which inherits the plan and the decisions. A fork takes at
most one step, under the same rules, and reports what it changed, verified, fixed and found. Its
diff is read as your own work; the review by the `reviewer`, the record and the report stay
yours, since a fork has seen the work.

### Editing and shell safety

*   Markdown stays within 100 characters
    ([rules](docs/CODING-GUIDELINES.md#comments-and-documentation)); the pre-commit hook runs
    `scripts/check-wrapping.sh`. A paragraph, list item or comment edited is rewrapped by
    `scripts/rewrap.sh file line…`, which changes nothing but the breaks; read the diff only where
    it reports.
*   A rename across the repository leaves `issues/` alone.
*   Long runs (the test suite, a commit through the hook) go to the background, so that the next
    steps can be discussed meanwhile; the working tree stays untouched until they end.
*   Never `pkill -f` a pattern that is in the current command line; kill the exact PID.
*   With the IDE's MCP server (`mcp__rustrover__*`), rename a Rust symbol by `rename_refactoring` at
    its declaration (`contextSnippet`), then check `git diff --stat` and `cargo check` and fix names
    in comments and documents by hand. `get_file_problems` checks one file fast. Not used:
    `analyze_calls` (finds no Rust symbol), `build_project` (slower than `cargo check`).
