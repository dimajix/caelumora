# 687 — A tool call's status has no owner of its transitions

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The status of a tool call of a turn's step (`ToolCallStatus`) is kept in the domain's `ToolStep` and `ToolCallState`, but changed in four places of two crates - its first status by `ToolExecutor::admit`, its decisions, answers, start, result, interruption and abandonment by the short-lived view `ToolCalls` the turn hands out, and its answer after a restart by `AgentThreadState::prepare_resume` -, so that no type can be read, or tested alone, as the machine of a call.

## The problem

Drawing every state of an agent and every transition between them (on the branch
`agent-actor-state-diagram`, `docs/AGENT-STATES.md`, level 5) shows the calls of a tool step as a
machine of their own: `WaitingApproval`, `WaitingUser`, `Ready`, `Running`, `Finished`, with some
twelve transitions. What it is, and where it changes:

- **The data and its queries** are the domain's: `ToolStep` (`caelumora-domain/src/course.rs`) with
  `runnable`, `interruptible`, `finished`, `waits`; `ToolCallState` and `ToolCallStatus`
  (`caelumora-domain/src/tool/call.rs`) with their constructors (`pending`, `asking`, `approved`,
  `answered`) and `finish`; `TurnState::pending_approvals` and `pending_questions`.
- **The first status** is decided by `ToolExecutor::admit`
  (`caelumora-agents/src/tool/executor.rs`), which picks the constructor: answered before it runs,
  waiting for an approval or for answers, or ready.
- **Every transition while the turn runs** is a method of `ToolCalls`
  (`caelumora-agents/src/turn/tool_calls.rs`), a view the turn hands out for a moment
  (`TurnUnderWay::tool_calls`): `register`, `decide`, `answer`, `decline`, `left`, `start`,
  `record`, `skip`, `abandon`, `collect`. It lives in the agents' crate because the results it
  writes - denied, timed out, declined, unanswered, not executed - are fixed texts of the agents'
  prompt catalogue, labelled as the turn's work is.
- **The transition after a restart** - a call found `Running` answered as interrupted, one found
  `Ready` as not executed - is `AgentThreadState::prepare_resume`
  (`caelumora-domain/src/agent/thread_state.rs`), which is handed the texts by a closure.

The callers reach through the turn to the view at each use: `AgentMachine` in `settle_waiting`,
`interrupt_call`, `start_calls`, `take_over_calls`, `next_call` and `calls_running`, the turn
itself in `commit` and `give_up`.

## Why it matters

The rules of a call - which status follows which, what a call that waits for a person needs to go
on, what a turn's end does to the calls left open - are a concept of their own (AGENTS.md, "A large
type orchestrates its parts": a part cut by its data, tested alone). Today a reader puts them
together from four files, and a new status or rule - a call held back, an approval given for a
whole step - touches all of them. The view `ToolCalls` is the nearest to an owner, but it is no
type with data of its own: it borrows the turn's state, and its tests need a turn.

## Considerations

- **The owner: `ToolStep` in the domain**, where its data is (`caelumora-domain` holds data and
  rules): each transition a method of it, returning the events to tell, as `ToolCalls` returns
  them now. The fixed texts are handed in, as `prepare_resume` is handed them already - a value
  holding the texts of a call's results, made by the agents' crate from its prompt catalogue and
  the turn's label. `ToolCalls` goes, or shrinks to the way from the turn to its step.
- **Or the owner in the agents' crate**, a type holding the step it changes, `ToolCalls` made a
  type of its own: the texts stay where they are, but the step's data and its rules are cut apart
  again, and `prepare_resume` stays in the domain beside it.
- **`ToolExecutor::admit` stays** where it is: whether a call may run at all, and whether a person
  is asked, is the executor's decision, in the name of the kernel; the step takes the call with
  the status admitted, by the constructors that exist.
- **What the machine keeps of the calls that run stays the machine's** (`TurnAt::Calling` in
  `Doing`: which run, what ended and is held, the failure held): it is no stored status. That its
  set of calls that run could in part be derived from `ToolCallStatus::Running` is noted, not part
  of this issue.
- [688](688-the-course-of-a-turn-has-no-owner.md) cuts the course of the turn the same way; its
  loop holds the step (`LoopStep::Tools`). Doing this issue first leaves the course's issue the
  step as a part that is cut already.

## Done when

- Every transition of `ToolCallStatus` but the first - which `admit` decides by the constructors -
  is a method of one type, whose tests build a step without a turn.
- `prepare_resume` asks that type for what it does to the calls left open.
- No behaviour changes: the agent's tests hold.

## History

- **2026-12-10** — Opened with the maintainer, from the state diagram of the `AgentActor`: of its
  machines only the shell, `AgentMachine` and `Doing` have one type that holds their state and
  their transitions together; the calls of a tool step and the course of a turn
  ([688](688-the-course-of-a-turn-has-no-owner.md)) have none.
