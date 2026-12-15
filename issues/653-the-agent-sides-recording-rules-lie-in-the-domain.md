# 653 — The agent side's rules of recording a turn lie in the domain, in a type the kernel reads

**Status:** in progress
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
- **2026-12-15** — Planned with the maintainer. The kernel reads little of an agent's state: what
  it used, the inquiries it waits on, the window it keeps, the parts the store holds and the
  transcript; every production caller of the recording rules and of a turn's lifecycle is on the
  agent side. Decided:
  - **`AgentChannelRecord`** - not `AgentRecord`, since it is bound to a channel - is the part of
    `AgentChannelState` kernel and agent side both read: the transcript, a branch per thread, the
    prompt texts, tool sets and frames kept by digest, and the attachment index.
    `ContextResolver::of` takes it, which breaks the import cycle.
  - **`AgentChannel`** in `caelumora-agents` is the one owner of an agent's state in a channel
    (answer 8): it holds the stored document and the rules by which it is kept - its threads,
    its turns, how what it hears, says and is given is recorded -, and what it recorded to tell
    the channel, unsaved, as a field of its own rather than a return value: the intake records
    between two moves, whose events go out with the next. Measured, the rules (about 620 lines of
    code, 39 tests against the state alone) would only grow `TurnUnderWay` (about 1,460 lines)
    and `AgentMachine` (1,431) further; as a part of their own both agents' machines, the turn
    and the intake use them, and they are tested alone. `AgentBody`, the machines and
    `TurnUnderWay` hold it in place of the document.
  - What serves the rules alone moves with them (`known::alike`, `Known::of`, `parts_as_given`);
    what is a rule of the domain's type itself becomes public (`Batch::let_go`,
    `AttachmentIndex::number`, `ToolStep::after_step`, `Branch::new`).
  - `Journaled` for `Chain`, `Transcript` and `Kept` is left out: they are composed as parts
    already (`ChainPart`, `KeptPart`).
  - **Steps:** (1) `AgentChannelRecord` in the domain, `ContextResolver::of` over it, and the
    six writes of a turn's context reference to its branch's head as one private append; (2) the
    rules move into `AgentChannel` with their tests, and 211's "small form" is recorded as
    reopened in its History; (3) what `TurnUnderWay` and `AgentMachine` do with the state alone
    becomes `AgentChannel`'s: a turn finished or given up taken out of its thread by the rule,
    sleeping and waking - a turn begun wakes the agent, leaving clears the batch -, the thread of
    a turn by its id, a prompt kept and put on the frame of a work, a message stamped with the
    context it was produced from (`said` and the external agent's exchange alike), the renamed
    forwarders of `TurnUnderWay` gone; and the external agent's notice of a change
    (`give_notice`) is recorded by a rule rather than pushed onto the transcript by hand.
- **2026-12-15** — Step 1 done: `AgentChannelRecord` (`caelumora-domain/src/agent/record.rs`) is
  the part of `AgentChannelState` both sides read - the transcript, the numbers of its attachments,
  and the prompt texts, tool sets and frames kept by digest, with `keep_prompt`, `keep_offer`,
  `keep_frame` and `tool_sets`, and its share of what the state keeps of it: of `keep_window`,
  and of the parts a store keeps apart (`AgentChannelRecord::parts`), which `State::parts` takes
  whole. What a context names of the kept stores its reference says (`ContextRef::prompt_texts`,
  `tool_offer`), for the record and the store's `TranscriptStore::named_by` alike. The kept stores
  are read within the domain alone - the resolver -, by tests through what the domain's `testing`
  offers. Where a turn's context places what goes before its input stays the agent side's
  (`before_the_input`). The state holds the record as `record`, flattened into its document, so
  that **the stored form is unchanged**: the numbers of the attachments stand where they stood,
  the rest is kept apart as before (`its_document_keeps_its_form_with_the_record_a_part_of_it`).
  `ContextResolver::of` takes the record, and the resolver no longer imports `AgentChannelState`
  but in its tests: the import cycle is gone. The six places that moved a turn's context reference
  to its branch's head by hand are one, `move_to_head`, called where a rule recorded on the
  branch; a turn begun still starts at the head.
