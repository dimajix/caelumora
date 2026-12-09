# 667 — An agent's state machine is implicit, spread over a flat enum, its turns and its run control

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `ActorState` flattens an agent's lifecycle, its sleep and the step of a turn into one enum beside a step kept per turn, its steps block the run loop so that control reaches it past the events through `RunControl`, and the rules of when what happens cut across every state in `AgentActor::run`.

## The problem

- **One enum, several dimensions.** `ActorState` (`caelumora-domain/src/actor/state.rs`) holds
  whether the agent sleeps (`Idle`, `Sleeping`), the step of a turn (`Planning`, `ExecutingTools`,
  `Busy`, `Reflecting`, `Cancelling`), waiting for a person (`WaitingForUser`) and carrying out a
  command (`CarryingOutCommand`). Since
  [602](602-an-actor-takes-part-in-one-thread-of-its-channel-alone.md) every turn keeps its own
  step as well (`TurnState::step`, `caelumora-domain/src/turn.rs`), so the state in `RunControl`
  repeats the step of the turn that runs.
- **State and data apart.** The turn is not part of the state it belongs to: `turn_under_way`
  returns a `Result`, since "a step of a turn, and no turn" can be represented and is caught at
  run time.
- **Two ways in.** What is said reaches the agent through its `EventReceiver`, taken only between
  steps (`take_in_during_turn` in `handle_planning`). Control - `cancel`, `stop`, `end`,
  `retry_turn`, `interrupt_tool_call`, `wakeup` - reaches it through `RunControl`: a mutex, a
  `CancellationToken` per turn, a `Notify` and an interrupt byte. That second way exists because a
  step holds the loop for as long as a model call or a tool runs.
- **Rules across every state.** `AgentActor::run` carries, beside the `match` over the states:
  storing the next step before going on ([85](85-turn-state-in-agent-channel-state.md)), giving up a
  lowered turn before every step ([141](141-turn-during-reclassification.md)), deciding an
  interrupt after the step it interrupted ([152](152-three-signals-end-a-turn.md)), the retry with
  its `given_up_for` ([235](235-retry-of-an-answer-under-way.md)), stopping where the turn stands
  ([377](377-stopping-a-session-aborts-its-actors.md)) and setting aside a turn that waits for a
  person ([602](602-an-actor-takes-part-in-one-thread-of-its-channel-alone.md)).
- **Mechanism and decision mixed.** `stop`, `end` and `cancel` cancel the turn's token, which
  interrupts the step in flight; what that means the loop decides afterwards from the interrupt
  byte. A tool's interruption tells a stop from a cancel by the order in which tokio-util locks
  the token (`RunControl::stop`, `call_interrupts::interruption`).

## Why it matters

The structure is simple - an agent takes in what reaches it and acts on it by its state - but it
is hard to see in the code, and every feature of turns so far grew `run`, `RunControl` or a
`handle_…` step. The architecture review cut the actor's interface (T2,
[643](643-the-actor-trait-is-an-agents-trait.md): `ActorState` becomes the `Turns` facet's
`TurnStep`), but did not look at the agent's inside; 643 would fix a cut of the state that this
issue questions.

## Considerations

- **State as data, one level per concept.** The agent: its lifecycle, whether it sleeps, which
  thread it answers in, a command it carries out. Its part in each thread: listening, answering
  with a turn, waiting for a person with a turn. The turn: its step. The data of a state lies in
  its variant, so that what cannot be is not representable.
- **Wished and actual, for lasting intentions alone.** Running, stopped or left, and awake or
  asleep, are wished from outside and reached at a safe point - which `run` does implicitly today
  (152). A request aimed at one turn - cancel in a thread, retry a turn, interrupt a call - is no
  wished state but an input to that turn.
- **A machine without I/O, and a thin shell.** The machine takes one input and returns what is to
  be done, never awaiting; long work - a model call, tools - is an effect whose end comes back as
  an input. The shell waits on control (first), the ends of effects and what is said, and stores
  the machine's state after every input, before any effect starts (85). Control then needs no way
  of its own: it reaches the machine at once, because nothing holds it, which keeps the rule of
  CHANNELS.md that `cancel`, `stop` and `end` go past the events. `RunControl` shrinks to
  publishing the state for the synchronous questions (`state`, `turn_under_way`, `cancel`'s
  answer).
- **Who decides an abort.** The machine decides and asks for an effect to be aborted; the shell
  aborts and reports how the effect ended. An end that arrives after the abort was asked is a
  combination of state and input of its own, not a remark in a comment. An abort may carry how a
  tool is to be stopped, never the reason of the lifecycle: the machine knows why it asked.
- **Where an effect runs.** An effect carries the work of its turn (initiator, classification),
  and is carried out in the agent's name for that work - which is the cut of
  [644](644-the-actor-runtime-takes-the-work-at-every-call.md).
- **A `match` rather than a trait per state.** An exhaustive `match` over state and input shows
  every combination not handled; states behind a trait hide which one swallows an input, and
  spread the state that 85 needs as one snapshot. A trait only where the set is open
  ([668](668-the-work-of-a-turn-is-not-composed.md)).
- **The test of the design:** each rule listed above gets exactly one place - 85 the shell, 141 a
  guard before an effect is given out, 152 a decision per state whether to abort or await, 235 an
  input to the thread's turn, 377 the wished lifecycle, 602 the part of a thread waiting for a
  person. If a rule still cuts across the states, the cut is wrong.
- **The external agent** fits the same shell, its remote tasks being effects; a shared generic
  machine only if it pays.
- **Open:** whether every read the agent makes while taking something in (`perceive`, `hear`,
  building the context) can be moved out of the machine into effects or the shell.
- **Membership** - which threads the agent takes part in, since when - comes from the channel as
  an input; what the agent does when it starts after being let go is being decided in step 8 of
  [659](659-procedures-start-a-session-to-change-it.md), and enters this design as an input.

## Decisions (2026-12-04, with the maintainer)

Taken in discussion and validated by a prototype, a crate of its own outside the workspace
(`work/2026-12-04-agent-machine/`, whose README is the full account; it is removed once the design
is carried over). Each step of it was reviewed and committed with the maintainer.

**Goal.** The agent's code is rebuilt, not restructured with its behaviour kept: what the decisions
below change of how the agent behaves is part of this issue, and so are the faults of today's code
found on the way, which the rebuild fixes rather than carries over:

- A cut-off in the middle of a tool step answers calls that ran as not executed: their results are
  kept in memory alone until the step ends (`AgentActor::handle_executing_tools`), and
  `AgentThreadState::prepare_resume` answers every approved call without one so. Fixed by storing
  each call as running before it starts and with its result as it ends.
- A call may run before an earlier one it conflicts with that waits for an approval, since
  `ToolCalls::to_run` gives every call that may run. Fixed by starting a call only once every
  earlier call it conflicts with has ended.

**The cut of the state.**

- The machine holds the agent's stored state. Of its own it holds only its life (running,
  stopping, leaving), what it does (nothing; a turn and those of its steps that run; a command),
  and where it last told it stands.
- A thread's part is its turn, the turn given up there for a retry - stored with it, today a local
  of `run` -, and the turn that just answered there (567). A turn is an answer - its course (668)
  and its ending once decided: done, cancelled or given up - or a command.
- Waiting for a person is derived from the turn's tool step, not a state of its own: `set_aside`
  and `resume` go.
- `ActorState` is no longer the machine's state. What the agent tells of where it stands is a
  projection of it, as `RunControl::standing` is today.

**Steps.** A step is given its input as data and brings its output as data; it writes none of the
stored state. The machine writes what a step brings as it takes the step's end, and so only what it
takes. A model call is given its context, an activity the branch it works on, a tool's call a view
of its turn - what the turn staged, its plan, the calls of its step, no transcript -, a command the
command. Nothing of the transcript is copied beyond what is copied today: the model call and the
compaction build their request from it already.

**What a tool changes** falls into four kinds, each with its writer:

- Changes to a system service (notes, memory): staged by the call's result, taken into the turn's
  staged changes as the machine takes the result, committed with the turn - staging on two levels,
  the call's and the turn's.
- Changes to the agent's own context (a skill given, an attachment put aside, what was read): given
  by the call's result and written by the machine. The rule of `Turn::give` to give only once
  nothing can fail any more falls away.
- Steering the course (a plan, the turn's end): nothing is written; the course reads the successful
  calls (668).
- Effects in the world: the tool's, not to be undone (issue 20).

A call broken off, or failed, leaves nothing. `Tool::execute` taking a view of the turn instead of
`&mut Turn`, and `ToolOutput` carrying what a call changes, is a change of the interface plugins
implement; it is decided later.

**Persisting during a turn.** The shell stores after every move of the machine, in one order: what
the move committed, the state, what it tells, the steps it starts - 85, 65 and 405 in one place. A
tool's call is a step of its own, stored as running before it starts and with its result as it
ends. A call that ran as the agent was cut off is told as maybe run, not as not executed; one still
to run when the channel stopped is told as not executed, as today, and does not run as the turn
resumes. The results of one model answer are one tool message in the transcript, in the order of
the calls, written once the step ends in any way.

**Control.** A signal is an input decided on the state. A cancel or a retry decides the turn's
ending - giving up included -, the first wins, and the turn is ended by the next move that comes to
it once no step of it runs; its steps that run are broken off. A retry answers whether the turn was
under way, also when a cancel decided first: the channel delivers the request on that answer
(`ChannelLoop::record_and_route`). The machine moves by one at a time, so that what is said is
taken in between (431). The token per turn, the interrupt byte, `CallInterrupts`, and telling a
stop from a cancel by the order in which tokio-util locks a token go.

**Calls of one answer** run in parallel where they do not conflict, asked for by the maintainer.
Each call says what it reads and writes, as its tool says of a call with its arguments: `Access`, a
mode (`AccessMode`: read or write) and a `ResourcePattern` - a name in the form of a URI with
placeholders, `workspace://w1/**`, `notes://**`, `turn://plan` -, or nothing known, which conflicts
with every call. Two calls conflict where one writes what both name. A call starts once every
earlier call it conflicts with has ended - running, still to run, or waiting for an approval -, and
the machine starts calls while others run. A call reads the view of its turn as it stood when it
started. `create_plan` and a listing of notes after a note need no code of their own.

**Carrying it over** is a rebuild in steps, each reviewed and committed on its own. No step
rebuilds today's behaviour where the decisions change it, nor a fault only for a later step to fix
it; each step names the behaviour it changes, and its tests hold it. A step that only prepares
another stays a step of its own, without a change of behaviour ("restructure, then extend").

**Open:**

- Whether what the agent tells of where it stands is derived after every move, as the store is.
  `Reflecting` and `Cancelling` are no longer told; the web UI names them (`ANSWERING`,
  `INTERRUPTIBLE`).
- Which of several turns that go on by themselves comes first.
- What the views cost in the real code, measured.
- How a synchronous answer - of `cancel`, `retry_turn`, `interrupt_tool_call` - stays true once
  control is an input: the lock over the published state.
- What the prototype leaves out: the batch of what is taken in at once, who leaves while a turn
  waits (482), the external agent.
- `Tool::accesses(params)` beside `matcher` and `questions`, by default what the description
  declares; whether the schemes map to the entity kinds by which `KnowledgeSource::Entity` records
  what was read (538).
- For 643: its facet would give out the projection of where the agent stands, per thread, rather
  than `ActorState` as a `TurnStep`.

## Steps (2026-12-07, with the maintainer)

Every step of today's agent lends the agent's state to what it calls, through `Turn<'_>`: the
model call (`ToolExecutor::admit`, `say`, `show`), `Tool::execute` (56 implementations),
`ActivityProvider::carry_out`, `AgentCommand::execute`, and beginning a turn. The machine cannot
hold the state and decide a signal on it while a step has it lent, so the interfaces of the steps
change before the machine, as a step of their own. What a tool reads of its turn is more than the
prototype's `TurnView`: the results of the turn's earlier calls and its calling message
(`Turn::tool_results`, `Turn::calling_message`, the sub-agents), the attachments its transcript
names (`AgentChannelState::attachments`), what was last known of a place (`last_known`, the
workspace's file tools), and what the turn put aside.

1. A call is stored as running before it starts and with its result as it ends; one that ran as
   the agent was cut off is told as maybe run, one still to run as not executed. In today's code.
2. No call runs before an earlier one that has not ended: every call conflicts with every other
   until step 7, so the calls of one answer run in their order. In today's code.
3. The course of 668 in the turn's stored state, in place of its plan, its counts, its calls and
   `requested_state`; with it the turn's ending once decided (`Ending`) and its kind
   (`TurnKind`), in place of `TurnState::step` - decided as step 3 was laid out, since the step
   of the course's loop holds what `step` holds, and two holders of one fact would have to be kept
   in step by hand. Where today's run loop stands is derived from the turn
   (`TurnState::standing`) until step 5.
4. The steps are given their input as data and bring their output as data: `Tool::execute` takes
   a view of its turn and `ToolOutput` carries what the call changes; activities and commands
   alike. Today's run loop writes what they bring. Its interface is put before the maintainer
   first.
5. The machine and its shell for the `AgentActor`, in place of `AgentActor::run`, `CallInterrupts`
   and the turn's token. `Reflecting` and `Cancelling` are no longer told (web UI, REST API).
6. The external agent on the same shell; `RunControl` goes.
7. `Tool::accesses(params)`: the calls of one answer run in parallel where they do not conflict.
8. The prototype is removed, and "not kept yet" of `PATTERNS.md` with it.
9. What the copies of the steps cost (measured in step 5b, see History), taken up once more at the
   end (2026-12-08, with the maintainer):
   - A model call's copy of the turn pays for what the call never reads - what the agent knows,
     the results of the turn's earlier steps, the numbers of the attachments -: a narrower type
     than `Turn` for the model call.
   - The results of the turn's earlier steps read by cloning only the turn's own messages, if no
     change of the transcript can change a message's `turn_id` - to be checked.
   - What is derived from the branch shared by the calls of one step, which does not change the
     branch while they run: a cache, with the rule of when it goes stale.
   - The transcript as it stands (`as_they_stand`) cloning only the messages a change applies to:
     every reader gains, the model call's request too, but it touches the one rule every reader
     reads the transcript by.

**A synchronous answer** - of `cancel`, `retry_turn`, `interrupt_tool_call`, and the reads
`state`, `turn_under_way`, `answering_in` - stays true by the machine and the state behind one
`std::sync::Mutex`, which the shell and the methods of `Actor` move alike. A signal is taken under
the lock (`on_signal`), what it asks for is queued for the shell in the order of the moves, and the
method answers once its decision is in the state: before it is stored, before a step is broken off,
before the turn's end is told. The lock is never held across an `await`: a move is computation
alone, and nothing asynchronous - perceiving, building a context, admitting a call - is part of
one. The time a method waits is that of the longest move, of which cloning what is stored is the
part to measure (step 5). A signal sent to the shell with its answer awaited was rejected: the
methods of `Actor` would become asynchronous, and the channel's loop, awaiting an agent's answer,
could wait for an agent that waits to hand it its output. *Changed on 2026-12-08 (see History):
no lock over the state; the methods leave signals and answer from what the machine publishes.*

## Done when

- An agent's state is data, one level per concept; what is said, what is asked of it and the end
  of its own work enter it in one place; each rule listed above lives in one place; nothing
  interrupts a step from outside. ~~Behaviour unchanged: the agent's tests hold.~~
- (2026-12-04) The agent's code is rebuilt as decided above, in place of `AgentActor::run`,
  `RunControl` and `CallInterrupts`: what the decisions change of its behaviour is changed, and
  the agent's tests hold the rest. A call that ran is never told as not executed, and no call runs
  before an earlier one it conflicts with.

## History

- **2026-12-03** — Opened with the maintainer, from a discussion of why the active parts of the
  core (session, channel, agent) carry so much code for what they do; the agent's inside was not
  part of the architecture review of 2026-11-29. Placed in the epic before 643, whose `Turns`
  facet depends on how the agent's state is cut.

- **2026-12-04** — The design decided with the maintainer and validated in a prototype on the
  branch `issue-667-agent-machine-prototype` (Decisions above); in progress. The calls of one
  answer in parallel, asked for by the maintainer, became part of it. The prototype found two
  faults of today's code, for the maintainer to decide whether they become issues of their own or
  are left to this one: a cut-off in the middle of a tool step answers calls that ran as not
  executed - their results are kept in memory alone until the step ends
  (`AgentActor::handle_executing_tools`), and `AgentThreadState::prepare_resume` answers every
  approved call without one so -; and a call may run before an earlier one it conflicts with that
  waits for an approval, since `ToolCalls::to_run` gives every call that may run.
- **2026-12-04** — Decided with the maintainer: this issue rebuilds the agent's code rather than
  restructuring it with its behaviour kept (Goal above), so that "behaviour unchanged" of "done
  when" no longer holds. The two faults named in the entry before are this issue's, fixed by the
  rebuild.
- **2026-12-07** — The steps of carrying the design over decided with the maintainer (Steps
  above): the two faults fixed first in today's code, 668 as step 3, the interfaces of the steps
  before the machine, the external agent within this issue, and the lock that keeps a synchronous
  answer true.
- **2026-12-07** — Step 1 done: every call of a tool step is stored as running, with when it
  started (`ToolCallStatus::Running`), before it runs, and with its result as it ends; a call
  found running as its turn resumes is answered as interrupted, with its start, one still to run
  as not executed. Finishing a call is one method of the domain (`ToolCallState::finish`), which
  `prepare_resume` uses too, so that a call cut off keeps who approved it.
- **2026-12-07** — Step 2 done: the calls of a step run in the order the model made them, up to
  the first that waits for a person (`ToolCalls::to_run`), so that no call runs before an earlier
  one that has not ended. A call ready behind one that waits can now be stored with its waiting
  turn; as it resumes, it is answered as not executed, its answers gone, as a call ready to run is
  at any step. Such a call cannot be interrupted alone until the call it waits behind is decided
  (`CallInterrupts` knows the calls of the step that runs): a limit step 5 removes, recording a
  skip in the turn's state.
- **2026-12-07** — Step 3 done, with 668: the turn's stored state keeps its kind (`TurnKind`: a
  command, or an answer with its course and its `Ending` once decided) in place of
  `TurnState::step`, the plan, the counts, the calls, `after_step` and `requested_state`; where the
  run loop stands is derived from it (`TurnState::standing`), and `AgentBody::store` no longer
  writes a step. A cancel decided by the run loop is stored as the turn's ending. A turn waits
  for a person where the first call of its step without a result waits for one; a turn settled
  only in part - one of two approvals decided - is no longer taken up to run nothing and wait
  again. The course knows `create_plan` and the turn-end tools by the name of a successful call,
  whichever tool answered: an MCP tool named `stop` would end the turn - a limit until step 4,
  where what a call asks of its turn comes with its output.
- **2026-12-08** — Step 4a done, the interface decided with the maintainer: a tool's call reads its
  turn through a view (`TurnView`) and changes nothing of it - what it stages, gives and puts aside
  comes with its output (`ToolOutput::stage`, `give`, `put_aside`), which the `ToolExecutor` takes
  over where the model is given the result (`Turn::take_changes`). A call that fails, is broken off
  or whose result is withheld leaves nothing; before, what a tool had staged or given before it
  failed or was dropped stayed. The `Situation` holds none of the agent's state: the
  `ContextProvider` and `ActivityProvider::is_due` are given it beside the situation. The step
  keeps the message that carries its calls (`ToolStep::message`) in place of a search of the
  transcript; `stands_given` is `given_already`; `planned_steps` answers `None` where the turn has
  no plan and none is proposed, so that `create_plan` tells an empty plan in play as one. Commands
  and activities are still handed the `Turn` (4b, 4c): a command reaches its writer through
  `Turn::view`, an activity the agent's state through `Turn::agent_channel_state`, which the actor
  also hands the `ContextProvider` and `is_due` - bridges those steps remove. The view still reads
  the agent's state through a borrow; step 5 builds it from what the shell holds while calls run.
  Once no plugin is handed the `Turn` any more, the view takes the name `Turn` and the actor's
  handle another, in a commit of its own, as the maintainer decided the target. That the course
  knows `create_plan` and the turn-end tools by name (step 3) is not resolved by 4a: what the
  output of a call asks of the course is put before the maintainer.
- **2026-12-08** — Step 4a′ done, decided with the maintainer: what a successful call asks of its
  turn's course comes with its output (`ToolOutput::steer`, a `Steering`: a plan proposed, the
  turn's end with where the agent lands) and is kept with its result (`ToolCallResult::steering`),
  only where the model is given the result. The course takes it from the results of a step as it
  is collected, and `planned_steps` counts the plans asked for: it no longer knows `create_plan`
  and the turn-end tools by name, so that a tool of another component named `stop` ends nothing -
  the limit of step 3 resolved. What a call asks of the course stays with the step's calls: the
  step's tool message holds none of it.
- **2026-12-08** — Step 4b done, the interface decided with the maintainer: an activity is given the
  branch of the agent's transcript it works on (`Branch`, made by `AgentChannelState::branch`:
  its entries, what it carries over, its context size, where its entries stand in tokens, the
  conversation up to an entry) and the view of its turn, and brings what came of it and what
  replaces the start of its branch (`ActivityOutput`, a `BranchReplacement`), which the actor
  writes once it is done (`Turn::compact`); `/compact` writes it the same way. The compaction
  changes nothing itself; its restorers read the situation alone, its strategy the view; the view
  gives the model's messages for what a branch gives, with what is given along
  (`TurnView::messages_of`, `load_attachments`). `Situation::token_positions` and
  `Turn::conversation_until` are gone; of the agent's state, only the `ContextProvider` is still
  handed it. A replacement that cannot be written fails the activity with a message for the users,
  as a failed compaction does. The attachments the summary's model is given along raise the turn's
  label only with the replacement, classified at least as them (`Situation::label_having_seen`):
  a compaction that fails leaves the label as it was, which its types hold - it is given only the
  view and the branch. In step 4b the branch reads the state it borrows; step 5 builds it from a
  copy while the activity runs.
- **2026-12-08** — Step 4c done, the interface decided with the maintainer: a command of an agent
  is given the view of its turn and the branch it runs on, and brings what it answers, what it
  changes of the turn and what replaces the start of the branch (`AgentCommandOutput`), which the
  agent takes over as it succeeded (`Turn::take_command_output`); `/compact` brings its
  replacement so. What a step changes of its turn is one type, for a tool's call and a command
  alike (`TurnChanges`, `ToolOutput::changes`). No component is handed the `Turn` any more: its
  writing methods are the crate's, and the tests of other crates reach them through
  `caelumora_agents::testing` under names of their own (`record_given`, `record_staged`, ...).
  `/subagent` gives its brief, `/skill` its skill, only once the command succeeded. What a command
  brings is taken over whole or not at all: the replacement first, which alone can fail. The
  builder `AgentCommandOutput::stage` agreed was left out, as no command stages; a test command
  stages through `TurnChanges::stage`.
- **2026-12-08** — Renamed, as the maintainer decided the target: the view a step of a turn is given
  is the `Turn`, and what the actor works on a turn through is the `TurnUnderWay` - in the code and
  the documents, not in the issues, which keep the names of their time. No behaviour changes.
- **2026-12-08** — Refactored, no behaviour changes: what an activity and what a command bring is
  taken over in one place, the `TurnUnderWay` (`take_activity_output`, `take_command_output`),
  rather than the activity's replacement in the actor.
- **2026-12-08** — Step 5 laid out with the maintainer, in three parts, since a step that borrows
  the state cannot run while the state is behind a lock never held across an `await`: 5a, the
  `AgentMachine` and its shell, one step at a time, the steps still borrowing; 5b, the steps given
  `Turn` and `Branch` from a copy; 5c, the lock and `on_signal`, the interrupt byte, the token per
  turn and `CallInterrupts` gone, `Reflecting` and `Cancelling` no longer told. The machine takes
  `Input` (a batch taken in between turns, `TakenIn`; what was heard during a turn; `Woken`) and
  `StepEnd` (`Prepared`, `Answered`, `StreamEnded`, `ActivityDone`, `CallDone`, `Interrupted`,
  `Failed`), and orders `Act`s (`Commit`, `Store`, `Tell`, the steps, `DropAnswered`, `Exit`); after
  every move the shell commits, stores, tells, then starts steps. In 5a `RunControl` publishes what
  the machine writes, at one place per move, and keeps the signals; the external agent stays on it;
  commands stay in the batch taken in. 5a changes three things: what a turn says is stored before it
  is sent, a model call is counted and stored before it runs, and what a model call is given along
  raises the turn's label only with its answer.
- **2026-12-08** — Step 5a done: an agent run here moves by its `AgentMachine`, over its body,
  its activities and the calls a user may interrupt, whose moves await nothing - they change the
  state, gather what they tell (`Telling`), what the agent recorded meanwhile included, and hand
  over what they leave to do -, and the actor's run is its shell, which commits, stores, tells,
  then runs what comes next. As the maintainer decided, a move hands over not a list of `Act`s,
  whose order each move would choose, but `Moved` - what was committed, whether to store, what to
  tell, what to drop as answered -, which the shell alone carries out in one order, and what comes
  next as exactly one `Next`: `Advance`, `Start(Step)` (`Prepare`, `CallModel`, `CarryOut`,
  `RunCall`), `Hear` - what was said while the turn worked, before a model call -, `Wait` or
  `Exit`. The `Input`s include `Closed`; an activity is named by its place among the
  agent's. The calls of a tool step are a move each, so that each is stored as running before it
  starts. A model call's step labels what it produces and admits its calls as the turn is once it
  has seen what it was given along (`TurnUnderWay::having_seen`, `ModelRequest::seen`), which the
  turn sees with the answer. Of the plan, `RunControl` is not yet written at one place: the machine
  moves it as the run loop did, and reads where the agent stands from it, until step 5c. Besides
  the three changes planned, a turn is now asked whether it still flows into its channel also
  between the calls of its tool step, what cannot be sent of a move costs only that event, not what
  follows it (`Telling::send`), and a turn begun is stored and told only once it is prepared: its
  `ResponseStarted`, and a retry's acceptance with it, come after its context is assembled.
- **2026-12-08** — Step 5b done, as laid out with the maintainer: the steps borrow nothing of the
  agent's state; what each reads the move that starts it copies (`Step`). A tool's call reads the
  turn as it stood when the call started (`TurnSnapshot`: its working state, the tool sets it was
  offered, the results of its earlier steps, what the agent knows on its branch - `Known`, now the
  one place of `last_known` and `given_already` in the domain, read in one pass over the branch -
  and the numbers of the attachments; no transcript), from which its view is built (`Turn`, now
  `Clone` rather than `Copy`, `Turn::situation` borrowing from the view). A model call is given its
  request, resolved in the move (`TurnUnderWay::model_request`), and a copy of the turn, which sees
  what the call is given along as it is loaded (`Turn::seeing`): `having_seen` and `view_of` of 5a
  are gone. A step carries its copy of the turn as an `Arc` rather than the `Box` agreed, since the
  view holds it so. Preparing a turn and an activity, which work on the whole branch and are rare,
  are given a copy of the agent's state; freeing the `ContextProvider` of it waits for step 6,
  since the external agent shares it. `AgentChannelState::last_known` is gone, its readers read
  `Known`. No behaviour changes. Measured in a release build, messages of some 400 characters: a
  `TurnSnapshot` costs 0.32 ms on a branch of 1000 messages and 2.0 ms on one of 5000, half of it
  `Known`, the rest mostly the earlier results - each a pass over the branch as it stands, cloning
  every message -; resolving a model call's request 0.61 and 4.0 ms; a whole copy of the state
  0.11 and 0.56 ms.
- **2026-12-08** — Decided with the maintainer, changing the decision on a synchronous answer
  (2026-12-07): the methods of `Actor` are to return at once, whatever the agent is doing, and the
  agent is an actor whose state one task owns. So the state is behind no lock: the methods leave a
  signal in the agent's control (`AgentControl`) and answer from what the machine published after
  its last move (`Published`, derived whole from its state, never a fact of its own) and the
  signals not taken yet. The answer is a report of that state, not a promise: a signal that comes
  while a move ends the turn finds it over, as today. No caller was found whose correctness needs a
  promise; the register of a turn's ending that would make one was left out. Splitting storing and
  taking in into halves, which the lock needed, is not done. Step 5 goes on in three parts: 5c-1
  the control and the signals, 5c-2 the machine keeping where it stands, 5c-3 `Reflecting` and
  `Cancelling` no longer told.
- **2026-12-08** — Step 5c-1 done: the methods of the agent's actor leave a `Signal` in its
  `AgentControl` - `cancel`, `retry_turn`, `interrupt_tool_call`, `stop`, `end`, `wakeup` - and
  read `state`, `turn_under_way` and `answering_in` there; the machine publishes after every move.
  The shell takes the signals first, also while a step runs, and the machine decides each on its
  state (`AgentMachine::on_signal`): a cancel or a retry decides how the turn ends - the first
  decision stands (`TurnState::end_as`) -, carried out by the next move that comes to the turn
  once no step of it runs; a stop or leaving ends the run; a call interrupted alone is broken off
  if it runs, answered at once if it is still to run. The shell breaks off a step a signal ends,
  telling it how (`Interruption`, decided by the machine). The interrupt byte's use by the agent,
  the token per turn, `CallInterrupts` and `interruption()` are gone; `RunControl` keeps where the
  agent stands until 5c-2, and the rest for the external agent until step 6. Rather than the
  `Ending::GivenUp(GivenUpReason)` agreed, the ending a retry decides is `Ending::Retried`: a
  signal gives a turn up for no other reason, and `Ending` stays `Copy`; stored, it survives a
  restart, and the turn resumed is given up (`Cancelling`). A turn begun keeps what its beginning
  told and changed back until it is prepared, whatever signal comes meanwhile; a step a signal
  breaks off before it started still runs, broken off at once, so that a call stored as running
  ends with a result. Behaviour changes: a retry answers that the turn is under way also once a
  cancel decided its end, as decided; a call still to run that a user interrupts is answered at
  once, not when its turn comes, and one behind a call waiting for a person can be interrupted
  alone too - the limit of step 2 removed; a sleeping agent is awake for `state()` as the wakeup is
  left, and moves to `Idle` with the next move; a cancel followed by a stop is stored as decided,
  and the turn resumed is taken over as cancelled, where before it went on. While a command is
  carried out within what is taken in, `state()` answers from the move before (`Idle`), as no move
  publishes then; commands are no step of the machine yet.
- **2026-12-08** — Decided with the maintainer: the agent's commands become a step of its machine
  before the machine keeps where it stands, so that nothing changes the state of an agent run here
  beside its machine, and no hook of `RunControl` is needed for what a command is shown as. Step 5
  goes on: 5c-2 commands as a step, 5c-3 the machine keeping where it stands, 5c-4 `Reflecting`
  and `Cancelling` no longer told.
- **2026-12-08** — Step 5c-2 done: an agent run here carries out a command as a step of its
  machine (`Step::Command`, `StepEnd::CommandDone`), where it came in what it takes in: the machine
  holds back what came before it (`batch`), carries it out, and takes in what the inbox holds
  already with the rest of the batch (`Next::TakeIn`, `TakenIn::then`). The parts of carrying a
  command out are one for both kinds of agent (`AgentBody::begin_command`, `execute_command`,
  `end_command`); the external agent carries its commands out within what it takes in until step
  6. A command turn is never stored under way - what a signal changes meanwhile is stored with the
  command's end - and is not broken off by a signal; the rest of the batch is taken in before
  anything else, also before a stop or leaving ends the run, as the batch was before. The parts
  read the command's thread from its request: `begin_command` answers whether it began. Behaviour
  changes: `state()` tells `CarryingOutCommand` while a command is carried out - the limit of step
  5c-1 removed; for an agent run here `CommandStarted` is told before `StateChanged`, which the
  shell tells after the move (until 5c-3); `CommandExecuted` and `CommandFailed` are said in the
  context the command began in, as `CommandStarted` is.
- **2026-12-08** — Decided with the maintainer: while a turn is prepared, the agent stands in it
  (`Planning`), and the external agent's order of `CommandStarted` and `StateChanged` is aligned
  now. Step 5c-3 goes in two commits: the machine keeping where it stands, then `RunControl` moved
  to the `ExternalAgentActor` (5c-3b), a refactoring without behaviour changes.
- **2026-12-08** — Step 5c-3 done: an agent run here keeps of its own what it works on (`Doing`:
  nothing, a turn, a command), and where it stands is derived from that and its state, never kept
  (`Doing::standing`): the step of the turn it works on, else asleep - kept in its state
  (`AgentChannelState::asleep`), which the machine writes, no longer the store -, carrying out a
  command, waiting for a person while a turn waits (`Doing::waiting`: every answering turn under
  way but the one it works on), or idle. `resume` and `let_go_of` are gone, and this agent uses
  `RunControl` no longer; which turn it goes on with as it resumes is the
  domain's (`AgentChannelState::resumes_in`), for both kinds of agent. `Published` is derived from
  what it works on. The machine tells `StateChanged` itself, in what a move tells, after what the
  move did, held back while a turn is prepared. Behaviour changes: while a turn is prepared,
  `state()` tells `Planning`, it answers in its thread, and a cancel reaches it - ending it once
  it is prepared; `Cancelling` is told as soon as a signal decides the turn's end, while its step
  is still broken off, and the turn is ended by the next move without one in between; where the
  agent stands is told after what the move did - `CommandStarted` before `CarryingOutCommand`, for
  the external agent too -, once as it starts, after the turns of stale threads were given up, and
  as it leaves the channel; what of it cannot be told costs the turn under way, as anything told
  does.
- **2026-12-08** — Step 5c-3b done, a refactoring without behaviour changes: the `RunControl` is
  the `ExternalAgentActor`'s, no longer the body's, and so are announcing where it stands and
  carrying out the commands within what it takes in (`ExternalAgentActor::hear`, `carry_out`);
  the body keeps the context and the event that tell where an agent stands
  (`AgentBody::standing_in`), shared by both kinds of agent.
- **2026-12-09** — Step 5c-4 laid out with the maintainer, in two commits: the machine deciding by
  a turn's ending (5c-4a), a refactoring without behaviour changes, then `Reflecting` and
  `Cancelling` no longer told (5c-4b). The name `standing` stays, the concept's name in every
  place that says where an agent or a turn stands.
- **2026-12-09** — Step 5c-4a done, a refactoring without behaviour changes: the machine ends a
  turn whose end is decided by its ending (`TurnState::ending`), whatever step it stands at, rather
  than by `Reflecting` and `Cancelling`; as it starts, a turn whose end is decided asks for nothing
  again; a turn whose end is decided goes on by itself as the channel runs again
  (`AgentThreadState::has_work_under_way`), also one that waited for a person, as it did by
  `Cancelling`.
- **2026-12-09** — Step 5c-4b done: `Reflecting` and `Cancelling` are gone from `ActorState`, and
  with them `ActorState::interruptible`, now `in_turn`: a turn's end is no step of its own. A turn
  stands where its course stands also once its end is decided (`TurnKind::standing`), the next move
  ends it, and where the agent stands is not told meanwhile, so that a turn-end tool tells no
  `Planning` before the agent lands. A turn that waits, its end decided, is taken up between turns
  and ended by the next move, as every turn whose end is decided (`AgentMachine::advance`), rather
  than ended where it is taken up: of a lowered channel and a retry, the lowered channel gives it
  up, and an end that fails gives it up as failed rather than being logged. An agent asleep stands
  asleep whatever it works on (`Doing::standing`): the only turn it takes up asleep is one that
  waited, to end it. Where the agent was published standing elsewhere than it last told, while
  that was held back, the next telling corrects it (`AgentMachine::shown_untold`), so that what a
  client read of `state()` meanwhile does not stay. Behaviour changes, for the web UI, the
  terminal and the REST API alike: `StateChanged` no longer tells the two states, and `state()`
  tells, until the next move, the step at which the end was decided - also while a cancelled step
  is broken off, so that the web UI shows the stop button and the stop icon of a call that runs
  meanwhile, where a second cancel finds nothing to end and the call's interruption is refused; a
  turn cancelled as it is prepared tells no `Planning`, and `Idle` once it ended.
- **2026-12-09** — Step 5c-5 done, decided with the maintainer, a refactoring without behaviour
  changes: what the agent's machine works on carries how far the step of its turn is
  (`Doing::Turn` with a `TurnAt`: being prepared, with what that holds back, a step running, or
  between its steps), in place of the machine's `preparing` and `stepping`, so that a turn
  prepared without a step running, or a step running without anything worked on, can no longer
  be represented; `told` is `None` once the agent was published standing elsewhere, in place of
  `shown_untold`. What a move gathers - what it tells, commits and answered, and whether what is
  stored changed - stays the machine's: `changed` outlives the moves held back, which the others
  do not, and a type of their own would only bundle them; so does the rest of a batch
  (`batch`), which outlives its command by a move, and `given_up_for`, which belongs to threads
  the machine does not work on.
- **2026-12-09** — Step 6 laid out with the maintainer, as the issue decided it: the external
  agent gets a machine of its own on the agent's shell, and `RunControl` goes; keeping its loop
  with only `AgentControl` in it, or folding its exchange into `AgentMachine`, conflict with that
  decision. A step on the shell cannot borrow the state, since the shell takes signals while it
  runs: what the remote agent sends comes in as inputs, a move each. Three parts: 6a, the shell
  shared and generic over its machine (`Machine`, `Effects`), its effects running at once, each
  bringing back what it brings - a step its end, a stream its events - and broken off one by one,
  the one mechanism for the external agent and for the calls of step 7, the `AgentActor` on it one
  step at a time, no behaviour changes; 6b, the external agent's code restructured in its loop -
  what writes its state apart from what awaits -, no behaviour changes; 6c, its machine on the
  shell. Decided for 6c: what another open task brings during an answer is taken in, but said
  only after the answer; a second cancel finds the answer's end decided, as for an agent run
  here; commands are a step, as for an agent run here; a cancel reaches only the open tasks going
  on when it came (591), held by a test; `answering_in` is answered from what the machine
  publishes, while `turn_under_way` and `retry_turn` keep their defaults.
- **2026-12-09** — Step 6a done, a refactoring without behaviour changes: the shell is its own
  module (`shell::run`), generic over its machine (`Machine`: what it starts, what that brings,
  how it takes inputs and signals) and the actor that runs its effects (`Effects`). It runs the
  effects a move starts, several at once, each bringing back what it brings, and breaks them off
  one by one as a move names them (`Moved::start`, `Moved::abort`); a move that starts a step
  awaits it (`Next::Await`) in place of `Next::Start`. The `AgentActor` runs its steps on it one at
  a time, an effect each, named by nothing more. Rather than an `EffectId` of the shell, what names
  an effect is the machine's own (`Machine::EffectId`, at most one running effect each), an effect
  is given the output it shows on (`Effects::run`), as a model call shows its partials, and what
  could not be told comes back to the shell to log where nothing pays for it
  (`Machine::untold` answers a `Result`). The shell's own rules are held by tests with a machine
  of their own: what could not be told costs the work under way, and an effect a signal breaks off
  as it starts starts broken off.
- **2026-12-09** — Step 6b done, a refactoring without behaviour changes, the interface agreed with
  the maintainer: the external agent's code is a module of its own (`external_agent/`), and what
  writes its state awaits nothing. An answer under way is an `Exchange` (`exchange.rs`), whose
  parts are synchronous - begun, what it asks, the prompt parts taken in, its outbound message,
  sent, what an event of the remote agent comes to, broken off, ended -, while the actor sends,
  follows and cancels at the remote agent and gathers the prompt parts; what it decides of the
  open tasks it follows (`OpenTasks`) is apart from the streams it follows them by
  (`TaskStreams`), and the handling of an open task leaves what it did (`Handled`: the remote tasks
  to cancel, whether to store, what it told) for the run loop to carry out in that order - the
  remote agent asked to cancel first, as before. The prompt parts not given yet are the run
  loop's, no longer a lock of the actor. Beside the agreed parts, `Exchange::take_in_prompts`
  takes in what the context provider assembled, `broke` a stream that broke before its task ended
  and `answered_so_far` what came; rather than one `broken_off`, an exchange broken off is
  `stopped`, or has its task closed (`close_task`) and ends as left or `cancelled` once the remote
  agent was asked to cancel it - as the security suite holds, the remote task is cancelled before
  it is asked whether what came may still be published, and whether the agent left is read after
  the cancel, as before. What differs, without consequence: the thread an exchange gives its
  transcript of is read as it begins, not again after the send; what an open task's handling
  tells is made into envelopes as it is told, before the store and the remote cancel; and of what
  cannot be told, the first failure is logged, not each.
- **2026-12-09** — Step 6c laid out with the maintainer, in two commits: 6c-1, what both machines
  share, without behaviour changes; 6c-2, the external agent's machine on the shell
  (`external_agent/machine.rs`, its `Doing` with how far an answer is, its effects - gathering
  the prompt parts, sending, following a task, cancelling one, a command -), `RunControl` gone.
  Agreed for 6c-2: a remote cancel starts after what its move told, except where the security
  suite holds the order, where the machine awaits the cancel before it decides; what another
  open task brings during an answer is held in its order and taken after it.
- **2026-12-09** — Step 6c-1 done, without behaviour changes: the shell waits between turns also
  for what an effect that runs brings, and until a time a move names (`Next::Wait { until }`,
  `Input::Due`), held by tests with a machine of their own; how far a run has come (`Life`) is
  the shell's, and what both machines would otherwise repeat is a type each - the rest of a batch
  a command ended (`Batch`, `intake.rs`), and where an agent last told it stands (`Told`,
  `body.rs`), which the `AgentMachine` takes. Rather than the `Result` agreed, what to handle of a
  batch is a type of its own (`Taking`: the whole batch, or the command that ends it). Fixed along
  the way: a test machine's effect waited to be broken off whatever it was.
- **2026-12-09** — Step 6c-2 done: the external agent moves by a machine of its own
  (`ExternalMachine`, `external_agent/machine.rs`) on the shell every agent's machine has, its
  remote agent's calls, its context provider and its commands the effects its actor runs;
  `RunControl` is gone, and `cancel`, `stop` and `end` leave signals in its `AgentControl`, which
  answers from what the machine publishes (`Published::new`: in its one thread, the answer's turn
  while its end is open, else that of an open task going on - never the answer's own task -, else
  the answer's, its end decided). What the handling of an open task left (`Handled`) is a move,
  and `TaskStreams` gave way to the effects that follow a task (`Effect::Follow`). Deviations from
  the interface agreed: the answer's effects are named by its turn (`EffectId::Answer(TurnId)`),
  so that what an effect of an answer that ended brings late is not taken for the next one's; how
  far an answer is carries what it needs - what it asks while the task that asked back is cancelled
  and while its parts are gathered, the parts while it is sent (`Exchanging::Sending`, added: a
  send is not broken off before the remote agent has it), the task it cancels -; an effect a signal
  breaks off brings `Brought::Interrupted` last, with which how the answer ends is decided, as an
  agent's step ends `Interrupted`; the exchange and the outbound message are boxed. Behaviour
  changes: where the agent stands is told after what the move did - `ResponseStarted` before
  `Planning` (the channel test that holds the order changed), as it starts after what it gave up,
  and an answer that ends in the move that begins it - refused, with nothing new to ask, or begun
  as the run ends - tells its begin and end alone, no `Planning` and `Idle`; a remote cancel starts
  after what its move told - as an open task is given up, cancelled between requests or as the
  agent leaves -, except where the security suite holds the order, where the machine awaits the
  cancel before it decides; a second cancel finds the answer's end decided; `answering_in` tells
  the thread of the answer; a cancel, a stop or leaving while the prompt parts are gathered ends
  the answer before anything is sent, where before it was sent and then ended; a request taken in
  as the run ends is answered at once - with nothing as the channel stops, as before, since an
  external agent resumes no answer; given up as the agent leaves; a request to respond the answer
  answered too is dropped after the answer's end is told; what one move does to several open tasks
  is stored once; what open tasks bring is held while a command is carried out too, as while it
  answers; open tasks due are followed again whenever the agent comes to stand between requests;
  and of a cancel and a stop of an answer, the first decides, as for an agent run here (5c-1) - a
  cancel decided first ends it as cancelled, its task cancelled at the remote agent, a stop after
  it notwithstanding. Fixed after the review, each held by a test of the machine: the rest of a
  batch was taken in while its command ran, which lost the command; a task's end told during a
  command came before it was stored; an answer begun as the run ended ran to its end; what a
  follow brought of a task followed no longer was taken; what could not be told left a cancel that
  never began awaited, an answer whose message was being sent ended before the remote agent had
  it, and a signal taken between a move and its failed telling hid what the move had started;
  what could not be told while a message was sent outlived its answer; the answer's own task
  counted as an open task going on besides it. Left to the maintainer: what both machines repeat -
  the move under way, carrying out a command -, and whether the open tasks' handling becomes an
  owner of its own.
- **2026-12-09** — Step 6d, decided with the maintainer, a refactoring without behaviour changes.
  Of what both machines repeat, only the move under way is a type (`Moving`, beside `Moved`: what
  a move tells, commits, starts and breaks off, what its turn answered, whether what is stored
  changed, handed over with `Storing::Now` or `HeldBack`), which both machines hold in place of
  their fields of it; a whole shared run would have turned what the machines do differently - when
  they tell and store - into parameters of a shared method, and telling where the agent stands and
  publishing stay each machine's. A turn being prepared holds back only what its beginning told
  (`Preparing`): what it changed waits in the move under way, as every move while it is prepared
  stores nothing. Of the external agent's open tasks, what a cancel asked to end and what they
  brought while it worked - typed as the machine's effects bring it - is `OpenTasks`'s, their
  handling stays with the machine, in an `impl` block of its own: an owner of its own would need
  the machine's parts passed to every method. Rather than as agreed, the remote cancels not come
  back stay the machine's (`cancelling`): they are not only open tasks', but also the task of an
  answer broken off and the one asked back before its channel was lowered. How far a run has come
  (`Life`) is beside the signals that move it (`agent_control.rs`).
- **2026-12-09** — Decided with the maintainer, resolving the open question of the schemes: a
  scheme of a `ResourcePattern` is named after the kind of entity whose resources it names, as
  `KnowledgeSource::Entity` records what was read (538), where there is one - `workspace`,
  `notes`, `memory` -; no link between them in the code while nothing needs one.
- **2026-12-09** — Step 7a done, as laid out with the maintainer, without behaviour changes: what a
  tool's call reads and writes is `Accesses` (`caelumora-domain/src/tool/access.rs`: nothing
  known, or `Access`es of an `AccessMode` and a `ResourcePattern`, stored as its text), which a
  tool says of a call as it is admitted (`Tool::accesses`, by default what its description
  declares, `ToolDescription::accesses`) and the call keeps (`ToolCallState::accesses`, left out
  where nothing is known). The calls that may run are those whose every earlier call they
  conflict with has ended (`ToolStep::runnable`, in place of `ready`), and a step waits for a
  person once none runs or may run and one waits (`ToolStep::waits`). The `AgentMachine` names
  its steps (`StepId`: the turn's one step, or a call by its place) and starts every call that may
  run at once, each stored as running before it starts, while others run (`TurnAt::Calling`, the
  calls that run); the turn's end breaks off every call that runs, a call interrupted alone only
  its own. A turn that fails while calls run - what any move told cannot be told, whether it
  started calls or not, or a step fails - is given up once the last has ended, the others broken
  off, so that no end of a call comes after the turn is gone, the first failure standing; the
  calls a move started whose telling failed never ran, and are answered as not executed with the
  turn given up, as every call without a result is; an end of a call it no longer runs is
  nothing, and no call starts once the turn failed. A failure of the step that takes a call's end
  is not reached by the tests: it needs the turn gone, which nothing else allows. A call still to
  run that a user interrupts while others run lets what it blocked start once a call ends, not
  with the signal's move, which starts nothing (as the external agent's). Every tool still
  declares nothing, so calls run one after another in their order, as before. Fixed along the
  way: `tokio-util` is a dependency of the agents crate's tests alone, as 6c-2 left it unused by
  the library, whose build alone it failed.
- **2026-12-09** — Step 7b done: the tools say what their calls touch, and the calls of one answer
  that do not conflict run at once - the notes' reading reads `notes://**` and their writing
  writes it, the memory's tools write `memory://**`, the workspace's file tools read
  `workspace://<path>` (`publish_file` too, which changes nothing), list and search all under it,
  and write what they change and all under it - a directory moved or deleted with what it holds,
  a move both its paths -, `create_plan` writes `turn://plan`, the turn-end tools `turn://end`,
  and calculating and echoing touch nothing; every other tool, `run_command` among them, says
  nothing is known, and its calls run one after another (TOOLS.md). The turn's one workspace has
  no name in the pattern, and the notes of both kinds are named as one. Decided with the
  maintainer: paths are compared as written - a symbolic link to a directory and a filesystem that
  ignores case are not seen, minding them is the user's and the agent's matter -; while calls run,
  the agent takes in nothing but the signals, so that an approval or an answer for another call of
  the step waits until they have ended; and what a call brings - its result and what it changes of
  the turn, staged, given to read, put aside - is held until every earlier call that runs has
  ended, so that among the calls that ran at once it is taken over in the order the model made
  them, not in the order they ended: the order as the calls really ran, which across a call
  started later may depend on timing. Its result is held with it, so that the rule of step 1 now
  reads "with its result as it is taken over": until then the call stands as running, and a
  restart answers it as interrupted rather than as having run with what it changed lost - at the
  cost that a call that had finished is told as interrupted after a restart, and that a call
  conflicting with a held one waits for earlier calls it does not conflict with. A call that
  ended, its end held, is none to interrupt alone any more. `StepEnd::CallDone` and
  `Step::RunCall` lost the call's place, which the effect's name (`StepId::Call`) carries.
  Behaviour changes: calls of one answer that do not conflict run at once; their results are still
  told in the order the model made the calls.
- **2026-12-09** — Step 8 done: the prototype (`work/2026-12-04-agent-machine/`) is removed, its
  design carried over; its last state, with its README, is commit `56fc0fe6`. The "not kept yet"
  of `PATTERNS.md` on the agent's machine went with step 6c-2, once the external agent moved by a
  machine of its own. No behaviour changes.
- **2026-12-09** — Step 9 taken up once more and closed with the maintainer, none of its four
  points carried out. Measured again in a release build, messages of some 400 characters, on a
  branch of 1000 and 5000 messages: a turn's copy for a tool step or a model call (`TurnSnapshot`)
  0.31 and 1.96 ms - `Known` 0.16 and 1.08, the results of the turn's earlier steps 0.13 and
  0.83 -, a model call's request 0.57 and 3.70 ms, a whole copy of the state 0.11 and 0.51 ms,
  the transcript as it stands 0.13 and 0.83 ms, of which all but 0.006 and 0.09 ms is cloning
  messages no change applies to. A turn of three model calls and two tool steps costs some 3 ms
  at 1000 messages and 22 ms at 5000, well below a hundredth of its model calls, and a branch
  stays bounded by its compaction. A narrower type for the model call, the earlier results read
  from the turn's own messages - which no change of the transcript can take from it: none
  changes a message's `turn_id` -, and the transcript as it stands cloning only the messages a
  change applies to would each add code for milliseconds beside seconds; what is derived from
  the branch is shared already by the calls a move starts at once (step 7a). The last is the one
  to take up should branches far longer be kept.
