# 650 — The history records a copy of each event, mapped there and back, instead of the event

**Status:** done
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
- **2026-12-14** — Work begun on `issue-650-history-records-a-copy`. Of the smaller points, the
  approvals were made one already: [648](648-approvals-and-questions-are-implemented-twice.md)
  records an approval decided as one `InquiryDecided` with its `ApprovalStatus`. Decided with the
  maintainer, in six steps, each reviewed and committed on its own: 1, the `Intermediate*`
  variants into `PartialMessageGenerated` and `CompleteMessageGenerated`, whether a message is
  internal its own flag alone (`Message::internal`) - first, since a message said is then found
  under one variant of the event, as a store's filter paths need; 2, a fitting an event of the
  channel (`ActorEvent::ChannelFitted`), recorded and delivered by the one rule, of which the
  agents take no note; 3, the classifiers on the event, or on the envelope where they need its
  head - whom an inquiry goes to by the kind of its sender, whose turn ended -, `HistoryEntry`
  asking them, a test holding both to agree for every event recorded; 4, one digest scheme for new
  entries: the event recorded without the times in it, the sender, their name and the initiator
  of its head, and whom it went to - stored digests stay; 5, the readers given the envelope as
  seen (`HistoryPageItem`), and REST mapping the event and its head into the items it gives as
  today; 6, `Recorded` holding the envelope (`Recorded { envelope, sender, recipients }`), and
  `HistoryEntry`, `Envelope::entry` and `HistoryEntry::event` gone. Reopens the decision of
  [223](223-full-inbox-drops-events.md) that the two round-trip. Where the two enums answer a
  classifier differently today, the difference is put before the maintainer.
- **2026-12-14** — Step 1 done: `IntermediatePartialGenerated` and `IntermediateMessageGenerated`
  are gone, a step of a plan is a `PartialMessageGenerated` or `CompleteMessageGenerated` marked
  internal (`Message::internal`). Without a change of behaviour: agents are never given an
  internal message, the thread's delegate passes over one as no part of the answer, and the TUI
  and the web UI show it as a step, as before. Nothing stored holds a message event; no stored
  data breaks.
- **2026-12-14** — Step 2 done: a fitting is the channel's event (`ActorEvent::ChannelFitted`),
  recorded in the system's name in its line and - decided with the maintainer - announced by the
  running channel as it records it (`ChannelLoop::fit`, `ChannelStateController::fit`), though no
  frontend reads it yet: agents filter it out, the TUI prints nothing, the web UI ignores it. A
  stopped channel, or one whose loop did not carry it out, is fitted by its state alone; the
  fitting of a running channel that fails to store is logged and stored with the next change, as
  an announcement of a thread is. Every entry now has an event, so a history delivers each again
  (`Recorded::envelope`). Fittings recorded before name nobody as their sender; delivered again,
  they reach the users, whose frontends ignore them - no stored data has to be deleted.
- **2026-12-14** — Step 3 done, decided with the maintainer otherwise than planned: `HistoryEntry`
  does not ask the event - its classifiers that answer a value cannot build an entry back without
  the head, and those that answer a `bool` would clone the entry at every call -, the two stand
  side by side until step 6 deletes the entry's, held together by a test over every event the
  history records (`an_entry_is_judged_as_the_event_it_records`). On the event: whether it is an
  item, of a thread, of the conversation, the message it says or changes and how it folds into
  one, whose call it carries, what it was produced from, and what the reader of its sender's
  context and the person whose call it carries see of it; on the envelope, whom it goes to, by
  its sender for an inquiry (`Envelope::recipients`, no longer through the entry). Whose turn
  ended needs the head, and waits for step 6. The one difference found, decided with the
  maintainer for the event's rule: a compaction is not published - the agent's record of its
  context, as what it was given -, which changes nobody's view, since it goes to nobody; the
  items kept of new compactions say so, those of old ones keep theirs, and no stored data has to
  be deleted.
- **2026-12-14** — Step 4 done: a history's entries are digested in one scheme
  (`caelumora.history-recorded.v4`, `digest::history_chain`) - the event it records, without the
  times in it (`timeless`: a field named as a time and holding one, replaced by `null`, but in
  what was written freely - a call's arguments, a message's metadata -, kept whole), the
  sender, their name and the initiator of its head, whose word it is, whom it went to and - decided
  with the maintainer, as it decides with them whom it reached - the thread it happened in -,
  in place of the 37 schemes by kind of entry. A digest is now of the whole event, not of a
  choice of its fields as a message's was (`message_chain`): what describes a message beside what
  a model sees - its resolved mentions, what it was produced from - is covered too. A test holds
  that no time is left in what is digested of any event the history records (`recorded_events`,
  now in `history::testing`, with every kind of time an event can hold). Stored digests stay as
  they were made; no stored data has to be deleted.
- **2026-12-14** — Step 5 done: an item of a page of a history is the envelope the history delivers
  again, as its reader may see it - decided with the maintainer as the item itself, its position and
  its thread read from it, not kept beside it (`HistoryPage::items`) -, and a page gives its events
  (`HistoryPage::events`); the REST API maps an item from the event and its head - who did it and by
  which name its sender, who caused it its initiator, when its time - into the items it gave before,
  whose form does not change for the web UI, and gives as items what the history counts as items
  (`ActorEvent::is_item`), but what a newcomer was given. The terminal, the agents' tool that reads
  a channel and the views read the events; so do the tests, through the envelope where they asked
  who did what. No stored data changes.
- **2026-12-14** — Step 6 done: a history records the envelope itself (`Recorded { envelope, sender,
  recipients }`), its event as the history records it (`ActorEvent::as_recorded` - what streams,
  what only asks and the answers to questions not, a turn's end without its answer), and
  `HistoryEntry`, `Envelope::entry` and `HistoryEntry::event` are gone with the classifiers that
  stood twice since step 3; the store's filter paths go through the event
  (`["envelope", "event", "CompleteMessageGenerated", ...]`), and the channel's state follows a
  delegation by the envelope, whose head says who did it. What is delivered again of an entry is
  `Recorded::delivered_at`; what only the tests used - recording by hand (`Recorded::new`, which
  now names its sender in the head too) and folding a range of a history (`fold`) - went to
  `history::testing`. Decided with the maintainer as well: the
  head keeps its session and channel, though the chain is the channel's - leaving them out needed
  a stored form of the head of its own and the session filled back on every read, for some 80
  bytes an entry. The history stores no more than before: what the entry held beside the event
  was its head's, stored already since [223](223-full-inbox-drops-events.md). **The stored
  channel states, with their histories, are to be deleted.** For a later look: issue
  [395](395-message-change-applied-twice.md) found a change of a message applied by `HistoryEntry`
  and `TranscriptEntry` alike; with the first gone, the event and `TranscriptEntry` are the two.

- **2026-12-15** — Done. The history records the envelopes the events came in, and `HistoryEntry`
  with `Envelope::entry` and `HistoryEntry::event` is gone; a new kind of event adds a variant to
  `ActorEvent` alone, and the event says whether and how the history records it
  (`ActorEvent::as_recorded`). Its entries are digested in one scheme
  (`caelumora.history-recorded.v4`), which holds the event without its times, and the REST API maps
  the event and its head into the items it gave before. A plan's step is a message marked
  internal (step 1), and a fitting the channel's event (step 2).
