# 688 — The course of a turn has no owner of its transitions

**Status:** done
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

## The interface

Agreed with the maintainer on 2026-12-10: the owners are `Loop` and `Course`, in the domain, where
their data and the rules read from it already are (`TurnKind::standing`, `TurnState::end_as`,
`Plan::MAX_STEPS`, `ToolStep`) - not the agents' crate, as the module docs of `course` had it. The
course does nothing to its turn: it returns what happened, in order, for `TurnUnderWay` to place,
tell and decide. The texts of a plan's instructions are handed in as a closure - no type as
`UnrunResults`, which carries a label besides -, worded by the agents' crate in one place, which
`name_plan_again` finds them by.

```rust
// caelumora-domain/src/course/turn_loop.rs (Loop, LoopStep)
pub const MAX_MODEL_CALLS: u32;          // moved here from the agents' crate

impl Loop {
    /// Whether it may still ask its model: not once it made `MAX_MODEL_CALLS`.
    pub fn may_call_model(&self) -> bool;
    /// Counts a call of its model; each activity may be tried again before the next.
    pub fn count_model_call(&mut self);
    /// Whether it tried the activity of `component` since its last model call.
    pub fn tried(&self, component: &str) -> bool;
    /// Records the activity of `component` as tried before its next model call.
    pub fn try_activity(&mut self, component: &str);
    /// Stands in a tool step of `calls`, carried by `message`; without calls nothing changes.
    pub fn enter_tools(&mut self, message: MessageId, calls: Vec<ToolCallState>);
    /// Takes its tool step out once every call has its result, asking the model next.
    pub fn take_tools(&mut self) -> Option<ToolStep>;
    /// The tool step it stands in, if it does (and `tool_step_mut`).
    pub fn tool_step(&self) -> Option<&ToolStep>;
    /// Where it stands: the step that comes next.
    pub fn step(&self) -> &LoopStep;
}

impl Course {
    /// The model answered without calls: the loop's answer ends the turn, a plan's step moves the
    /// plan on; `instruct` words the instruction for the plan where it stands.
    pub fn answered(&mut self, instruct: impl Fn(&Plan, PlanProgress) -> Result<String, PromptError>)
        -> Result<Vec<CourseEvent>, PromptError>;
    /// A tool step of `calls` was collected: takes what their successful calls ask, in order.
    pub fn collected(&mut self, calls: &[ToolCallState], instruct: impl Fn(..) -> ..)
        -> Result<Vec<CourseEvent>, PromptError>;
    /// How many steps its plan has once its loop's tool step is collected (issue 412).
    pub fn planned_steps(&self) -> Option<usize>;
}

/// What happened in the course as it went on, in order, for its turn to place and tell.
pub enum CourseEvent {
    StepFinished { step_index: usize, total_steps: usize, description: String },
    StepStarted { step_index: usize, total_steps: usize, description: String, instruction: String },
    Finalizing { instruction: String },
    Ends { then: Landing },
}
```

`TurnUnderWay` keeps the way to them (`running_loop`, `running_loop_mut`) and places and tells
what the course returns. `Course` and `LoopStep` stay enums open for writing: closing them takes a
private wrapper of their stored form, and no writer outside the domain is left once the course's
transitions are its own.

The two questions above, decided with the maintainer as recommended:

- **`LoopStep::Activity` is not stored.** An activity due is carried out as the agent finds it
  before a model call; the agent is `Busy` while it runs (`TurnAt::CarryingOut`). A turn stored as
  one ran resumes asking its model, hearing first what was said meanwhile, and carries it out
  again. This revises 668's decision that an activity is carried
  out "as the step `Activity`".
- **A stream that ends without a complete message is an answer without one**: in a step of a plan
  the plan moves on, as it does for an answer the emit processors drop, rather than ending the
  turn; in the plain loop nothing changes.

## Order

1. `LoopStep::Activity` goes (question 1): the machine carries an activity due out as it finds it,
   `Busy` derived from the step that runs. Changes behaviour: after a restart; `ActivityStarted` is
   told before `StateChanged(Busy)`; a stop that breaks an activity off tells `Planning`.
2. `Loop` a part of its own, with its transitions and `MAX_MODEL_CALLS`, tested without a turn;
   its fields closed for writing. The machine calls them on the loop that runs.
3. Collecting a step is one method of the turn: it collects the step, says its tool message,
   writes what was put aside and returns the calls; `close_step` goes, `ToolStep::message` and
   `after_step` are closed for writing.
4. The course's transitions in the domain (`Course::answered`, `collected`, `planned_steps`,
   `CourseEvent`), tested without a turn; a plan adopted is worded before the course changes, which
   `adopt` did after.
5. `StepEnd::StreamEnded` goes (question 2): a model call whose stream ends without a complete
   message is answered without one. Changes behaviour in a step of a plan.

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
- **2026-12-10** — Interface and order agreed with the maintainer: the owners `Loop` and `Course`
  in the domain, the texts of a plan handed in as a closure, the course returning `CourseEvent`s;
  both questions decided as recommended (The interface).
- **2026-12-10** — Step 1 done: `LoopStep::Activity` is gone. The machine carries an activity due
  out as `heard_during_turn` finds it - the move `busy`, which asked again, is gone -, and the
  agent is `Busy` while it runs (`TurnAt::CarryingOut`, `Doing::standing`); a step started is
  marked before where the agent stands is told (`AgentMachine::hand_over`). Without
  compatibility code (CODING-GUIDELINES): an agent's state that holds a turn stored at the former
  step `activity` is to be deleted. Changes behaviour: a turn cut off while an activity ran resumes
  asking its model, hearing first what was said meanwhile, and carries it out again;
  `ActivityStarted` is told before `StateChanged(Busy)`; an activity a stop breaks off has the
  agent tell `StateChanged(Planning)` as the run ends, where it told nothing before.
- **2026-12-10** — Step 2 done, without behaviour changes: `Loop` and `LoopStep` are a part of
  their own (`caelumora-domain/src/course/turn_loop.rs`), with `MAX_MODEL_CALLS` and the
  transitions agreed, its fields closed for writing; `take_tools` takes the step only once every
  call has its result, which `TurnUnderWay::collect_calls` checked before. `TurnUnderWay` keeps
  the way to it (`running_loop`, `running_loop_mut`); the machine counts, tries and asks the limit
  on the loop. Unlike the interface, the loop offers no `step()`, which nothing outside the domain
  reads. `Course::active` and `active_mut` are renamed `running_loop` and `running_loop_mut`, as
  the turn's way to the loop is named, one name for one concept. A command turn runs no loop:
  `TurnUnderWay::running_loop` fails for one, at one place, instead of every caller deciding what
  its absence means - the machine's steps before and after a model call and `register_calls` fail
  the turn then, which no command turn reaches.
- **2026-12-11** — Step 3 done, without behaviour changes: collecting a tool step is one method of
  the turn (`TurnUnderWay::collect_step`, replacing `collect_calls`): it takes the step out of the
  loop, says its tool message, writes after it what was put aside and returns the calls, for the
  course to read. The machine (`next_call`) and the turn's end (`abandon_tool_calls`) call it;
  `close_step` is gone. `ToolStep::message` and `after_step` are closed for writing: the step is
  read by `message()` and taken apart as it is collected (`into_parts`).
- **2026-12-11** — Step 4 done: the course's transitions are its own (`Course::answered`,
  `Course::collected`, `Course::planned_steps`), returning what happened (`CourseEvent`), tested
  without a turn; `TurnUnderWay::answered` and `collected` hand in the plan's instructions, worded
  in one place (`plan_instruction`, which `plan_texts` uses too), and follow what the course
  returns: the instruction placed, the steps told, the end decided. No code outside the domain
  builds or replaces a course any more. Changes behaviour where an instruction of a plan cannot be
  worded - a text of the agent's that does not render -, which fails the turn as before: the course
  is worded before it changes - a plan adopted, steps added to one that was finalizing, all the
  calls of a step taken or none -, where `adopt` switched to the plan before its first step was
  worded. A command turn runs no course: the turn's way to it (`TurnUnderWay::course`,
  `course_mut`) fails for one, at one place, and `running_loop`, `answered` and `collected` build
  on it - the last two ended a command turn or did nothing before; no command turn reaches them.
- **2026-12-11** — Step 5 done, and with it the issue: `StepEnd::StreamEnded` is gone. A model call
  whose stream ends without a complete message is answered without one (`StepEnd::Answered`), as
  one the emit processors drop is. Changes behaviour in a step of a plan: the plan moves on to its
  next step, or to its final answer, where the turn ended as `Done`; in the plain loop and while
  finalizing the turn ends as before. The transitions `T33` and `C7` of
  [AGENT-STATES.md](../docs/AGENT-STATES.md) are gone with it.
