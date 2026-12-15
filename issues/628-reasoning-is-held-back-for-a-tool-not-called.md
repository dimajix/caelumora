# 628 — Reasoning is held back for a tool that is not called

**Status:** done
**Type:** feature
**Priority:** medium
**Area:** Context and knowledge
**Summary:** An agent that merely has a tool whose arguments are the owner's - in the default seed the assistant, by its memory - streams no reasoning in any turn, whether it calls the tool or not, and reasoning that is the owner's reaches nobody live, not even the agent's owner.

## The problem

Who sees a message's reasoning is decided by `label` (`caelumora-agents/src/actor/agent.rs`), by
three rules (CONFIDENTIALITY.md, *Reasoning*): the reasoning is the owner's if the personality's
`reasoning_visibility` is `owner`, if the turn has seen the agent's private knowledge, or if a call
the reasoning leads to has `owner` arguments - of the message's own calls once it is complete, and,
while it streams, of every tool the agent could still call. `Message::published` drops reasoning
that is the owner's before the message reaches the channel.

The third rule, while the message streams, holds for every turn of an agent that has such a tool
at all. In the default seed of `caelumora-tui` (`defaults/assistant.yaml`) the assistant has
`agent_memory`, whose four tools are `ToolVisibility::HIDDEN`
(`caelumora-memory/src/component/tool.rs`); the helper it delegates to as a sub-agent
(`defaults/helper.yaml`) has none. So the sub-agent's reasoning streams into its thread, and the
assistant's never streams into the line.

Seen by the maintainer on 2026-11-28 in the full-screen terminal: "thinks" lines of the sub-agent
in its thread, none of the assistant in the line.

Two things make it worse:

- **Reasoning that is the owner's reaches nobody live.** `published()` makes no exception for the
  agent's owner; the owner sees it only in the context panel of the web UI, afterwards.
- **The terminal shows reasoning only while it streams** (`live_lines`): what is printed of a
  complete message, and of the history, carries no reasoning. Reasoning held back while streaming
  and published with the complete message - which the web UI shows folded above its content -
  never appears in the terminal. For the assistant of the default seed, the terminal shows no
  reasoning at all.

## Why it matters

- The rule protects little. The arguments of a hidden call are what the agent derives from what
  its turn has seen: where that holds private knowledge, the second rule withholds the reasoning
  already; otherwise it is what the channel holds anyway. What the third rule adds is that the
  call itself - that the agent writes a memory, a private note - cannot be read from reasoning
  that announces it. For that, every turn of the agent streams no reasoning, whether it calls the
  tool or not.
- The answer itself carries no flag (CONFIDENTIALITY.md): an agent that read its memory may write
  what it read into its answer, which the channel gets. Reasoning is held to a stricter rule than
  what is said; the one argument for that is that models do not hold their reasoning back as they
  hold back an answer - they repeat in it what they were told not to disclose, while weighing
  whether to. That argument carries the second rule, not the third. It is not measured here.

## Considerations

This changes the decision of issue [61](61-reasoning-leaves-the-agent.md) (2026-09-27, *Streaming*:
"reasoning partials are streamed only if the label known before the call may be published and the
agent has no non-public tools"), and the rule of issue
[281](281-tool-argument-visibility.md) that follows `arguments`. Issue 61 was found by a reasoning
that spelled out the text of a `note_private` call verbatim; under the second rule that stays
withheld wherever the text came from private knowledge, and where it came from the channel, the
reasoning tells the channel what it holds already, and that a private note is written.

1.  **Drop the third rule.** The reasoning is the owner's where the personality says so or the
    turn saw private knowledge; a tool the agent could call, or calls, decides nothing. Reasoning
    may then announce a hidden call.
2.  **Treat reasoning as what is said.** Only the personality decides; the second rule goes too.
    The most consistent, but nothing is left against a model that repeats private knowledge in its
    reasoning.
3.  **The agent's owner sees reasoning that is the owner's live**, beside 1 or 2. This touches the
    principle of issue 61 (2026-09-27) that what of an actor's information is visible in a channel
    depends on the channel alone, not on its participants, which rejected deciding per viewer: the
    owner's reasoning would not be published to the channel, but go to the owner by a way of its
    own, as the context panel shows it now - live instead of afterwards. Which way that is - an
    event to the owner alone, a reading of the agent's context as it streams - is to be designed
    with this issue.

Option 1 alone does not make the assistant's reasoning visible in every turn: what its memory
recalls into the prompt is private knowledge (`private: true`,
`caelumora-memory/src/component/mod.rs`), so every turn in which it recalls something withholds
its reasoning by the second rule.
Once its memory holds entries that are recalled, that is most turns - and option 3 is what shows
them to the owner.

The terminal's gap - no reasoning of a complete message or of the history - is separate from the
rule: once the third rule is gone, a reasoning published is streamed as well; what is printed of
the history, as a channel is switched to or a thread followed, still shows none, where the web UI
shows it folded.

## Decision

Decided by the maintainer on 2026-11-28: options 1 and 3. Option 3 is to be designed so that it
keeps the principle of issue 61 - the channel's visibility depends on the channel alone -, and put
before the maintainer before it is built.

## Plan

Decided by the maintainer on 2026-11-28, step by step, each a commit of its own:

1.  **Option 1.** `label` (`caelumora-agents/src/actor/agent.rs`) decides by the personality and
    the private knowledge the turn saw alone; the security suite holds that a call whose arguments
    are the owner's withholds them, not the reasoning.
2.  **Option 3, through the channel.** Actors never reach each other directly: the channel
    delivers an agent's messages whose reasoning is the owner's to every user taking part who may
    read the agent's context (`AccessQuestions::may_read_agent_context`, the rule of the context
    panel), as the published form with that reasoning added - hidden calls stay hidden -, and the
    published form to everyone else. The live delivery and every read of the history follow one
    rule, `Recorded::as_seen_by`, so that a reload and an inbox reading from the history give what
    was delivered live: `Reader::Participant` names besides the participant the agents it reads
    as. The channel asks the policy which users read which agent's context as someone joins and
    as every answer of an agent begins, not at every piece streamed; a right withdrawn holds from
    the next answer on.

## Done when

- A tool an agent could call, or calls, does not decide whether its reasoning is published;
  CONFIDENTIALITY.md and WEB-UI.md say so, and the security suite holds it.
- The agent's owner sees reasoning that is the owner's while it streams, by a way that does not
  publish it to the channel.
- With the default seed, the assistant's reasoning streams in the line of the terminal where its
  turn saw no private knowledge.

## History

- **2026-11-28** — Opened after the maintainer saw the sub-agent's reasoning in its thread and none
  of the assistant in the line. The cause found in the code: the assistant's memory tools make
  every partial's reasoning the owner's, and the terminal shows no reasoning of a complete
  message. The maintainer questioned why reasoning should be more confidential than what is said;
  decided: options 1 and 3.
- **2026-11-28** — Planned with the maintainer (*Plan*): option 3 through the channel, to whoever
  may read the agent's context, the reasoning alone added, asked as someone joins and as an answer
  begins. Step 1 done: the third rule is gone from `label`; CONFIDENTIALITY.md and WEB-UI.md say
  so, and the security suite holds it
  (`a_call_whose_arguments_are_the_owners_withholds_them_not_the_reasoning`).
- **2026-11-28** — From the review of step 1: *Why it matters* claims too much where it says the
  arguments of a hidden call are private knowledge or what the channel holds. A turn also sees
  results that are the owner's without being private knowledge - those of a `CALL_ONLY`,
  `WITHOUT_RESULT` or `HIDDEN` tool that records none -, and a later step's reasoning may repeat
  them. The removed rule held such reasoning back only by chance, while it streamed and only for an
  agent with a tool whose arguments are the owner's; now it is guarded as the answer text is, by
  what the model is told, which CONFIDENTIALITY.md says. Whether a result that is the owner's is to
  count for the second rule is put before the maintainer. AGENT-TURN.md, which says nothing of who
  sees reasoning, taken out of *Done when*. The scripted model of the agents' tests streams an
  answer's reasoning before it, as a reasoning model does, so that the security suite holds the
  reasoning as it streams.
- **2026-11-28** — Decided by the maintainer: a result that is the owner's does not count for the
  second rule; reasoning after it is guarded as the answer text is.
- **2026-11-28** — Step 2 cut by the maintainer: 2a, the pieces of an answer as they stream, here;
  2b, the complete message and the history - `Reader`, the three stores and their condition, a
  message of which nothing is published -, issue
  [630](630-the-owners-reasoning-is-lost-once-the-message-is-complete.md).
- **2026-11-28** — Step 2a done: `ChannelLoop::route_event` gives every user taking part who may
  read the sender's context (`ChannelLoop::context_readers_of`) a piece of an answer streaming
  with its reasoning that is the owner's (`ActorEvent::for_context_readers`,
  `Message::published_with_reasoning`), in place of the piece as published (`deliveries`), and
  also where nothing else of it is published, without a moderator, where the rule sends it. Unlike
  *Plan*, the policy is asked neither as someone joins nor as every answer begins, but at the
  first piece of a turn that streams such reasoning, and kept for the turn: asked as a user's
  actor started, the question ran beside whatever the channel did then and showed in every check
  of a session's making; asked at every answer, in every turn of every agent, also where nothing
  of the owner's streams. A user who joins during a turn is given it from the next turn on, as a
  right withdrawn holds from then; so is one let go and taken in again within a turn, who is not
  asked again. Agreed by the maintainer. The security suite holds that alice, the owner, is given
  it and bob is not, and that both are asked anew in each turn
  (`the_owners_reasoning_streams_to_whoever_may_read_the_agents_context_alone`,
  `who_is_given_the_owners_reasoning_is_asked_anew_in_each_turn`).
- **2026-12-15** — Reopened in one point by
  [651](651-who-sees-what-is-decided-by-method-pairs.md), step 3, as the maintainer decided there on
  2026-11-29: "hidden calls stay hidden" no longer holds. Every part only the owner sees - the
  reasoning, a call that is the owner's, arguments and results withheld from everybody else - goes
  to whoever may read the agent's context, live and in the history, by the same rule; the readers
  are asked at the first message of a turn that carries any such part
  (`Message::has_owners_parts`), on the system's word, and kept for the turn.
