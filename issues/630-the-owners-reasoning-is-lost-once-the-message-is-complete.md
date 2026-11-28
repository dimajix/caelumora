# 630 — The owner's reasoning is lost once the message is complete

**Status:** done
**Type:** feature
**Priority:** low
**Area:** Context and knowledge
**Summary:** Reasoning that is an agent's owner's reaches whoever may read the agent's context only while it streams; the complete message, the history, a reload and an inbox reading from the history give them what everybody is given, and a message of which nothing but such reasoning and hidden calls is left is recorded to nobody.

## The problem

Issue [628](628-reasoning-is-held-back-for-a-tool-not-called.md) has the channel deliver the pieces
of a message streaming whose reasoning is the owner's to every user taking part who may read the
agent's context, with that reasoning (step 2a). Those pieces are transient: the history never holds
them. The complete message is recorded, and what a history gives is decided by one rule,
`Recorded::as_seen_by`, which gives the sender its entry whole and everybody else the published
form - reasoning that is the owner's dropped. So for the reader of the agent's context:

- the reasoning they saw stream is gone once the complete message arrives - in the web UI, which
  folds the reasoning of a complete message above its content, it disappears;
- a reload, a page of the history and an inbox that reads on from the history show none of it;
- a message of which nothing is published - reasoning that is the owner's beside a hidden call, as
  where an agent's memory recalled something and it writes a memory - is recorded as gone to
  nobody (`Audience::Only` of nobody) and routed to nobody: the reader of its context never sees
  it, live or afterwards.

## Considerations

Decided with issue 628 (2026-11-28) and to be kept: the live delivery and every read of the
history follow one rule, so that a reload and an inbox give what was delivered live; whoever may
read the agent's context (`AccessQuestions::may_read_agent_context`) is given the published form
with the owner's reasoning added - hidden calls stay hidden.

- **`Reader` names whom it reads as.** `Reader::Participant` names besides the participant the
  agents whose context it may read (`contexts`), and `Recorded::as_seen_by` gives an entry of
  theirs as published with its reasoning. `Reader` is used by the three history stores, and the
  rule is a condition a database answers (`Filter::seen_by`, over the stored `Published`): an entry
  whose published form is empty is filtered out before `as_seen_by` sees it.
- **What is published to nobody.** To give such a message to the reader of its sender's context,
  the channel has to record it to someone though nothing of it is published, while the moderator
  decides on the published form alone (CHANNELS.md, *Moderators*). Either it is recorded to the
  users by the rule (`Envelope::recipients`) without the moderator, or what is published to whom
  gains a third column beside `Published`.
- Who reads which agent's context the channel asks as someone joins and as every answer of an
  agent begins (issue 628); a read of the history asks the policy itself, as the views do.

- **Marked as the owner's.** Neither frontend tells reasoning that is the owner's as it streams
  from reasoning everybody is given: the web UI marks it on a complete message alone
  (`MessageView`, `ownerOnly`), not on the answer under way (`conversation.ts`,
  `ConversationView`), and the terminal reads no `reasoning_visibility` at all (`live_lines`).
  Decided by the maintainer on 2026-11-28 to belong here: both mark it wherever they show it.

## Done when

- Whoever may read an agent's context is given its reasoning that is the owner's with the complete
  message, live and in every read of the history alike, also of a message of which nothing else is
  published.
- The security suite holds that nobody else is.
- The web UI and the terminal mark reasoning that is the owner's wherever they show it, while it
  streams and once complete.

## History

- **2026-11-28** — Opened as part 2b of issue 628, which the maintainer split off: step 2a
  delivers the reasoning while it streams, this the rest.
- **2026-11-28** — The mark of reasoning that is the owner's, in the web UI and the terminal, added
  by the maintainer's decision, found in the review of issue 628, step 2a.
- **2026-11-28** — Decided by the maintainer: whether someone may read an agent's context is asked
  at every read of the history, with the rights as they are then, not recorded with the entry -
  rights recorded would let one whose right was taken away read on what the context panel refuses
  them. Three steps: the marks in the web UI and the terminal (step 1, done); `Reader::Participant`
  naming the agents whose context it may read (`contexts`), without a change in behaviour (step
  2, done); complete messages live and in the history (step 3).
- **2026-11-28** — Step 3 done: the channel gives whoever may read an agent's context every message
  of the agent's that carries reasoning that is the owner's - streaming, complete, the answer of a
  turn that finished - with that reasoning, and records one of which nothing else is published
  where the rule sends it (`Audience::Everybody`) instead of to nobody. `Recorded::seen_by`,
  `as_seen_by` and `Filter::seen_by` give a participant's `contexts` their entries as published
  with their reasoning (`HistoryEntry::published_with_reasoning`, kept as
  `KeptItem::published_with_reasoning`); the history view and an inbox that reads on from the
  history fill `contexts`, asking at every read - the inbox of the agents that sent something of
  what it reads alone, so that reading on from a join asks nothing. The unread count, the read
  mark and the opening of a thread at a message read without them: a message of nothing but such
  reasoning is no new one, and the web UI marks nothing read and opens no thread at it
  (`isOwnersReasoningAlone`), as decided by the maintainer.
