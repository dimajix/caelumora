# 631 — The web UI recomputes whether a message is the owner's reasoning alone

**Status:** rejected
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Summary:** The web UI tells a message of nothing but reasoning that is the agent's owner's by a rule of its own (`isOwnersReasoningAlone`), which repeats what the server decides with `Message::published`; a change of the server's rule leaves the web UI wrong without anyone noticing.

## The problem

Since issue [630](630-the-owners-reasoning-is-lost-once-the-message-is-complete.md), whoever may
read an agent's context is given a message of which nothing is published but its reasoning that is
the owner's, live and from the history. The server reads the history for a read mark
(`UserController::mark_read`) and for opening a thread at a message (`require_origin`) without the
agents whose context the reader may read, so that such a message is not found there: it is no new
message. The web UI therefore neither marks it read nor offers a thread at it - decided by the
maintainer on 2026-11-28 -, and tells it by `isOwnersReasoningAlone`
(`caelumora-web-ui/src/messages.ts`): reasoning marked `owner`, and no content, attachments, calls
or results.

That condition is the server's emptiness test of `Message::published` again, plus the owner's
reasoning. Should the server count another part of a message as shown, or drop one, the web UI
still decides by the old rule: it would skip a message it may mark, or mark one the server does not
find - the 404 it swallows, and the messages before it stay unread.

## Considerations

- **A flag the server derives.** What the server hands out of a message says whether nothing but
  the owner's reasoning is left of it, derived in the domain where `published` and
  `published_with_reasoning` are - a field of the message as it is given to a reader of its
  sender's context, or of the item of the history. The web UI reads the flag instead of the rule.
  Costs a field on the wire (`caelumora-rest-api`, `types/index.ts`) that only such messages
  carry.
- **The server finds the message.** `mark_read` and `require_origin` read with the reader's
  contexts, as the history view does (`ChannelView::contexts_read`), so that the web UI needs no
  rule at all. Weighed with issue 630 and not chosen then: the `UserController` would need the
  access policy and the agents' attributes, and a message of nothing but such reasoning would count
  as new for the unread count too.
- **Keep it.** The rule is small and held by a test of the web UI; a change of
  `Message::published` is rare.

## Done when

- The web UI no longer decides by a rule of its own whether a message is the owner's reasoning
  alone; what it skips for a read mark and a thread follows what the server decides.

## History

- **2026-11-28** — Opened from the review of issue 630, step 3, by the maintainer's decision.
- **2026-11-29** — Rejected by the maintainer's decision: no flag on the wire. Whether nothing of a
  message but the owner's reasoning is shown is derived from the message as it is given - that its
  reasoning is marked `owner` and that `published` would leave nothing else of it -, so that a
  flag would carry again what the message already says; the rule stays in the web UI. Looking at
  it showed that the web UI asked it of the message as the chat shows it, after the quiet calls
  were left out (`withoutQuietCalls`): a message of the owner's reasoning and nothing but quiet
  calls that did not fail, which the server finds, it passed over for the read mark, marking the
  message before it, and offered no thread at it. The web UI now asks it of the messages as the
  server sent them (`ConversationView`); a test of `isOwnersReasoningAlone` shows why, but no test
  holds where the component asks it, since the web UI's components are not tested.
- **2026-11-29** — Found in the review of the fix, and done by the maintainer's decision as a step
  of its own: up to which message a conversation - the line, or a thread - is marked read, and at
  which messages a thread may be opened, is no longer computed in `ConversationView`, but by
  `readUpTo` (`unread.ts`) and `threadOrigins` (`messages.ts`) from the messages as the server
  sent them, each held by tests with the case of the quiet calls.
