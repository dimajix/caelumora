# 650 — The history records a copy of each event, mapped there and back, instead of the event

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `HistoryEntry` mirrors `ActorEvent` variant by variant, `Envelope::entry` and `HistoryEntry::event` convert between them, `Recorded` keeps the envelope's head beside entries that repeat it, and each new kind of event therefore adds variants to two enums, arms to about 13 exhaustive matches and a hand-written digest scheme that nothing verifies.

## The problem

- `HistoryEntry` (`caelumora-domain/src/history/entry.rs:27-302`, 37 variants) mirrors
  `ActorEvent` (`domain/actor/event.rs`, 50 variants); `Envelope::entry` (`envelope.rs:237`) and
  `HistoryEntry::event` (`entry.rs:728`) are a round-trip pair. `Recorded` stores sender, context
  and timestamp beside the entry, and the fields every entry adds (`actor`, `by`, `by_name`, `at`,
  `issuer`) are, for every variant traced, the head's sender, name, time and initiator - but for
  `HistoryShared.by`, `EventRefused.to` and `Fitted`.
- The classifiers (`is_item`, `is_of_thread`, `said`, `fold_into`, `recipients`, `published`, ...)
  stand on both enums; 37 digest schemes (`domain/digest.rs:397-671`) name each variant, and the
  history's digest is read as "up to where it was read" but never recomputed or checked.
- Issue 621's `ThreadDelegated` (`ffebf009`) touched 26 files.
- Smaller, of the same family: `Intermediate{Partial,Message}Generated` encode `Message::internal`;
  `ApprovalGranted/Denied/TimedOut` are three variants where the history records one
  (`ApprovalDecided`).

## Why it matters

Every new kind of happening in a channel costs two enums, a dozen matches and a digest scheme; the
history is the kernel's record and should record what happened, not a translation of it.

## Considerations

- The recorded envelope is the history's entry: `Recorded { event, context, timestamp, sender,
  recipients }`. `HistoryEntry` goes; the classifiers move to `ActorEvent`; one small
  `ActorEvent::as_recorded` keeps what the mapping does: transient events and answers to questions
  are not recorded, `TurnFinished` is recorded without its messages and refilled by
  `HistoryStore::answer` (issues [223](223-full-inbox-drops-events.md),
  [261](261-turn-finished-repeats-the-answer.md)). `Fitted` becomes an event the channel announces.
- One generic digest scheme over the event's canonical form, time excluded, for new entries; stored
  digests stay ("records are not recomputed"). Stored histories may be deleted.
- The `Intermediate*` variants into `Partial` and `Said` with the message's flag; one approval
  decided.
- Conflicts with issue 223, which chose the round-trip deliberately. Issue
  [395](395-message-change-applied-twice.md) rejected a `MessageChange` type; after this, two of its
  three enums are one, which is to be weighed again then.

## Done when

- The history records the events themselves; `HistoryEntry` and its two mappings are gone; one
  digest scheme serves new entries; REST maps `ActorEvent`.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T5.1,
  T5.5).
