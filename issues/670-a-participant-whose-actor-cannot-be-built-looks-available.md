# 670 — A participant whose actor cannot be built looks available to everyone else

**Status:** open
**Type:** feature
**Priority:** medium
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** A participant whose actor cannot be built - its personality withdrawn, its components unreadable - is left out by its running channel with nothing but a warning in the log, while the participant list, the agents' prompts and its memberships show it as if it took part, and a mention of it is plain text that draws no one in and tells the writer nothing.

## The problem

Who takes part in a channel and whether a participant can run are two facts with two owners:

- **Membership** - listed in the channel's document, a member of these threads - is state, held by
  the `ChannelStateController` (issues 658, 659) and recorded whether the channel runs or not.
- **Whether an actor can be built** for the participant depends on what lies outside the channel:
  its personality may be withdrawn from its owner, the components it is built from may become
  unreadable, and either may be repaired later, while the channel does nothing.

Only the running channel learns the second, as it starts: it leaves the participant out
(`ChannelLoop::reconcile`, issues 568, 590), logs a warning, and gives it back once it can be built
(`SessionLoop::follow_agents`). Nothing of that is visible to anyone else:

- **What reads the document and the state shows the participant as available**: the participant
  list of the channel (`ChannelView::participants`) in the frontends and over REST, with its name,
  its introduction and the threads it is a member of; the agents' prompt part naming the other
  participants (`caelumora-agents/src/prompt/channel_participants.rs`), which also tells an agent
  how to mention them.
- **What reads the running channel does not know the participant at all**: the directory of
  handles a mention is resolved by is built from the running actors
  (`ChannelLoop::rebuild_mentions`), and so are routing and the threads' moderators. A mention of
  the participant stays plain text: no join, no `NotDrawnIn` for the writer, no answer. An agent
  told that the participant is in the channel mentions it into nothing, without noticing.

Since issue 659 (step 5d-2b, 5d-2b′) such a participant is taken into threads, let go from them, and
drawn in as the author of the message a thread is opened at, as one whose actor runs - its
membership recorded, its actor following once it can be built. That is right for the membership,
and makes the missing availability the more visible.

## Why it matters

A participant that cannot answer is presented as one that can, to people and to agents alike; who
addresses it waits for nothing. The cause - a personality withdrawn, a component broken - is known
to the running channel and logged, but not shown where it could be acted on.

## Considerations

- **The pattern exists for channels**: a channel whose components cannot be read is held as
  unavailable by its session, with a cause the views and REST show (issue
  [463](463-unavailable-channel-components-keep-the-session-closed.md),
  `ChannelRun::Unavailable`). A participant has no counterpart. Issue 659's step 5d-2c makes the
  cause of an unavailable channel more general - one whose history cannot be read joins the one
  whose components cannot be read -, which could describe a participant's cause too.
- **Where the availability is kept**: it is a fact of the running channel, found as it builds an
  actor, not state to store - it changes outside the channel and is found again at every start. The
  views would read it from the running channel, as they read what exists only while it runs; a
  channel that does not run knows nothing of it.
- **What follows from it**:
  - the participant list marks such a participant as unavailable, with its cause, as far as the
    viewer may see it;
  - the agents' prompt names it as not reachable now, or leaves it out;
  - a mention of it tells the writer that it cannot answer now, as `NotDrawnIn` tells of one a
    closed circle does not draw in - or the directory of handles is built from the listed
    participants, the mention resolved and the participant drawn in, which alone tells the writer
    nothing; then `run`'s check as it closes a thread asks the attendance, not only the running
    actors.
- **Deleted agents** resting in a channel are another way of not running; issue
  [669](669-a-deleted-agent-rests-in-its-channels.md) takes them out of their channels instead, so
  this issue is about participants that exist.

## Done when

- A participant whose actor cannot be built is shown as unavailable, with its cause, where its
  channel's participants are shown, to people and to agents.
- A mention of such a participant tells the writer, instead of staying plain text.
- CHANNELS.md describes it.

## History

- **2026-12-03** — Opened while working on issue 659, step 5d-2b′: a running channel now draws in
  an author whose actor does not run, as one that does not run does, which showed that whether a
  participant can run is nowhere visible but in the log.
