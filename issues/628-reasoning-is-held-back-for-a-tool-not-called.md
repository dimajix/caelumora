# 628 — Reasoning is held back for a tool that is not called

**Status:** open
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

## Done when

- A tool an agent could call, or calls, does not decide whether its reasoning is published;
  CONFIDENTIALITY.md, AGENT-TURN.md and WEB-UI.md say so, and the security suite holds it.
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
