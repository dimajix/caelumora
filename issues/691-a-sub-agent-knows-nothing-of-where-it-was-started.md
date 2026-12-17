# 691 — A sub-agent knows nothing of where it was started

**Status:** open
**Type:** feature
**Priority:** low
**Area:** Sessions and channels
**Summary:** A sub-agent begins with its personality's prompt and its brief alone - its branch of its thread begins at the root -, so that whoever starts it has to write into the brief everything said before that the task needs; there is no way to start a sub-agent that knows the conversation it was started from, as a fork of Claude Code does.

## The problem

A sub-agent ([558](558-no-agent-hands-a-task-to-a-sub-agent.md), given by persons and agents alike
since [690](690-sub-agents-as-operations-of-the-session.md)) is a new agent of a personality, which
founds a closed thread of its own: as it joins, its branch of the thread begins at the root, since
it has no branch of the thread its own hangs at (`Transcript::fork`). It knows nothing but its
personality's prompt and the brief, and the texts tell the model to write the brief so that it can
be worked on without what was said before. Claude Code offers, beside such a subagent, a fork: a
subagent that begins with the conversation as it stood.

## Why it matters

A brief that has to retell the conversation is long, costs the giver's tokens and loses what the
giver did not think to retell. A task that follows from what was said - "check what we just
decided against the code" - is the one a sub-agent suits, and the one hardest to brief from
nothing.

## Considerations

Two meanings of a fork, found on 2026-12-17 with the maintainer:

- **A. The sub-agent inherits its giver's context.** A new agent of the giver's personality,
  beginning with a copy of the giver's transcript up to the message that carries the call - its own
  tool results and reasoning included.
  - The transcript is part of the agent's state in the channel (`AgentChannelRecord`), kept apart
    by a store with what it names by digest - prompts, tool sets - and the numbers of its
    attachments; `Transcript::fork` forks a branch within one agent's transcript. Copying from one
    agent into another, and the new agent's state seeded before it starts, would be new, across
    the cut between the kernel and the agents.
  - The transcript holds whatever the giver saw: the sub-agent would have to be cleared exactly as
    its giver - not only no wider, as 597 asks -, and results only their sender sees - private
    notes, the agent's memory - would pass into another agent's identity, if of the same owner.
  - Every call of the sub-agent carries the inherited context.
  - **A person has no transcript and no personality**: a person could not fork - against the
    decision of 690 that whoever gives a sub-agent, person or agent, gives it alike.
- **B. The sub-agent is given the conversation.** The sub-agent begins with the history of the
  thread its own was opened at, up to the message it hangs at, as the channel shows it to it - as a
  newcomer is given the history so far (`HistoryAccess`, CHANNELS.md *How much history a newcomer
  sees*).
  - Alike for persons and agents as givers; what the sub-agent may see is decided by the mechanisms
    that decide it for everyone - confidentiality, who may read what.
  - It knows what was said, not the giver's own work: its tool results that were not heard, its
    reasoning.
  - Whether the history given to a newcomer fits an agent that takes part in a closed thread alone -
    given the origin's history, not its own thread's - is not checked yet.

The maintainer prefers B for now: A alone could not be given by a person, who has no personality.

## Done when

- It is decided whether a sub-agent can be started knowing the conversation, and how; if so, it is
  built, offered by the operation that starts a sub-agent, tested, and TOOLS.md and CHANNELS.md say
  so.

## History

- **2026-12-17** — Opened with the maintainer, from the work on
  [690](690-sub-agents-as-operations-of-the-session.md): there is no fork of a sub-agent; the two
  meanings considered, B preferred.
