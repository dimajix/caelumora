# Coding Guidelines

The general rules for code in Caelumora: style, error handling, asynchronous code, logging and
tests. Rules that belong to one subject live with it - where permission checks go in
[SECURITY.md](SECURITY.md), how a component is written in [COMPONENTS.md](COMPONENTS.md).
[ARCHITECTURE.md](ARCHITECTURE.md) gives the overall picture, the principles of design are in
[AGENTS.md](../AGENTS.md#design-principles).

## Rules for every change

The rules most often missed, each with the section that gives its reasons. Every change is checked
against this list, rule by rule, before it is reported (the self-review of
[AGENTS.md](../AGENTS.md#workflow)).

*   Import what you use with `use` at the top of the module, or of the one function or block that
    uses it, and write it by its name: `impl Stored for Skill`, `Skill::KIND` - never
    `impl crate::store::Stored for Skill` or `caelumora_domain::skill::Skill::KIND`, also not for a
    single use or in a test. A function may be called by its module (`time::sleep` after
    `use tokio::time;`), never by a longer path. A path is written out only where an import cannot
    serve ([Imports](#imports); clippy checks it).
*   A module begins with its `mod` declarations, then its re-exports (`pub use`) as a block of
    their own, then its private imports in one block, without blank lines; a function's or a
    block's imports stand in one block at its start ([Imports](#imports);
    `scripts/import-blocks.sh` checks it).
*   One `let` binds several values by a tuple only where they belong together and the line stays
    within 100 characters; values that merely begin at the same place get a `let` each
    ([Small return values](#small-return-values); `scripts/tuple-bindings.sh` checks the length).
*   Every module begins with `//!` whose first sentence names its responsibility
    ([Comments and documentation](#comments-and-documentation)).
*   No `unwrap()` or `expect()` in production code ([Types](#types); clippy checks it).
*   A method of a trait answers a specific error type, never `anyhow` - except the few named in
    [Types](#types).
*   Errors in a turn end the turn, not the agent: a step of a turn ends with its error
    (`StepEnd::Failed`), it does not escape the actor's run ([Errors in a
    turn](#errors-in-a-turn-end-the-turn-not-the-agent)).
*   Error messages name what failed and never contain secret values or file paths - but those of
    reading the configuration at startup, which name the file
    ([Messages name what failed](#messages-name-what-failed)).
*   Log through `tracing`, never through `log` or `println!`; message content only at `trace!`,
    credentials never ([Logging](#logging); clippy checks `println!`).
*   REST handlers return `Result<_, crate::error::ApiError>`; never map an error to a bare status
    code ([REST errors](#rest-errors)). Keep the REST API compatible with `caelumora-web-ui`
    ([Crates and interfaces](#crates-and-interfaces)).
*   A type takes the services it uses - the `AccessPolicy`, the stores, the event bus - when it is
    made and keeps them as fields; it does not fetch them through the kernel at every use
    ([Services are held, not fetched](#services-are-held-not-fetched)).
*   A pure access question is a method of `AccessQuestions` - a verb on one stored entity its one
    question `may`, for every kind -, an act checks its own permission with
    `Enforcement::require` - before it asks anything of others - and a frontend never asks the
    `AccessPolicy` itself (see [SECURITY.md](SECURITY.md)). A plugin asks about its kind by `may`
    and verbs of its own, gives its kind a node of a stored entity (`EntityView`), extends the
    views by a trait of its own on `Views` for what else they offer, and adds nothing about its
    kind to the kernel (see [PLUGINS.md](PLUGINS.md)).
*   A library of the agent side - `caelumora-agents`, a crate that brings an agent's components -
    links `caelumora-api`, the domain and other libraries, never the kernel, `caelumora-security` or
    `caelumora-store` - but as a dev-dependency, for the world of its tests -: it registers through
    its `LibraryBuilder` alone, asks the kernel through `ActorRuntime` and the `WorkRuntime` of a
    piece of work, `Situation` and `Turn`, and reads through the readers
    ([ARCHITECTURE.md](ARCHITECTURE.md#principles); `scripts/library-deps.sh` checks its
    dependencies).
*   A new action that acts in someone's name, or a change to what an action asks, comes with its
    test in the security suite (`caelumora-kernel/tests/security_suite.rs`, an agent's in
    `caelumora-agents/tests/security_suite.rs`, see
    [SECURITY.md](SECURITY.md#the-security-suite)) - a plugin's in its own tests, in the suite's
    world (`caelumora_kernel::testing`, feature `test-support`; with agents,
    `caelumora_agents::testing`).
*   A test uses what the code offers its callers, not its fields; what tests alone use - a fixture
    shared by several files, a method of a type - stands in a `testing` module or a guarded `impl`
    block of its own, never loose beside the code or guarded inside the type's own `impl`
    ([Testing](#testing)).
*   A change to what is stored comes without compatibility code; the summary says which stored
    data has to be deleted ([Crates and interfaces](#crates-and-interfaces)).
*   Comments and Markdown documents wrap prose at 100 characters, and no line of it starts with a
    dash; `scripts/wrapping.sh` finds the lines of a change that break either
    ([Comments and documentation](#comments-and-documentation)).
*   A condition a kind offers for lists is a constructor of `Filter` beside its fields, never a
    function of the entity's type - but what lies in a holder (`LiesIn`)
    ([Conditions are made by `Filter`](#conditions-are-made-by-filter)).
*   A method of a manager or a controller takes a channel by its coordinates or its document,
    never by a view or a loop; a loop acts on no other resource for its callers
    ([Running objects and their entities](#running-objects-and-their-entities)).
*   A guarded structural change - one that has to hold objects a `Key` names against other such
    changes - is a procedure; an attribute that conflicts only with another write of it is kept
    apart by its revision, but a session's (`procedure::session::Update`). Building blocks know
    nothing of locking and enforce what they do themselves; no procedure announces anything or
    carries out another ([PATTERNS.md](PATTERNS.md#procedure);
    [ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers)).
*   Rust code is laid out by rustfmt: `cargo fmt --all --check` passes. What it leaves as written -
    the inside of a macro call it cannot parse, a statement around a string literal it cannot fit -
    is broken by hand within 100 characters as rustfmt would break it
    ([Comments and documentation](#comments-and-documentation); `scripts/code-width.sh` checks the
    width).
*   `cargo clippy --workspace --all-targets` stays silent
    ([Comments and documentation](#comments-and-documentation)).

## Comments and documentation

*   **Doc comments:** use `///` for public APIs (structs, traits, methods). Document parameters,
    return values and potential errors.
*   **Internal comments:** use `//` for implementation details. Explain *why* something is done if
    it is not obvious from the code.
*   **Module docs:** every module begins with `//!`, and its first sentence names the module's
    responsibility - one sentence, without an "and also" (the test of
    [one owner per concern](../AGENTS.md#design-principles)). What follows describes the module in
    detail. A change after which that sentence no longer holds is a
    [finding](../AGENTS.md#findings); a module without such a sentence gets it when its content
    is changed anyway. A mechanical change across many modules - a lint's fix, a rename - does not
    count, so that it stays one change of its own.
*   **Consistency:** mirror the comment frequency and style of the module you are editing.
*   **Comments wrap at 100 characters**, as the Markdown documents do - in Rust and in the
    TypeScript of `caelumora-web-ui` alike. Older comments are wrapped narrower; they are rewrapped
    when they are changed anyway, not on their own.
*   **Markdown documents** (`docs/`, `issues/`, `AGENTS.md`, `.claude/agents/`) wrap prose at 100
    characters. Headings, table rows, code blocks and links that would not fit stay on one line;
    field lines such as `**Status:**` keep a line of their own.
*   **No line of prose starts with a dash**, in comments - doc comments and plain ones, Rust's and
    TypeScript's - as in Markdown documents. To rustdoc and to Markdown, a line that begins with
    `- ` is a list item, and the sentence it goes on with breaks apart; in a plain comment the
    reader takes it for one - also inside a list item. Wrap so that a dash ends the line before it
    instead. A list is told apart by the line before it: it follows a blank line, a heading, or a
    line that ends in `.`, `:`, `?`, `!` or a title in bold (`**…**`); a further item stands where
    the item before has its marker, not where its prose begins.
*   **Wrapping is checked by `scripts/wrapping.sh`**, in the files these rules cover. It counts
    lengths in characters, not bytes, by the exceptions above; a link counts as one word, not broken
    even in its text. It finds a line beginning with a dash where the prose of the line before
    begins - after its marker, in a list item -, if that line belongs to the same comment, is no
    heading or table row, and ends in none of the marks above. Without arguments it checks the lines
    a change adds or changes, against `HEAD`, and new files whole; given files, it checks them
    whole. The pre-commit hook gives it the Markdown, Rust and TypeScript files a commit adds or
    changes. Neither is checked by hand or with another tool: other tools count bytes or know no
    exceptions, and clippy's `doc_lazy_continuation` finds a dash in a doc comment only where a line
    follows it in the same paragraph.
*   **Code is laid out by rustfmt** (issue 487), with the settings of `rustfmt.toml`: `cargo
    fmt --all` before a commit; the pre-commit hook refuses Rust code that `cargo fmt --all --check`
    does not pass. Code is not laid out by hand. rustfmt keeps code within 100 characters, as
    comments are wrapped, where a layout of its own can: it breaks no string literal, so that a line
    with one may be longer, and some lines it lays out longer itself, which stay - the head of a
    test with a long name, a return type, the pattern of a `let … else`, `async move { … }` on one
    line. Three things it leaves as they are written, and their layout is the author's: comments;
    the inside of a macro call it cannot parse - `matches!` with a guard, `context!`,
    `tokio::select!`, `stream!`, a `macro_rules!` of our own -; and a statement that holds a string
    literal it cannot fit. Their code is broken by hand within 100 characters as rustfmt would
    break it (issue 624): a `matches!` as a call, its arguments on lines of their own once they do
    not fit on one, and the guard on the line after a pattern it does not fit beside, one level
    further in. In `let f = |e| { matches!(…) }` rustfmt takes the block away while the
    `matches!` stands on one line, and joins it to a line too long; there the `matches!` is broken
    within the block. `scripts/code-width.sh` checks the width, in every Rust file or in those it
    is given: rustfmt is asked whose a line longer than 100 characters is, by breaking it in a copy
    of the file, and a line it leaves broken is the author's. The pre-commit hook gives it the Rust
    files a commit adds or changes. The commit that laid out the whole code is named in
    `.git-blame-ignore-revs`, which `git blame` passes over once a clone has it enabled
    (`git config blame.ignoreRevsFile .git-blame-ignore-revs`).
*   **No clippy warnings.** `cargo clippy --workspace --all-targets` stays silent; the pre-commit
    hook in `.githooks` refuses a commit of Rust code otherwise, once a clone has it enabled
    (`git config core.hooksPath .githooks`). Where a lint is wrong for a case, say why with
    `#[expect(clippy::…, reason = "…")]` on the item - `expect` rather than `allow`, so that it is
    noticed once the lint no longer fires.
*   **Rules a lint checks.** `[workspace.lints]` in `Cargo.toml` turns on the lints that check
    rules (issue 452): `absolute_paths` ([Imports](#imports), with `absolute-paths-max-segments =
    2` in `clippy.toml`), `unwrap_used` and `expect_used` ([Types](#types)), `print_stdout` and
    `print_stderr` ([Logging](#logging)), `allow_attributes` and
    `allow_attributes_without_reason` (the rule above), `unreachable_pub` (visible only what is
    used from outside, [AGENTS.md](../AGENTS.md#design-principles)), `unused_dependencies`
    ([Crates and interfaces](#crates-and-interfaces)); and `dbg_macro` and `todo`, so that no
    debugging output and no unfinished code is committed. `clippy.toml` allows
    unwrapping and printing in tests; test code outside `#[cfg(test)]` - a `testing` module, a
    suite, the helpers of an integration test - says so at its top with
    `#![expect(clippy::unwrap_used, …, reason = "test code: …")]`. `unreachable_pub` checks only
    part of its rule: it finds a `pub` item its crate's root cannot reach, not one in a public
    module that only its own crate uses, nor a `pub(crate)` item that only its own module uses.
    A trait the crate keeps to itself, over which a public blanket implementation is written -
    `impl<P: InSession> Procedure for P` -, is declared `pub` in a `pub(crate)` module
    (`procedure::in_session`, issue 659): Rust refuses a `pub(crate)` trait there, and outside the
    crate nobody can name it, so nobody implements it; what of the module is used outside is
    re-exported where it is used (`procedure::SessionAt`). That is the one way to keep such a trait
    the crate's - not a sealed trait with exceptions of the lints (issue 607).
*   **Long functions.** `too_many_lines` warns of a function longer than 100 lines. A new function,
    or one that grows past the limit, is split rather than given an `expect`. One that was
    longer before the lint (issue 452), or that rustfmt made longer when it laid out the code
    (issue 490) - or the macro calls in it, broken by hand by its rules once (issue 624) -,
    carries `#[expect(clippy::too_many_lines, reason = "…")]` naming its issue, which
    fires as unfulfilled once the function is shorter, and is then removed: these attributes are
    the list of what is still to be simplified, and it only gets shorter. `cognitive_complexity` is
    not on: it counts what the logging macros expand to, which differs with the features a build
    enables (issue 452).

### What goes where

What is known about the code has three places, each kept by whoever changes what it describes:

*   **The documents in `docs/`** explain what the code does not show by itself: the concepts and
    who owns them; the principles and rules - invariants, orders, who checks what, what is never
    done and why; and how the parts fit together. A type or method is named where a reader needs
    the name to find the code - the name, not what it does in detail. A document says what holds,
    not how it came to be, and is read before every piece of work on its subject, so every line of
    it costs every reader.
*   **Doc comments and module docs** (`///`, `//!`) hold what one type, method or module does in
    detail: its variants and fields, its steps and their order, its errors, its constants. They are
    changed and reviewed with the code they describe.
*   **Issues** hold how something came to be: the options weighed and why one was chosen. A
    document links an issue only where a rule would otherwise look wrong or arbitrary and the issue
    says why - not to record which issue added what.

A change updates the document on its subject where it changes a concept, a rule or how the parts
fit together, and only the doc comments where it changes how something is done. A rule that only a
document states is moved, not dropped, when the document is shortened.

## Imports

A type, trait or function used by name is imported with `use` at the top of the module and written
by its name, not by its path (`impl Scoped for Agent`, not `impl crate::scope::Scoped for
Agent`) - also when adding the import means touching the import block for a single use. What only
one function or block uses - a test above all - may be imported there instead, so that it stands
with what needs it (issue 589).

A path of two segments is written where its first says where something comes from:

*   **A function or macro by its crate or module**, so that the call says where it lives:
    `tokio::spawn(…)`, `serde_json::json!(…)`, or `time::sleep(…)` after `use tokio::time;`.
*   **A type by its module where the module names its kind** - `fmt::Formatter` and
    `fmt::Display` in an implementation of `Display`, `mpsc::Sender` beside `broadcast::Sender`.
*   **Two items of one name in one module** - `secret::USE` and the skills' `access::USE`,
    `sync::Mutex` beside tokio's `Mutex` -: one is written by its module, or renamed on import.
    Where a module needs both `std::fs` and `tokio::fs`, tokio's is `fs` and std's is renamed
    (`use std::fs as std_fs;`); other modules of one name are renamed by where they come from
    the same way.
*   **The derive of `thiserror`**, `#[derive(Debug, thiserror::Error)]`: imported, `Error` would
    stand beside `std::error::Error` and `anyhow::Error`, which many of the same modules use.

A longer path is written only where no import can serve: inside a `macro_rules!`, which expands in
other modules and writes `$crate::…`. `absolute_paths` checks it, with
`absolute-paths-max-segments = 2` (issue 452).

A module begins with its `mod` declarations, then its re-exports (`pub use`), then its private
imports - in a `mod tests` as at the top of a file. The private imports stand in one block, without
blank lines, which rustfmt sorts; the re-exports are a block of their own, set apart by a blank
line, since rustfmt would sort them in among the imports. The imports are not grouped by origin:
rustfmt keeps groups only as they are written, the option that would keep them (`group_imports`)
is unstable, and an import added by a script or by an editor lands in its place only where there
is one block for `cargo fmt` to sort (issue 507).

A function's or a block's imports - a closure's, an `async` block's - stand in one block at its
start, before its first statement; an import after code, in a module, a function or a block, is out
of its place.

`scripts/import-blocks.sh` checks the order and the one block - of a function's imports too -, and
that no import follows code, in every Rust file or in those it is given; the pre-commit hook gives
it the Rust files a commit adds or changes.

## Crates and interfaces

*   **Domain and kernel.** When you change `caelumora-domain`, keep `caelumora-kernel` compatible
    with it.
*   **REST and web UI.** When you change the REST API - its routes in `caelumora-rest-server`, its
    types in `caelumora-rest-api` -, keep `caelumora-web-ui` compatible with it.
*   **Components.** A new component kind is registered in the `ComponentRegistry` - a library's
    through its `LibraryComponents` (issue 516); where it goes and how it is named is described in
    [COMPONENTS.md](COMPONENTS.md).
*   **A new crate.** A crate of the workspace takes `version`, `edition` and `license` from
    `[workspace.package]` in the root `Cargo.toml` (`version.workspace = true`, ...) and its lints
    from `[workspace.lints]` (`[lints] workspace = true`); it states none of them itself. Without
    them it builds as well, but has no license and escapes the lints.
*   **Dependencies.** Every dependency - of another crate of the workspace too - is declared once
    in `[workspace.dependencies]`, with its version, `default-features = false` if any crate needs
    it, and the features every crate using it needs. A crate names it with `workspace = true` and
    adds only its own features and `optional`. A version is raised there, for all crates at once,
    in the update made once a month ([CRATES.md](CRATES.md#keeping-the-dependencies-up-to-date)).
    A crate declares only what it uses, in every build of it: `unused_dependencies`
    (`[workspace.lints.cargo]`, issue 620) fails a build that leaves a dependency unused - a crate
    on both levels makes one that only a feature uses optional, part of that feature.
*   **Stored data.** Stored data need not stay readable: until further notice, old data may be
    deleted. A change to what is stored comes without compatibility code - no `serde` aliases, no
    readers of an older form. Instead, the summary of the change says which stored data has to be
    deleted.

### A module's manager

A manager is the one owner of the lifecycle of a kind - it makes, deletes, restores and purges it:
`AgentManager`, `WorkspaceManager`, `GroupManager`, `ControllerManager`, `UserManager`; of a
lifecycle that is procedures', the `ProjectManager` and the `SessionManager` keep the lifecycles the
procedures carry the change out by (below), and the `ProjectManager` what makes a shared project.
The kind's `Lifecycle<T>` is the manager's tool, and complete: it stores and announces, asks ahead,
guards the holder of the scope, removes what is kept behind (`KeptBehind`) and keeps the companions
in step (issue 639) - and its documents have them follow every change (issue 677); the manager says
only what its kind adds - the document made from its spec with the services of its kind, the rules
of its kind on the verbs, its error type - and orders none of that by hand. What runs is no
manager's: the sessions that run are the `SessionRegister`'s, a register, which makes and deletes
nothing. The manager lives in its module's `manager.rs`, declared `mod manager;` and exported from
`mod.rs` with `pub use manager::XyzManager;`, so that it is imported by its module's path
(`crate::workspace::WorkspaceManager`). `mod.rs` holds the module's description, its error type,
what its parts share, and its exports, so that the manager's methods and tests do not bury them.
Test helpers the module offers to other modules' tests are its `testing.rs` (issue 364). Its error
type makes the store's `NotFound` of an entity of its kind its own `NotFound(id)`, in a
`From<StoreError>` written by hand (`StoreError::not_found`), not derived with `#[from]`, so that a
`?` answers it; a `NotFound` of another kind, or of a lookup by name, stays the store's (issue 638).

Its methods are named by the verbs of the lifecycle, without the kind - the manager names it:
`create`, `delete`, `restore` and `purge` (`AgentManager::delete`; issue 354), as a register's are
for what runs: `start` (`SessionRegister::start`). A lifecycle whose changes hold objects against
each other - a session's, a shared project's - is a procedure's (issue 593): each verb a type named
so in the module `procedure` of the kind (`procedure::session::Open`, `procedure::project::Delete`),
which an entry point makes and the kernel's `ProcedureExecutor` carries out. The procedures carry
the change out themselves, by the `Lifecycle` the manager holds (`ProjectManager::lifecycle`,
`SessionManager::session_lifecycle`), which knows nothing of what holds the objects: that is the
executor's. A holder - a session, a channel, a project - goes with what lies in it, its companions
and what is kept behind it by one cascade (`procedure::holder`), which its procedures carry the
change out by. The manager keeps what makes the kind (`ProjectManager::create`), the register what
runs (`SessionRegister::start`).

The verbs on one entity, found by its id, answer what is not there - or not the caller's to see -
alike: `delete` and `purge` answer `false`, since for whoever wants it gone it is gone (how a REST
handler answers that is in [REST-SERVER.md](REST-SERVER.md#errors)); `restore` fails with the
`NotFound` of its kind, since it needs what it restores. This holds for whoever offers a kind's
lifecycle, a session for its channels too, running or not (`procedure::channel::Delete`) - but for a
channel the caller reached whose mark the store no longer finds, which fails with
`SessionError::ChannelNotFound` so that the compensation of taking it off the session's list runs
(issue 593).

What a caller chooses of a new entity is a `…Spec`, which the method making the entity takes -
`create`, `procedure::session::Create::from_template`, `procedure::channel::Create`,
`procedure::thread::Open` -, in the `spec.rs` of its module and exported from it: `WorkspaceSpec`,
`ProjectSpec`, `AgentSpec`, `GroupSpec`, `SessionSpec`, `ChannelSpec` and `ThreadSpec`. It holds
only what the caller may choose, never what the manager sets (its id, owner, access list, times);
free text as a `String`, validated as the entity is made.
Its required parts are given to its `new`, the others are public fields with their defaults, so that
a new optional part changes no caller:
`WorkspaceSpec { description, ..WorkspaceSpec::new(name, scope, storage) }`. A spec with required
parts has no `Default`; one without has nothing but `Default` (`SessionSpec`).

### Small return values

A function that returns two values, called from a few places close to it - inside its module or
crate, not a public API - returns a tuple, not a type made for it: `TurnUnderWay::give_up`
returns `(answering, abandoned_calls)`, and the caller names the parts where it destructures them.
A type that only bundles a return value is one more name to read and keep. A type is worth it once
the value has a meaning of its own: it gets methods, travels further than its caller, is stored or
serialized, has more than two parts, or its parts have the same type and could be swapped
unnoticed.

One exception: what builds several new documents at once for its one caller to store returns
them as a tuple, also from another crate and with more than two parts - `SessionTemplate::build`
returns the session and its channels. The parts have types of their own, are taken apart at once
and go no further; a type for them would only name the call.

A tuple made on the spot to be taken apart again binds values that belong together: of one kind
in one role (`let (alice, bob) = (UserId::new(), UserId::new());`), the parts of one thing (a
session's id and its channel's), or what is cloned to go into a closure together. It reads as one
statement, so it stays on one line of at most 100 characters, the indentation counted. Values of
different kinds that merely begin at the same place - a usage, a list of notes, a list of pending
questions, each filled on its own - get a `let` each, as does every binding that does not fit on
one line (issue 489). A `let … else` with a tuple on its right matches a pattern; the rule is not
about it.

`scripts/tuple-bindings.sh` checks the length, in every Rust file or in those it is given, in
characters, and on as many lines as rustfmt may spread a binding over; the pre-commit hook gives it
the Rust files a commit adds or changes. Whether values belong together is no script's to judge:
that is the reviewer's, by the list above.

### States are types

Fields that make sense only in certain combinations - two `bool`s of which only three combinations
occur, an `Option` that is set exactly when another field has a certain value - become an `enum`
whose variants hold what belongs to them. A state that cannot be represented needs no check at its
callers, and a `match` over it is checked by the compiler. The same holds for parameters: a `bool`
that switches a function between two behaviours becomes two functions, or an `enum` that names the
behaviours.

### A match is no multiplexer

A `match` that serves as a multiplexer - dispatching by a name or a kind to functions that are
different in themselves, each case calling one of them - is a smell: what belongs to one case lies
in several places (its name, its arm, its description elsewhere), a constant has to hold them
together, and an arm answers a case that cannot come. Whoever writes or meets one weighs giving
each case a type of its own, or a trait the cases implement, so that a case is found as itself and
not matched again: a command is an object (`ChannelCommand`, `TerminalCommand`, issue 583), found by
its set, as a tool is (`Tool`, issue 584), found by the executor among its providers' tools - not a
name its provider matches. A `match` over the variants of a state that handles each in the same
respect ([States are types](#states-are-types)) is no such multiplexer.

### A name is a `Name` where it is looked up

`Name` (`value::name`) is a name that something is found by - compared regardless of case and of
how whitespace runs, checked when it is made. A name is a `Name` where it is looked up as a key:
an entity's (`ScopedName`), and a participant's, which commands name someone by
(`ParticipantView::name`, `command::named_one`). A name only shown - a label in a list, a prompt or
an answer, such as the author of notes (`PublishedNotes::name`) - stays a `String`: a `Name` there
would promise a lookup nobody makes.

### Conditions are made by `Filter`

A condition that a kind offers its callers for their lists is a constructor of `Filter`, in an
`impl Filter<KindField>` beside the fields of its kind - or `impl<F: SharedField> Filter<F>` over
the field trait several kinds share, as `ScopedField` -, named after what meets it:
`Filter::teams()`, `Filter::with_member(actor)`, `Filter::said_by(sender)`. It is never a function
of the entity's type or of a value's: there it reads as a question to the entity or the value, and
hides that a condition is made. A plugin, which cannot add to `Filter` for its own kind, offers its
conditions by an extension trait of its own on `Filter<KindField>`, as it adds its views to `Views`
(see [PLUGINS.md](PLUGINS.md)). A condition composed for one caller stays at the
caller. Since the conditions of every kind share the names of `Filter`, a name says what it is
about (`lying_within`, beside the range of a number, `within`). A predicate that judges one entity
the same way stays with the entity and returns `bool` (`Group::has_member`, `Scope::contains`); the
condition's doc comment names it, and a test holds both together.

One condition is a function of the kind: what of a kind lies in a holder - a session, a channel, a
project - is `LiesIn::lying_in` (issue 639), so that what goes with a holder is found by one
generic call, whatever the kind, and said in one place - by its scope for every kind with one, by a
constructor of `Filter` for a kind whose place is a value of its own (`Filter::in_project`,
`Filter::in_session`).

### Running objects and their entities

A running object - `SessionLoop`, `ChannelLoop`, `ParticipantRuntime` - and the stored entity it
holds (`Session`, `Channel`) share their work by three rules:

*   **The domain derives.** A value derived from an entity is computed in `caelumora-domain` - a
    method of the entity (`Session::effective_time_zone`) or a constructor of the derived type
    (`SessionPrivacy::of(&Session)`) -, a context of an entity in `caelumora-security`
    (`SecurityContext::of_agent`) - never in the kernel, so that the stored document and the
    running object cannot disagree about it.
*   **A running object answers about its own entity, not about the one above.** A loop may have
    getters for attributes of its own entity that callers need often; they return owned values. Its
    snapshot - `channel()`, `session()` - is an `Arc`, not an `arc_swap::Guard` - as is a
    controller's document (`load()`, see [STORAGE.md](STORAGE.md#controllers)): what a caller is
    given it may hand on to a method and hold across an `await`, which a `Guard` should not be
    (each thread has few slots for them), and the interface says nothing of how the loop or the
    controller keeps it.
    Everything else is read from its snapshot. The entity above is reached through the parent -
    `channel.session_loop()` - never through a forwarder such as a `session_privacy()` on the
    channel's loop. What holds when the parent is missing is the caller's to decide.
*   **The actor's runtime is its interface.** The one exception to the rule above: an actor reaches
    its channel through its runtime - the `ParticipantRuntime`, and an agent's actor the
    `ActorRuntime` the kernel serves from it (issue 516). The channel as it stands, its
    classification and attributes are read from the channel's controller, which the runtime holds as
    the session's (issue 374); what only the running channel can answer - its users for the
    questions of a tool call (issue 370) - is asked of the channel; the session's workspace is asked
    of its `WorkspaceController`, reached through the session's loop - for the workspace's writer
    with the session and the channel as their controllers hold them, for its reader as its views
    reached them (`WorkspaceWriter`, `WorkspaceReader`). Both answer `None` or refuse while the
    channel is being built or once it is gone, so that the caller still decides what that means. The
    public API of `ChannelLoop` is the frontends' - and that of a plugin's command carried out for
    its issuer, which reaches the channel as a frontend does (`SessionLoop::channel_for`, the
    sub-agents' commands of issue 690); it acts in a user's name too (`ChannelLoop::user_actor`),
    and is not an actor's. What an actor needs of its channel and does not find on its runtime is
    added there. `ParticipantRuntime::channel_loop` stays the kernel's (`pub(crate)`): for the
    user's and the approver's actors, which act for a person as the frontends do, for the views,
    and for the runtime of an agent's work (`AgentWork`), which answers what the agent's work asks
    of its channel.
*   **A loop gives out what it holds; a manager is given coordinates and properties.** A method
    of a manager or a controller on what lies in a channel takes the channel by its coordinates - an
    id, an `Address<Channel>` - or by its document (`Session`, `Channel`), the properties it needs;
    never by a view, which is a layer of access reached in someone's name, nor by a loop, which is
    where messages are exchanged (`AttachmentManager::create`, `WorkspaceController::files_in`,
    `ArtifactManager::publish`; issue 468). Whoever holds the live documents hands them over - a
    frontend from the loops it opened (`SessionLoop::channel_for`), an actor from its
    runtime - and decided, in reaching them, that the caller reads the channel; the manager
    asks what is its own. A loop does not act on other resources for its callers: it holds no
    forwarder to a workspace or a manager.
*   **One name, one kind of thing.** In the kernel, `channel()` and `session()` return the entity's
    document as it is now; `channel_loop()` and `session_loop()` the running object above; loading
    any stored entity is `load_…` (`ActorRuntime::load_channel_state`). On the interface of the
    agent side - `WorkRuntime`, `Situation` -, which holds no document of the kernel, `channel` and
    `session` are the readers of the entity, in the name of a piece of work (`ChannelReader`,
    `SessionReader`, issue 516).
*   **Found by id, by name, for someone.** What a running object holds is found by its id under the
    plain name of what it is (`SessionLoop::channel(id)`, `ChannelLoop::actor(id)`), by its name
    with `_named` (`SessionLoop::channel_named`, `ChannelLoop::agents_named_in`), and in someone's
    name - who may reach it, asked - with `_for` (`SessionLoop::channel_for(context, id)`); never
    `_by_id` or `_by_name` (issue 354).

### Services are held, not fetched

A type takes the services it works with - the `AccessPolicy`, the stores, the event bus, the
`ComponentRegistry` - when it is made, and keeps them as fields:

*   **Constructor injection.** `new` takes the services, or takes them once from the kernel or the
    runtime it is given, and stores them as `Arc<dyn Trait>`: `dyn`, since the policy and the stores
    are chosen at run time, and `Arc`, since the type lives in a task. No service is fetched again
    through the kernel at every use, and none sits in a global (`static`, `OnceLock`), which would
    hide the dependency and tie every test to one instance. The services never change while the
    process runs, so a held one cannot go stale.
*   **What it holds says what it needs.** A type holds the services it uses, not the kernel that
    reaches all of them. Several services that go together travel as a small context holding exactly
    those - `ComponentContext`, `Views` - never as one that holds everything again. A scoped runtime
    such as `ParticipantRuntime` is such a context; it does not hand out the `Kernel` behind it, so
    that its users cannot reach past it (issue 359). A procedure is the exception: it holds only
    what it was asked for and is handed the `Kernel` as it is carried out (issue 593) - one action
    across objects, whose services are those the kernel has; what it records to undo holds what
    that undo touches, not the kernel - but for an undo that is itself such an action: a session
    not made, deleted and purged as a whole, holds the kernel, as the procedures it repeats are
    handed it (`procedure::session::record_creation`).
*   **The policies travel as a pair.** A type that asks both the `AccessPolicy` and the
    `ConfidentialityPolicy` holds them as one `Policies` (`caelumora-security`) and is made with
    `&Policies`, as a manager is made with `&EntityStores`, and a function that asks both takes
    `&Policies` (`may_reach`, `channel_reading`); who hands them out lends `policies()` beside
    `access_policy()` and `confidentiality()` for whoever asks one. A component of the kernel is the
    exception: it takes each policy as a service of its own from its `ComponentContext`, where the
    services are found by their type; one of a library holds none (issue 516).
*   **No threading next to the owner.** A service is not passed into a function beside the object
    that already holds it; the function becomes a method of that object, or takes the object.
*   **Accessors lend.** An accessor returns `&Arc<dyn …>` or `&dyn …`; whoever keeps the service
    clones it, with `Arc::clone` (see below).
*   **One step to ask.** A check reads as the question it is -
    `views.access_policy().may::<Agent>(views.context(), Verb::Custom(&APPROVE), …)` - not as a
    walk through the kernel. A
    type that is asked often in someone's name holds that name with the services, as `Views` holds
    its viewer.

### Cloning shared pointers

An `Arc` (or `Rc`) is cloned with `Arc::clone(&value)`, not `value.clone()`: the call says that
only a reference count goes up, where `.clone()` reads the same as a deep copy of a `Vec` or a
`String` - the convention of the Rust book, and what clippy's `clone_on_ref_ptr` asks for, which the
workspace turns on (`[workspace.lints.clippy]` in `Cargo.toml`). Where an
accessor lends `&Arc<…>`, it is `Arc::clone(runtime.access_policy())`. A clone is made only
where an owner is needed - a field, a task, a value moved elsewhere; a call that only uses the
value borrows it. An `Arc<Concrete>` that becomes an `Arc<dyn Trait>` where it is passed names its
type, `Arc::<MemoryStore>::clone(&store)`, since the type cannot be inferred from the place it goes.

## Error handling

Errors carry what failed, and only what may be shown goes to users.

### Types

*   Use `anyhow::Result` for general application logic, especially in the kernel, where diverse
    error types are aggregated: code that gathers errors and passes them on, within an act or
    at the top of a task - not at the boundary to implementations of others.
*   Use `thiserror` for domain-specific error types, as in `caelumora-domain`.
*   A method of a trait answers a specific error type, never `anyhow`: who implements it is not
    fixed - a module of the kernel today, a plugin tomorrow -, and its caller has to tell its errors
    apart. The type is the contract: what the caller can distinguish - what may be shown, a refusal,
    a store's error -, and the compiler makes every implementation translate into it. Context that
    `anyhow` attaches with `.context(…)` becomes a variant of the type (`ContextError::Component`).
    For a plugin, the type is one of the kernel's (see
    [PLUGINS.md](PLUGINS.md#errors-a-plugin-answers-the-kernel-in-the-kernels-types)). The
    exceptions are named, so that "its caller only logs it" is no excuse for the next one: traits
    whose only caller is the top of the program or of a task and logs the error whole -
    `Plugin::register`, `Library::register`, `SeedSection::seed` and `Actor::run` -, and
    `LibraryBuilder`, whose only caller is `Library::register` (issue 516).
*   Avoid `unwrap()` and `expect()` in production code. Use `?` or handle the error explicitly.

### Messages name what failed

*   An error caused by configuration names the component id (and kind) and the parameter.
    `ComponentError::Build` wraps every failure of a component graph with the component's id and
    kind.
*   An error caused by a remote system names the endpoint, without credentials, query or fragment
    (`caelumora_domain::remote::redact_endpoint`), and the chain of its causes (the kernel's
    `caelumora_api::error::describe_chain`; for a failed request without the URL `reqwest` writes
    into it, `describe_request_error`). `ModelError` names the endpoint, the model and the backend's
    own explanation (`Connection`, `Rejected`, `Backend`, `InvalidResponse`).
*   Messages never contain secret values or file paths, because they may be shown to users. The
    one exception are the errors of reading the configuration at startup - the configuration file,
    the seed files (`caelumora_kernel::seed`), the files of the prompt variants and workflows -:
    only the operator who starts the program sees them, and of several files the one that failed
    is not found without its path. Secret values stay out of them as well.

### What users see

What users may see is decided by whoever defines an error type, in one function each: the API's
types in `caelumora_api::error::user_message_with`, the kernel's own besides in
`caelumora_kernel::error::user_message`, the types of the agents' logic - the errors of its facets -
in `caelumora_agents::error::user_message` (issues 370, 516). Each looks through an error chain for
a domain error written to be read and returns its message; the kernel's and the agents' ask their
own judgement first and the API's for the rest, in one walk
(`caelumora_api::error::user_message_with`), so that the outermost error that may be shown is shown.
Anything else stays in the log. A program judges its own types the same way, in one function: the
terminal its `SessionsError` in `error_printed` of `caelumora-tui`, before the kernel's
`user_message` for the rest (issue 570).

A new error type meant for users must meet the rules above and be added to the function of whoever
defines it. A plugin's error type is never added there: where the plugin answers the kernel or the
agents' logic, it answers in a type of theirs (see
[PLUGINS.md](PLUGINS.md#errors-a-plugin-answers-the-kernel-in-the-kernels-types)).

### Rolling back

An act that stored something and then fails part of the way is rolled back: what it stored is
set back to how it was before - in the kernel's name, since the act was permitted -, and its
caller gets the error. A procedure records how to undo each step in its `Compensation`, which the
executor undoes, the last first, once a later step fails (`procedure::session::Create`, issue
593); a part of a procedure that is kept or undone as a whole, whatever becomes of the rest, is
carried out with a compensation of its own (`compensation::all_or_nothing`), as a building block's
change of several steps is - a lifecycle's with its companions (issue 639). Elsewhere, a step that
does so is named `roll_back_…` after what it rolls back (`AttachmentManager::roll_back_content`).
It is no transaction: what cannot be set back is logged and stays (issue 354). One exception: who
is let go from a session stays let go when one of its channels fails to let them go, since taking
them out of the others ended their turns or recorded their leaves - asking again finishes it (see
[CHANNELS.md](CHANNELS.md#letting-someone-go-from-the-session)).

### Errors in a turn end the turn, not the agent

If an error occurs while an `AgentActor` is in a turn - an unreachable model, a fail-closed
component, a failing tool executor - the agent logs it, discards the turn's unfinished work, emits
`ActorEvent::TurnGivenUp` with `GivenUpReason::Failed { message }` and returns to `Idle`. A step
of a turn ends with its error (`StepEnd::Failed`), which its machine decides on; don't let a
turn-time error escape the actor's run.

Moderators forward `TurnGivenUp` to the users, whose actors pass it on to the UI. The failure's
message is not given to a model: what it is told of a turn given up is a fixed text of the kernel's,
with the reason. What a model is told of a failed tool call is the `ToolExecutor`'s (see
[TOOLS.md](TOOLS.md#results)).

### REST errors

REST handlers return `Result<_, crate::error::ApiError>`. Never map an error to a bare status code;
the server answers every error with problem details, as described in
[REST-SERVER.md](REST-SERVER.md#errors).

*   Pass an error on with `?`: it answers itself. An error type that reaches a handler implements
    `From<…> for ApiError`, answering each of its variants with a status and a code; a new variant
    gets its answer there, not in the handlers.
*   An error that means a refusal carries the `Refused` that `Enforcement::require` hands over as
    its `#[source]` - never `#[error(transparent)]` directly around it, which would hide it from
    the chain. The one exception is the refusal a plugin answers in the kernel's types as a text,
    without the rule (`CommandError::PermissionDenied`, see
    [REST-SERVER.md](REST-SERVER.md#errors)).
*   Use `ApiError::internal` for server errors: it logs the full chain and discloses only what
    `user_message` allows.
*   Use the `Json`, `Path` and `Query` extractors from `crate::error`, so that malformed requests
    get problem details too.

## Asynchronous programming

*   Caelumora makes heavy use of `async`/`await`.
*   Prefer `tokio` for async primitives (`Mutex`, `RwLock`, `mpsc`, ...).
*   No `arc_swap::Guard` is held across an `await` - bound to a name, or as a temporary of a
    `match` or a `for` that awaits: what is kept on is taken as an `Arc` first (`….load_full()`), or
    the value needed read out of it. Clippy checks a guard held by itself
    (`await_holding_invalid_type`, set in `clippy.toml`, issue 659) - not one inside an `Option` or
    a tuple, which this rule forbids all the same.
*   Traits with async methods use `#[async_trait]` if they need to be object-safe, or if the
    surrounding code already uses it. Many internal traits use `BoxStream` for streaming responses.

## Logging

### Setup

*   Every crate logs through `tracing` (`tracing::{debug, info, warn, error, trace}`), never through
    `log` or `println!`. Records from dependencies that still use `log` are forwarded into
    `tracing`.
*   No crate but the programs installs a subscriber. The programs install it with
    `caelumora_logging::init`; `caelumora-logging` is the one place of the setup and the only crate
    that depends on `tracing-subscriber` (issue 330).
*   `RUST_LOG` selects the records; the configuration's `logging` section sets the format (`text`,
    the default, or `json`) and an optional file (see [CONFIGURATION.md](CONFIGURATION.md)). The
    REST server logs to stderr, the TUI to `tui.log` of its state directory, so that log lines do
    not break its prompt.

### Levels

*   `error!` only for failures that abort an act.
*   `warn!` for degraded but continuing service: an MCP server that failed discovery, a queue that
    dropped an event.
*   `info!` for lifecycle transitions: a channel or actor starting or stopping, a session created.
*   `debug!` for per-event detail. Anything that happens once per message or per read or write of a
    store is `debug!` at most; once per streamed chunk is `trace!`.

### Content

*   Message text, prompts and tool arguments only at `trace!`.
*   At `debug!` and above, log ids, event kinds (`ActorEvent::kind`, `Envelope::describe`) and
    sizes.
*   Credentials, tokens and cookies are never logged, at any level.

### Correlation

A message crosses several tasks - REST handler, `UserActor`, `ChannelLoop`, moderator,
`AgentActor` - connected by channels, so `tracing`'s span nesting alone cannot follow it. The ids of
its `EventContext` can. Ids therefore belong on spans, not repeated in messages.

Every span that works on an envelope carries the ids as fields named after the `EventContext`
fields: `span_id`, `event_id`, `correlation_id` and `span_depth`. There are three kinds of span:

*   **`request`** - one REST request, with `method`, `uri`, `request_id`, the authenticated
    `user_id`, and the `span_id` of the envelopes the request started.
*   **`envelope`** - handling one envelope in the `ChannelLoop` or an idle agent
    (`caelumora_api::logging::envelope_span`), with session, channel, sender and event kind.
*   **`turn`** - one iteration of an agent's cognitive cycle, with agent and state and the ids of
    the turn's `EventContext`. An idle or sleeping agent runs in an `agent` span instead.

Searching the log for one `span_id` therefore finds the request, the routing and the agent's turn
that answered it.

## Testing

A test uses what the code offers its callers. One that needs an internal - a field or method made
visible for it, beyond what the `testing` modules and the blocks for tests below offer - says that
a cut is wrong: it is a [finding](../AGENTS.md#findings), and the visibility is not widened for it.

### Unit tests

*   **Placement:** in a `mod tests` block at the bottom of the file, guarded by `#[cfg(test)]`.
*   **Shared fixtures:** what the tests of several files use lives in a `testing` module of the
    module it builds, e.g. `session::testing` - a free function no less than a type, never loose in
    `lib.rs` or beside the code (issue 567). It is private, `#[cfg(test)] mod testing` with
    `pub(super)` items, while the tests of its parent module and of the modules within it use it
    (`routes::testing` of the REST server, the `testing` of a tool's crate); `#[cfg(test)]
    pub(crate)` while other modules of the crate do; `#[cfg(any(test, feature = "test-support"))]
    pub` once the tests of another crate do (`channel::testing`, `session::testing`,
    `workspace::testing`, `component::testing`, issue 370), inline in its module's file
    (`question::testing`) or as its `testing.rs`. The tests of the actors in a running channel live
    in `channel/tests/` of the kernel, those of the agents in `channel_tests/` of
    `caelumora-agents`.
*   **What a type offers tests:** a method or constructor only tests use stands apart from the
    type's own API, in an `impl` block of its own, guarded as a `testing` module is (`#[cfg(test)]`,
    or `#[cfg(any(test, feature = "test-support"))]` once another crate's tests use it), whose doc
    comment says what the tests do with the type past its own API (issue 567). The block lies in
    the nearest `testing` module above the type that reaches what the method needs, the crate's
    own included (`impl ChannelLoop` in `channel::testing`, with `actor_of`; `impl Turn` in
    `caelumora_agents::testing`); only where none does, beside the type, after its own `impl`
    (`EventSubscription`, `UserActor`). No single method of the type's own `impl` is guarded for
    tests: who reads the type sees its API apart from what only tests are given, and nothing widens
    it outside the guard.
*   **Documents in tests:** a test that needs a document of the domain starts from what the
    `testing` module of its kind makes - `make_personality`, `make_session`, `make_user`,
    `make_template`, `make_channel`, `make_message` - and writes beside it only what it differs in
    (`Personality { kind, ..make_personality("remote") }`), so that a new field of the kind changes
    one place and every test says what is particular about its document. A message with any field
    set starts from `make_message` and writes what it differs in - `content: None` and its role
    included, where they differ (`Message { content: None, attachments, ..make_message(id) }`);
    only a message without anything in it is `Message::new(classification)`, the empty message the
    domain makes, as a scripted agent's silent answer is. What stands in for an actor or a model
    in a test - `testing::ScriptedAgents`, a test model - builds its messages as the one it stands
    in for does; what a test hands it to answer with is a document like any other
    (`testing::saying`). What a test records in a
    history by hand happens in a context it names: `actor::testing::context_in` - its channel's
    line, in a session of its own -, or `EventContext::new` where it knows the session; never
    `EventContext::default()`, whose thread is the line of no channel, so that a reader of the
    line finds nothing of it (issue 599). These modules are the domain's, so that its own tests
    reach them too; what stores documents in `EntityStores` and needs nothing of the kernel -
    `stored_agent`, `record_users` - is the stores'
    (`caelumora_store::testing`), and the policies a test opens them by are
    `caelumora_security::testing`'s. The kernel's `testing` modules build what runs and stores - a
    kernel, a running or a stored session.
*   **A kernel in tests:** a test builds its kernel with `testing::TestKernel` (issue 375), whose
    parts all have defaults - a new memory store, no policy, the default rules, the default
    configuration, the kernel's component kinds with a model that is not to be asked
    (`with_unasked_language_model`) and agents that answer "ok" - and names only those it differs
    in: `TestKernel { libraries: vec![&AgentsLibrary], ..Default::default() }.build()`, or
    `try_build()` for a test of what refuses to be built. Nobody else calls `KernelBuilder::new` in
    a test but the program's own (`caelumora-app`), which builds the kernel as the program does, so
    that a change to it is a change to one place, and what a test differs in is what it names; a
    test of building from a configuration goes through `KernelBuilder::from_config`, as the programs
    do. `session::testing::test_kernel()` and `owned_kernel(rules)` are the two kernels most tests
    share.
*   **Sessions in tests:** a test that needs a session makes it as the kernel does - running, with
    `Kernel::create_session` (`session::testing::create`, `World::session_of`); stored and not
    started, with `session::testing::persist` -: the session with the groups of its participants, a
    project of its own and its channels (issues 471, 486). Its document, by the rule above, comes
    from the domain's `session::testing::make_session`: a user's session, as a template builds one.
    `bare_session` of the same module is the system's session that holds nothing but its id; a test
    starts from it where the session is nobody's in particular - in the tests of the stores, whose
    subject the document is, and of what the domain derives from a session's fields -, and where it
    stores a session's document alone - a controller's, a step of `create_from_template` -, which
    says why where it makes or stores it. Outside `caelumora-kernel`, a session is started by the
    kernel's helpers alone (`Kernel::create_session`, `open_session`): `SessionLoop::new` and the
    `SessionRegister` are the crate's.
*   **Agents in the kernel's tests:** a test of what a channel, a session or the views do with an
    agent among their participants runs a scripted agent (`testing::ScriptedAgents`, issue 370),
    which begins, ends or hangs in its answers as told; a test of what an agent does runs the
    agents' library, in `caelumora-agents`. A test that puts an actor straight into a channel or
    before a moderator - whom it finds, wakes or cancels, whoever the actor is - puts a
    `testing::StandIn` there, which does nothing (issue 372). No other test implements `Actor`,
    except one that needs what no actor of the kernel can do, such as sending envelopes in another's
    name - and then names the actor so.
*   **Async tests:** use `#[tokio::test]` for tests involving async code.
*   **Naming:** use descriptive names, e.g.
    `an_answer_is_its_whole_messages_and_what_was_being_written`.
*   **Assertions:** use `assert!`, `assert_eq!` and `expect()` with descriptive messages.

### Integration tests

Integration tests go into the `tests/` directory of the relevant crate, or into `examples/` if they
serve as documentation.
