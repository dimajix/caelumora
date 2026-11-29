# Architecture review — area `lifecycle`

How entities are made, changed, deleted, restored and purged, and how running sessions are held.
All paths are relative to the repository root. Unless a path says otherwise, line numbers are
from `grep -n` on the current `main` (bdba2710).

## Scope read

**Read in full (non-test code):**
- `caelumora-kernel/src/procedure/`: `mod.rs`, `compensation.rs`, `executor.rs`, `locks.rs`,
  `follower.rs`, `session.rs` (to l.1277), `participant.rs` (to 1188), `channel.rs` (to 634),
  `thread.rs` (to 261) and `project.rs` (to 448).
- `caelumora-kernel/src/session/`: `mod.rs`, `manager.rs`, `channels.rs` and `spec.rs`.
- `caelumora-kernel/src/controller/`: every file. `document.rs` was read to about l.300 of 333;
  the tail is `classifications` and helpers.
- `caelumora-kernel/src/lifecycle.rs`, `scoped.rs` (to 562), `behind.rs`, `group/mod.rs` and
  `group/manager.rs`.
- `caelumora-kernel/src/template.rs` (non-test) and `kernel/mod.rs`.
- `caelumora-kernel/src/agent/manager.rs`, plus the `workspace/manager.rs` lifecycle methods and
  the `project/manager.rs` own-project methods.
- `caelumora-domain/src/session.rs`, `removal.rs` and `scope.rs`.

**Read in part:**
- `caelumora-domain/src/template.rs`: everything except the tail of `ParticipantTemplate` and the
  tests.
- `caelumora-domain/src/group.rs`: skimmed without doc comments, up to the `Stored` impl.
- `caelumora-kernel/src/kernel/builder.rs`: the struct, `Sections` and `build`; the 150-line
  `new` was skipped.
- `kernel/extension.rs`: header only. `seed.rs`: header and outline only.
- `ChannelLoop`: only `ActorChange` (`channel/mod.rs:304`) and the signatures of the steps that
  procedures call.
- Commands: `command/mod.rs:95-219`.

**Docs:**
- `docs/ARCHITECTURE.md`: crates, the domain, state and persistence, *Managers and controllers*,
  and *Principles*.
- `docs/STORAGE.md`: names and scopes, deleted entities, one writer, controllers, following
  changes, and several instances.
- `docs/CHANNELS.md`: sessions, and how a participant is taken in and let go.
- `docs/CODING-GUIDELINES.md` lines 241–560: the manager, running objects, services held, and
  rolling back.

**Issues:** 593 (most of it), plus 492, 458, 461, 358, 556, 335, 601, 554 and 122, mostly their
summaries and considerations.

**Tests:** only skimmed to judge setup. Every procedure test needs a whole `Kernel`
(`session::testing::test_kernel`, `testing::TestKernel`). `testing/mod.rs:882` adds a test-only
`impl Kernel` facade with 11 methods (`create_session`, `delete_session`, …) that wrap
`procedures().run(…)`.

## Responsibilities inventory

The task asks for each public type's responsibility in one sentence. Where that sentence needs an
"AND ALSO", that is marked.

| Type | One sentence | Remark |
|---|---|---|
| `Procedure` (`procedure/mod.rs:107`) | One guarded change across the objects it locks: it enumerates and locks them, then carries out the change with compensation. | Clear contract. The name and doc say "change of a lifecycle", which several implementors are not (see *Procedures*). |
| `ProcedureExecutor` (`executor.rs:29`) | Runs procedures in tasks of their own, under the lock table, and refuses nested ones; once shutting down, it admits none. | Fine. Shutdown admission is a natural part of it. |
| `Key` (`mod.rs:56`) | The path of an object that a procedure locks. | It is a third encoding of "where an object lies" (finding F7). |
| `Locks`, `Deferred` | A procedure's view of the lock table. | Fine. |
| `Compensation` (`compensation.rs:16`) | The undo log of a procedure, AND ALSO a holder of guards to drop at the end (`keep`, l.35). | `keep` exists only for `SessionHold` (F5). |
| `SessionFollower` (`follower.rs:30`) | Turns global events into procedures for running sessions. | Fine. Its `follow` (l.61) knows two unrelated triggers: agent deletion and delegation let go. |
| `SessionManager` (`session/manager.rs:35`) | The register of running sessions, AND ALSO cross-process holds (`hold` 177, `forget` 193), AND ALSO the lifecycles of sessions and channels (293/299), AND ALSO purging channels with what plugins keep behind them (`purge_channel` 274), AND ALSO the weak kernel for undos (`kernel` 287). | Four groups of methods with disjoint fields (F9). |
| `SessionLoop` (`session/mod.rs:224`) | A running session that runs its channels, AND ALSO holds the attached workspace live and changes it (`update_workspace` 541, `attach_workspace` 575), AND ALSO hands out the executor (`procedures` 403). | `update_workspace` asks the permission, stores and shares: an attribute change on a loop (F10). |
| `ChannelEntry`/`ChannelRun`/`Listed` (`session/mod.rs:181/193`) | Whether a listed channel runs. | Three types for one state (F11). |
| `Found` (`session/manager.rs:72`) | A session, either running or stored. | Same running-or-stored branching (F11). |
| `SessionSpec`/`ChannelSpec` | What a caller chooses for a new session or channel. | Fine. |
| `Lifecycle<T>` (`lifecycle.rs:18`) | Create, mark deleted, restore, purge and discard documents of one kind, announcing each change except purges. | Clear, but four other pieces complete it (F1). |
| `ScopeMember` (`scoped.rs:115`) | A kind that may lie in a scope: its lifecycle plus what lies behind each entity. | Overlaps `KeptBehind` (F1). |
| `ScopedKind`/`ScopedEntities` (`scoped.rs:140/254`) | Cascade delete, restore and purge over everything lying in some scopes. | Fine (issue 461). |
| `Unowned<T>` (`scoped.rs:343`) | A lifecycle without announcements for kinds that have no manager. | Personalities, templates and bundles have no manager, no controller and no production writer except the seed (F12). |
| `ScopeHolders` (`scoped.rs:368`) | Checks that a scope's holder exists before and after a write into it, and takes back what was written too late. | A guard of its own (see *Procedures* §2). |
| `ScopeNotEmpty` | The refusal when a scope still holds something. | Fine. |
| `KeepsBehind`/`KeptBehind<T>` (`behind.rs:16/26`) | What a plugin keeps behind an agent or channel, removed on purge. | Synonym of `ScopeMember::remove_behind` (F1). |
| `ControllerManager` (`controller/manager.rs`) | Where controllers come from, AND ALSO whether an agent exists (`agent_exists` 124), AND ALSO owner contexts (`owner_context` 274), AND ALSO actor names (`actor_name` 297), AND ALSO agent attributes (312), AND ALSO the follower of the bus for shared controllers. | The doc admits the "beside them" (F6). |
| `LiveDocument<T>`/`Writing` (`document.rs`) | The single writer's live copy of a document, and one change of it under lock with a revision retry. | Good generic (issue 358). |
| `SessionController`/`ChannelController` | The single writer of a running session's or channel's document, AND ALSO keeps the participants group following (`keep_participants`). Channel: AND ALSO announces non-document events (`announce_said` 271, `announce_waiting_changed` 281, `announce_delegation_let_go` 292). | The channel controller is also the channel's announcer (F6). |
| `AgentController` | The single writer of an agent, AND ALSO the agent's security context. | Acceptable: the context is derived from the live agent and its owner. |
| `UserController` (`controller/user.rs`) | The live user and the writer of the profile, AND ALSO the writer of `UserChannelState` (`mark_read` 244). | Two writers in one type with two locks (F6). |
| `WorkspaceController` | The single writer of a workspace, AND ALSO hands out its terminal, reader and shell per channel (`usable_in_channel`). | Large, but the second part is about access to the workspace's storage. Borderline. |
| `ProjectController` | The single writer of a project, AND ALSO lifts an own project (`lift`). | Fine. |
| `PersonalityController` | The live copy of a personality, re-read on every get. | Not a controller in the writer sense (issue 406). The name misleads. |
| `GroupManager` (`group/manager.rs`) | The writer of teams, AND ALSO the companion lifecycle of participant and member groups (`…_participants`, 258–329). | Two concepts. Its doc says so. |
| `ProjectManager` | Makes projects, AND ALSO the companion lifecycle of own projects (`make_own`, `discard_own`, `purge_own`), AND ALSO holds the project `Lifecycle`. | Same companion pattern (F2). |
| `AgentManager`/`WorkspaceManager` | The lifecycle of their kind, guarded by `ScopeHolders`. | The bodies are near-identical (F3). |
| `Kernel` (`kernel/mod.rs:76`) | What a process shares. | A service locator: 25 `pub` accessors, 5 `pub(crate)` and 1 private (F8). |
| `KernelBuilder` | Builds the kernel from the configuration and plugins. | Large (`new` is marked `too_many_lines`, issue 490), but one concept. |
| domain `Session` | The document of a session, with its participant rules (`take_in`, `undo_take_in`, `let_go`). | Fine. |
| domain `Scope` | A name space where things are found by name. | See F7. |
| domain `Removal` | The mark of one deletion. | Fine. |
| domain `SessionTemplate` | What sessions are built from; `build` returns `(Session, Project, Vec<Channel>)`. | Fine. |

## Families / duplications

1. **Companion groups.** Session, channel and project each have a group of their participants or
   members, created first, deleted last, restored first and purged with the entity.
   - The group calls (`keep_participants`, `delete_participants`, `restore_participants`,
     `purge_participants`, `discard_participants`, `record_discarding_group`) are made by hand at
     **61 call sites** outside `group/`.
   - Hand-written variants of the same idea: `ProjectManager::make_own/discard_own/purge_own`,
     `SessionManager::purge_channel`, and the `groups: Lifecycle<Group>` field plus
     `keep_participants` in three controllers.
   - Hidden generic: a `Lifecycle<T>` whose kind declares its companion (`fn companion(&T) ->
     Option<Group>`), so that `create`, `delete`, `restore` and `purge` order the companion
     themselves.
2. **Scope-holder cascades.** The order "mark the holder, record the undo, delete what lies in
   its scope, check `ScopeNotEmpty`, delete the groups" is written three times:
   - `procedure/session.rs:649 delete`, `channel.rs` `Delete::carry_out`, and `project.rs`
     `Delete::carry_out`.
   - Restore is also written three times: `session.rs:738`, `channel.rs` `Restore` and
     `project.rs` `Restore`.
   - So is purge: `session.rs:909 remove_behind`, `project.rs:388 remove_behind`, and
     `SessionManager::purge_channel`.
   - Hidden generic: the lifecycle of a **scope holder**, meaning a kind that holds scopes and
     whose delete, restore and purge cascade.
3. **Single-object managers.** The lifecycle methods of `AgentManager`, `WorkspaceManager`,
   `SkillManager` and `ArtifactManager`, and `GroupManager` for teams, share one shape:
   - delete: get as ctx, ask, `lifecycle.delete`, log;
   - restore: `holders.restore(self, …)`;
   - purge: `lifecycle.purge(…, self.remove_behind)`;
   - create: `holders.require`, store, `holders.keep_made`.

   Five copies of each. Issue 461 already unified the cascade loops but not these.
4. **Procedure shells.** Of 24 procedure types, 11 begin `enumerate` with `lock_to_open`
   (`session.rs:421`) and 10 begin `carry_out` with `session::open(kernel, &context, …)`.
   Almost all have `type Plan = ()`, a `{context, ids}` struct, a `new`, and a `carry_out` that
   destructures and calls a free function.
5. **Ways in and out.** There are three enums for coming in and one for going out, plus three
   pairs of functions:
   - `ComingIn::{Added,Joining}` (`participant.rs:48`), `Entry::{Added,Joining,Founding,
     FoundingThread}` (413) and `ThreadEntry::{Added,Joining,Founding}` (882);
   - `Exit::{Removed,Leaving}` (178);
   - `take_into_session/channel/thread` and `let_go_from_session/channel/thread`;
   - `require_entry`/`require_thread_entry` and `require_exit_from_session/channel`.

   The hidden concept is "**a participant's part in a place** (session ⊃ channel ⊃ thread), entered
   or left by a way (added/joining/founding, removed/leaving)".
6. **Controller attribute setters.** About 20 one-line wrappers around `update(ctx, Event)`:
   - session: 8 (`controller/session.rs:67–176`);
   - channel: 6;
   - agent: 1;
   - workspace: 3;
   - project: 2.
7. **Shared-controller registry.** Five copies of get-or-load
   (`controller/manager.rs:135/169/190/221/249`), and two four-way copies in `Follower::take` and
   `catch_up`. Hidden generic: `Registry<K, C: Live>`, where `Live` provides `id`, `load` and
   `reload`.
8. **Revision retry loops.** `Writing::change` (`document.rs:235`), `UserController::change`
   (`user.rs:192`), `GroupManager::update` (`group/manager.rs:116`) and `keep_participants`
   (`group/mod.rs:169`).
9. **Hand-rolled rollback beside `Compensation`.**
   - `GroupManager::delete_participants/restore_participants`, each with its own reverse loop;
   - `ProjectManager::make_own`;
   - `taken_back` in `take_into_channel` (`participant.rs:662`), run by hand before it is
     recorded;
   - the workspace cleanup in `make_from_template` (`session.rs:217`);
   - `WorkspaceManager::create`, which discards when making the place fails.
10. **`Stored` boilerplate.** `deleted`/`set_deleted`/`revision`/`set_revision`/`purging`/
    `set_purging` are written by hand in 18 files (21 impls), next to three identical fields.
    This is the store area's, but it is the data the lifecycle runs on.

## Glossary

| Term | Meaning | Overlap / synonym |
|---|---|---|
| procedure | a guarded change across objects | "lifecycle change" (too narrow), "operation" (`PERMISSION-CHECKS.md`), command (entry), `ActorChange` (step) |
| building block | a method of an object that a procedure calls | — |
| entry point | whoever makes a procedure: REST, terminal, command, follower, plugin writer | — |
| `Key` | lock path: Session > Channel > Thread; Session > Participant; Project | `Scope`, `Address<T>`, `Stored::Within` |
| `Scope` | name space plus "goes with its holder" | `Key`, `Address` |
| scope holder | session, channel or project | (no type) |
| `ScopeMember` | kind lying in a scope | `ScopedKind` (erased) |
| remove behind / kept behind | what is removed before purging | the same concept under two names (`ScopeMember::remove_behind`, `KeptBehind`, `Lifecycle::purge(remove_behind)`) |
| `Lifecycle` | per-kind create/delete/restore/purge with announcement | "manager" (module owner of a lifecycle) |
| manager | owner of a kind's lifecycle | `SessionManager` is a register, not a lifecycle owner |
| controller | single writer of a document's attributes | `PersonalityController` is no writer |
| `LiveDocument`/`Writing` | live copy plus one change | — |
| hold / `SessionLocks`/`SessionHold` | cross-process ownership of a session | lock (`Locks`), keep (`Compensation::keep`) |
| lock / `Locks` | in-process procedure lock | `building_mentions`, `write_lock`, `read_lock` |
| compensation / undo / roll back / discard / take back | reversing a step | five words for one concept; "discard" means "delete and purge something just made" |
| removal / mark / deleted | soft delete | — |
| purge begun / `purging` | irreversible purge state | — |
| follow / follower | turning events into procedures, or into a live copy | `ControllerManager`'s `Follower` vs `SessionFollower`: two "followers" |
| reconcile | bring derived state in line on start | `follow_agents`, `channel::Start` |
| running / stored / unavailable | runtime state of session or channel | `Found`, `ChannelRun`, `ChannelEntry` |
| own project / shared project | — | — |
| participants group / members group / team | `Group` by where it lies | "companion" (no type) |
| take in / let go / join / leave / found / add / remove | the ways in and out | `Entry`, `ThreadEntry`, `ComingIn`, `Exit` |

## Change-history analysis

Commit tally by issue over `procedure/`, `session/`, `controller/`, `scoped.rs`, `lifecycle.rs`
and `kernel/mod.rs`:

| Issue | Commits |
|---|---|
| 593 | 30 |
| 602 | 10 |
| 590 | 8 |
| 560 | 6 |
| 598 | 5 |
| 557 | 5 |
| 601 | 4 |
| 564 | 4 |
| 562 | 4 |
| 607, 567, 554, 517, 516 | 3 each |

`session/manager.rs` alone has 157 commits, `session/mod.rs` 100 and `controller/session.rs` 88.

Classified:

- **Ownership moved (dominant).** 593 (R1–R6, 5a–5e) moved the lifecycle out of `SessionManager`,
  `SessionLoop` and `ChannelLoop` into procedures, then moved it again within the procedures (the
  "thin building blocks" step was halted and redone as R3–R6). 601 moved who owns the
  `SessionManager`. 593 R3c moved purging into `Lifecycle`. 554 moved find-or-make into the
  managers.
- **New feature needed parameters or methods.**
  - 602 (threads) added `TakeIntoThread`, `LetGoFromThread`, `ThreadEntry`, `Key::Thread`, and
    thread locks in `lock_letting_go` and `Follow::enumerate`.
  - 598 added `Close` with owned agents and the follower's second trigger.
  - 590 added `LetGo`, `let_go_where_not_running`, `reconcile` and `undo_take_in`.
  - 562 added `Exit::Leaving`. 564 added the controller methods that answer whether a document
    listed someone.
- **Bugs / races.** 458 (`ScopeHolders`), 492 (revisions), 500, 469 (removal id), 495, 62 and
  171 (in the 593 narrative).
- **Security tightening.** 516 and 517 changed signatures (stores and policies in their own
  crates, `Acting`), but barely the lifecycle's shape.

**After 593, did new features still force new types?** Yes:

- 602 added two procedure types, an entry enum and a key variant.
- 598 extended `Close` and the follower.
- 607 added `KeptBehind<Channel>` and `SessionManager::purge_channel` with plugins.
- 611 touched `procedure/session.rs` again.

The executor itself stayed stable (4 commits on `lifecycle.rs`, few on `executor.rs` and
`locks.rs`): **the mechanism is mature, the vocabulary above it is not.** Each new *place* (thread)
or *thing behind* (notes) multiplied types instead of adding a variant. Two generalisations would
have absorbed most of 602 and 607:

- "participation in a place" (F4/F5): a thread is one more place;
- "behind hooks on `Lifecycle`" (F1): a plugin's channel notes would be one more hook, not a new
  `KeepsBehind` impl plus a `SessionManager` field.

## Findings (ranked)

### F1 — One kind-lifecycle instead of five cooperating pieces (high value, confidence high)

**Where:**
- `lifecycle.rs:18` (`Lifecycle`);
- `scoped.rs:115` (`ScopeMember::lifecycle` and `remove_behind`);
- `behind.rs:26` (`KeptBehind`);
- `scoped.rs:368` (`ScopeHolders::require`, `keep_made`, `restore`);
- `group/manager.rs:258–329` (companion groups);
- `project/manager.rs` `make_own/discard_own/purge_own`;
- `session/manager.rs:274` (`purge_channel`).

**What is wrong.** "What happens when an entity of kind T is created, deleted, restored or
purged" is spread over five places:
- `Lifecycle` stores and announces;
- `ScopeHolders` guards the holder before and after;
- `ScopeMember::remove_behind` and `KeptBehind` remove what lies behind, under two names;
- the companion group is ordered by hand at 61 sites.

Every manager and procedure assembles them in the right order by hand. That is why the managers
of agents, workspaces, skills and artifacts look alike (family 3), why `purge_channel` exists,
and why 607 had to add a `KeepsBehind` impl and a `SessionManager` field.

**Proposal.** `Lifecycle<T>` holds what makes a kind's lifecycle complete:
- its **behind-hooks**: `Vec<Arc<dyn Behind<T>>>`, the owner's and the plugins' alike, replacing
  `ScopeMember::remove_behind`, `KeptBehind` and `KeepsBehind`;
- for `T: Scoped`, the **holder guard** (the current `ScopeHolders` logic inside `create` and
  `restore`);
- optionally a **companion** (the participants or members group, ordered first on create and
  restore, last on delete).

`create`, `restore` and `purge(ctx, id)` then do everything, and `ScopeMember` reduces to "this
kind's `Lifecycle`". `KernelBuilder::keeps_behind` registers a hook onto the kind's lifecycle.

**Replaces:**
- `KeptBehind`, `KeepsBehind` and `ScopeMember::remove_behind`;
- the public `ScopeHolders` API (internal afterwards);
- `ProjectManager::make_own/discard_own/purge_own`, `SessionManager::purge_channel` and
  `record_discarding_group`;
- most of the 61 group calls, and the `groups` fields of three controllers;
- the near-identical bodies of five manager lifecycles (they become one-liners or vanish into a
  generic `delete(ctx, id)` on `Lifecycle`).

**Cost.** A medium refactor across kernel and plugins (skills, artifacts, memory, notes).
`Lifecycle` gets `where T: Scoped` specialisations, or an optional guard object. Error types:
managers answer their own error, so `Lifecycle` stays in `StoreResult` and managers map.

**Conflicts.**
- 461 rejected "a generic member calling the managers' own operations" because those re-read and
  ask in the caller's name. This proposal goes the other way: the managers' operations become the
  generic's.
- 593 R3c made `Lifecycle` the one place for create/delete/restore/purge. This proposal completes
  that decision rather than contradicting it.

### F2 — The "scope holder" cascade is a concept, written three times (high, confidence high)

**Where:** `procedure/session.rs:649/738/909`, `procedure/channel.rs` `Delete`/`Restore`, and
`procedure/project.rs` `Delete` (54), `Restore` (139) and `remove_behind` (388).

**What is wrong.** Session, channel and project each repeat: mark the holder, record the undo,
`delete_lying_in`, `ScopeNotEmpty::require_empty`, `delete_participants`, and the inverse order
for restore. Nested holders are composed by hand: a session's own project is folded in with
`held_by(id, own)`, and a project's sessions with `delete_sessions` plus `all_or_nothing`.

**Proposal.** Building on F1, a `ScopeHolder` trait (`fn holds(&T) -> Vec<Scope>`) on the three
kinds. `Lifecycle::<T: ScopeHolder>::delete_with_scope(ctx, entity, removal, log)` does the
cascade and its compensation once. Recursion (project → sessions → own project) becomes "a holder
lying in a holder".

**Replaces:** three delete, three restore and three remove-behind bodies (about 250 lines),
`held_by`, `lying_in` and `delete_sessions`.

**Cost.** The cascade must accept a `Compensation`, so `Lifecycle` would know `Compensation`. That
is acceptable: `Compensation` knows nothing of locks. The rules differ per kind: a session's
channels are not marked with it, a project's sessions are deleted whole or not at all. Those
become parameters of the holder, not separate code paths.

**Confidence:** medium-high. The differences are real, but small next to the shared shape.

### F3 — Participation in a place: session ⊃ channel ⊃ thread (high, confidence medium-high)

**Where:** `procedure/participant.rs`, about 1190 lines: `TakeIn` 40, `LetGo` 168,
`TakeIntoThread` 262, `LetGoFromThread` 329, `Entry` 413, `ThreadEntry` 882, `ComingIn` 48,
`Exit` 178, and the `take_into_*`, `let_go_from_*` and `require_*` functions.

**What is wrong.**
- Coming in and going out are "one way in, asked for in N ways", but there are three entry enums
  over overlapping variants (`Founding` vs `FoundingThread`, and `Joining` meaning
  `JOIN`-for-session vs `GetChannel`-for-thread).
- There are four procedure types where two would do.
- Each level writes its own `require_*`.

The 602 commit added the thread as a third place by copying the pair.

**Proposal.**
- A `Place` (`Session(id) | Channel(s, c) | Thread(s, c, t)`), which is exactly `Key` minus
  `Participant` and `Project`; see F7.
- One `Entry { Added(HistoryAccess) | Joining | Founding }` and one `Exit`.
- Two procedures, `TakeIn { place, participant, entry }` and `LetGo { place, participant, exit }`,
  each walking down the place path, so that a newcomer to a thread is taken into the channel and
  the session first, as `thread::open` already does by hand.
- What differs per level (which `ActionType` "joining" asks; whether the document changes, since
  thread membership is not in the channel's document) is a `match` on the level in one function.

**Replaces:** `TakeIntoThread`, `LetGoFromThread`, `ComingIn`, `ThreadEntry`, `lock_thread_change`,
`require_thread_entry`, and the founder partition in `thread::open`.

**Cost.** One more `match` on place depth. The thread level changes no document and the others
do, so this asymmetry stays visible.

**Decisions.** 602 deliberately made thread participation "a set of threads" on the actor, not a
document change. That stays true here.

### F4 — "A procedure within a session" is an unnamed concept (medium, confidence high)

**Where:**
- 11× `lock_to_open` (`session.rs:421`) and 10× `session::open(kernel, &context, …)` in
  `carry_out`;
- `channel_for(&context, …)` right after, in `Reclassify`, `TakeIntoThread`, `LetGoFromThread`,
  `thread::Open`/`Close` and `channel::Delete`.

**What is wrong.** Nearly every procedure first opens its session (and starts it if needed), then
reaches a channel in the caller's name. This is a convention held by copy, not a type, and opening
can start a session as a side effect of any of them.

**Proposal.** A trait `InSession: Procedure`-helper, or a generic wrapper
`InSession<P: SessionStep>`:
- `enumerate` locks the session via `lock_to_open`, then delegates `P::lock(running, locks)`;
- `carry_out` opens the session, then calls `P::carry_out(&Arc<SessionLoop>, kernel, log)`;
- a `ChannelStep` variant also resolves `channel_for`.

The public types stay (`pub type Reclassify = InChannel<ReclassifyStep>`, or the struct keeps its
name and implements `ChannelStep`).

**Replaces:** about 10 copies of 6–10 lines each, and makes "this procedure may start the
session" visible in the type.

**Cost:** small.

**Decisions.** 593 decided that procedures are public types and never nested. A wrapper composes
a step in one procedure; it does not nest. No conflict.

### F5 — The cross-process hold sits beside the lock table (medium, confidence medium)

**Where:**
- `session/manager.rs:177` `hold`, and `holds: DashMap` (l.45);
- `Compensation::keep` (`compensation.rs:35`);
- the calls in `session.rs` (`establish` 293, `open` 451, `delete` 649, `restore` 738, `purge`
  873) and `project.rs` (`Lift`).

**What is wrong.**
- Six places remember to take `sessions.hold(id)?` next to `locks.exclusive(Key::Session(id))`.
- `Compensation` gained `keep` only to carry the hold.
- The hold has two lifetimes: for a procedure (delete, restore, purge, lift) and for the run
  (`start` stores it in `holds`, `stop_running` drops it).

**Proposal (two-lifetime aware).** Make the lock table aware of an optional
`SessionLocks` backend:
- `Locks::exclusive(Key::Session(id))` also tries the cross-process hold, unless this process
  already holds it as running, and returns `Deferred`/`RunsElsewhere` otherwise;
- the procedure-lifetime hold is released with the locks;
- the run-lifetime hold stays with `SessionManager::start`/`stop_running`, as now.

`Compensation::keep` and the six manual calls go.

**Cost.**
- `Locks::exclusive` becomes fallible with a second error than `Deferred`, which the executor
  turns into the procedure's error (`SessionError::RunsElsewhere`).
- The executor needs the `SessionLocks`. The executor is no longer purely in-process; that is
  honest about what it guards.

**Conflicts.** 593's *Done when* named the holds as a guard that stays beside the procedures, and
ARCHITECTURE.md *Managers and controllers* says so too. This proposal reopens that, for the
procedure-lifetime part only. Issue 122 (several instances, open) will need exactly this seam for
shared projects, whose deletion is today "serialised by a lock in one process alone"
(STORAGE.md, *Several instances*).

**Confidence:** medium. Worth it only if 122 is pursued; otherwise it is a cleanup of six call
sites.

### F6 — The controller family: uniform core, divergent edges (medium, confidence high)

**Where:** `controller/*`.

**Uniform and good.** `LiveDocument`/`Writing` (issue 358) is a sound generic.

**Divergent:**
- **Setters.** About 20 `update_x` wrappers each build one `…UpdateEvent` variant. 358 decided to
  keep the wrappers of the loops, not of the controllers. Proposal: a public
  `update(ctx, T::Update)` on each controller, keeping only the setters that do more
  (`update_approval_rules` validates, workspace `update_classification` asks the storage).
  About 15 methods go.
- **The shared-controller registry.** Five copies, and two four-way copies in `Follower`
  (`controller/manager.rs:135–270`, `Follower::take`/`catch_up`). Proposal:
  `Registry<K, C: Live>`, where
  `trait Live { fn id(); async fn reload(); fn take_over(&GlobalEvent) }`.
- **How changes from elsewhere are taken over.** Agent and user take the value from the event;
  workspace and project reload from the store; a personality reloads on every get. These
  differences are **documented, not without reason**: `AccessChanged` carries no list, and
  personality changes are never announced (STORAGE.md *Following changes*, issue 406). But one
  rule, "reload as stored on any `Updated` about it", would serve all four. It costs one store
  read per foreign change and removes two code paths. It also removes the requirement that every
  update event carry its resulting value.
- **`UserController`.** It is two writers: the profile (`change`, `write_lock`) and the
  `UserChannelState` (`mark_read`, `read_lock`). `mark_read` belongs to a per-user state writer
  next to the agent's state writer (its actor). It is a symmetry issue between users and agents:
  an agent's channel state is written by its actor, a user's by its controller.
- **`ChannelController` as announcer.** `announce_said`, `announce_waiting_changed` and
  `announce_delegation_let_go` are events of the running channel, not changes of the document.
  They sit on the controller because it knows the classification and address. Acceptable, but it
  breaks "the controller is the one writer of the document" as its one sentence.
- **`PersonalityController`.** It is no controller (no writer). Rename it to `LivePersonality`, or
  give personalities a manager and controller (see F12).
- **Error types.** Session, channel and agent answer `StoreResult`; workspace and project answer
  their kind's error. These are explained by "reached first", which shared kinds need. Justified.

### F7 — Three encodings of "where an object lies" (medium, confidence medium)

The three: `Key`, `Scope`, and `Address`/`Within`.

**Where:** `procedure/mod.rs:56` (`Key` with `path`/`parent`), `domain/scope.rs`
(`Scope::contains`/`holders`/`depth`), and `Stored::Within`/`Address<T>` (store area).

**What is wrong.** Session ⊃ channel is encoded three times, with three parent functions. Project
is a sibling in two of them. `Key::Thread` and `Key::Participant` are not entities but parts of
the runtime; `Scope::User/Group/Global` are name spaces.

**Proposal.** One `Place`/path type for the containment tree (`Session`, `Channel`, `Thread`,
`Project`), from which:
- `Key` = `Place` + `Participant(SessionId, ActorId)`;
- `Scope` = `Place`'s holders + `User`/`Group`/`Global`;
- `Address<T>` = the place of an entity.

**Decisions.** 335 deliberately kept `Scope` (name space) apart from enclosure and rejected a
`ChannelAddress` id. 556 (open) asks exactly this question for the stores. This proposal sides
with 556 option C plus a shared type, and would answer 556 too.

**Cost:** large, crossing store, events and domain. Recommend deciding it under 556, not here.

### F8 — `Kernel` is a service locator; procedures take all of it (medium, confidence medium)

**Where:** `kernel/mod.rs:136–323`, with 31 accessors (25 `pub`, 5 `pub(crate)`, 1 private).

**Grouped:**
- **policies (3):** `policies`, `access_policy`, `confidentiality`;
- **stores (4):** `entity_stores`, `state_store`, `history_store`, `transcript_store`;
- **lifecycle managers (7):** `group_manager`, `project_manager`, `agent_manager`,
  `workspace_manager`, `attachment_manager`, `session_manager`, `actor_manager`;
- **lifecycle machinery (3):** `procedures`, `scoped_entities`, `command_reaper`;
- **live state (2):** `controller_manager`, `participation`;
- **component and agent building (6):** `component_registry`, `agent_kinds`, `services`,
  `extensions`, `prompts`, `new_command_executor`;
- **identity and secrets (2):** `user_manager`, `secret_manager`;
- **misc (4):** `event_bus`, `approval_rules`, `views`, `seed`.

Procedures use about 15 of them (`entity_stores` 55×, `session_manager` 32×, `project_manager`
20×, …).

**Assessment.** CODING-GUIDELINES *Services are held, not fetched* names procedures as the one
deliberate exception (593 R3), and the reason holds: a procedure is one action across objects.
So `&Kernel` in `Procedure` is **justified**.

**The god-object smell is elsewhere:**
1. The kernel exposes managers that are pure building blocks of procedures (`project_manager`,
   `group_manager` and `agent_manager` are `pub`). Procedure-only machinery could sit behind one
   `pub(crate)` `Lifecycles` context (managers, scoped, session manager), which a procedure takes
   instead of `&Kernel`.
2. Callers lack a facade: tests rebuild one (`testing/mod.rs:882`, 11 methods), and REST and the
   TUI write `kernel.procedures().run(procedure::session::Delete::new(&ctx, id))` 33 times.

**Proposal.** Split the kernel's surface into context objects:
- `Kernel::lifecycles()` (`pub(crate)`), handed to procedures;
- `Kernel::sessions()`, a small public facade of verbs that build and run procedures,
  replacing the test facade and the entry-point boilerplate;
- leave the rest as is.

This makes "what does a procedure need" visible, and lets tests build less than a whole kernel.

**Cost:** medium; mostly signature changes in procedures.

### F9 — `SessionManager` mixes register, holds and lifecycles (medium, confidence high)

**Where:** `session/manager.rs:35`.

**What is wrong.** Four method groups with disjoint fields:
- register: `sessions`, `handles`, `start`, `running`, `running_ids`, `stop_running`, `find`;
- cross-process: `locks`, `holds`, `hold`, `forget`;
- lifecycles: `session_lifecycle`, `channel_lifecycle`, `purge_channel`, `kept_behind`, `groups`;
- undo support: `kernel`.

Its module doc needs "and" three times.

**Proposal.**
- Keep `SessionManager` as the register of running sessions (it owns `holds` for the run
  lifetime).
- Move the two lifecycles to the session's module manager position, or into the F1
  `Lifecycles` context.
- `purge_channel` dissolves into the channel `Lifecycle`'s behind-hooks plus companion.
- `kernel()` is only for `record_creation`, which could take `&Arc<Kernel>` from the executor
  (`carry_out` has `&Kernel`, so an `Arc` handle would be needed). Alternatively, make the undo a
  procedure-level step.

**Decisions.** 593 R3b/R5b put the lifecycles here ("the `SessionManager` holds them for sessions,
their channels and their own projects"), and 601 step 3 put the holds here. This proposal reopens
the cut, not the rule "whoever makes a change announces it".

**Cost:** small to medium.

### F10 — The procedure / building block / controller boundary differs by kind (medium, high)

- **The project a session lies in is a procedure (`session::Move`); the workspace attached to it
  is not.** `SessionLoop::update_workspace` (`session/mod.rs:541`) asks the permission, stores,
  holds live and shares, on the loop. That goes against CODING-GUIDELINES *Running objects*: "a
  loop does not act on other resources for its callers; it holds no forwarder to a workspace".
  Attaching shares a workspace with the session's group (a change across objects), exactly like
  `Move` shares a project. Proposal: `session::AttachWorkspace` as a procedure, or a
  `SessionController` method. Either way, not on the loop.
- **Shared projects.** Their create is a manager method, delete/restore/purge are procedures, and
  `lift` is a procedure calling the controller. Their own projects are made by
  `ProjectManager::make_own` inside session procedures.
- **Agents.** Create, delete, restore and purge are manager methods (no procedure). Deletion is
  then *followed* by a procedure (`participant::Follow`). `thread::Close` deletes agents through
  the manager from within a procedure.
- **Teams.** Create, delete, restore and purge go through the manager. Attribute changes also go
  through the manager, with a hand-written revision loop (`group/manager.rs:116`), not
  `LiveDocument`, since there is no controller ("a controller is made once something holds it
  live").
- **Personalities, templates and bundles.** No manager, no controller, no production writer
  except `seed`. They have only an `Unowned` lifecycle for scope cascades.

The single rule behind all this (ARCHITECTURE *Managers and controllers*: "procedures for
lifecycles touching several objects, managers for one-object kinds") is coherent. The exceptions
are `update_workspace` (on the loop) and the follow-on procedure for agent deletion.

### F11 — Running vs stored is branched by hand everywhere (medium, confidence medium)

**Where:**
- `Found` (`session/manager.rs:72`);
- `ChannelEntry`/`ChannelRun`/`Listed` (`session/mod.rs:181/193`);
- `lock_to_open` (shared if running, exclusive if not);
- `let_go_where_not_running` (`participant.rs:1041`);
- `project_of` (`session.rs:958`: running, stored or deleted);
- `channel::Start` (rebuild unavailable channels);
- `hold_unavailable`.

**What is wrong.** A session or channel document is changed through two paths: its live
controller when running, or a throw-away controller (`new_channel_controller` in
`let_go_where_not_running`) when not. And 10 procedures *start* a session just to change it.

**Judged against "Reconciled as it starts" (ARCHITECTURE *Principles*, 590).** That principle
says that what changes while an object does not run is stored in its document alone, and the
object reconciles on start. Procedures that start a session only to change it work against the
principle. `let_go_where_not_running` follows it.

**Proposal.**
- A procedure that changes a document of a stopped session writes it through a controller made
  for the stored document (as `let_go_where_not_running` already does), and does not start the
  session.
- `SessionLoop`/`Found` collapse into "the session's controller, running or not" plus "its loop,
  if running".
- `ChannelEntry` and `ChannelRun` merge (one enum, `Running(loop)`/`Unavailable(doc, cause)`).

This is also where issue 381 (unload idle channels) will need the same split.

**Cost:** medium. Starting on demand is user-visible (agents resume work). The current behaviour
is simple to reason about, so this is a choice, not a defect.

### F12 — Kinds without an owner (low–medium, confidence medium)

**Where:** `scoped.rs:343` (`Unowned`), `seed.rs`.

**What is wrong.** Personalities, session templates and component bundles are written only by
the seed (and tests). They have no manager, no controller and no announcements, but they lie in
scopes and are cascaded. As soon as a user may edit a personality (the agent-as-company epic 617
implies it), a fourth writing path appears.

**Proposal.** Give them a generic manager over F1's `Lifecycle` (create, delete, restore, purge,
update with revision retry). With F1, that is nearly free.

### F13 — Rollback has several forms (low, confidence high)

**Where:** family 9.

**What is wrong.** CODING-GUIDELINES *Rolling back* names `Compensation` and `roll_back_…`. In
practice there are also hand-written reverse loops (`GroupManager::delete_participants` and
`restore_participants`), a "run the undo by hand before recording it" (`take_into_channel`), and
local cleanups (`make_from_template`'s workspace, `WorkspaceManager::create`, `make_own`).

**Proposal.** Use `all_or_nothing` for all of them. With F1, the group cases vanish.

### F14 — Revision retry is written four times (low, confidence high)

**Where:** family 8.

**Proposal.** A generic `retry_written(store, ctx, id, |doc| change)` next to `Writing::change`,
used by `UserController`, `GroupManager::update` and `keep_participants`. Issue 492 decided the
behaviour ("every writer a way to retry"), not that each writer writes its own loop.

## Procedures

### 1. Is the concept sharply defined?

Stated in one sentence, as the code actually does it: **"A procedure is an operation over
objects of the session/project tree that must hold some of them against other such operations;
it enumerates and locks them, checks the state and the permissions once, and carries the change
out step by step with a compensation log, in a task of the executor's."**

The docs' sentence, "one change of a lifecycle across the objects it touches"
(ARCHITECTURE.md; `procedure/mod.rs:104`), is **not kept by the code**. Several procedures change
no lifecycle:
- `channel::Reclassify` and `session::Move` change attributes (593 made them procedures because
  they *conflict structurally*);
- `channel::Start` rebuilds runtime objects;
- `session::Open` and `Stop` change only what runs;
- `participant::Follow` is a reaction, not a request.

The real criterion, applied consistently, is *conflict*: does the change cross another change of
the same objects? That is a good criterion. The name and docs should say it: "a guarded change",
not "a lifecycle change".

The surrounding rules are kept:
- **Entry points make procedures:** REST, terminal, commands (`CommandContext::carry_out`,
  `command/mod.rs:106`), the follower, and plugin writers. Yes.
- **The executor runs them in its own task, refusing nesting:** `executor.rs`, task-local
  `CARRYING_OUT`. Yes.
- **`Key` locks top-down with deferral:** `locks.rs`. Yes. The plan types are honest (`Plan`
  carries read errors).
- **`Compensation`:** yes, but it is not the only undo (F13), and it carries a foreign guard
  (`keep`, F5).
- **"Building blocks neither lock nor check":** true for *locking*. Not true for *checking*, and
  593 R5r says so on purpose ("who acts enforces"). `ChannelLoop::open_thread`, `close_thread`
  and `reclassify` enforce, and stores enforce on write. The procedures in turn ask "ahead" what
  the store asks again (e.g. `to_restore`, `session.rs:795`). So permissions are checked once
  *as a decision* and again *as enforcement*. That is consistent with R5r, but the docs'
  "checks the permissions, once" overstates it.
- **Commands as entry points:** commands live in the procedure's world cleanly (commands
  `channel/create`, `delete`, `join`, `leave`, `participant/add`, `remove` all go through
  `carry_out`).

### 2. Should procedures be THE mechanism for every guarded change?

Assessed guard by guard:

| Guard | Absorb into procedures? | Verdict |
|---|---|---|
| `SessionManager::hold` (cross-process) | **Partly.** The procedure-lifetime hold can be acquired by the lock table for `Key::Session` (F5). The run-lifetime hold must stay with the running session. | Absorb the procedure part if 122 is pursued. |
| `ScopeHolders` (check before and after a write into a scope) | **Possible, at a cost.** A manager's `create`/`restore` of a scoped kind would become a mini-procedure locking `Key::of(holder)` shared, which removes `keep_made`/`keep_restored` (writing and then taking back). But the executor is in-process, and `ScopeHolders`' check-after-write works across processes through the store. Every agent, workspace, skill and artifact create would go through the executor, including from within procedures (nesting is forbidden, so a `Locks` would have to be passed down). | **Justified exception today.** Fold it into `Lifecycle` (F1) so that it stops being a separate concept. Absorb it only when the lock table is cross-process (F5/122). |
| Manager lifecycles without a procedure (agent, workspace, team, skill, artifact) | They change one object. Their effect on running channels is followed (`Follow`). 593 kept them out ("nothing anybody else reaches is locked or changed"). | **Justified**, given F1 removes the duplication. The cost of making them procedures (executor round-trip, no nesting) buys nothing beyond `ScopeHolders`. |
| `ChannelLoop::building_mentions` | Orders two rebuilds of one derived value inside one object. | **Justified.** It guards no lifecycle (593 says so); it is an internal lock of the object. |
| Revision checks (492) | Optimistic concurrency per document, across processes. | **Orthogonal and right.** Procedures order *structure*; revisions order *attribute writes* that no procedure orders. Not absorbable, and it should not be. |
| `LiveDocument` write lock / `UserController` locks | In-process ordering of the live copy and the announcements. | Justified (implementation of the single writer). |
| `purging` flag, `Removal` id | Store-side states that make purge and restore safe across processes. | Justified (they are state, not locks). |
| `ProcedureExecutor::admitting` | Shutdown. | Part of the executor. |

**Conclusion.** Procedures should stay the mechanism for **structural** conflicts; revisions are
the mechanism for **attribute** conflicts. Two of the remaining guards (`hold` for procedures,
`ScopeHolders`) are structural and are outside procedures only because the executor is
in-process. Making the lock table optionally cross-process (F5) is the one change that would let
procedures absorb them. Without it, they are justified exceptions. They should not be separate
*concepts*, though: fold `ScopeHolders` into `Lifecycle` (F1) and the hold into `Locks` (F5).

### 3. Are the procedure types a uniform family?

- **The shells are uniform:** a `{context, ids}` struct, `new`, a lock pattern, and a `carry_out`
  that calls a free function. That uniformity is boilerplate a generic removes in part (F4:
  `InSession`/`InChannel` steps). The shell-plus-free-function split is **justified**: the free
  functions (`session::delete`, `restore`, `purge`, `participant::take_in`, `let_go_from_session`)
  are reused by other procedures (`project::Delete` deletes sessions, `thread::Close` lets agents
  go, `session::Create` takes founders in), and 593 forbids nesting.
- **Verbs × kinds is not the real family.**
  - Create/Delete/Restore/Purge × Session/Channel/Project share the **scope-holder cascade**
    (F2); that is what a generic should capture, below the procedure, in `Lifecycle`.
  - TakeIn/LetGo × Session/Channel/Thread share **participation in a place** (F3).
  - A generic `Delete<K>` procedure would not help much: locking differs per kind (a session's
    project shared, a project's sessions exclusive, a channel's session to open), and the
    checks differ.
- **The boundary procedure / building block / `Lifecycle` is not drawn in one place for every
  kind:**
  - sessions and channels: procedure → `SessionManager` lifecycles → store;
  - projects: procedure → `ProjectManager::lifecycle()` (shared) or `make_own`/`purge_own`
    (own);
  - agents and workspaces: the manager, with no procedure;
  - groups: inside both;
  - the workspace attachment: the loop (F10).

  F1 plus F9 would put every kind's lifecycle in its `Lifecycle` (with hooks), every multi-object
  orchestration in a procedure, and nothing in loops.

### 4. Procedures, commands and the channel's `run`: one concept?

There are three layers, and they are **rightly separate**, but they lack one named shape:

- **Request (entry):** a command (`ChannelCommand::execute`, gated by `ShowCommand` and
  `ExecuteCommand`), a REST handler, a tool, or the follower. It turns an outside request into a
  procedure.
- **Procedure:** the guarded change across objects.
- **Step (`ActorChange`, `channel/mod.rs:304`):** a request into one object's own loop, answered
  once carried out (`Answer`). It serialises within the object. Procedures wait for these answers
  while holding their keys.

Commands and tools are both "an operation someone asks for, checked (`ExecuteCommand` /
`ToolExecutor` approval) and carried out". At that level they are one concept. That matters for
the maintainer's goal that commands could be offered to agents as tools: since commands are thin
entry points over procedures, **a tool that runs a procedure is the same entry point**. Nothing in
the procedure layer distinguishes users from agents. The `SecurityContext` carries who acts.
So the separation request → procedure → step is sound.

- **Do not merge procedures into commands:** procedures have callers that are not commands
  (REST, follower, plugins).
- **Do not merge `ActorChange` into procedures:** it serialises the actor loop's own flow
  (`Delegate`, `DrawIn`), which 593 deliberately kept outside procedures.

**What could be unified:**
- Procedures and `ActorChange` both "ask, then get an answer when carried out". The executor's
  `run(P) -> Output` and `ChannelLoop::request(change) -> Answer` are the same idea at two
  levels. Naming that shape (e.g. both return a typed `Answer<T>`) would make the layering
  readable.
- `SessionLoop::procedures()` and `CommandContext::carry_out` are two access paths for entry
  points inside a session. That is fine, but a facade (F8) would make it one.

## Ways to change an entity today (task a)

**Ways to write:**

| # | Way | Kinds | Where |
|---|---|---|---|
| W1 | Procedure via `ProcedureExecutor`, using building blocks | session, channel, shared-project lifecycle, participants, threads, move, reclassify, lift | `procedure/*` |
| W2 | `Lifecycle<T>` create/delete/restore/purge/discard/purge_for_good | every kind with a manager; the building block of W1 and W3 | `lifecycle.rs:18` |
| W3 | Manager method without a procedure | agent, workspace, team, skill, artifact, shared-project create | `agent/manager.rs:93…`, `workspace/manager.rs:92…`, `group/manager.rs:66…` |
| W4 | Cascade through `ScopedEntities` (in the caller's name) | everything lying in a scope | `scoped.rs:283/310/330` |
| W5 | Controller via `LiveDocument`/`Writing::change` (revision retry) | session, channel, agent, workspace, project attributes; session and channel participants and channel list | `controller/document.rs:235` |
| W6 | `UserController::change` (own loop); `mark_read` writes state | user profile; user channel state | `controller/user.rs:192/244` |
| W7 | Manager with its own revision loop | team attributes | `group/manager.rs:116` |
| W8 | Companion writer in the kernel's name | participants and members groups | `group/mod.rs:169`, `group/manager.rs:258–329` |
| W9 | A loop acting directly | session workspace (`SessionLoop::update_workspace`); channel reclassify, open/close thread (as steps) | `session/mod.rs:541`; `channel/settings.rs:36`, `channel/threads.rs:141/196` |
| W10 | Throw-away controller for a stopped document | channel participants of a stopped or restored channel | `participant.rs:1041` |
| W11 | Store directly | seed (`create_unless_taken`), `UserManager` (user records), `Unowned` kinds | `seed.rs:200`, `scoped.rs:343` |

**Guards:**

| # | Guard | Guards against | Scope | Where / issue |
|---|---|---|---|---|
| G1 | `Key` locks | structural change vs structural change | in-process | `locks.rs`, 593 |
| G2 | `SessionManager::hold`/`SessionLocks` | two processes running or changing one session | cross-process | `session/manager.rs:177`, 554 |
| G3 | `ScopeHolders` | writing into a scope whose holder is being deleted | cross-process via store | `scoped.rs:368`, 458 |
| G4 | revision (`Outdated`) | lost update of a document | cross-process | store, 492/500 |
| G5 | `LiveDocument` write lock | order of the live copy and announcements | in-process | `document.rs`, 358 |
| G6 | `UserController` write and read locks | profile writes; user state puts | in-process | `user.rs` |
| G7 | `purging` (purge begun) | restore crossing purge | cross-process | store, 492/496 |
| G8 | `Removal::id` | restoring what went with which deletion | data | 469 |
| G9 | name uniqueness | two of a name | cross-process | store, 250 |
| G10 | `Compensation` / `all_or_nothing` | partial failure | per procedure | 593 |
| G11 | hand-written rollbacks | partial failure | local | family 9 |
| G12 | `building_mentions` | stale rebuild | in-object | 585 |
| G13 | executor `admitting` | change during shutdown | process | 593/297 |
| G14 | `MemoryManager` per-agent lock (plugin) | concurrent turn commits | in-process | memory plugin |

That is 11 ways to write and 14 guards. **F1, F5, F13 and F14 together remove W8, W10 (into W5),
G11, and the separate identities of G2 (procedure part) and G3.** G4, G5, G7, G8, G9 and G12 are
justified as they are.

## User/agent asymmetries in this area

| Asymmetry | Where | Verdict |
|---|---|---|
| Template users must exist; template agents are found or made | `template.rs` `resolve_participants`, `TemplateParticipants` | **Justified:** an agent can be made, a person cannot. |
| Only users own sessions, workspaces, teams and projects (`OwnerNotAUser`) | `procedure/session.rs` `make_from_template`; `workspace/manager.rs` `create`; `group/manager.rs` `create`; `Session::new_own_project` | A policy, not a technicality. It blocks agents from starting sessions on their own (relevant to 612, 617, 618). Worth revisiting: an agent's session could be owned by the agent's owner, with the agent as initiator, as `SecurityContext::of_agent` already models delegation. |
| Project members and teams are users only | domain `group.rs` (`of_project`, `team`) | Same policy. Agents reach projects through session participant groups. Inconsistent with participant groups, which include agents. |
| The follower follows `Agent` deletion only | `follower.rs` `follow` | Justified: users are not soft-deleted by the system (records are the system's). If users become deletable, the same `Follow` must cover them. Generalise to `Participant` when that happens. |
| User channel state is written by `UserController`, agent channel state by its actor | `controller/user.rs:244` | An unjustified asymmetry of *writer*: both are "a participant's state in a channel". See F6. |
| Joining "their own agent" needs the owner's act | `Participation::require_own_act` | Justified (delegation). |

## Rejected ideas / justified specialisations

- **One generic `Delete<K>/Restore<K>/Purge<K>` procedure per kind:** rejected. Locking and checks
  differ substantively per kind. The shared part belongs in `Lifecycle` (F1/F2), not in the
  procedure.
- **Making every manager lifecycle a procedure:** rejected for now (see *Procedures* §2).
- **Absorbing revision checks into procedures:** rejected. They are orthogonal and cross-process.
- **Removing `&Kernel` from `Procedure`:** rejected as a goal in itself. The guideline's exception
  is sound. A narrower context (F8) is an improvement, not a fix.
- **Merging `ActorChange` with procedures:** rejected. They are different levels.
- **The shell + free-function split in procedures:** justified, by reuse without nesting.
- **Agent vs workspace vs project controller error types:** justified.
- **`SessionTemplate::build` returning a tuple:** justified by the guideline's explicit exception.
- **`Unowned` announcing nothing:** consistent while nothing announces those kinds. It is to be
  revisited with F12.

## Open questions

1. Is issue 122 (several instances) on the roadmap? That decides whether F5 (cross-process lock
   table) is worth it, and with it whether `ScopeHolders` can become a lock instead of a
   write-then-take-back.
2. Should `procedure` be renamed in its docs from "change of a lifecycle" to "guarded change"
   (the criterion the code applies), or should `Reclassify`, `Move`, `Start`, `Open`, `Stop` and
   `Follow` be argued back into "lifecycle"?
3. Should procedures start a stopped session in order to change it (F11), or write the stored
   document and let the session reconcile when it starts (590's principle)?
4. May agents own sessions, projects or workspaces (on behalf of their owner)? Several
   `OwnerNotAUser` checks stand between the current design and the epics 612, 617 and 618.
5. Should F7 (one place/path type for `Key`, `Scope` and `Address`) be decided within 556?
