# 671 — A channel or session deleted while it does not run ends nothing of its actors

**Status:** open
**Type:** bug
**Priority:** medium
**Area:** Sessions and channels
**Summary:** Deleting a channel or a session that runs has its actors leave - agents give their turns up, an external agent cancels its open remote tasks -, but deleting one that does not run ends nothing of them: they stopped with their session keeping their turns and remote tasks, so an external agent's remote tasks are never cancelled, and restored and opened again, an agent resumes the turn of before the deletion.

## The problem

A channel or session ends its actors one of two ways (`ChannelLoop::end_actors`, `Ending`):

- **Stopped** with its session (`Ending::Stop`, issue 377): what an actor is in the middle of is
  kept, to be resumed when the channel runs again - a turn under way or set aside, an external
  agent's open remote tasks.
- **Deleted** (`Ending::Leave`): an actor ends for good, nothing of it is resumed, and an external
  agent's open remote tasks are cancelled.

Deleting reaches the actors only where they run: `procedure::channel::Delete` stops the channel and
has its actors leave if its session runs (`SessionLoop::remove_channel`), and
`procedure::session::Delete` has its actors leave if it ran. Since issue 659 (step 6c) a channel is
deleted without starting its session; a session never was started to be deleted. Where neither ran,
the actors stopped earlier, with `Ending::Stop`, and nothing the deletion records undoes that:

- **An external agent's open remote tasks** are never cancelled on its remote side, once the
  session was stopped while they were open and the channel or the session is deleted then.
- **A turn of before the deletion is resumed**: the channel or the session restored and opened
  again, an agent takes up the turn it stopped in, as though the deletion had not happened.

## Why it matters

Deleting means the work in the channel ends; whether it does must not depend on whether the
session happened to run. A remote task left open costs on the remote side and may go on acting;
a turn resumed after a restore acts on what the owner ended.

## Considerations

- **Reconciled as it starts** (ARCHITECTURE.md): an object put into service again is brought in
  line as though the change had happened while it ran. The agents already reconcile their stored
  state as they start (`AgentActor::reconcile`, `ExternalAgentActor::reconcile`, issue 659): where
  a membership ended or changed since what they stored began, the turn is given up, and an external
  agent gives up every open task. A deletion that ended the memberships of the channel's
  participants would so reach them as they start - but a deleted channel is not built, and only a
  restored one starts again; remote tasks would be cancelled at the restore at the earliest, or
  never.
- **Ending the actors' work without building them**: the deletion could give up the stored turns
  and cancel the remote tasks itself, through what the agents store - without an actor, which only
  a running channel builds.
- **Channel and session alike**: both have the gap and should be decided the same way; restoring
  either must not resume what deleting it ended.
- **Decided for now** in issue [659](659-procedures-start-a-session-to-change-it.md), step 6c: a
  channel deleted while its session does not run ends nothing of its actors, as a session deleted
  so does not.

## Done when

- Deleting a channel or a session that does not run ends its actors' work as deleting one that runs
  does: no turn of before is resumed after a restore, and an external agent's open remote tasks are
  cancelled.
- CHANNELS.md describes it.

## History

- **2026-12-04** — Opened while working on issue 659, step 6c: the procedures of a channel no longer
  start its session, which showed that a deletion reaches the actors only where they run.
