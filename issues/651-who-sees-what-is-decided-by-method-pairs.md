# 651 — Who sees what of a message is decided by method pairs on five types, and by two rules for one audience

**Status:** open
**Type:** feature
**Priority:** medium
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** What a reader sees of a message is decided by parallel methods - `published`, `published_with_reasoning`, `for_context_readers` - on `Message`, `ActorEvent`, `Envelope` and `HistoryEntry`, by two flags in the store and by a cache of readers in the channel, and the readers of an agent's context get its owner-only reasoning live but not its owner-only tool arguments and results.

## The problem

- The pairs stand on `Message` (`message.rs:232, 264`), `ActorEvent` (`event.rs:520, 558`),
  `Envelope` (`envelope.rs:485, 492`) and `HistoryEntry` (`entry.rs:833-911`), as booleans on
  `KeptItem` and `HistoryField::{Published, PublishedWithReasoning}`, and as
  `Reader::Participant { contexts }`. The live path decides by `Envelope::for_context_readers` and
  a cache of readers (`ChannelLoop::context_readers_of`, three branches in `route_event`), the
  history by `Recorded::as_seen_by` - though issue
  [628](628-reasoning-is-held-back-for-a-tool-not-called.md) decided "one rule,
  `Recorded::as_seen_by`". Issue
  [630](630-the-owners-reasoning-is-lost-once-the-message-is-complete.md) touched 27 files.
- Since 628, 630 and 631, owner-only reasoning reaches whoever may read the agent's context
  (`ReadAgentContext`, the owner); owner-only tool arguments and results do not - "hidden calls
  stay hidden" -, though the same readers see them in the context view.

## Why it matters

A new audience, or a new owner-only part, is threaded through every level again; and one audience
has two rules.

## Decided

With the maintainer on 2026-11-29 (answer 5b of the architecture review): **every owner-only part
goes to the readers of the agent's context**, live and in the history - reasoning, hidden
arguments, hidden results. One rule for one audience; it extends 628's option 3 to all owner-only
parts, which stays within the exception 628 made to issue 61's principle.

## Considerations

- One audience tier with one projection on `Message` that every level delegates to: published
  (everybody) and owner (the readers of the agent's context). The store keeps the widest tier that
  sees anything instead of two flags. Its name is to be agreed: `Audience` (the moderator's) and
  `Visibility` (the per-part flag the tier is computed from) are taken.
- The live path and the history use the same projection, with the existing `history::Reader` as
  the viewer - which carries out 628's decision in the live path too. With
  [650](650-the-history-records-a-copy-of-the-event.md) there is one record type to project.
- The frontends show hidden calls folded, as reasoning is today.

## Done when

- Who sees what of a message is decided by one projection over a tier, live and in the history;
  owner-only tool arguments and results reach the readers of the agent's context as reasoning does;
  CONFIDENTIALITY.md says so.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T5.2),
  with the maintainer's answer to its question 5b.
- **2026-12-10** — From [689](689-the-channel-loop-holds-its-actors-tasks-and-table-itself.md): the
  cache of the readers of a context (`ChannelLoop::context_readers`, `context_readers_of`,
  `contexts_read_by`) has data of its own and would be a part of the loop, but 689 deliberately does
  not cut it, since this issue replaces it.
