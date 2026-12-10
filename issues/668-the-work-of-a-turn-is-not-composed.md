# 668 — The work of a turn is not composed: planning and activities are special cases of the agent's steps

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** How a turn works towards its answer - the plain loop of model calls and tools, a plan worked through step by step, an activity such as compacting the context - is decided inside the agent's steps by checks of its own each, so that a new way of working changes the steps instead of being composed with the existing ones.

## The problem

- **Planning** lives in the turn (`caelumora-agents/src/turn/plan.rs`: where a plan stands, the
  instruction for each step, the final answer once every step is done) and is offered by the
  `planning` component (`create_plan`, a planning prompt). But the agent's steps know it by name:
  `handle_planning` ends a step of a plan on an answer without tool calls (`plan_converged`), and
  whether a message is shown depends on `Turn::in_plan_step`. `ActorState::Planning` covers
  everything from research to proposing a plan, executing its steps and the plain loop of a
  personality without planning.
- **Activities** ([284](284-automatic-context-compaction.md)) are a facet (`ActivityProvider`:
  `is_due` before the next model call, `carry_out` on the turn), checked in `handle_planning`
  (`due_activity`), carried out as a step of their own (`ActorState::Busy`).
- **The limit of model calls** (`MAX_MODEL_CALLS`) is a check in `handle_planning` as well.

Each way of working is a check at a place in the steps; how they combine - an activity before a
model call in a step of a plan - follows from the order of those checks, not from a structure.

## Why it matters

A further way of working - a review of its own answer before it is given, a plan revised as it
goes, a different strategy per personality - would add another check to the steps. With the
agent's steps made a machine ([667](667-an-agents-state-machine-is-implicit.md)), the work of a
turn is the part that decides what the turn asks for next; it can be composed instead.

## Considerations

- **A strategy without I/O.** The work of a turn as something that is told what was observed - the
  model's answer, the results of tools, a person's decision - and says what comes next: call the
  model, run tools, ask a person, or the answer is done. It returns effects of the machine of 667
  and awaits nothing, so that it composes and is stored as data.
- **Composed by wrapping.** A plan worked through is a strategy around the plain loop: for each
  step of the plan it runs the inner one to its answer, then moves on. An activity may wrap the
  strategy of the turn: before a model call it asks whether it is due. The limit of model calls is
  a wrapper too, or a rule of the machine.
- **Trait or enum.** Activities come from components, so their set is open: a trait. Whether
  planning stays a component that brings a strategy, or becomes a closed set of strategies, decides
  whether the strategy of a turn is a trait object or an enum. Either way every level keeps its
  state in the turn's stored state (`TurnState`), so that a turn resumes after a restart
  ([85](85-turn-state-in-agent-channel-state.md)).
- **The closest patterns:** `turn/plan.rs` for a way of working kept in the turn, and
  `ActivityProvider` for one brought by a component.
- **Nothing without a user:** only the strategies there are today - the plain loop, the plan,
  activities -; no strategy is added for its own sake.

## Decisions (2026-12-04, with the maintainer)

Validated in the prototype of [667](667-an-agents-state-machine-is-implicit.md).

**Goal**, as 667's: the work of a turn is rebuilt, not restructured with its behaviour kept; what
the decisions below change of how a turn behaves is part of this issue.

- **The work of a turn is its course**, a closed enum kept in the turn's stored state:
  `Course::Loop(Loop)` or `Course::Plan { steps, at, inner: Loop }`. It is named `Course`, since
  `TurnState::work` is the `Work` already (644). No trait object: no fourth way of working has a
  user.
- **A loop** counts its model calls and the activities tried since its last call, notes whether
  something was heard since, and stands at a step: `CallModel`, `Activity`, or `Tools`. The calls of
  a tool step and what came during it (`after_step`) live in the tool step alone, so that
  `in_step` becomes a match.
- **A plan comes into being from the plain loop.** `create_plan` checks its arguments and the size
  of the plan and changes nothing of the turn; the course adopts the successful calls in their
  order once the tool step is collected, after its tool message. The comparison of the plan's
  progress before and after the step in `handle_executing_tools` goes. Steps added to a finalizing
  plan are worked on. The turn-end tools the same: a successful call ends the turn, and no
  `requested_state` is written.
- **Each step of a plan, and its final answer, runs a loop of its own**, so that the limit of model
  calls counts per loop (412) without `count_model_calls_anew`.
- **What the model says is internal by the course** (`Course::internal`), not by
  `Turn::in_plan_step`.
- **Activities stay a facet**, asked by the loop at `CallModel` - the limit first, then an activity
  due - and carried out as the step `Activity`; a compaction brings its replacement as data.
- **Not courses:** the command turn, a kind of turn of its own beside the answer (667); the external
  agent's remote task, until both kinds of agent share the machine; finalizing, a place of the plan.

**Open:** whether this issue is carried out as a step of 667 rather than after it, since 667's
decision puts the turn's step into the course's loop.

## Done when

- The plain loop, planning and activities are strategies composed for a turn, each holding its
  own part of the turn's state; the agent's steps know none of them by name. ~~Behaviour
  unchanged.~~
- (2026-12-04) The work of a turn is rebuilt as decided above, with 667: what the decisions change
  of a turn's behaviour is changed, and the agent's tests hold the rest.

## History

- **2026-12-03** — Opened with the maintainer, together with
  [667](667-an-agents-state-machine-is-implicit.md), on which it builds: the effects of its
  machine are what a strategy asks for.

- **2026-12-04** — The design decided with the maintainer together with 667 and validated in its
  prototype (Decisions above); in progress.
- **2026-12-04** — Decided with the maintainer: as 667, this issue rebuilds rather than
  restructures with the behaviour kept (Goal above). Of the faults 667 names, none is this
  issue's: both lie in running a tool step and storing it, which is 667's.
- **2026-12-04** — Priority raised to medium with the maintainer: it is part of the same rebuild as
  667.
- **2026-12-07** — Decided with the maintainer: carried out as step 3 of 667, on its branch, after
  the two faults of 667 and before the interfaces of the steps change (667, Steps): the course's
  loop is the state the machine matches over.
- **2026-12-07** — Carried out as step 3 of 667 (`caelumora_domain::course`, `turn/course.rs`): the
  course is a closed enum in the turn's stored state, each step of a plan and its final answer a
  loop of its own; `create_plan` and the turn-end tools change nothing of the turn, and the course
  takes what their successful calls ask as their step is collected, after its tool message
  (`Turn::collected`); an answer without calls goes on by `Turn::answered`; what is internal is
  `Course::internal`. The run loop still asks for an activity due before a model call, until the
  machine of 667 takes it over.
- **2026-12-08** — With step 4a′ of 667: a call asks the course with its output
  (`ToolOutput::steer`, a `Steering`), kept with its result, and the course takes that, no longer
  the names of `create_plan` and the turn-end tools.
- **2026-12-09** — Done: since 667 the agent's machine takes up an activity due before a model call
  (`due_activity`, `StepEnd::ActivityDone`), so that the run loop asks for none of its own any
  more; nothing of the turn's work is decided outside its course or the machine.
- **2026-12-10** — With step 1 of [688](688-the-course-of-a-turn-has-no-owner.md), decided with the
  maintainer: an activity is no longer carried out as a stored step `Activity` of the loop. The
  machine carries an activity due out as it finds it before a model call, and the agent is `Busy`
  while it runs.
