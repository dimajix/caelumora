# 690 — Whether sub-agents become operations of the session, given by persons directly

**Status:** open
**Type:** question
**Priority:** medium
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The agent's tools `start_subagent`, `ask_subagent` and `end_subagent` only wrap work the kernel does through `SubAgentWriter`; with the session's operations one interface for persons and agents ([645](645-tools-and-commands-are-described-twice.md)), they could become operations of the session, which a person gives directly and an agent through `session_operations` - but that reverses [596](596-a-user-cannot-start-a-sub-agent-by-command.md)'s "no command of the channel", and asks where a person's thread hangs, how the turn guard of `ask` survives and where the list of personalities lives.

## The problem

Issue 645 made the session's operations one interface (`SessionOperationsReader`,
`SessionOperationsWriter`), which a person's line goes through and which an agent's model reaches
through the component `session_operations`. Its step 5 was to move the tools that only wrap the
kernel's work to operations of the kernel, so that no operation is written twice. The sub-agents
were to be first: their tools read the arguments and call `SubAgentWriter`
(`caelumora-subagents/src/component/tool.rs`), which the plugin binds to an agent's work and which
does the work in the kernel (`caelumora-subagents/src/writer.rs`).

Planning it showed questions that need a decision of their own, so the maintainer moved the subject
out of 645 on 2026-12-16.

## Why it matters

Today a person has an agent start a sub-agent (`/subagent @agent <personality> <brief>`, a person's
call of the agent's tool): the person borrows the operation from an agent, which 645 set out to end
for every operation. As an operation of the session, a sub-agent would be started by whoever gives
it, person or agent, by one implementation.

## Considerations

Found while planning, on the branch of 645 as it stood on 2026-12-16:

- **It reverses 596.** 596 decided on 2026-11-23: no command of the channel - a person asks an
  agent, which stays the giver. Its reasons: a sub-agent keeps its giver's context small, and a
  person has none; the answer would be seen twice; the closed circle keeps the person from asking
  again; the gain stands in for a view of threads. Since then `ask_subagent` exists and 595 is
  done; the first two reasons would be accepted for a person's own background job.
- **What already holds for a person as giver.** Nothing checks the giver's kind: a person is at
  depth 0, has a tree of their own bounded by `max_open`, passes the cleared-wider check (no limit),
  opens the thread and may close it, and is given the answer as `GivenToRead`. What a person's
  sub-agent answers no agent hears.
- **Where a person's thread hangs.** An agent's hangs at the message calling the tool; a person's
  line is no message. A proposal: the command records the person's call as their message, as
  `/workspace run` does, and the thread hangs at it - which moves `require_origin` from the
  building block `thread::open` to the frontends' procedure.
- **The turn guard of `ask`** (616: no ask in the turn that briefed): with the agent's tool gone,
  the operation would have to know the turn - `invoke` carrying the call (`InvokedIn { thread,
  call: Option<ModelCall { message, turn }> }`) and the command keeping the turn of the last brief,
  in memory or in the delegation's state.
- **The list of personalities** is a parameter of each personality's `subagents` component today
  (604 closed on that ground). An operation of the session is built once per session, so the list
  would become the session's (a parameter of the kernel's component), or be dropped.
- **Names.** Keeping `start subagent`, `ask subagent`, `end subagent` (and the alias `subagent`)
  keeps the tool names, places' rules on them and the texts measured for 616.
- **A person's word** (598): an agent's sub-agent is let go once the giver has read and ended a
  turn without a word; a person ends no turn, so theirs would stay until ended or until they leave.
- **Breaks:** personalities configuring `kind: subagents` (the terminal's `assistant.yaml` among
  them), variants of the sub-agents' texts; texts in the default variant only.

## Done when

- The maintainer decided whether a person gives sub-agents directly; if so, the sub-agents are
  operations of the session, the agent's tools and `SubAgentWriter` are gone, and the documents
  say so; if not, the decision is recorded here and in 645.

## History

- **2026-12-16** — Opened from step 5 of [645](645-tools-and-commands-are-described-twice.md), with
  the maintainer, as an open question: the plan for moving the sub-agents to operations of the
  session raised the reversal of 596 and the questions above.
