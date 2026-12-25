# Coding Guidelines

How code is written in Caelumora: comments, imports, types, errors, logging and tests. Rules of one
subject live with it: permission checks in [SECURITY.md](SECURITY.md), components in
[COMPONENTS.md](COMPONENTS.md). The principles of design are in
[AGENTS.md](../AGENTS.md#design-principles).

## Rules for every change

The rules most often missed. Every change is checked against them, one by one, before it is
reported.

*   What a tool checks passes: rustfmt, clippy, the scripts of the pre-commit hook
    ([Checked by tools](#checked-by-tools)).
*   Comments say what holds: no issue numbers, no history, no callers
    ([Comments and documentation](#comments-and-documentation)).
*   Every module begins with `//!` whose first sentence names its one responsibility, in two lines
    of `//!` at most ([Module docs](#comments-and-documentation)).
*   Doc comments: first sentence standing alone, then only what the signature does not say.
*   No `unwrap()` or `expect()` in production code.
*   A trait method answers a specific error type, never `anyhow`, but for the few named in
    [Types](#types).
*   An error in a turn ends the turn (`StepEnd::Failed`), not the agent.
*   Error messages name what failed and hold no secret and no file path, but those of reading the
    configuration at startup.
*   Log through `tracing`; message content only at `trace!`; credentials never.
*   REST handlers return `Result<_, ApiError>`, never a bare status; keep `caelumora-web-ui`
    compatible with the REST API.
*   A type holds the services it uses, taken when it is made
    ([Services are held](#services-are-held-not-fetched)).
*   A pure access question is `AccessQuestions::may` with a verb; an act checks its own permission
    by `Enforcement::require` before asking anything of others; a frontend never asks the
    `AccessPolicy` (see [SECURITY.md](SECURITY.md)). A plugin with a kind asks about it by `may`,
    gives it an `EntityView`, extends `Views` by a trait of its own, and adds nothing about its kind
    to the kernel ([PLUGINS.md](PLUGINS.md)).
*   A plugin of the agent side links nothing that decides: not the kernel, `caelumora-security` or
    `caelumora-store` (`scripts/check-crate-links.sh`). It asks through `ActorRuntime`,
    `WorkRuntime`, `Situation` and `Turn`, and reads through the readers.
*   A new act in someone's name, or a change of what an act asks, comes with its test in the
    security suite (`caelumora-kernel/tests/security_suite.rs`, an agent's in the
    `tests/security_suite.rs` of its kind's crate; a plugin's in its own tests in the suite's world,
    [SECURITY.md](SECURITY.md#the-security-suite)).
*   A test uses what the code offers its callers; what only tests use stands in a `testing`
    module or a guarded `impl` block ([Testing](#testing)).
*   A change of what is stored comes without compatibility code; the summary says which stored
    data to delete.
*   A condition for lists is a constructor of `Filter`, not a function of the entity's type
    ([Conditions](#conditions-are-made-by-filter)).
*   A method of a manager or a controller takes a channel by coordinates or document, never by a
    view or a loop ([Running objects](#running-objects-and-their-entities)).
*   A structural change that has to hold the objects a `Key` names against other such changes is
    a procedure ([ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers)).

## Checked by tools

The pre-commit hook in `.githooks` runs these on what a commit changes, once a clone has it
(`git config core.hooksPath .githooks`). Their messages say what is wrong; nothing here is checked
by hand or with another tool.

| Rule | Tool |
|---|---|
| Code is laid out by rustfmt (`rustfmt.toml`) | `cargo fmt --all --check` |
| Code within 100 characters, also what rustfmt leaves as written | `scripts/check-code-width.sh` |
| Prose in comments and Markdown within 100 characters, no line of it starting with a dash | `scripts/check-wrapping.sh` |
| A module's first sentence in two lines of `//!`, where a change edits its first paragraph | `scripts/check-module-docs.sh` |
| Imports: one block after `mod` and `pub use`, none after code | `scripts/check-import-blocks.sh` |
| A tuple binding on one line of at most 100 characters | `scripts/check-tuple-bindings.sh` |
| What a crate may link by its trust | `scripts/check-crate-links.sh` |
| No issue number in a comment a change adds | `scripts/check-comment-issues.sh` |
| No dash set off by spaces, em or en dash, that a change brings into prose outside `issues/` | `scripts/check-asides.sh` |
| No method or field a change adds with a reach of its own | `scripts/check-member-visibility.sh` |
| The public API of what the agent side is given, as its snapshots say | `scripts/check-public-api.sh` |
| The rulebook within its budget | `scripts/check-rules-size.sh` |
| The graph of the crates in CRATES.md as the manifests say | `scripts/gen-crate-graph.sh --check` |
| Every document of `docs/` linked from AGENTS.md, *Documentation* | `scripts/check-documents.sh` |
| The types and sections GLOSSARY.md names exist | `scripts/check-glossary.sh` |
| Clippy silent, with the lints of `[workspace.lints]` and `clippy.toml` | `cargo clippy --workspace --all-targets` |

`scripts/list-large-types.sh` lists the types over about 25 methods that a change touches; it
informs the review and refuses nothing.

The lints check: paths of at most two segments (`absolute_paths`), no `unwrap`/`expect` outside
tests, no `println!`/`eprintln!`, no `dbg!`, no `todo!`, `Arc::clone` (`clone_on_ref_ptr`),
`expect` with a reason instead of `allow`, no unused dependency, no function over 100 lines
(`too_many_lines`).

What no tool checks:

*   **Macros rustfmt cannot parse** (`matches!` with a guard, `context!`, `tokio::select!`,
    `stream!`, our `macro_rules!`) and statements around a string literal it cannot fit are
    broken by hand as rustfmt would: arguments on lines of their own once they do not fit, a guard
    on the next line one level in. In `let f = |e| { matches!(…) }` break the `matches!` inside
    the block, since rustfmt removes the block and joins the line.
*   **A lint that is wrong for a case** gets `#[expect(clippy::…, reason = "…")]` on the item.
*   **Test code outside `#[cfg(test)]`** (a `testing` module, a suite, helpers of an integration
    test) says so at its top: `#![expect(clippy::unwrap_used, …, reason = "test code: …")]`.
*   **A long function** is split, not given an `expect`. Functions longer before the lint carry
    `#[expect(clippy::too_many_lines, reason = "…")]` naming what is to be simplified; the list
    only gets shorter.
*   **An item's `pub`** says it is the crate's API; no lint holds it, since a member's `pub` is its
    type's ([Visibility](#visibility)).
*   **A crate-private trait named in the implementation of a public trait** (`InSession`, in the
    `Procedure` that `procedure_in_session!` implements) is declared `pub` in a `pub(crate)`
    module, and what of it is used outside is re-exported where it is used
    (`session::procedure::SessionAt`); not as a sealed trait with exceptions of the lints.
*   **Whether the values of a tuple binding belong together** is the reviewer's to judge
    ([Small return values](#small-return-values)).

## Comments and documentation

*   **Say what holds.** Comments and doc comments state what the code is and does. No issue
    numbers, no history ("was", "no longer", "now"), no callers ("used by …"), no use case. A
    reason is given where the code would look wrong without it, as the reason itself. History
    belongs to issues and git.
*   **Doc comments** (`///`) on public items. The first sentence says what it is or does and stands
    alone. Then only what the signature does not say: preconditions, invariants, order, errors
    (`# Errors`). A parameter or return value only where its name and type do not say it.
*   **Plain sentences.** One statement per sentence, main clause first. No asides between dashes: no
    dash set off by spaces, em or en dash; a list instead of a chain of semicolons. A doc comment
    longer than its code is a sign the concept is not clear.
*   **Module docs** (`//!`): the first sentence names the module's one responsibility, without "and
    also"; details follow. It is the module's line in [MODULES.md](MODULES.md), which is searched to
    find where something lies. So the first sentence stands alone, says the concept in the words the
    documents use for it, names the module's main type if it has one, and fits in two lines of
    `//!`. A change after which it no longer holds is a [finding](../AGENTS.md#findings). A module
    without such a sentence gets it when its content changes anyway; a mechanical change across many
    modules does not count. A change of the first paragraph, a mechanical one too, keeps it in two
    lines (`scripts/check-module-docs.sh`).
*   **Plain comments** (`//`) say why, where the code does not show it.
*   **Wrapping:** prose in comments (Rust, TypeScript, scripts, TOML) and in Markdown (`docs/`,
    `issues/`, `AGENTS.md`, `.claude/agents/`) wraps at 100 characters. Headings, table rows, code
    blocks, field lines (`**Status:**`) and links that do not fit stay on one line; a link or a code
    span is not broken. No line of prose starts with a dash: rustdoc and Markdown read it as a list
    item. Wrap so that the dash ends the line before. Older comments are rewrapped when they are
    changed anyway.

### What goes where

*   **`docs/`** explains what the code does not show: concepts and their owners, rules
    (invariants, orders, who checks what, what is never done and why), how the parts fit. It names
    a type where a reader needs the name to find the code. It says what holds, not how it came to
    be, and links an issue only where a rule would otherwise look arbitrary.
*   **Doc comments and module docs** hold the detail of one item: variants, fields, steps and
    their order, errors, constants. They change with the code.
*   **Issues** hold how something came to be: the options and why one was chosen.

A change updates the subject's document where it changes a concept, a rule or how the parts fit;
otherwise only the doc comments.

## Imports

What is used by name is imported with `use` and written by its name (`impl Scoped for Agent`).
What only one function or block uses may be imported there, at its start. A path of two segments
is written where its first says where something comes from:

*   a function or macro by its crate or module: `tokio::spawn`, `serde_json::json!`,
    `time::sleep` after `use tokio::time;`;
*   a type by a module that names its kind: `fmt::Formatter`, `mpsc::Sender` beside
    `broadcast::Sender`;
*   two items of one name: one by its module, or renamed on import by where it comes from
    (`use std::fs as std_fs;` beside tokio's `fs`);
*   `#[derive(Debug, thiserror::Error)]`.

A longer path only where no import can serve: `$crate::…` in a `macro_rules!`. A module begins with
its `mod` declarations, then its re-exports (`pub use`) as a block of their own, then its private
imports as one block that rustfmt sorts; imports are not grouped by origin.

## Crates and interfaces

*   **Compatibility inside the workspace:** a change of `caelumora-domain` keeps the kernel
    compatible; a change of the REST API keeps `caelumora-web-ui` compatible.
*   **Components:** a new kind is registered in the `ComponentRegistry`, a plugin's through a
    `ComponentRegistration` ([COMPONENTS.md](COMPONENTS.md)).
*   **A new crate** takes `version`, `edition` and `license` from `[workspace.package]` and its
    lints from `[workspace.lints]` (`[lints] workspace = true`).
*   **Dependencies** are declared once in `[workspace.dependencies]` with version,
    `default-features = false` if any crate needs it, and the features all users need; a crate
    adds only its own features and `optional`. Versions are raised once a month
    ([CRATES.md](CRATES.md#keeping-the-dependencies-up-to-date)). A dependency only a feature uses
    is optional, part of that feature.
*   **Stored data** need not stay readable for now: no `serde` aliases, no readers of old forms.

### Visibility

A type is the unit of its interface, as a class is:

*   **An item** of a module (type, trait, function, constant) carries its reach: `pub` for the
    crate's API, else `pub(crate)`, `pub(super)` or private.
*   **A member** (method, field) is `pub`, its type's interface as far as the type reaches, or
    private; never a reach of its own. A method one caller elsewhere needs is part of the
    interface, and named as such, or its work is the owner's.
*   **A type's `impl` stays in its module**, since what is private is private to the module; a part
    is a type of its own. A trait implemented for it only where its parameters are of a trait of
    another module stays with that trait. Exceptions: the conditions of `Filter` beside each kind's
    fields, and a type's testing block.
*   **Types in one module see each other's private parts:** a type with invariants of its own has
    a module of its own.
*   **Configured, then used:** a value is configured by its maker, in its constructor or by a
    consuming `with_…`, before it is handed out, and is not changed in place once handed out. A new
    value made of it (`SecurityContext::with_roles`) is no change: the one handed out stays as made.
    So with building: what builds is done before what it built is used, and a runtime holds no
    builder; what is to be built while others run is built by a factory (`AgentBuilder`).
*   **What the agent side is given** (`caelumora-api`, `caelumora-factory`, `caelumora-microkernel`,
    a subject's `-domain`) is kept in a snapshot of its public API: a change of it is a change of
    the grants, made with `scripts/check-public-api.sh --update` and reviewed as such. The script
    needs a nightly toolchain and `cargo-public-api`.

### A module's manager

What a manager and a `Lifecycle` are is in
[ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers). In code:

*   The manager lives in its module's `manager.rs`, exported from `mod.rs`
    (`pub use manager::XyzManager;`). `mod.rs` holds the module docs, the error type, what the
    parts share and the exports; test helpers for other modules are its `testing.rs`.
*   Its methods are the verbs of the lifecycle without the kind: `create`, `delete`, `restore`,
    `purge`; a register's are `start`, `stop`. A verb that is a procedure is a type in the kind's
    module `procedure` (`session::procedure::Open`). `controller` hands out the kind's controller.
*   Its error type makes the store's `NotFound` of its kind its own `NotFound(id)`, in a
    `From<StoreError>` written by hand (`StoreError::not_found`); a `NotFound` of another kind or of
    a lookup by name stays the store's.
*   A verb on one entity found by id answers alike what is missing and what the caller may not
    see: `delete` and `purge` answer `false`, `restore` fails with `NotFound`. This holds for
    whoever offers a kind's lifecycle, a session for its channels too. One exception: a
    channel the caller reached whose mark the store no longer finds fails with
    `SessionError::ChannelNotFound`, so that taking it off the session's list is undone.
*   What a caller chooses of a new entity is a `…Spec` in the module's `spec.rs`: only what the
    caller may choose (never id, owner, access list, times), free text as `String` validated on
    making. Required parts go to `new`, the others are public fields with defaults, so a new
    optional part changes no caller: `WorkspaceSpec { description, ..WorkspaceSpec::new(…) }`. A
    spec with required parts has no `Default`; one without has only `Default`.

### Small return values

A function called from a few places in its module or crate (not a public API) that returns two
values returns a tuple, which the
caller names as it destructures it. A type for it is worth it once the value has a meaning of its
own: methods, travels further, stored or serialized, more than two parts, or parts of one type that
could be swapped. Exception: what builds several new documents for its one caller to store returns
them as a tuple (`SessionTemplate::build`).

A tuple made on the spot binds values that belong together: of one kind in one role
(`let (alice, bob) = …`), parts of one thing, or what is cloned into a closure together. Values
that merely begin at the same place get a `let` each.

### States are types

Fields valid only in some combinations become an `enum` whose variants hold what belongs to them.
A `bool` that switches a function between two behaviours becomes two functions or an `enum`.

### A match is no multiplexer

A `match` that dispatches by a name or a kind to functions different in themselves spreads one case
over several places. Whoever meets one weighs making each case a type or a trait
implementation, found as itself: a
command is an object (`ChannelCommand`, `TerminalCommand`), as a tool is (`Tool`). A `match` that
handles every variant of a state in the same respect is no multiplexer.

### A name is a `Name` where it is looked up

`Name` (`value::name`) compares regardless of case and whitespace and is checked when made. A name
used as a key is a `Name` (`ScopedName`, `ParticipantView::name`); a name only shown stays a
`String`.

### Conditions are made by `Filter`

A condition a kind offers for lists is a constructor of `Filter` beside its fields (`impl
Filter<KindField>`, or `impl<F: SharedField> Filter<F>` for a shared field trait), named after what
meets it: `Filter::with_member(actor)`, `Filter::said_by(sender)`. Never a function of the entity's
type or of a value's. Since all kinds share `Filter`'s names, a name says what it is about
(`lying_within` beside `within`). A plugin offers its conditions by an extension trait on
`Filter<KindField>`. A condition composed for one caller stays at the caller. A predicate on one
entity stays with the entity and returns `bool` (`Group::has_member`); the condition's doc names it
and a test holds both together. The one condition that is a function of the kind is what lies in a
holder (`Holding::lying_in`), so that the cascade of a holder finds it generically.

### Running objects and their entities

A running object (`SessionLoop`, `ChannelLoop`, `ParticipantRuntime`) and the entity it holds
(`Session`, `Channel`) share their work so:

*   **The domain derives.** A value derived from an entity is computed in the domain (a method,
    `Session::effective_time_zone`, or a constructor, `SessionPrivacy::of`), a context in
    `caelumora-security` (`SecurityContext::of_agent`); never in the kernel.
*   **A loop answers about its own entity.** Its snapshot (`channel()`, `session()`) is an `Arc`,
    as a controller's `load()` is. Getters only for attributes callers need often, returning owned
    values; everything else is read from the snapshot. The entity above is reached through the
    parent (`channel.session_loop()`), never through a forwarder; what holds when the parent is
    missing is the caller's to decide.
*   **An actor reaches its channel through its runtime** (`ParticipantRuntime`; an agent's
    `ActorRuntime`), which reads the channel from its controller and asks the running channel only
    what only it can answer. It answers `None` or refuses while the channel is built or gone. What
    an actor needs and does not find there is added to the runtime. `ChannelLoop`'s public API is
    the frontends', and a plugin command's acting for its issuer; `ParticipantRuntime::channel_loop`
    stays `pub(crate)`.
*   **Managers take coordinates.** A method of a manager or a controller takes a channel by its
    coordinates (an id, an `Address<Channel>`) or its document, never by a view or a loop. Whoever
    holds the live documents hands them over, and decided in reaching them that the caller reads
    the channel; the manager asks what is its own. A loop acts on no other resource for its callers.
*   **One name, one thing.** In the kernel `channel()` and `session()` return the document as it
    is now, `channel_loop()` and `session_loop()` the running object, `load_…` loads. On the agent
    side, `channel` and `session` are the readers of the entity.
*   **Found by id, by name, for someone:** `SessionLoop::channel(id)`, `channel_named(name)`,
    `channel_for(context, id)`; never `_by_id` or `_by_name`.

### Services are held, not fetched

*   A type takes the services it uses (policy, stores, event bus, `ComponentRegistry`) when it is
    made and keeps them as `Arc<dyn Trait>`. None is fetched through the kernel at every use, none
    sits in a global. Services never change while the process runs, so a held one cannot go stale.
*   It holds what it uses, not the kernel. Services that go together travel as a small context of
    exactly those (`ComponentContext`, `Views`). A scoped runtime does not hand out the kernel
    behind it. A component is handed a narrow context, not its actor's runtime; an actor its own
    channel, not the session. A procedure alone is handed the `Kernel`, or `Procedures`, as it is
    carried out; its undo holds what the undo touches, but an undo that is itself such an action
    holds the kernel (`session::procedure::record_creation`).
*   A type or function that asks both policies takes and holds `Policies` (`may_reach`,
    `channel_reading`). A kernel component takes each policy from its `ComponentContext`; one of the
    agent side holds none.
*   No service is held or passed beside the object that holds it: the function becomes its method
    (a controller asks its kind's own verbs of its document, `StoredDocument::require`).
*   Accessors lend (`&Arc<dyn …>`, `&dyn …`); a keeper clones with `Arc::clone`.
*   A check reads as its question (`views.access_policy().may::<Agent>(…)`). A type asked often in
    someone's name holds that name with the services, as `Views` holds its viewer.
*   An `Arc` is cloned with `Arc::clone(&value)`, and only where an owner is needed; an
    `Arc<Concrete>` that becomes an `Arc<dyn Trait>` names its type,
    `Arc::<MemoryStore>::clone(&store)`.

## Error handling

### Types

*   `anyhow::Result` where errors of many kinds are gathered and passed on, within an act or at
    the top of a task; `thiserror` for the types of a domain or a module.
*   A trait method answers a specific error type: its implementer may be a plugin tomorrow, and its
    caller must tell the errors apart. Context becomes a variant (`ContextError::Component`). A
    plugin answers in the kernel's types
    ([PLUGINS.md](PLUGINS.md#errors-a-plugin-answers-the-kernel-in-the-kernels-types)). Named
    exceptions, whose only caller logs the error whole: `SeedSection::seed`, `Actor::run`,
    `Opens::open`, `Compensation::undo`.
*   An error that crosses a trust boundary names, in the terms of its interface, what the caller
    may learn: no error of a crate beneath the interface, which would hand the caller that crate
    (`SessionError::RunsElsewhere`, not the executor's `ProcedureError`); the domain's and the
    API's are its terms. A fault behind it is one variant.

### Messages name what failed

*   An error of configuration names the component id, its kind and the parameter
    (`ComponentError::Build`).
*   An error of a remote system names the endpoint without credentials, query or fragment
    (`redact_endpoint`) and its chain of causes (`describe_chain`, `describe_request_error`).
    `ModelError` names the endpoint, the model and the backend's own explanation.
*   No secret values, no file paths: users may see the message. Exception: errors of reading the
    configuration, seed, prompt variant and workflow files at startup name the file.

### What users see

Whoever defines an error type decides in one function what users see: `user_message_with` in
`caelumora_api::error`, `user_message` in `caelumora_kernel::error` and in
`caelumora_agent_body::error`, `error_printed` in `caelumora-tui`; a kind of agent judges its own
facets' errors as it tells a failed answer (`failure_message_with`). Each looks through the chain
for an error written to be read; the kernel's, the agents' and the terminal's ask their own
judgement first and the API's for the rest, in one walk, so the outermost error that may be shown is
shown. Anything else stays in the log. A new error type for users is added to its definer's
function; a plugin's never.

### Rolling back

An act that stored something and then fails is rolled back in the system's name and its caller gets
the error. A procedure records each step's undo in its `CompensationLog`, undone last first by the
executor; a part kept or undone as a whole uses `compensation::all_or_nothing`. Elsewhere a step
that rolls back is named `roll_back_…`. It is no transaction: what cannot be set back is logged.
Exception: who is let go from a session stays let go if one channel fails to let them go
([CHANNELS.md](CHANNELS.md#letting-someone-go-from-the-session)).

### Errors in a turn end the turn, not the agent

An error in a turn (a model unreachable, a component failing closed, a tool executor failing) is
logged, the turn's unfinished work discarded, `ActorEvent::TurnGivenUp` with
`GivenUpReason::Failed` emitted, and the agent returns to `Idle`. A step ends with its error
(`StepEnd::Failed`); no turn-time error escapes the actor's run. Moderators forward `TurnGivenUp`
to the users, whose actors pass it to the UI. Of a turn given up, a model is told a fixed text of
the kernel's with the reason, never the failure's message; of a failed tool call, what the
`ToolExecutor` gives ([TOOLS.md](TOOLS.md#results)).

### REST errors

*   Errors pass on with `?`; an error type that reaches a handler is converted beside the handlers,
    each variant to a status and a code: by `From<…> for ApiError` if their crate owns it, else a
    function ([REST-SERVER.md](REST-SERVER.md#errors)).
*   A refusal carries the `Refused` of `Enforcement::require` as `#[source]`, never
    `#[error(transparent)]` around it. Exception: `CommandError::PermissionDenied`, a plugin's
    refusal as text.
*   `ApiError::internal` for server errors: it logs the chain and shows only what `user_message`
    allows. The extractors `Json`, `Path` and `Query` come from `crate::error`.

## Asynchronous code

*   `tokio` for async primitives. `#[async_trait]` where a trait must be object-safe or the code
    around uses it; many internal traits stream as `BoxStream`.
*   No `arc_swap::Guard` across an `await`, also not inside an `Option` or a tuple (clippy finds
    only a bare one): take an `Arc` first (`load_full()`) or read the value out.

## Logging

*   Every crate logs through `tracing`, never `log`; records of dependencies that use `log` are
    forwarded into it. Only the programs install a subscriber, through `caelumora_logging::init`;
    `caelumora-logging` alone depends on `tracing-subscriber`. `RUST_LOG` selects; the `logging`
    section sets format and file ([CONFIGURATION.md](CONFIGURATION.md)).
*   Levels: `error!` aborts an act; `warn!` degraded but continuing; `info!` lifecycle transitions;
    `debug!` per event. What happens once per message or store access is `debug!` at most, once
    per streamed chunk `trace!`.
*   Content (message text, prompts, tool arguments) only at `trace!`; at `debug!` and above ids,
    kinds (`ActorEvent::kind`, `Envelope::describe`) and sizes. Credentials, tokens, cookies never.
*   Correlation: ids go on spans, not into messages. Every span on an envelope carries `span_id`,
    `event_id`, `correlation_id` and `span_depth`. Three spans: `request` (method, uri,
    `request_id`, `user_id`, the `span_id` of the envelopes it started), `envelope`
    (`envelope_span`: session, channel, sender, kind) and `turn` (agent, state, the turn's ids; an
    idle agent runs in `agent`).

## Testing

A test uses what the code offers its callers. A test that needs an internal shows a wrong cut: it
is a [finding](../AGENTS.md#findings), and no visibility is widened for it.

*   **Placement:** unit tests in `#[cfg(test)] mod tests` at the end of the file; integration tests
    in the crate's `tests/`, or `examples/` where they document. Actor tests of a running channel in
    the kernel's `session/channel/tests/`, agents' in the `channel_tests` of their kind's crate.
*   **Shared fixtures** live in a `testing` module of the module they build, never loose in
    `lib.rs`: `#[cfg(test)] mod testing` with `pub(super)` items for its own subtree,
    `#[cfg(test)] pub(crate)` for the crate, `#[cfg(any(test, feature = "test-support"))] pub`
    once another crate's tests use it, which enables the feature itself, not through a third.
*   **What a type offers tests** stands in an `impl` block of its own, guarded like a `testing`
    module, with a doc comment saying what tests do past the type's API; in the nearest `testing`
    module that reaches what it needs, else after the type's own `impl`. No method of the type's
    own `impl` is guarded for tests.
*   **Documents** start from the domain's makers (`make_personality`, `make_session`, `make_user`,
    `make_template`, `make_channel`, `make_message`, `make_bundle`, `make_components`) and write
    what differs: `Personality { kind, ..make_personality("remote") }`. An empty message is
    `Message::new(classification)`. Stand-ins (`testing::ScriptedAgents`, test models) build
    messages as what they stand in for. A history written by hand has a context
    (`actor::testing::context_in`, or `EventContext::new`), never `EventContext::default()`.
    Store fixtures are `caelumora_store::testing`'s, policies `caelumora_security::testing`'s.
*   **A kernel** is built with `testing::TestKernel`, naming only what differs:
    `TestKernel { agent_side: vec![Arc::new(InternalAgents)], ..Default::default() }.build()`
    (`try_build()` for one that must fail). It checks by the policies of its stores (`store`): what
    a test writes before it runs what it tests, it writes through them as the system. Only
    `TestKernel` and `KernelPlugin` call `KernelBuilder::new`. A test of the configuration goes
    through the microkernel, as the programs do (`testing::kernel_of`); one of a program's kernel
    through the program's `kernel_of`. Most tests share `session::testing::test_kernel()` and
    `owned_kernel(rules)`.
*   **A session** is made as the kernel makes it: running by `Kernel::create_session`
    (`session::testing::create`), stored by `session::testing::persist`. `bare_session` is for
    the tests of the stores and of what the domain derives from a session's fields, and for a test
    that stores a session's document alone, which says why. Outside the kernel crate sessions
    start only through the kernel's helpers.
*   **Agents in kernel tests** are scripted (`testing::ScriptedAgents`); an actor put straight
    into a channel is a `testing::StandIn`. No other test implements `Actor` unless it needs what
    no kernel actor can do, and names it so.
*   **Waiting** for what another task brings about is `caelumora_domain::testing::eventually`'s,
    with its deadline; a test polls by no loop of its own.
*   **Names** are the statement the test checks, in at most about ten words. Async tests use
    `#[tokio::test]`; assertions carry messages.
