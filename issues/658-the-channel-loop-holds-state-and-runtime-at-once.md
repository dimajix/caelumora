# 658 — The running channel holds its stored state and its runtime at once, written from two sides

**Status:** open
**Type:** refactoring
**Priority:** high
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `ChannelLoop` - 19 fields, about 130 functions, an error of 25 variants - supervises actors, admits, routes and delivers, and also records the history, holds the threads, follows delegation, reclassifies and reconciles, its state changed both by `run` and from callers' tasks, and who takes part in a thread is kept in four places.

## The problem

- **One type, many concerns** (`caelumora-kernel/src/channel/`, `run.rs` 1,582 production lines):
  supervision, the roster, the door, the record, routing and delivery, replay, threads, delegation,
  control, reclassification, reconciling. 19 functions take `running: &HashMap<ActorId,
  RunningActor>` only to pass it on. Its tests need a whole kernel.
- **Two concurrency models.** `run` is meant to carry changes out one after the other, but
  `adopt`, `open_thread`, `drop_actor`, `reclassify` and `rebuild_mentions` change state from the
  caller's task first; `still_taken_in`, the re-check on closing and the `building_mentions` mutex
  exist to compensate. The state's lock is held across store writes.
- **Thread membership four times**: `ChannelActor::threads` (shared with the runtimes), each thread
  moderator's `ModeratorActors`, the history's attendance and the document; 602 restructured all.
- **Admission** is a 185-line match (`run.rs:912-1097`) of sender kind, action, precondition, parts
  and attachments, grown by 557, 567, 594 and 602.
- The users' read marks are written by `UserController::mark_read`, beside the profile.

## Why it matters

`run.rs`, `participants.rs` and `channel/mod.rs` were the most changed files of the core in the
four weeks before the review (67, 61 and 49 commits); every feature of threads or delegation
touched all of them.

## Decided

With the maintainer on 2026-11-29 (answers 8 and 9 of the architecture review): **the logic of
state changes leaves the running objects.**

- A **`ChannelStateController`** is the one writer of a channel's state - history, threads,
  attendance, delegation -, held live per process like the other controllers and reachable whether
  the channel runs or not. It records, opens and closes threads, takes into and lets go from
  threads, reclassifies and follows delegation, under its lock.
- The **`ChannelLoop` orchestrates its actors alone**: supervision, door, routing, delivery. It
  delivers what the controller appended - the inboxes read on from their position, as after an
  overflow or a restart - and reconciles by one function as it starts and as its state changes.
- Underneath, a generic **`LiveState<S>`** - loading, lock, journal, storing, announcing - as
  `LiveDocument` is for documents; the users' read marks move onto it.
- No state controller of an agent in the kernel
  ([653](653-the-agent-sides-recording-rules-lie-in-the-domain.md)).

## Considerations

- Steps without a change of behaviour: take the controller out, the loop delegating to it; every
  change of the state through it; delivery of what it appended and one reconcile; the runtime
  `Thread` derived from the state's membership, the moderator given the members per call.
- Admission as data: the sender rule and the action are the event's (`ActorEvent::sent_by`,
  `ActorEvent::action`), the precondition a small match.
- `Session` and `Channel` share a membership value (take in, let go, undo, lists).
- ARCHITECTURE.md and STORAGE.md ("for state, the writer is the channel loop") change. 593's
  decision of 2026-11-18 ("building blocks become requests to `run`") is replaced; recorded in
  593's History when this is done. 557's reasons for a thread being state, not an entity, all hold.
- Builds on [657](657-the-state-store-is-written-per-state-kind.md); procedures use the controller
  in [659](659-procedures-start-a-session-to-change-it.md).

## Done when

- A channel's state has one writer, reachable without its loop; the loop orchestrates actors and
  reconciles; thread membership is kept once; admission is data; the read marks have their own
  writer; the documents describe the cut.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T6 as
  revised), with the maintainer's answers to its questions 8 and 9.
