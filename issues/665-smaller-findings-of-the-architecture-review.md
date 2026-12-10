# 665 — Smaller duplications of the core that no other issue of the architecture review carries

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** A handful of small duplications and misplaced methods remain from the architecture review - a participant's security context built twice, three "own" checks, two message lookups, control written per target, a controller that announces what is no change of its document, live predicates beside their page filters, two byte stores with two path types.

## The problem

From Appendix A of the review:

- `ResolvedParticipant::context` and `context_in` build the same context twice
  (`caelumora-kernel/src/channel/resolved.rs:154-182`).
- `Participation::require_own_act`, `require_own_leave` and `require_own`
  (`channel/participation.rs:62-121`) differ by whether the system may act and in which context.
- `ChannelLoop::message` and `said_in` (`channel/history.rs:67-91`) make the same store call.
- `cancel`/`cancel_actor` and `wakeup`/`wakeup_actor` (`channel/control.rs:25-190`) differ by
  their target.
- `ChannelController` announces the running channel's facts (`announce_said`,
  `announce_waiting_changed`, `announce_delegation_let_go`, `controller/channel.rs:255-300`), one
  method per custom event.
- `ControllerManager` also answers whether an agent exists, owner contexts and actor names
  (`controller/manager.rs:124, 274, 297`); the reaper builds a participant's context by kind
  (`workspace/reaper.rs:178-205`).
- Live predicates and their page filters written twice (`Envelope::is_shown_in_line` and
  `Filter::shown_in_line`, ...), each pair held by a test.
- Workspace storage and content storage: `ContentStorage` keys are strings validated per backend
  (`content/local.rs:62-67`), while workspaces have `WorkspacePath`; both bound what may be put into
  them (`destination`).
- `ContentRef` carries three per-copy transient fields (`caelumora-domain/src/content.rs:41-53`).
- Groups share their holder's UUID (`GroupId::of_session`), so that a bare UUID names no kind.

From the reviews of the work since:

- `Admitted` names two things: what the door of a running channel lets in
  (`caelumora-kernel/src/channel/door.rs`), and a policy's `Admission` as a condition of SQL
  (`caelumora-store-postgres/src/access.rs:66`); the second would be `AdmissionCondition`.

## Why it matters

None is large; each is a second way of doing one thing, which AGENTS.md asks to move to one place.

## Considerations

- Each item is a step of its own, taken when its module is changed anyway, or skipped where the
  rule on one-line helpers argues against a function.
- The `announce_*` methods become one generic custom announcement; the content of `SAID` stays
  (issue [404](404-unread-and-mentions-in-overview.md) rejected a content-free event).
- Merging workspace and content storage is rejected (an object store has no directories, moves or
  shell); one validated path type and one `destination` concept are proposed.

## Done when

- Each item is done or decided against, with a History entry here.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md),
  Appendix A).
- **2026-12-02** — The name `Admitted`, which two types bear, added from the review of issue 658,
  step 9.
- **2026-12-10** — From [689](689-the-channel-loop-holds-its-actors-tasks-and-table-itself.md):
  `message`, `said_in`, `rejoining` and `attending` read the store or the state alone; 689 leaves
  them to their owners, and the store call `message` and `said_in` make twice stays this issue's.
