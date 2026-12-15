# 651 — Who sees what of a message is decided by method pairs on five types, and by two rules for one audience

**Status:** done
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
- **2026-12-15** — Planned with the maintainer. Since 645 there is a third audience beside everybody
  and the readers of a context: the person who invoked a call, given it whole
  (`published_to_invoker`, `Apart::Invoker`, `KeptItem::invoked_by`); and the live path and the
  history give either the invoker or the context readers a piece apart, the invoker first, so that
  one who is both is given the invoker's view - and live the context readers nothing apart of a
  message that carries a person's call. A changed message and one given to read go to everybody
  as published.
  Decided:
  - **No name of its own for the tier.** How far a reader sees is the scale a part is visible on,
    and so a `Visibility`, as a `Classification` is both what a message is and what a destination
    may read: `Message::as_seen_by(reader, visibility)`, which gives a part as far as it is
    visible, and the calls `reader` invoked whole; `ActorEvent::as_seen_by` and
    `Envelope::as_seen_by` delegate to it, `Reader::visibility_of(sender)` says how far a reader
    sees - `None`: the sender and the channel, given what was recorded. The store keeps the widest
    visibility of what is seen of an entry (`ActorEvent::visibility`) instead of two flags,
    `invoked_by` beside it. The `published…`, `for_…` methods and `Apart` go.
  - **What the owner's readers are not given:** what the tools read or wrote
    (`ToolCallResult::knowledge`) and what a message was produced from stay with the sender; the
    context panel shows them.
  - **The readers of a context are asked once per turn**, as 628 decided, also now that a hidden
    call asks for them in most turns of an agent with a memory; the cache gives each recipient its
    reader, so that the live path decides by `Reader::visibility_of` too.
  - **Steps:** (1) the history and the store read by one projection, `Owner` still the reasoning
    alone; (2) the live path delivers by it, and `Apart` goes; (3) `Owner` is every part only the
    owner sees, the frontends fold hidden calls, CONFIDENTIALITY.md and the security suite say so,
    and 628's "hidden calls stay hidden" is recorded as reopened in its History.
- **2026-12-15** — Step 1 done: a reader of a history is given what they see of an entry by one
  rule: how far they see into what its sender sent (`Reader::visibility_of`), as far as a part is
  visible (`Visibility::shown_to`), and the calls they invoked whole (`Message::as_seen_by`, which
  `ActorEvent::as_seen_by` and `Envelope::as_seen_by` delegate to; `Message::published` and
  `ActorEvent::published` are what everybody is given). `Owner` is still the owner's reasoning
  alone. The store keeps how far anything of an entry is seen (`KeptItem::visibility`,
  `HistoryField::Visibility`, from `ActorEvent::visibility`) instead of `published` and
  `published_with_reasoning`; `Message::published_to_invoker`, `published_with_reasoning`,
  `ActorEvent::is_published`, `is_published_with_reasoning`, `published_with_reasoning` and
  `published_to_invoker` are gone; the live path still gives its pieces apart (`Envelope::apart`),
  made by the same projection. What a reader of the history is given changes: one who invoked a
  call and may read its sender's context is given both; and a change of a message, and one given
  to read, are given as their reader sees the message - the person whose call it carries among
  them (`ActorEvent::invoked_by`, of every message it carries). Until step 2 the channel records a
  change of which nothing is published to nobody, so that this holds where something of it is;
  and a message given to read comes from a delegate, whose context nobody reads. CONFIDENTIALITY.md
  names where the live path differs until then. **The stored channel states are to be
  deleted.**
- **2026-12-15** — Step 2 done: the channel gives each recipient live what a reader of the history
  is given (`Reader::given`, which `Recorded::as_seen_by` uses too): the readers of the sender's
  context are found as before, once per turn (`ChannelLoop::context_readers_of`), and each read as
  a participant reading with that context. `Envelope::apart`, `Apart`,
  `ActorEvent::for_context_readers` and `for_invoker` are gone, and so is what served them alone
  (`said_apart`); the moderator is asked of what is published, and no longer hands it back
  (`Thread::route`); the channel asks the readers of a context where it builds what it delivers
  (`deliveries`), instead of passing them on. What changes live: one who
  invoked a call and may read its sender's context is given both, the readers of a context the
  owner's reasoning also of a message carrying a person's call, and a change of a message as each
  sees it - recorded, where nothing of it is published but someone sees something of it, where
  the rule sends it (`ActorEvent::is_seen_by_others`), as a message is. With the maintainer:
  `ActorEvent::messages` stays without the message given to read, which the transport does not
  count as the sender's (`speaks_as`) and the door lets in as text alone, so that it holds no call;
  `invoked_by` no longer looks at it.
- **2026-12-15** — Step 3 done: `Owner` is every part only the owner sees. `Message::as_seen_by`
  gives a call, its arguments and its result as far as each is visible (`Visibility::shown_to`),
  as it gave the reasoning, so that whoever may read the agent's context is given hidden calls,
  arguments and results whole - but what the tools read and what a message was produced from -,
  live and in the history, and nobody else; nothing of it is classified above the channel, since
  the agent is withheld a result the channel does not admit. The channel asks for those readers
  at any part only the owner sees (`Message::has_owners_parts`), and on the system's word now
  (`security_context_of(user, ActorId::System)`, as the approver asks whom to count), also for an
  inbox reading on: it asks on its own whom to deliver to, no action of the user's - else a
  person's hidden call, made on their word, would be followed by a refusal of their own, against
  the order of SECURITY.md, whose rule 5 now says so. A message of nothing but a hidden call is
  recorded where the rule sends it, as one of nothing but the owner's reasoning. The web UI folds
  a call the user is given only as a reader of the context - hidden, not invoked by them
  (`isOwnersCall`) - under its head until opened, and marks nothing read and opens no thread at a
  message of nothing but what the owner sees (`isOwnersAlone`); the terminal says what of a call
  only the owner sees (`owner_only`). The security suite holds it (`what_only_the_owner_sees_…`,
  `a_bystander_asks_an_agent_for_its_operation`), and so do the memory and notes plugins' tests:
  the agent's owner is given a person's `/memory` and `/private-notes` too. CONFIDENTIALITY.md
  says so; 628's "hidden calls stay hidden" is recorded as reopened in its History. **The stored
  channel states are to be deleted** again: an entry of nothing but a hidden call is kept as seen
  as far as `owner` now.
- **2026-12-15** — Done. Who sees what of a message is decided by one projection over how far a
  reader sees (`Message::as_seen_by`, a `Visibility`), which `ActorEvent` and `Envelope` delegate
  to, live and in the history alike (`Reader::given`); the store keeps how far anything of an entry
  is seen (`KeptItem::visibility`) instead of two flags. Whoever may read an agent's context is
  given every part only its owner sees - reasoning, hidden calls, arguments and results -, asked
  once per turn on the system's word; CONFIDENTIALITY.md says so.
