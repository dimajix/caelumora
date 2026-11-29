# 659 — Procedures start a stopped session in order to change it, and its hold stands beside their locks

**Status:** open
**Type:** feature
**Priority:** medium
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Ten procedures open their session, starting it if it does not run - resuming agents' turns and loading channels -, against the principle that what changes while an object does not run is written to its document and reconciled as it starts, and the hold of a session against other processes is taken by hand at six places beside the procedure's locks.

## The problem

- `thread::Open`, `thread::Close`, `channel::Create`, `Delete`, `Restore`, `Reclassify`,
  `participant::TakeIn`, `LetGo`, `TakeIntoThread` and `LetGoFromThread` call `session::open`,
  which starts a stopped session. Only `let_go_where_not_running`
  (`caelumora-kernel/src/procedure/participant.rs:1041`) writes a stopped channel's document and
  lets it reconcile. ARCHITECTURE.md, *Reconciled as it starts* (issue
  [590](590-a-session-lets-nobody-go.md)), says the latter. Running or stored is branched by hand
  (`Found`, `ChannelEntry`/`ChannelRun`/`Listed`, `lock_to_open`, throw-away controllers).
- `SessionManager::hold` is taken beside `locks.exclusive(Key::Session(id))` at six places, and
  `Compensation::keep` exists only to carry it.

## Why it matters

Starting as a side effect resumes work the user did not ask for and loads what issue
[381](381-inactive-channels-held-in-memory.md) wants unloaded; with several programs on one store
(issue [554](554-the-terminal-program-keeps-its-data-like-a-server.md)), a procedure that changes a
session without starting it must hold it against the others.

## Decided

With the maintainer on 2026-11-29 (answers 8 and 9 of the architecture review):

- **Procedures change stored state and documents and no longer start a session** to change it:
  documents through their controllers, a channel's state through its `ChannelStateController`
  ([658](658-the-channel-loop-holds-state-and-runtime-at-once.md)). A running session reconciles as
  its documents and state change; a stopped one as it starts.
- **The procedure-lifetime hold moves into the lock table**: who locks a session it does not run
  holds it against every process sharing the store. The run-lifetime hold stays with the
  `SessionManager`.
- Issue [122](122-several-instances.md) is not on the roadmap but stays the direction: a session
  runs in exactly one instance; everything else stays in step through stored state and global
  events.

## Considerations

- The effects of a procedure on running actors become asynchronous - a participant let go is ended
  as the loop reconciles. Safe, since the door admits only who takes part by the state; the
  security suite and CHANNELS.md say so.
- `Found`, `ChannelEntry`/`ChannelRun`, `let_go_where_not_running` and the throw-away controllers
  go; `Locks::exclusive` can fail with "runs elsewhere".
- The same for the session: its loop reconciles its channels as its document changes.
- `ScopeHolders` could become a lock once the lock table is cross-process; it folds into
  `Lifecycle` first ([639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md)).
- Reopens 593's *Done when* on the holds beside the procedures, for the procedure-lifetime part.

## Done when

- No procedure starts a session to change it; a stopped session is held through the lock table; the
  running objects reconcile on change; ARCHITECTURE.md and STORAGE.md describe it.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T7.8 and
  F5), with the maintainer's answers to its questions 8 and 9.
