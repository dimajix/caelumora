# 726 — The workspaces into a service of their own

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The workspaces lie in the kernel, whose builder makes their manager, their lifecycle and their storages, and whose controller of a workspace asks the sessions' rule of reading a channel, so that the workspaces are no service and the cut between them and the sessions shows nowhere.

## The problem

Issue [696](696-the-subjects-into-crates-of-their-own.md) moves the kernel's subjects into crates
of their own; the workspaces come after the components
([724](724-the-components-into-a-service-of-their-own.md)). Today, in
`caelumora-kernel/src/workspace`:

- The `WorkspaceManager` owns the workspaces' lifecycle and their places in the storages, and hands
  out their controllers; the `KernelBuilder` makes it, its lifecycle among the kinds that lie in
  scopes (`held_kinds`), and the storages the configuration names (`workspaces.storage`) over the
  backends the plugins bring (`BackendFactories<dyn WorkspaceStorage>`, `caelumora-open-terminal`).
- The `WorkspaceController` changes a workspace and answers whether it may be used directly or in
  a channel of the session it is attached to. `usable_in_channel` asks the sessions' rule of reading
  a channel (`session::view::channel_reading`); the reaper is its one caller.
- The `ProcessReaper` ends the processes nobody may run any longer: it reads the sessions and the
  channels, resolves their participants (`session::channel::ActorDirectory`) and asks each whether
  it could start the process where it runs.
- The kernel's extension binds the workspace of a channel to every piece of work (`extension`), and
  the views read workspaces among the others (`WorkspaceView`, `session::view::Views`).
- Attaching a workspace to a session is the kernel's procedure (`procedure/workspace.rs`).

## Why it matters

As long as the kernel makes the workspaces, a second service that needs them reaches them through
the kernel, and nothing keeps the workspaces' own code from asking the sessions' internals.

## Considerations

- The design ([work/2026-12-18-service-architecture.md](../work/2026-12-18-service-architecture.md),
  section 8) gives `caelumora-workspaces` the workspaces, their storages, processes and reaper, and
  notes that it reaches into the sessions service (`SessionLoop`) and is cut last. What reaches
  into the sessions is the extension, the reaper and `usable_in_channel`; the manager, the
  controller's other methods, the spec and the storages need only the domain, the policies, the
  stores, the events and the secrets.
- The pattern is the projects' ([722](722-the-projects-into-a-service-of-their-own.md)) and the
  content's ([719](719-the-content-into-a-service-of-its-own.md)): the service makes the manager
  over the lifecycle and the storages over the backends the plugins bring; the kernel takes the
  manager from the wiring and hands it out (`Kernel::workspace_manager`); what needs the sessions
  stays in the kernel until the sessions' step, the view among the kernel's views as `ProjectView`.
- The storages' backends are an extension point of the microkernel already, so the backends of
  `caelumora-open-terminal` reach the service without a change of theirs but the crate they name.
- The workspace's section of `AppConfig` (`WorkspacesConfig`) is claimed by the service's plugin,
  as `ContentConfig` is by the content's.
- The design's `caelumora-workspaces-domain` (files, shell) and `caelumora-workspaces-agent`
  (`caelumora-tool-workspace`) are not this step's: the interfaces of files and shell stay in the
  API (`caelumora_api::workspace`).

## Done when

- `caelumora-workspaces` registers the service of the workspaces by a plugin of its own, and the
  kernel's module `workspace` holds only what the kernel's sessions and procedures need of them.
- The kernel's builder makes no `WorkspaceManager`, no lifecycle of workspaces and no storage.
- CRATES.md, ARCHITECTURE.md, PLUGINS.md and WORKSPACE.md say where the workspaces lie.

## History

- **2026-12-24** — Opened as the workspaces' step of
  [696](696-the-subjects-into-crates-of-their-own.md), after the components' (724).
- **2026-12-24** — Steps 1 and 2 done: the rule of reading a channel lies in
  `caelumora_security::confidentiality` (`channel_reading`, `ReadingBasis`), so that the
  controller asks no session's code, and `WorkspaceView` among the kernel's views.
- **2026-12-24** — The maintainer decided a crate of small generic functions, `caelumora-commons`:
  it links no crate of Caelumora and takes a function only once two crates use it. Its first is
  `file::write_whole`, out of the content's crate, which the workspaces' local storage writes by.
- **2026-12-24** — The service `workspaces` binds the holders of scopes as `agents` does, which
  the microkernel refused. The maintainer decided that any number of services bind an interface
  and any service or frontend uses it, as its reach admits; an extension point keeps one
  collector. And that what a service needed as an extension point it collects: `needs` became
  `collects`, `Wiring::all` `Wiring::collected`, `Unneeded` `Uncollected`, `NotTheHolder`
  `NotTheCollector`, `Backends::gather` `collect`. The components' `needs`, a facet several
  components may need, is a concept of its own and keeps its name.
- **2026-12-24** — Step 3 done: `caelumora-workspaces` holds the manager, the controllers, the
  specs and the storages, and the service `workspaces` (`WorkspacesPlugin`); the kernel takes the
  manager, the lifecycle and the storages from the wiring. The extension, the reaper, the procedure
  of attaching a workspace and the helpers of tests that need a kernel stay in the kernel until
  the sessions' step. The built-in storages are registered by the workspaces, which a refusal of a
  type brought twice now names.
- **2026-12-24** — Step 4 done: the documents say where the workspaces lie. Left: step 5, the
  poison-tolerant locking and `describe_chain` into `caelumora-commons`.
- **2026-12-24** — Step 5 done: `caelumora-commons` takes a lock also when a panic poisoned it
  (`sync`: `locked`, `read_locked`, `write_locked`, `into_inner`) and describes an error with its
  causes (`error::describe_chain`, before in the factory, re-exported by the API). Every crate that
  took a poisoned lock in a way of its own, and the five plugin tests that described an error by a
  copy of their own, use them. Decided with it: every crate may link `caelumora-commons`, which
  links none, and no rule of what a crate may link counts it (`scripts/check-library-deps.sh`); the
  graph of docs/CRATES.md leaves it out. Done.
