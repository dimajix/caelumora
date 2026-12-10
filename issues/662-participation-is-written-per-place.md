# 662 — Taking part in a session, a channel and a thread is written three times

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Coming into and going out of a session, a channel and a thread are one concept - a participant's part in a place, entered or left by a way - written as three entry enums, four procedures where two would do, parallel `require_*`, `take_into_*` and `let_go_from_*` functions, and the membership code of `Session` and `Channel` twice.

## The problem

- `caelumora-kernel/src/procedure/participant.rs`: `TakeIn` (40), `LetGo` (168),
  `TakeIntoThread` (262), `LetGoFromThread` (329); `ComingIn::{Added, Joining}` (48),
  `Entry::{Added, Joining, Founding, FoundingThread}` (413), `ThreadEntry::{Added, Joining,
  Founding}` (882), `Exit::{Removed, Leaving}` (178); `take_into_session/channel/thread`,
  `let_go_from_session/channel/thread`, `require_entry`, `require_thread_entry`,
  `require_exit_from_session/channel`. Issue 602 added the thread level by copying the pair.
- `Session::take_in`, `undo_take_in`, `let_go`, `takes_part`
  (`caelumora-domain/src/session.rs:255-296`) match `Channel::take_in`, `undo_take_in`, `let_go`,
  `lists` (`domain/channel/mod.rs:304-422`);
  `Channel` keeps former participants, `Session` does not - an accident or a choice, nowhere said.

## Why it matters

A new place, or a new way in, multiplies types instead of adding a variant.

## Considerations

- One `Entry { Added(HistoryAccess) | Joining | Founding }` and one `Exit`; two procedures,
  `TakeIn { at, participant, entry }` and `LetGo { at, participant, exit }`, over a locator of the
  place, walking down its path - so that a newcomer to a thread is taken into the channel and the
  session first, as `thread::open` does by hand. What differs per level - the action "joining"
  asks, whether a document changes - is one match.
- A domain value for membership (participants and former participants, take in, let go, undo,
  lists) held by `Session` and `Channel`; the thread's membership stays the channel's state
  ([658](658-the-channel-loop-holds-state-and-runtime-at-once.md)). Whether a session keeps former
  participants is decided then.
- The locator is open issue [556](556-what-an-id-lies-in-is-found-by-searching.md)'s question; the
  membership value can come before it. 602's "one way of taking part, for users and agents" holds.

## Done when

- Taking part in a place is one pair of procedures and one entry and exit; `Session` and `Channel`
  share their membership code.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T7.3 and
  the channel reviewer's finding 7).
- **2026-12-01** — From 658 (its step 6): the membership value for sessions and channels is this
  issue's, as *Considerations* says, together with whether a session keeps former participants; 658
  leaves it here, since its fields are read in some 300 places and the procedures over every place
  build on it.
- **2026-12-10** — From [689](689-the-channel-loop-holds-its-actors-tasks-and-table-itself.md): how
  a running actor follows a membership the state recorded (`ChannelLoop::take_part`) stays in the
  loop, over `ChannelActor::follow` of 689's `ChannelActors`; the procedures and the membership
  value of this issue are not touched by it. Whatever of this issue reaches the running channel goes
  through `ChannelActors` once 689 is done, which comes first.
