# 688 — The course of a turn has no owner of its transitions

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** How a turn works towards its answer - its `Course` with the plan in play and its `Loop` with the step that comes next (`LoopStep`) - is kept in the domain as data with hardly a method, while its transitions are methods of `TurnUnderWay` in two modules, of `ToolCalls` and of the machine, so that neither the course nor its loop can be read, or tested alone, as the machine it is.

## The problem

Drawing every state of an agent and every transition between them (on the branch
`agent-actor-state-diagram`, `docs/AGENT-STATES.md`, level 4) shows the course of a turn as two
machines, one inside the other:

- **The course**: the plain loop, a plan at one of its steps, or the plan finalizing - moved on by
  an answer without calls, by a plan a call proposes, by steps added, by a turn-end tool.
- **Its loop**, one for the plain course and one for each step of a plan and its final answer:
  the model to be asked, an activity to be carried out first, or the calls of the last answer
  (`LoopStep::CallModel`, `Activity`, `Tools`), with the model calls it counted and the activities
  it tried since its last call.

What they are, and where they change:

- **The data** is the domain's (`caelumora-domain/src/course.rs`): `Course`, `Loop`, `LoopStep`,
  `Steering`, `Ending`, with `Course::active`, `internal`, `plan`, `tool_step` and
  `Loop::take_tools`; where the agent stands is derived from it (`TurnKind::standing`).
- **The course's transitions** are methods of `TurnUnderWay`
  (`caelumora-agents/src/turn/course.rs`): `answered`, `collected`, `adopt`, `advance`, and after a
  compaction `name_plan_again` and `plan_wording`. `advance` places the instruction of a plan's
  step for the model itself (`place_turn_prompt`), with texts read from the turn's situation.
- **The loop's transitions** are spread: `may_call_model`, `count_model_call`, `tried_activity`,
  `try_activity`, `call_model_next` and `take_up_activity` on `TurnUnderWay`
  (`caelumora-agents/src/turn/mod.rs`); the tool step entered by `ToolCalls::register` and left by
  `ToolCalls::collect` through `Loop::take_tools`; a new loop begun by `advance`
  (`mem::take(inner)`).
- **The end the course decides** is decided past it too: an answer without calls and a turn-end
  tool decide it in `turn/course.rs`, a model's stream that ends without a complete message in the
  machine (`AgentMachine::step_ended`, `StepEnd::StreamEnded`).

`TurnUnderWay` holds the course's rules beside saying, giving, staging, compacting and ending a
turn: a method group on data of its own (AGENTS.md, "A large type orchestrates its parts").

## Why it matters

A new way for a turn to work - a plan of another shape, a step that is no model call - changes
`TurnUnderWay`, `ToolCalls`, the machine and the domain at once, and the rules of a plan can be
tested only through a whole turn. Two questions the diagram raised fall to whoever owns the course,
and have none today:

- **Whether `LoopStep::Activity` has to be stored.** The machine asks which activity is due before
  a model call (`heard_during_turn`), stores the loop at `Activity`, and asks again in the next move
  (`busy`); a turn resumed at `Activity` goes on as one resumed at `CallModel` does. `Busy` could be
  derived from the step that runs instead. That changes behaviour - after a restart the turn first
  hears what was said and checks its limit of model calls - and is a step of its own if decided.
- **Whether a stream that ends without a complete message ends the turn or the step.** In a step of
  a plan it ends the whole turn as `Done`, while an answer the emit processors drop moves the plan
  on to its next step. Unified, `StepEnd::StreamEnded` would be an answer without a message.

## Considerations

- **`Loop` a part of its own, inside the course.** Its data - the step that comes next, the model
  calls counted, the activities tried - and its transitions need nothing of the plan: entering and
  leaving the tool step, asking the model next, taking up an activity, counting a call, the limit.
  It can be built and tested alone, so it is cut as a part (AGENTS.md, "A large type orchestrates
  its parts"), and the course orchestrates it: it begins a new loop for each step of its plan and
  for the final answer, and hands each event of the turn to the loop that runs. The loop in turn
  holds the tool step, cut by [687](687-a-tool-calls-status-has-no-owner.md).
- **Or the loop absorbed into the course**: one type fewer, but the course then holds two groups
  of methods on data of their own - the plan's and the loop's -, and every test of the loop builds
  a course.
- **What the course does to the turn it returns**, rather than doing it: the instruction to place
  for the model, the events to tell (`PlanStepStarted`, `PlanStepFinished`), the end decided.
  `TurnUnderWay` places and tells. So the course needs no situation, only the texts of the plan's
  instructions, handed in as 687 hands in the texts of a call's results.
- **Where it lives**: in the domain, where its data is, the texts handed in; or a type of the
  agents' crate over the domain's data. As for 687.
- **After 687**: the loop holds the tool step, which is cut first.
- **Collecting the step is one sequence, done twice** (found in 687, step 5): the machine
  (`AgentMachine::next_call`) and the turn's end (`TurnUnderWay::abandon_tool_calls`) each collect
  the step (`TurnUnderWay::collect_calls`), say its tool message and write what was put aside
  (`close_step`), and take `after_step` out of the step each their own way; `close_step` exists
  only to be handed it. One method that collects the step, says the message, writes what was put
  aside and gives back what the course reads (`collected`, the calls) would name the sequence,
  `close_step` would go, and `ToolStep::message` and `after_step` could be closed for writing as
  `calls` is, leaving the step one rule of visibility.

## Done when

- The course's transitions are methods of one type, the loop's of one type - the course's or a
  part of its own, as decided -, each with tests that build no turn.
- `TurnUnderWay` keeps no method of the course but the way to it and placing and telling what it
  returns; `ToolCalls` enters and leaves no step of the loop.
- The two questions above are decided; a decision that changes behaviour is a step of its own.
- Otherwise no behaviour changes: the agent's tests hold.

## History

- **2026-12-10** — Opened with the maintainer, from the state diagram of the `AgentActor`, together
  with [687](687-a-tool-calls-status-has-no-owner.md). Asked whether the loop becomes a machine of
  its own or goes into the course: proposed as a part of its own inside the course, to be decided
  with the issue.
- **2026-12-10** — From [687](687-a-tool-calls-status-has-no-owner.md), done: the tool step is a
  part of its own (`ToolStep`, in the domain), the view `ToolCalls` is gone - entering and
  collecting the step are `TurnUnderWay::register_calls` and `collect_calls` now -, and the
  finding on collecting the step is noted under Considerations, decided by the maintainer to be
  this issue's.
