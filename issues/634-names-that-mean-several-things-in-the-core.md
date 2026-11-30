# 634 — Names in the core mean several things, and some code and documents have no reader left

**Status:** done
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Several words of the core name more than one concept - `Terminal` a workspace's files and the terminal frontend, `…Provider` facets and backends, "command" a user's and a shell's, two `Stored`, three `Kept`, place, admission, reader, delegate -, and some variants, fields and module docs describe what no longer exists.

## The problem

The architecture review collected the collisions (T10 and the glossary, section 9):

| Word | Meanings | Proposal |
|---|---|---|
| `Terminal`, `TerminalReader`, `TerminalProvider` | a workspace's file tree and its storage; the terminal frontend | `WorkspaceFiles`, `WorkspaceFilesReader`, `WorkspaceStorage` |
| `…Provider` | facets (`ToolProvider`) and backends (`SecretProvider`, `UserProvider`, `TerminalProvider`, `LanguageModelProvider`) | `…Backend` for backends |
| command | a user command; a shell command (`CommandState`, `CommandReaper`, `RUN_COMMAND`) | "shell command" or `Process` in the workspace's names |
| `Stored` | the entity trait; `chain::Stored<E>` | `StoredChain` |
| `Kept` | values by digest; `terminal::Kept`; a private cache type | `CommandRecord` for the terminal's |
| place | confidentiality `Place`; `StorePlaces`; a lookup's scope; a workspace's directory | keep `Place` for confidentiality; `StoreDirectories`; a workspace's root |
| admission | `security::Admission`; the channel's door; `admit_tool_call` | rename `security::Admission` |
| delegate | the thread's courier; an agent as its owner's delegate | goes with [661](661-delegation-is-followed-twice.md), else rename the courier |
| `Actor::leave` | ending an actor for good, beside leaving a channel | `end` |
| `ActorChange` | the run loop's commands, three not about actors | `RunCommand` |
| `ActorState` | an agent's turn step | `TurnStep` (with [643](643-the-actor-trait-is-an-agents-trait.md)) |
| `ActorManager` | users' outboxes | `OutboxManager` |
| `PersonalityController` | a live copy, no writer | `LivePersonality` |
| `owners_only` | anyone the agent's list lets read it | goes with [646](646-a-persons-invocation-of-an-agents-operation-is-a-command-turn.md) |
| `caelumora-api/src/guard.rs` | `EndOnDrop`, no guard | `end_on_drop.rs` |
| `USE` | two constants (skill, secret) | qualify |

Without a reader: `MessageEvent::EndOfTurn` is matched but never constructed
(`caelumora-domain/src/message.rs:622`); component tags are passed `None` by every caller
(`caelumora-domain/src/component.rs:33`). Stale module docs: `caelumora-kernel/src/agent/mod.rs:1-4`
names moved modules; `caelumora-domain/src/history/mod.rs:1` says "as an agent keeps it" (since 417
it keeps none); `caelumora-domain/src/role.rs:1-7` names the wrong policy; the docs of `Actor` and
of `kernel/actor` call approver and delegate participants.

## Why it matters

A name that means two things makes a reader find the wrong code and a writer extend the wrong
concept; AGENTS.md asks for one name per concept.

## Considerations

- Each rename is mechanical and a commit of its own; `issues/` is left alone.
- `LibraryBuilder::section`/`provide_erased` have no user either, but were kept by the
  maintainer's decision in issue [525](525-image-models-are-a-tool-s-own.md); not touched here.

## Decision

Taken with the maintainer on 2026-11-29, after the table was checked against the code:

- **Backends.** One rule for every service `Backends` makes: a storage is a `…Storage` -
  `TerminalProvider` becomes `WorkspaceStorage`, beside `ContentStorage` -, every other a
  `…Backend`: `UserBackend`, `SecretBackend`, `LanguageModelBackend`, `ImageModelBackend`,
  `DecisionModelBackend`, beside `PersistenceBackend`. `…Provider` stays the facets'. The
  kernel's module `user_provider` becomes `user`, as `secret` and `workspace` hold theirs, and the
  configuration's `users.providers` becomes `users.backends`, without compatibility code.
- **Shell commands.** What runs in a workspace is a process: `ProcessState`, `ProcessStatus`,
  `ProcessKey`, `Processes`, `ProcessReaper`, and `terminal::Kept` - a trait with `ended`, not a
  record - becomes the trait `Process`. "Command" is the command line. The names of the tools
  (`run_command`, `command_output`, `kill_command`) stay: models see them and kept rules of a place
  name them.
- **`ActorChange`** becomes `ChannelLoopChange`: it is a change handed to the run loop by
  `request`, wrapped in a `Request` and answered by an `Answer`, which keep their names. Neither
  `RunCommand` nor `…Command` with `execute`: the one who hands it in carries nothing out, and
  "command" would get a further meaning.
- **Admission.** `security::Admission` keeps its name. The tool call's `Admission` of
  `caelumora-agents` mirrors `ToolCallStatus` and has one caller, which turns it into the call's
  state at once: it is deleted, and `ToolExecutor::admit` answers the `ToolCallState` the call
  starts with. The channel's door is a verb only (`admit`) and keeps it.
- **`USE`** is not renamed: `secret::USE` and the skills' `access::USE` are told apart by their
  module, as CODING-GUIDELINES allows; a caller writes them so.
- **Deferred** to the issues that rework the concepts, so that nothing is renamed twice:
  `ActorState` to [643](643-the-actor-trait-is-an-agents-trait.md), `owners_only` to
  [646](646-a-persons-invocation-of-an-agents-operation-is-a-command-turn.md), delegate to
  [661](661-delegation-is-followed-twice.md); reader to the viewer of the architecture review's T5.
- **Steps**, a commit each: (1) the code without a reader, the stale module docs and `guard.rs`;
  (2) the log's label of a turn finished, found in step 1; (3) the backends but the workspaces'
  storages; (4) `Terminal` to `WorkspaceFiles` and `TerminalProvider` to `WorkspaceStorage`, so that
  the workspace's names change together; (5) processes; (6) `StoredChain`; (7) `StorePlaces` to
  `StoreDirectories`; (8) the tool call's `Admission`; (9) the kernel's actor names -
  `Actor::leave` to `end`, `ChannelLoopChange`, `OutboxManager`, `LivePersonality`.
- **The workspace's names** (step 4), in two commits. 4a moves the modules:
  `caelumora_api::terminal` goes into `caelumora_api::workspace`, as its `files` and its `shell`,
  with the error both answer beside `WorkspaceError`; `caelumora_kernel::terminal` becomes
  `caelumora_kernel::workspace::storage`. 4b renames: `Terminal` to `WorkspaceFiles`,
  `TerminalReader` to `WorkspaceFilesReader`, `TerminalProvider` to `WorkspaceStorage` with
  `LocalStorage`, `DockerStorage` and `SharedStorage`, `TerminalError` and `TerminalResult` to
  `StorageError` and `StorageResult`, and `terminal()`, `terminal_for` and `terminal_in` to
  `files()`, `files_for` and `files_in`. "Open Terminal", a product, and the terminal program keep
  their names.
- **The processes** (step 5), in four commits. 5a moves the modules: `caelumora_domain`'s
  `workspace/command.rs` becomes `workspace/process.rs`, the kernel's `storage/commands.rs`
  `storage/processes.rs`. 5b renames the types as decided above, the backends' own after the trait
  they implement (`LocalProcess`, `LocalProcesses`, `OpenProcess`, `OpenProcesses`),
  `StorageError::UnknownCommand` to `UnknownProcess`, and the methods and functions that name a
  process (`processes()`, `end_process`, `end_processes_of`, `process_state()`, the reaper's);
  `Shell`'s methods, the tools and their structs, `/workspace run` and the terminal's `!` line keep
  theirs. 5c changes the REST API with the web UI: the route
  `…/channels/{cid}/commands/{command_id}/kill`, beside the user commands under the same
  `/commands`, becomes `…/processes/{process_id}/kill`, its error `command_not_found`
  `process_not_found`. 5d changes what a model is told - the error of an unknown process, the
  descriptions of the shell's tools - where it means the process, not the command line.
- **The internal actors** called participants in the kernel's names, found in step 1, are recorded
  in [661](661-delegation-is-followed-twice.md), to be renamed with its decision.

## Done when

- The renames of the table, as decided above, are made in code and documents, the code without a
  reader is deleted and the stale module docs are corrected.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T10).
- **2026-11-29** — The table checked against the code and decided with the maintainer (see
  Decision). Step 1: `MessageEvent::EndOfTurn` and the component tags deleted, the stale module
  docs of `kernel/agent`, `history`, `role`, `Actor` and `kernel/actor` corrected, `guard.rs` of
  `caelumora-api` renamed `end_on_drop.rs`.
- **2026-11-29** — Step 2: `Envelope::describe` logs a turn finished as `TurnFinished`, after its
  event, no longer as `EndOfTurn`, which no type is named any more.
- **2026-11-29** — Step 3: the user, secret and model backends are `…Backend`, the kernel's module
  `user_provider` is `user`, the configuration's `users.providers` is `users.backends`, and the
  REST error `user_provider_unavailable` is `user_backend_unavailable`.
- **2026-11-30** — Step 4a: `caelumora_api::terminal` is `caelumora_api::workspace::files` and
  `::shell`, its error in `caelumora_api::workspace`; `caelumora_kernel::terminal` is
  `caelumora_kernel::workspace::storage`. `ByteStream`, which content, attachments and artifacts
  use as well, is `caelumora_api::content::ByteStream`, and `write_whole`, which the local storages
  of workspaces and of content share, the kernel's `local_file`, no longer public.
- **2026-11-30** — Step 4b: `WorkspaceFiles`, `WorkspaceFilesReader`, `WorkspaceStorage` with
  `LocalStorage`, `DockerStorage`, `SharedStorage` and `LocalFiles`, `StorageError` and
  `StorageResult` - `WorkspaceError::Storage` holding it -, and `files()`, `files_for` and
  `files_in`; "provider" and "terminal" in the sense of a workspace's storage and files are
  replaced in the code and the documents, but for the agents' prompt texts and the two passages of
  AGENT-TURN.md that tell an agent it reads the program's log and data "with a terminal that
  reaches" them: changing those changes what a model is told.
- **2026-11-30** — Step 4c: the prompts `program_log` and `store_places`, their passages in
  AGENT-TURN.md and the module docs of `store_places` tell an agent it reads the program's log and
  data "with a shell that reaches" them, which is what issue 577 meant: the files of a workspace
  never leave it. The docs of `LocalFiles` no longer speak of a shell it does not hold.
- **2026-11-30** — Step 5a: the processes' modules are `caelumora_domain`'s `workspace/process.rs`
  and the kernel's `workspace/storage/processes.rs`; the names in them are still those of commands.
- **2026-11-30** — Step 5b: `ProcessState`, `ProcessStatus`, `ProcessKey`, `Processes`,
  `ProcessReaper` and the trait `Process`, the backends' `LocalProcess`, `LocalProcesses`,
  `OpenProcess` and `OpenProcesses`, `StorageError::UnknownProcess`, and `processes()`,
  `end_process`, `end_processes_of`, `process_state()`, `end_processes_in`,
  `end_unusable_processes`, `process_reaper` and `make_process_state`; "command" where it means
  what runs is "process" in the code, the logs and the documents - WORKSPACE.md's section
  `#commands` is `#processes` -, and "the process" where it meant Caelumora's own is "Caelumora".
  The REST route and the web UI are 5c's, the error a model is told and the descriptions of the
  shell's tools 5d's.
- **2026-11-30** — Step 5c: the REST route that ends a process is
  `POST …/channels/{cid}/processes/{process_id}/kill` (`kill_process`), its error
  `404 process_not_found`; the web UI calls it so (`api.killProcess`) and names what it shows of a
  process after it - `ProcessState`, `processState`, `endedProcesses`, `onKillProcess` -, its card
  saying "Follows process" and "End this process".
- **2026-11-30** — Step 5d: what a model is told of a process says "process" where it means what
  runs: `run_command` returns one still running "as a process with its id", `command_output` and
  `kill_command` take "the id of the process", and an unknown one is "no process '…' is known
  here", as is the status Open Terminal answers unknown; a person reads a call that follows or
  ends one as "Follow process" and "Kill process". The tools' names and "a shell command" stay.
- **2026-11-30** — Step 6: a chain's stored form is `chain::StoredChain` (its writing form
  `StoredChainRef`), no longer a second `Stored` beside the entity trait; the stores of chains take
  it so. CODING-GUIDELINES' example of two items of one name is `secret::USE` and the skills'
  `access::USE` now.
- **2026-11-30** — Step 7: where a backend keeps its data on the host is `StoreDirectories`
  (`caelumora_store::directories`, `PersistenceBackend::directories`, `Persistence::directories`),
  what the work reads of it `StoreDirectoriesReader` (`caelumora_api::directories`), the kernel's
  `WorkDirectories` (`kernel::directories`), and the prompt part's kind `store_directories`
  (`StoreDirectoriesComponent`, its text `agents.store_directories`), as the maintainer decided
  without compatibility code: a personality that names `store_places` names `store_directories`
  now. The home store's own `Places`, its layout, keeps its name.
- **2026-11-30** — Step 8: the tool call's `Admission` of `caelumora-agents`, which mirrored
  `ToolCallStatus`, is gone; `ToolExecutor::admit` answers the `ToolCallState` the call starts
  with - `Finished`, `WaitingApproval`, `WaitingUser` or `Ready` -, which the agent registers as
  it is. `security::Admission` is the one `Admission` left.
- **2026-11-30** — Step 9a, the first of four commits of step 9: `Actor::leave`, which ends an
  actor for good because it left the channel, is `Actor::end`, and the agents' `RunControl::leave`
  `end` beside `stop`. What names the reason - the channel's `Ending::Leave`, the run control's
  `Interrupt::Leave` and its flag `left` - keeps its name, as do the acts of leaving a channel.
- **2026-11-30** — Step 9b: the changes handed to a channel's run loop - its actors, its threads,
  a delegation - are `ChannelLoopChange`, no longer `ActorChange`; `Request`, `request` and
  `Answer` keep their names.
- **2026-11-30** — Step 9c: what keeps the actors' outboxes across their runs is the
  `OutboxManager` (`actor::outbox`, `Kernel::outbox_manager`, `Views::outbox_manager`), no longer
  the `ActorManager`, which named the actors it does not manage.
- **2026-11-30** — Step 9d, the last: the live copy of a personality, which has no writer, is the
  `LivePersonality` (`ControllerManager::live_personality`), no longer a `PersonalityController`;
  STORAGE.md counts it beside the controllers, not among them.
