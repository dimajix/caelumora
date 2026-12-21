# 710 — The process reaper asks in the name of who no longer takes part

**Status:** open
**Type:** bug
**Priority:** medium
**Area:** Tools and approvals
**Summary:** `ProcessReaper::may_run` builds the context of a channel's participants itself, apart from `ActorDirectory::resolve`, and decides more widely than the channel does: a deleted user asks without roles, a deleted agent whose controller lives on counts, and an agent whose personality is gone asks unlimited, so that a process may run on that no current participant could start.

## The problem

A process in a workspace is its channel's and runs on only while some current participant of the
channel could start it there (`caelumora-kernel/src/workspace/reaper.rs`, `may_run`). The
reaper builds each participant's context itself. The channels resolve their participants through
`ActorDirectory::resolve` (`session/channel/directory.rs`), and the two differ in three cases:

| Case | `ActorDirectory` | the reaper |
|---|---|---|
| a user deleted | not resolved | asks in their name, without roles |
| an agent deleted, its controller alive | not resolved (`exists` asked first) | counts |
| an agent's personality gone | an error | asks unlimited, with its owner's rights |

## Why it matters

In each case the reaper decides more widely than the channel would. Where a workspace's access
list names a deleted user by id, its owner among them, a context of that id without roles may
still pass the write check, and a process runs on that nobody taking part could start. It is rare
and widens how long a process lives, not what anybody reads. Two ways of resolving a participant
are also two places to keep in step.

## Considerations

- **The reaper resolves through the kernel's `ActorDirectory`** and asks in the context
  `ResolvedParticipant::context_in` gives, with the kernel as initiator. Its own code for users
  and agents goes, and with it its fields of the users and the agents. Decided with the
  maintainer.
- A participant that cannot be run, an agent whose personality is gone, is left out as a starting
  channel leaves it out (`cannot_run`), not kept as a question that cannot be answered: a
  personality gone stays gone, and the process would run on for good.
- `ActorDirectory::resolve` resolved a deleted user while their controller lived on, which this
  instance keeps while a channel holds it: it asked agents whether they exist, not users. It asks
  both now (`NamedUsers::exists`), as its doc said, and a starting channel leaves the user out.

## Done when

The reaper resolves the participants as the channels do, and a test holds that a process whose
only participant is a deleted user is ended.

## History

- **2026-12-21** — Opened with the maintainer, from the findings of issue
  [695](695-the-kernel-transposed-from-layers-to-subjects.md).
- **2026-12-21** — Implemented on `issue-710-reaper`. The review found that a personality gone,
  kept as a question that cannot be answered, would keep the process for good; it is left out as
  the channel leaves it out. The tests found the directory resolving a deleted user whose
  controller lived on; it asks the store, as for agents.
- **2026-12-21** — Decided with the maintainer from the review: `acting::owner_context` had the
  same fault for the owner of a channel or a session, building their components and commands with
  the roles of a deleted user whose controller lived on. It asks the store whether they exist, as
  the directory does now, in a second commit of this issue.

