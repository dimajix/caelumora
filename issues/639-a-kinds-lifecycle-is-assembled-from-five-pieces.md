# 639 — A kind's lifecycle is assembled by hand from five pieces at every manager and procedure

**Status:** open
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

## Done when

- A kind's lifecycle is complete in its `Lifecycle`; no manager or procedure orders companions,
  holders or what lies behind by hand; the cascade of a holder is written once; `SessionManager`
  is the register of running sessions.
- Discarding what was made for a procedure that failed (`Lifecycle::discard`) removes what lies
  behind it, as purging it does.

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
