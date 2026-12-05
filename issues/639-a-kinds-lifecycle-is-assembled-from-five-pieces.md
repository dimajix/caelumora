# 639 — A kind's lifecycle is assembled by hand from five pieces at every manager and procedure

**Status:** in progress
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** What happens when an entity is made, deleted, restored or purged is spread over `Lifecycle`, `ScopeHolders`, two names for what lies behind it and the group of its participants ordered by hand at 61 call sites, so that five managers look alike, the cascade of a scope's holder is written three times for each verb, and the `SessionManager` is a register, a guard and two lifecycles at once.

## The problem

- `Lifecycle` (`caelumora-kernel/src/lifecycle.rs:18`) stores and announces; `ScopeHolders`
  (`scoped.rs:368`) guards the holder before and after a write; `ScopeMember::remove_behind`
  (`scoped.rs:131`) and `KeptBehind` (`behind.rs:26`) remove what lies behind - one concept, two
  names; the companion group (`keep_participants`, `delete_participants`, ...) is ordered by hand
  at 61 call sites outside `group/`. Hence `ProjectManager::make_own/discard_own/purge_own`,
  `SessionManager::purge_channel`, `record_discarding_group`, and the near-identical lifecycles of
  `AgentManager`, `WorkspaceManager`, `SkillManager`, `ArtifactManager` and teams.
- The cascade of a scope's holder - mark, record the undo, delete what lies in the scope, check
  `ScopeNotEmpty`, delete the groups - is written for sessions, channels and projects, three times
  each for delete, restore and purge (`procedure/session.rs:649, 738, 909`, `procedure/channel.rs`,
  `procedure/project.rs:54, 139, 388`).
- `SessionManager` (`session/manager.rs:35`) is the register of running sessions, the
  cross-process holds, the lifecycles of sessions and channels and `purge_channel`.
- Rollbacks are written by hand beside `Compensation` (`GroupManager::delete_participants`,
  `take_into_channel`'s `taken_back`, `make_from_template`, `WorkspaceManager::create`).

Issue [607](607-an-agent-s-notes-are-built-into-the-kernel.md) had to add a `KeepsBehind` impl and
a `SessionManager` field for the notes of a channel.

## Why it matters

Every new kind that lies in a scope, and every plugin that keeps something behind an entity,
assembles the pieces again, in the right order, by hand.

## Decided

With the maintainer on 2026-11-29 (answer 10 of the architecture review): the session's own
project stays, as issue [467](467-projects-hold-what-outlasts-a-session.md) decided; its lifecycle
becomes the session's companion, as the group of its participants is.

With the maintainer on 2026-12-05, as the plan was put before him:

- **What lies in a holder is the domain's to say, in one place.** A `Holder` - a session, a
  channel, a project - holds a scope (`holds`); what of a kind lies in a holder is the kind's
  condition (`LiesIn<H>::lying_in`): by its scope for every kind that has one, a session in a
  project by `Filter::in_project`, since where a session lies can change and stays a value of its
  document. What lies in a holder that is a holder itself - a session's own project, a project's
  sessions - lies in it with what lies in that one. Today the kernel writes these conditions
  itself, at four places (`held_by` and `lying_in` in `procedure/session.rs`, `in_project` in
  `procedure/project.rs`, `GroupManager::lying_in`, the list of channels in
  `procedure::session::remove_behind`). The containment as one address (review T8) is left to
  [556](556-what-an-id-lies-in-is-found-by-searching.md).
- **How a kind goes with its holder is the kernel's**, by one of three relations: what lies in it
  (`ScopedEntities` - deleted and restored as far as the caller may, what is left refusing the
  holder's deletion, purged in the kernel's name: the members of scopes and a project's
  sessions), a companion (in the kernel's name, all or none: the groups of participants, a
  session's own project), and what lies behind it (`KeptBehind` - removed as it is purged or
  discarded: a session's channels, an agent's state, a workspace's place, the plugins' documents).
- **The cascade of a holder is written once, in the procedures** (`procedure::holder`), generic
  over the holder, asking the domain and the three relations; not on `Lifecycle`, as the review
  proposed (T7.4): there it would need the kernel - to delete the sessions of a project, to stop a
  running one -, `Compensation` and `ScopedEntities`, and close a cycle between the lifecycles of
  sessions and projects.
- **A manager stays the one owner of its kind's lifecycle, `Lifecycle<T>` its tool**, made
  complete: stored and announced, asked ahead, the holder of the scope guarded, what lies behind
  removed, the companions with it. The manager says only what its kind adds - making a document
  from its spec with the services of its kind, the rules of its kind on the verbs, its error type -
  and keeps its verbs (`delete`, `restore`, `purge`); making them generic is a simplification for
  later, not part of this. Where the verbs hold objects against each other - sessions, channels,
  projects - they are procedures, carried out by the `Lifecycle` the kind's manager holds. There is
  no lifecycles context, against the consideration below.
- **The register of running sessions becomes an object of its own**; the `SessionManager` keeps
  the lifecycles of sessions and their channels, as the `ProjectManager` keeps the projects'. This
  meets the aim of *Done when* - no object is a register and a lifecycle at once -, not its
  wording.
- **One `Lifecycle<Group>`**, owned by the `GroupManager`; the controllers and the companions are
  given it. The controllers' keeping the groups in step with the participants stays outside this
  issue.
- Open: the order of the companions as they are made, deleted, restored and purged; whether
  `Lifecycle` asks ahead itself (`require_creatable`, proposed for the managers, which ask before
  anything else is read, issue 312); the registrations at the `KernelBuilder`; the error type of
  what lies behind (`StoreError::Backend` for every hook).

## Considerations

- `Lifecycle<T>` holds the kind's behind-hooks (the owner's and the plugins' alike), the holder
  guard for scoped kinds, and an optional companion; `create`, `delete`, `restore` and `purge` do
  everything. `KernelBuilder` gets one registration instead of `scope_member` and `keeps_behind`.
- A `ScopeHolder` trait on sessions, channels and projects; the cascade with its compensation once,
  parameterised by what differs per holder.
- `SessionManager` keeps the register of running sessions and their run-lifetime holds; the
  lifecycles move to a lifecycles context (with
  [636](636-a-procedure-is-defined-as-a-lifecycle-change.md)).
- Rollbacks by `all_or_nothing`.
- Issue [461](461-scope-members-repeat-their-loops.md) rejected a generic member calling the
  managers' operations; this goes the other way, the managers' operations become the generic's.
  593 R3c made `Lifecycle` the one place; this completes it.

## Plan

Planned on 2026-12-05, each step reviewed and committed on its own, each naming the behaviour it
changes:

1. What lies behind an entity is one concept: `KeptBehind<T>::remove_behind(&T)` on `Lifecycle`,
   implemented by whoever keeps it; `ScopeMember::remove_behind` and
   `SessionManager::purge_channel` go.
2. `Lifecycle::discard` and taking back what was put into the scope of a holder gone meanwhile
   (`ScopeHolders::keep_made`) are one purge with what lies behind.
3. The guard of the holder of a scope moves into `Lifecycle`; `ScopeMember` and `Unowned` go.
4. The companions, and asking ahead, in `Lifecycle`; the groups' and the own project's lifecycle
   pieces at the managers go.
5. What lies in a holder is the domain's to say (`Holder`, `LiesIn`), without a change of
   behaviour.
6. The cascade of a holder once (`procedure::holder`), its undo by `all_or_nothing`.
7. The register of running sessions is an object of its own; then the documents (see *Done when*).

A prototype in `work/` checks the bounds of steps 3 to 6 before step 3: the guard and the
companion over `Lifecycle<T: Stored>`, with the channel as holder, and `LiesIn`.

## Done when

- A kind's lifecycle is complete in its `Lifecycle`; no manager or procedure orders companions,
  holders or what lies behind by hand; the cascade of a holder is written once; `SessionManager`
  is the register of running sessions.
- Discarding what was made for a procedure that failed (`Lifecycle::discard`) removes what lies
  behind it, as purging it does.
- The documents state the cut, sharpened where they describe it otherwise: what a manager is and
  what its `Lifecycle` is (CODING-GUIDELINES, *A module's manager*; PATTERNS, *Manager* and
  *Building block*; ARCHITECTURE), what lies in a holder and how it goes with it (CHANNELS,
  PROJECTS, STORAGE), what a plugin registers (PLUGINS), and where the holder of a scope is asked
  (PERMISSION-CHECKS).

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T1.3,
  T7.4, T7.5), with the maintainer's answer to its question 10.
- **2026-12-04** — From issue 659, step 9i: `Lifecycle::discard`, which takes back a document made
  for a procedure that failed, purges the document alone (`purge_for_good`) and leaves what lies
  behind it, which a purge removes. Taking back a channel's creation (`procedure::channel::Create`)
  so left its state in the `StateStore`; since 659 it deletes it by hand
  (`StateStore::delete_channel`), but not its attachments nor what plugins keep behind it
  (`KeptBehind`) - nothing is said in a channel before its founders have joined, but in the moment
  a running channel is listed before they all have. What lies behind a channel is listed by hand in
  two places so: there and in a session's purge (`procedure::session::remove_behind`, then
  `SessionManager::purge_channel`). With the behind-hooks in `Lifecycle<Channel>`, `discard` runs
  them too, and both lists go.
- **2026-12-05** — Planned with the maintainer (*Decided*, 2026-12-05, and *Plan*): what lies in a
  holder is the domain's to say, how it goes with it the kernel's by three relations, the cascade
  once in the procedures; a manager stays the owner of its kind's lifecycle, `Lifecycle` its tool;
  the register of running sessions becomes an object of its own. The documents are sharpened at
  the end of the work (*Done when*). Counted again, the companion groups are ordered by hand in 42
  lines of 9 files outside `group/`, 14 of them the controllers keeping the groups in step with
  the participants, not 61.
