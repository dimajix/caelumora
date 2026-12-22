# 684 — Plugins keep their controllers past the kernel's registry

**Status:** done
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The kernel keeps the controllers it holds per instance in a `LiveRegistry`, weakly, dropping those nobody holds, while the memory's and the notes' managers keep theirs in a map of their own, strongly, until their agent or channel is removed, since the registry is not the plugins' to use and a controller dropped would hand out again the numbers it reserved.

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
  they live -, which is to be checked before. Checked: it does not survive (History of
  2026-12-19).
- **Store the reservation, and keep them weakly** (decided 2026-12-19): `reserve_id` stores the
  highest number handed out in the document, so that a controller made anew counts on from it, and
  the managers keep their controllers in a `LiveRegistry` of their own, as every service. It
  changes behaviour and stored data, so it is a step of its own after
  [694](694-the-entity-machinery-into-a-library.md), which makes the registry public.

## Done when

- The controllers plugins keep per instance are kept as the kernel's are, weakly in a
  `LiveRegistry`, the memory's and the notes' reservations stored in their documents.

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
- **2026-12-19** — Checked as the plan of [694](694-the-entity-machinery-into-a-library.md) was
  written: a reservation does not survive a weak entry. The controller holds it in memory
  (`next_id`, counted on from the memory as stored), and nothing holds the controller between
  `reserve_id` and the commit, the writer face being made anew for each ask. Decided by the
  maintainer: the reservation is stored, not held - `reserve_id` stores the highest number handed
  out in the document -, so that the memory's and the notes' managers keep their controllers
  weakly in a `LiveRegistry` of their own, as every service, and - once `reserve_id` writes on the
  revision it read (issue 492) - two processes sharing the stores (issue 554) no longer hand out
  one number twice. Not the turn holding its writer, for which the agent side has no holder. A
  step of its own after 694, which builds on the public registry; this issue is its issue.
- **2026-12-19** — Taken into epic [692](692-epic-a-service-architecture.md) as the step after its
  step 3, from epic [632](632-epic-architecture-of-the-core.md): a refactoring now, its question
  answered. *Considerations* names the option decided, *Done when* that option alone, and the
  *Summary* the reason the second form was kept, in place of its question.
- **2026-12-22** — Step 1 done, decided with the maintainer: the reservation lies in the ledger.
  `Ledger<K>` is no longer an alias of the chain but the chain with the highest number handed out
  (`reserve`, `is_new`), and an entry added counts as handed out. `reserve_id` stores it in the
  work's name under the controller's lock, making the memory or the notes where not made yet, so
  that another's work makes none. The controllers hold the lock alone. Step 2 keeps them weakly in
  a `LiveRegistry` of each manager. Left open: one writer of a stored document for both
  controllers, and whether a reservation is announced as `Updated`.
- **2026-12-22** — Step 2 done: the `MemoryManager` and the `NotesManager` keep their controllers
  weakly in a `LiveRegistry` of their own, and a purge no longer removes one.
- **2026-12-22** — Decided with the maintainer: the read-change-store loop the memory's and the
  notes' controllers both write stays in each. A generic writer would have these two users alone,
  no other kind is made by its first write without access lists, and it would save about 20 lines
  for a concept more in `caelumora-entity`. AGENTS.md ("No repeated logic") now tells a rule that
  must agree everywhere, which lives in one place, from code of the same shape, which is moved
  only where the shared part is a concept of its own.
- **2026-12-22** — Decided with the maintainer: a reservation stays announced as every write is,
  `Created` for the document it makes, `Updated` after. Nobody follows the memory's or the notes'
  announcements but tests, the notes' board follows `NOTES_CHANGED`, and leaving one out would make
  an exception to "Whoever changes announces". Should a follower need to tell a reservation from a
  change, the announcement says what changed.
