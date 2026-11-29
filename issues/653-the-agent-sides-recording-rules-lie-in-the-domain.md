# 653 — The agent side's rules of recording a turn lie in the domain, in a type the kernel reads

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Context and knowledge
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `AgentChannelState` holds both what the kernel reads of an agent - its transcript, the texts and tools it was given - and the agent side's rules of recording a turn, whose production callers are all on the agent side, imports `ContextResolver`, which imports it, and keeps an unsaved outbox as a field of stored state.

## The problem

`caelumora-domain/src/agent/channel_state.rs` (935 lines of code, about 1,970 of tests) holds six
groups: thread parts and turns; the transcript's recording rules (`perceive`, `modify`, `said`,
`given`, `give_parts`, `compact`, `retried`, `finish_turn`, `give_up_turn`, ...); three `Kept`
stores; `to_tell`, an outbox of `ActorEvent`s that is not stored; `remote` and the classifications
given; `heard`, `last_message`, `attachments`. Every production caller of the recording rules is on
the agent side; the kernel reads the transcript and kept stores, `pending_approvals`, `used`,
`has_work_under_way` and `turns`. `channel_state.rs:10` imports `ContextResolver`, `resolver.rs:8`
imports `AgentChannelState`. The structure review of 2026-09-28 found the mix of what lasts and the
turn's rules already.

## Why it matters

The agent's record is the agent side's (issue
[516](516-the-runtime-trusts-the-agents-linked-into-it.md)); with libraries designed as if they ran
in a process of their own (answer 6 of the architecture review), the kernel reads that record and
the library owns how it is written.

## Decided

With the maintainer on 2026-11-29 (answer 8 of the architecture review): no state controller of an
agent in the kernel; the one owner of an agent's state lies in `caelumora-agents`.

## Considerations

- `AgentRecord` - transcript, kept prompt texts, tool sets, frames, attachment index - is the part
  kernel and agent side both read; `ContextResolver` takes it, which breaks the cycle.
- The recording rules move to `caelumora-agents` (a type or an extension over the state); `to_tell`
  becomes a return value of the recording methods.
- The turn's context reference is moved to the branch head by hand in six places
  (`channel_state.rs:230-577`); one private append, or reading it from the head, does it once.
- `Chain`, `Transcript`, `Kept` and `AttachmentIndex` implement `Journaled` by hand without the
  trait; implementing it lets the agent's journal compose them.
- Conflicts with issue [211](211-turn-and-agent-work-structure.md) ("the state's rules move to the
  model, in the small form", 2026-10-03), decided before 370, 516 and 417; its reason - transcript
  and history kept consistent in one place - ended when the history became the channel's alone.

## Done when

- The domain holds the agent's record and what the kernel reads of its state; the rules of
  recording a turn are `caelumora-agents`'; the import cycle and the unsaved field are gone.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T5.4),
  with the maintainer's answer to its question 8.
