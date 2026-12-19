# 684 — Plugins keep their controllers past the kernel's registry

**Status:** open
**Type:** question
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The kernel keeps the controllers it holds per instance in a `LiveRegistry`, weakly, dropping those nobody holds, while the memory's and the notes' managers keep theirs in a map of their own, strongly, until their agent or channel is removed, since the registry is not the plugins' to use: should it be?

## The problem

Issue [677](677-a-kind-without-a-controller-has-its-attributes-written-by-its-manager.md) gives
the memory of an agent and its notes in a channel a controller per document
(`MemoryController`, `NotesController`), which holds the numbers of new entries handed out and the
lock of the commits. Their managers keep them for the process, in a `Mutex<HashMap<_, Arc<_>>>`
each, and drop them as their agent or channel is removed (`KeptBehind`).

The kernel keeps the controllers it holds per instance - of sessions, channels, agents, users,
workspaces, projects, of a channel's state and a user's in it - in a `LiveRegistry`
(`caelumora-kernel/src/controller/registry.rs`), which holds them weakly and drops the entries of
those nobody holds any more as a new one is kept. The registry is `pub(super)` to the kernel's
controllers, so a plugin cannot use it, and the two managers keep a second form beside it.

## Why it matters

Two ways of keeping the controllers of an instance, one in the kernel and one per plugin, which a
third plugin with a controller of its own would copy again. Held weakly, the controllers of the
memory and the notes would need no removal of their own as their documents go.

## Considerations

- **Keep them strongly, as built** (decided for issue 677): a controller holds the numbers it
  handed out, and dropped while a reservation is not committed yet it could hand a number out
  twice; how many there are is bounded by the agents, and the agents and channels, that wrote.
  STORAGE.md names the reason.
- **Open the `LiveRegistry` to plugins and keep them in it**: one form for every controller held
  per instance. Whether a reservation survives depends on whether the writer of a work holds its
  controller from `reserve_id` to the commit - `MemoryUse` and `NotesUse` hold it for as long as
  they live -, which is to be checked before.

## Done when

- The controllers plugins keep per instance are kept as the kernel's are, or the second form is
  kept by decision, with its reason.

## History

- **2026-12-07** — Opened from the review of step 12 of issue
  [677](677-a-kind-without-a-controller-has-its-attributes-written-by-its-manager.md), as a
  question: kept strongly there, by decision.
- **2026-12-18** — Answered by the design of epic [692](692-epic-a-service-architecture.md) (section
  4): the entity machinery, the `LiveRegistry` of the controllers with it, becomes a library every
  service with a kind of its own builds on, the kernel's as the plugins'; the registry is
  everybody's. Whether the memory's and the notes' controllers are kept in it, weakly, is decided as
  it moves ([694](694-the-entity-machinery-into-a-library.md)), with the check of whether a
  reservation survives.
- **2026-12-19** — Answered further: the `ControllerManager` dissolves (decided by the
  maintainer, the design's section 7), and `LiveRegistry`, `Follows` and the check on handing a
  controller out become public in the entity library, generic and knowing no kind
  ([694](694-the-entity-machinery-into-a-library.md)). Every service holds the registry of its own
  kind, and the memory and the notes keep their controllers in a `LiveRegistry` of their own, as
  every other service; the check of whether a reservation survives a weak entry is made as they
  move.
