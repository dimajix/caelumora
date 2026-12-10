# 687 — A tool call's status has no owner of its transitions

**Status:** done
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

## The interface

Agreed with the maintainer on 2026-12-10: the owner is `ToolStep`, in the domain, a module of its
own (`caelumora-domain/src/course/tool_step.rs`); the fixed texts are handed in by a value the
agents' crate makes, as `prepare_resume` was handed them by a closure.

```rust
/// Why a call of a tool step ends without its tool's result, which decides what its model is told.
pub enum Unrun<'a> {
    Denied, TimedOut, Declined, Unanswered,
    Skipped { by: &'a str },
    Abandoned(TurnEnd<'a>),   // moved here from the agents' crate
    NotExecuted,              // found ready after a restart
    CutOff,                   // found running after a restart
}
impl Unrun<'_> {
    /// The status a call ended so is recorded with.
    pub fn status(&self) -> ToolResultStatus;
}

/// The results of the calls of a step that do not run: worded by their agent, labelled as their
/// turn.
pub struct UnrunResults { /* label, words: Box<dyn Fn(&Unrun) -> String> */ }
impl UnrunResults {
    /// Calls answered with what `words` says of why, classified `label`.
    pub fn new(label: Classification, words: impl Fn(&Unrun) -> String + 'static) -> Self;
}

impl ToolStep {
    /// Records the decision on approval `id`; the call as decided, `None` if none waits for it.
    pub fn decide(&mut self, id: ApprovalId, decision: ApprovalStatus,
                  decided_by: Vec<ApprovalDecision>, unrun: &UnrunResults)
                  -> Option<&ToolCallState>;
    /// Records the answers of `by` to questions `id`: the call may run with them.
    pub fn answer(&mut self, id: QuestionId, by: ActorId, by_name: String,
                  responses: Vec<Response>) -> Result<ActorEvent, QuestionError>;
    /// Records that `by` declined to answer questions `id`: the call is answered so.
    pub fn decline(&mut self, id: QuestionId, by: ActorId, by_name: String,
                   unrun: &UnrunResults) -> Result<ActorEvent, QuestionError>;
    /// Takes `participant` off the questions; calls nobody is left to answer go unanswered.
    pub fn left(&mut self, participant: ActorId, unrun: &UnrunResults) -> Vec<ActorEvent>;
    /// The calls that may run now, each with its place and its answers.
    pub fn to_run(&self) -> Vec<(usize, ToolCall, Option<Answers>)>;
    /// The place of call `id` a user may interrupt alone, and whether it runs.
    pub fn interruptible_call(&self, id: &str) -> Option<(usize, bool)>;
    /// Marks the call at `index` as running since now.
    pub fn start(&mut self, index: usize);
    /// Records `result` as what the call at `index` gave.
    pub fn record(&mut self, index: usize, result: ToolCallResult);
    /// Answers the call at `index`, which `by` interrupted before it ran, as not executed.
    pub fn skip(&mut self, index: usize, by: &str, unrun: &UnrunResults);
    /// Answers every open call as abandoned because the turn ended so; returns them as they stood.
    pub fn abandon(&mut self, end: TurnEnd<'_>, unrun: &UnrunResults) -> Vec<ToolCallState>;
    /// Answers the calls found ready or running after a restart; returns how many.
    pub fn resume(&mut self, unrun: &UnrunResults) -> usize;
}
```

`decide` answers the call, not the request it now makes: a `QuestionRequested` needs the turn's
event context, which the step does not hold. The texts of the agents' crate - one function over
`Unrun` in place of one per case - render only what is used.

## Order

1. `ToolStep` a part of its own, with `Unrun`, `UnrunResults` and the transitions, tested without
   a turn; `TurnEnd` moved to the domain; `ToolCalls` passes on to the step.
2. `prepare_resume` asks `ToolStep::resume`, handed an `UnrunResults` per turn, classified as
   before (`work.classification`).
3. A call answered as a turn is resumed is labelled as its turn (`work.label()`), as every other
   call answered without running is, not at its channel's classification
   (`AgentThreadState::prepare_resume`): a fixed text is written as the turn (issue 168). Changes
   behaviour, held by a test.
4. The callers use the step, `ToolCalls` goes: entering and collecting the step and the requests
   are the turn's (`TurnUnderWay`), until [688](688-the-course-of-a-turn-has-no-owner.md) moves
   the loop's part. The documents follow.

5. `ToolStep::calls` and `ToolCallState::status` closed for writing outside the domain
   (`pub(crate)`), read by `calls()` and `status()`: only the step's transitions change where a call
   stands - decided with the maintainer after step 4.

## Done when

- Every transition of `ToolCallStatus` but the first - which `admit` decides by the constructors -
  is a method of one type, whose tests build a step without a turn.
- `prepare_resume` asks that type for what it does to the calls left open.
- No behaviour changes but step 3's: the agent's tests hold.

## History

- **2026-12-10** — Opened with the maintainer, from the state diagram of the `AgentActor`: of its
  machines only the shell, `AgentMachine` and `Doing` have one type that holds their state and
  their transitions together; the calls of a tool step and the course of a turn
  ([688](688-the-course-of-a-turn-has-no-owner.md)) have none.
- **2026-12-10** — Interface and order agreed with the maintainer: the owner `ToolStep` in the
  domain, the texts handed in by `UnrunResults` (not `Answering`, a name taken by the context an
  actor answers in); the different classification of a call answered as its turn resumes,
  found in the analysis, a small step of its own (3).
- **2026-12-10** — Step 1 done, without behaviour changes: `ToolStep` is a part of its own
  (`caelumora-domain/src/course/tool_step.rs`, `course.rs` became `course/mod.rs`), with `Unrun`,
  `UnrunResults` and the transitions agreed but `resume`, which comes with its user in step 2;
  `TurnEnd` moved to the domain. `decide` and `decline` finish a call by `ToolCallState::finish`
  as every other transition does, where they set its status by hand. The seven texts of a call
  that does not run are one function over `Unrun` (`unrun_result`), and `ToolCalls` passes on to
  the step, handing it `UnrunResults` labelled as the turn is as the view is made. `runnable` is
  the step's own; the documents name `ToolStep::to_run`. The step's tests build no turn; those of
  `ToolCalls` keep what the turn does: register, requests, the questions a decision asks, collect,
  and - new - that a call answered without running is labelled as the turn, not as its channel.
  From the review: the fixtures of calls in each status, of a call named by its id and of
  questions put to one are in the `testing` modules of `tool` and `question`
  (`make_waiting_call`, `make_named_call`, `make_questions`), used by the tests of the step, the
  course and the view.
- **2026-12-10** — Step 2 done, without behaviour changes: `AgentThreadState::prepare_resume`
  asks `ToolStep::resume` for what it does to the calls left open, handed what `unrun` makes of
  each turn (`impl Fn(&TurnState) -> UnrunResults`, in place of the closure that gave a text per
  status), as does `AgentChannelState::prepare_resume` for every thread. The agent hands the texts
  of the turn's variant and, as before, its channel's classification (step 3). `unrun_result` is
  private to the agents' texts: the test of a work's variant renders the text itself. From the
  review: what is answered how is held by the step's test - with who approved and the start kept -,
  the test of `prepare_resume` keeps what it adds itself: each turn answered by what `unrun` makes
  of it, at whatever step, the count, and a command turn dropped.
- **2026-12-10** — Step 3 done, changing behaviour: a call answered as its turn resumes is labelled
  as its turn (`Work::label`), no longer at its channel's classification. The rule has one place:
  `unrun_results` takes the turn's work, not a label, and labels by it, so the turn running and
  the turn resuming cannot label apart again; held by a test of the agents' texts, with a turn that
  has seen nothing but what is public below its channel. An agent's test of a resumed turn could
  not hold it: there the turn's label is its channel's. What follows from it: collecting the
  resumed step no longer raises the turn's label to its channel's, so the tool message and what
  the turn writes after it - messages, notes, memory - are written as the turn, as
  CONFIDENTIALITY.md ("What a turn writes as") already says. Decided with the maintainer from the
  review: `unrun_results` takes the prompt catalogue, not texts, and picks the variant of the
  work's profile itself, so that neither the label nor the variant is the caller's to get right;
  the test of the texts' variants holds it for a call answered without running.
- **2026-12-10** — Step 4 done, without behaviour changes: `ToolCalls` is gone. The machine moves
  the calls on at the step itself (`TurnUnderWay::tool_step_mut`), handing the transitions that
  answer a call without running it what the turn makes of such a call
  (`TurnUnderWay::unrun_results`); `turn/tool_calls.rs` keeps, as methods of `TurnUnderWay`, what
  is the turn's: taking the calls over as its step (`register_calls`), the requests it makes of a
  person (`requests`) and collecting the step with its tool message (`collect_calls`), until
  [688](688-the-course-of-a-turn-has-no-owner.md) moves the loop's part. The questions an approved
  call asks now the turn asks by the id the step gave them (`TurnUnderWay::question_request`,
  from the review, held by the test of the turn's calls); a turn's end abandons the calls at the
  step and collects it. The documents name the step's methods.
- **2026-12-10** — Step 5 done, without behaviour changes: `ToolStep::calls` and
  `ToolCallState::status` are `pub(crate)`, read by `ToolStep::calls` and `ToolCallState::status`;
  whoever holds a step to change it - the machine, the turn - changes where its calls stand by its
  transitions alone. From the review, so that this holds: `ToolCallState::finish` and
  `ToolCallState::approval`, which only the transitions use, are `pub(crate)` as well;
  `accesses`, set as a call is admitted and written by no transition, stays as `tool_call` is. The
  machine takes `after_step` out of the step collected rather than taking the step apart; the
  tests read the status and the calls by their methods, and those that built a call or a step by
  its fields build it by the fixtures (`make_running_call`, `in_tools`) or the transitions
  (`record`). With it the issue is done.
