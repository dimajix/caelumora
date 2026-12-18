# The States of an Agent

The states an agent run here moves through - its `AgentActor`, driven as an `AgentMachine` by the
shell (`shell::run`) -, every transition between them, and what each transition does besides. The
rules behind them, and why they are so, are described in [AGENT-TURN.md](AGENT-TURN.md); this
document draws them, level by level, so that the whole can be seen at once. An external agent's
machine (`ExternalMachine`) runs on the same shell but is not drawn here.

The diagrams name each transition by a number (`T12`); the tables below each diagram give, for
every number, what triggers it and under which condition, what it changes, and its side effects.
The columns of the tables:

*   **Trigger** - the entry point of the machine that takes it: `advance`, `take(…)` with one of
    the shell's inputs, the end of a step (`StepEnd`), a signal (`on_signal`), or `untold`.
*   **Change** - what the move changes of the machine and of the agent's state.
*   **Tells** - the events the move tells (`Telling`), sent once what it changed is stored -
    `StateChanged` only where it changed and is told at all (see
    [Level 0](#level-0-the-shells-loop)).
*   **Effects** - what the move leaves to the shell besides: what it commits, whether it stores
    (`store`; `held` where the move holds it back for a later one), the steps it starts or breaks
    off, and what comes next (`Next`).

## The state of an agent

Where an agent stands is no single value. It is the product of a few values, some kept by the
machine in memory, some stored with the agent's state in its channel, and some derived from both:

| Value | Kept where | Values | What it says |
|---|---|---|---|
| `Life` | machine | `Running`, `Stopping`, `Leaving` | whether the run is to end, and how |
| `ended` | machine | `bool` | the run ends with the move that sets it (`Next::Exit`) |
| `Doing` | machine | `Nothing`, `Turn(thread, TurnAt)` | what the agent works on |
| `TurnAt` | machine, in `Doing::Turn` | `Preparing`, `Stepping`, `CarryingOut`, `Calling{running, failed, ended}`, `Between` | how far the step of the turn worked on is |
| `given_up_for` | machine | turn by thread | the turn given up for a retry, until a turn begins there |
| `started` | machine | step ids | the steps the last move started - for `untold` |
| `Told` | machine | `ActorState` or none | where the agent last told it stands |
| `asleep` | stored, `AgentChannelState` | `bool` | the agent sleeps |
| `heard` | stored, `AgentChannelState` | position | where the agent stands in its channel's history |
| `batch` | stored, `AgentChannelState` | what batches asked, each of one branch, in the order it came, or none | what came before a person's call, answered once it may be - the oldest first, each branch once (`Batch`) |
| `TurnState` | stored, per thread | `course`, `ending` (and its work) | the turn under way in a thread, if any |
| `Ending` | stored, in `TurnState` | none, `Done{Awake, Asleep}`, `Cancelled`, `Retried` | how the turn ends, once decided |
| `Course` | stored, in `TurnState` | `Loop(Loop)`, `Plan{plan, at, inner}`, `Call{step}` | how the turn works towards its answer, or carries out a person's call |
| `PlanProgress` | stored, in `Course::Plan` | `Step(n)`, `Finalizing` | where the plan stands |
| `Loop` | stored, in `Course` | `model_calls`, `activities_tried`, `step` | the loop that runs now |
| `LoopStep` | stored, in `Loop` | `CallModel`, `Tools(ToolStep)` | the step that comes next |
| `CallStep` | stored, in `Course::Call` | `Making`, `Tools(ToolStep)`, `Made` | where a person's call stands |
| `ToolCallStatus` | stored, per call of a `ToolStep` | `WaitingApproval`, `WaitingAnswers`, `Ready`, `Running`, `Finished` | where each call stands |
| `ActorState` | derived (`Doing::standing`) | `Idle`, `Sleeping`, `WaitingForUser`, `Planning`, `Busy`, `ExecutingTools` | where the agent stands as a whole, as it tells it |
| `Published` | derived, in `AgentControl` | standing, thread answered in, turns under way | what the actor's synchronous methods answer from |

`ActorState` is derived in this order: `Sleeping` if `asleep`, whatever the agent works on; else,
working on a turn, `Busy` while an activity of it runs (`TurnAt::CarryingOut`), else the step of
that turn (`TurnState::standing`: `Planning` for `CallModel`, `WaitingForUser` for a tool step that
waits, else `ExecutingTools` - a person's call, which asks no model, also while it is being made
and once it is made); `WaitingForUser` while a turn of it waits; else `Idle`.

## Level 0: the shell's loop

Each turn of the shell's loop carries out one move (`Moved`) and then what comes next. The order
of a move's effects never changes: commit, store, tell, drop what the turn answered.

```mermaid
flowchart TD
    move["Moved: committed, store, told, drop_answered, start, abort, next"]
    move --> commit["commit what turns staged (StagedCommit::commit)"]
    commit --> store["store the state, if store"]
    store --> tell["send what was told (Telling::send)"]
    tell --> drop["drop the request the turn answered, then store again (Intake::drop_answered)"]
    drop --> exit{"next is Exit?"}
    exit -- yes --> done(["run ends"])
    exit -- no --> signals["take the signals left (AgentControl::take), each decided by on_signal and carried out the same way"]
    signals --> override{"signals taken and next is not Await?"}
    override -- yes --> advance_next["next becomes Advance"]
    override -- no --> untold
    advance_next --> untold{"telling failed and not the first move?"}
    untold -- yes --> under_way{"untold(error): a turn under way?"}
    under_way -- yes --> costs["break off what was to break off, start nothing; the move untold returns comes next"]
    costs --> move
    under_way -- no --> logged["logged only"]
    logged --> launch
    untold -- no --> launch["start the steps named, then break off those named"]
    launch --> next{"Next"}
    next -- Advance --> adv["advance()"]
    next -- Await --> await["await_effect: signals at once, what they could not tell logged only; what a step brings goes to brought(); with no step running, Advance"]
    next -- "Hear(thread)" --> hear["Intake::take_in_during_turn, then take(HeardDuringTurn)"]
    next -- TakeIn --> takein["take in what the inbox holds already, then take(TakenIn)"]
    next -- Wait --> wait["wait: a signal moves on (Advance); an event is taken in with all behind it, or a message that declines a waiting turn's questions peeked at, take(TakenIn) or take(Closed); a step's end goes to brought(); a time due take(Due)"]
    adv --> move
    await --> move
    hear --> move
    takein --> move
    wait --> move
```

Besides what it hands the shell, every move of the agent's machine does the same at its end
(`AgentMachine::hand_over`): it tells what the agent recorded meanwhile (`AgentBody::tell_recorded`:
given to read, a compaction), tells where it stands if that changed (`StateChanged`, not while a
turn is prepared nor while the end of the turn worked on is decided), marks the steps it starts in
`Doing`, and publishes what the agent is (`AgentControl::publish`). What a model call shows while it
streams - its partial messages - goes past all of this, straight to the actor's output
(`Turn::show`), and is never stored.

## Level 1: the run and between turns

```mermaid
stateDiagram-v2
    direction TB
    [*] --> Starting
    Starting --> Nothing: T1
    Starting --> Turn: T1
    Nothing --> TakingIn: T2 rest of a batch
    Nothing --> Turn: T5 takes up a waiting turn
    Nothing --> Listening: T6
    Listening --> TakingIn: an event
    Listening --> Nothing: T14 due
    Listening --> Nothing: T15 signal
    TakingIn --> Nothing: T7 settles a waiting turn
    TakingIn --> Turn: T11 turn begun
    TakingIn --> Turn: T43 call turn begun
    TakingIn --> Nothing: T12 nothing to answer
    TakingIn --> Nothing: T46 run ending
    Turn --> Nothing: T16 turn ended or given up
    Turn --> Nothing: T17 turn waits for a person
    Nothing --> Exited: T3 leaving
    Nothing --> Exited: T4 stopping
    Listening --> Exited: T13 inbox closed
    Exited --> [*]
```

`Nothing` stands for `Doing::Nothing`, which the agent tells as `Idle`, `Sleeping` or
`WaitingForUser`; `Listening` is `Nothing` while the shell waits (`Next::Wait`), `TakingIn` while it
takes in what it received with everything behind it, or what the inbox holds already
(`Next::TakeIn`), and the machine takes the batch (`take(TakenIn)`); `Turn` is drawn in [Level
2](#level-2-a-turn-worked-on). A signal can come in every state; what it does is in
[Signals](#signals). `T3` and `T4` are taken once no step runs: a model call, an activity or the
calls of a tool step are broken off first, and the move after the end of the last leaves; a
preparing step runs to its end. A rest of a batch held as a stop ends the run is stored with the
state and answered by the next run (`Batch`); leaving, the agent lets go of it (`T3`). So is what
a batch taken in as the run ends asked, the signal landing after the shell received it; a person's
request in it begins its call turn, its call not made (`T46`), given up at once - as cut off on a
stop, as every turn of a leave (`Left`) on a leave.

`advance` decides by priority, the first that applies:

1.  Between turns, while the run goes on (`Life::Running`), a rest of a batch is held that may be
    answered: take it in (`T2`). A run that ends begins no turn for it: stopped, it is stored
    (`T4`); leaving, let go (`T3`).
2.  Calls of the turn's tool step run: start what may run beside them, or await (`T39`).
3.  A step runs: await its end.
4.  `Life` is `Leaving` (`T3`) or `Stopping` (`T4`).
5.  Working on nothing: take up a waiting turn (`T5`), or wait (`T6`).
6.  The turn worked on no longer flows into its channel: give it up (`T20`).
7.  The end of the turn worked on is decided: end it (`T21` to `T23`).
8.  The turn worked on is a person's call still being made - its first step cut off: give it up
    (`T45`).
9.  By where the agent stands: `WaitingForUser` (`T17`), `Planning` (`T24`, `T25`),
    `ExecutingTools` (`T36` to `T38`); `Idle` or `Sleeping` with a turn
    worked on - no path to it is known - work on nothing. `Busy` does not occur here: it holds only
    while an activity runs, a step awaited (3). Asleep, only a person's call stands here: no other
    turn is taken up (5).

| T | Trigger | Change | Tells | Effects |
|---|---|---|---|---|
| T1 | `start` | each stale thread (`AgentBody::stale_threads`): turn given up as `Left`, part renewed and what was asked there let go (`AgentChannel::renew_memberships`); `Doing` is the turn that goes on by itself, if awake (`Doing::resuming`) | `TurnGivenUp`, withdrawals of the stale turns; `InquiryPut` again for every turn not decided; `StateChanged` where it starts, unless the end of the turn it goes on with is decided | store if stale; `Advance`. Before: `prepare_resume` has answered calls `Running` as interrupted, `Ready` as not executed |
| T2 | `advance` between turns, `Life::Running`, a rest held that may be answered | none | none | `TakeIn` |
| T3 | `advance`, `Life::Leaving` | every turn given up as `Left`; `asleep = false`, nothing held in `batch` (`AgentChannel::left`); `ended` | `TurnGivenUp`, withdrawals, per turn | store; `Exit` |
| T4 | `advance`, `Life::Stopping` | `ended`; every turn stays where it stands, what `batch` holds with them | none | store; `Exit` |
| T5 | `advance`, nothing worked on | `Doing::Turn(Between)` for a waiting turn whose end a cancel or retry decided, asleep or not; else one that goes on by itself - awake, any; asleep, a person's call (`goes_on_in`) | `StateChanged`, unless the turn's end is decided | store; `Advance` |
| T6 | `advance`, nothing worked on, none to take up | none | `StateChanged` if changed | `Wait{until: None}` |
| T7 | `take(TakenIn)` with what settles a waiting turn | approval decided, questions answered or declined - also by a message of one asked naming them (`Waiting::is_declined_by`), peeked at (`Pick::Peek`) and heard as anything said where a turn waits -, or someone left (`settle_waiting`, see [Level 5](#level-5-the-calls-of-a-tool-step)) | `InquiryPut`, `InquiryClosed`, withdrawals | store; `Advance` |
| T43 | `take(TakenIn)`, `Life::Running`, with a person's request of one of the agent's operations | call turn begun (`begin_call_turn`) at `CallStep::Making`, in the request's thread; `Doing::Turn(Between)`; the rest of the batch held | `ResponseStarted` | store; start `Step::Invoke`; `Await` |
| T46 | `take(TakenIn)` with a batch, `Life` not `Running` | what it asked held in `batch` (`Batch::hold`); a person's request in it begins its call turn, its call not made, given up at once: stopping, as `Failed` (`give_up_uncalled`); leaving, as `Left`, as every turn of a leave; `Doing::Nothing` | `ResponseStarted` and `TurnGivenUp`, for a call turn begun | store; `Advance` |
| T11 | `take(TakenIn)`, `Life::Running`, with a request, or a retry accepted | other retries refused; one judged (`retry`): accepted takes back the answer; turn begun (`begin_turn`), which has it awake (`asleep = false`); `Doing::Turn(Preparing)` | `RetryRefused`, `RetryAccepted`, `MessageRevoked`, `ResponseStarted` - all of it held back with the preparing, told by `T18` or `T19` | store held; start `Step::Prepare`; `Await` |
| T12 | `take(TakenIn)`, `Life::Running`, no request - one is dropped while asleep - and no retry accepted | the retries refused, the one judged included | `RetryRefused` | store; `Advance` |
| T13 | `take(Closed)` | `ended` | none | store; `Exit` |
| T14 | `take(Due)` | none - the agent's machine never waits until a time | none | `Advance` |
| T15 | a signal while waiting | none in the wait itself; the signal is taken as the next move begins | none | `Advance` |
| T16 | a turn's end, from Level 2 | `Doing::Nothing` | see `T19` to `T24`, `T35`, `T40`, `T45` | see there |
| T17 | `advance`, the turn worked on stands at `WaitingForUser` | `Doing::Nothing`: the turn waits, stored at its tool step | `StateChanged(WaitingForUser)` if changed - `T31` or `T40` told it already as a rule | store; `Advance` |

## Level 2: a turn worked on

```mermaid
stateDiagram-v2
    direction TB
    [*] --> Preparing: T11
    [*] --> Making: T43
    [*] --> Making: T1 T5
    [*] --> Planning: T1 T5
    [*] --> Tools: T1 T5
    [*] --> Decided: T1 T5
    Preparing --> Planning: T18 prepared
    Preparing --> Ended: T19 failed
    state "Planning (Between, CallModel)" as Planning
    state "Hearing (Next Hear)" as Hearing
    state "Busy (CarryingOut)" as Activity
    state "Model call (Stepping)" as ModelCall
    state "ExecutingTools (Between, Tools)" as Tools
    state "Calling (Calling)" as Calling
    state "Call being made (Between, Making)" as Making
    state "End decided (any step)" as Decided
    Planning --> Ended: T24 call limit
    Planning --> Hearing: T25
    Hearing --> Activity: T26 activity started
    Hearing --> ModelCall: T27 call started
    Activity --> Planning: T30 done
    ModelCall --> Tools: T31 answer with calls
    ModelCall --> Planning: T32 plan moves on
    ModelCall --> Decided: T32 answer done
    Tools --> Calling: T36 calls started
    Making --> Tools: T44 call made
    Making --> Ended: T45 cut off
    Tools --> Planning: T37 step collected
    Tools --> Decided: T37 turn-end tool, call made
    Tools --> Waits: T17 T38
    Calling --> Calling: T39 a call ended
    Calling --> Calling: T41 failed, others broken off
    Calling --> Tools: T40 last call ended
    Calling --> Ended: T40 failure held
    Decided --> Ended: T21 T22 T23
    Waits --> [*]: T7 then T5 take it up again
    Ended --> [*]: T16
```

`Ended` stands for both ways a turn ends - taken over or given up -, after which the agent works
on nothing (`T16`). Two transitions leave every state of a turn and are not drawn: a step that
fails gives the turn up (`T35`), and a step broken off - `StepEnd::Interrupted` - leaves the turn
where it stood (`T34`), for the next move to carry out what the signal that broke it off decided.
At every `advance` between steps the turn is first given up if it no longer flows into its
channel (`T20`), and ended if its end is decided (`T21` to `T23`); only then does its step decide.
A signal decides a turn's end at any step (`Decided`, see [Signals](#signals)); the move that ends
it comes once no step of it runs.

| T | Trigger | Change | Tells | Effects |
|---|---|---|---|---|
| T18 | `StepEnd::Prepared` | tools offered (`offer_tools`), context set; `given_up_for` of the thread cleared; `Between` | what `T11` held back; `StateChanged(Planning)`, unless a cancel or retry decided its end meanwhile | store; `Advance` |
| T19 | `StepEnd::Failed` of the preparing | given up as `Failed` | what `T11` held back; `TurnGivenUp`; `StateChanged` | store; `Advance` |
| T20 | `advance`, channel lowered below the turn | given up as `Lowered` | tool message of abandoned calls, withdrawals, `TurnGivenUp`; `StateChanged` | store; `Advance` |
| T21 | `advance`, `Ending::Retried` | `given_up_for` set; given up as `Retried` | tool message of abandoned calls, withdrawals, `TurnGivenUp`; `StateChanged` | store; `Advance` |
| T22 | `advance`, `Ending::Cancelled` | turn taken over (`commit`), calls without result abandoned | tool message of abandoned calls, withdrawals, `TurnFinished`; `StateChanged` | commit staged; store; `Advance` |
| T23 | `advance`, `Ending::Done` | turn taken over (`commit`); `asleep` if it lands asleep (`AgentChannel::sleep`) | as `T22` | commit staged; store; drop the request it answered; `Advance` |
| T24 | `advance` at `Planning`, `MAX_MODEL_CALLS` reached in the loop | given up as `CallLimit` | tool message of abandoned calls, withdrawals, `TurnGivenUp`; `StateChanged` | store; `Advance` |
| T25 | `advance` at `Planning` | none | `StateChanged(Planning)` if changed | `Hear(thread)` |
| T26 | `take(HeardDuringTurn)`, an activity due | heard placed for the model, if any; `CarryingOut` | `ActivityStarted`, `StateChanged(Busy)` | store; start `Step::CarryOut`; `Await` |
| T27 | `take(HeardDuringTurn)`, no activity due | heard placed, if any; model call counted, `activities_tried` cleared; `Stepping` | none | store; start `Step::CallModel`; `Await` |
| T30 | `StepEnd::ActivityDone` | branch replaced, if the activity brought it (`take_activity_output`); activity tried; `Between` | `ActivityFinished`, what was recorded (a compaction); `StateChanged(Planning)` | store; `Advance` |
| T44 | `StepEnd::Invoked` | what the person may invoke there offered (`offer_tools`); the call registered as the call's tool step (`CallStep::Tools`); message said | as `T31` | store; `Advance` |
| T45 | `advance`, a person's call still being made (`CallStep::Making`) - its `Step::Invoke` cut off by a stop or a restart | given up as `Failed`, as `T46` gives one up on a stop (`give_up_uncalled`): the call is not made again | `TurnGivenUp`; `StateChanged` | store; `Advance` |
| T31 | `StepEnd::Answered` with calls | calls registered as the tool step (`LoopStep::Tools`); message said | `InquiryPut`, then the message; `StateChanged` | store; `Advance` |
| T32 | `StepEnd::Answered` without calls, or without a message - dropped by the emit processors, or a stream that ended without one | message said, if any; the course moves on (`TurnUnderWay::answered`, [Level 4](#level-4-the-course)): a plan's next step, or `Ending::Done` | the message, `PlanStepFinished`, `PlanStepStarted` | store; `Advance` |
| T34 | `StepEnd::Interrupted` | none: the turn stands where it stood, `Between` | `StateChanged(Planning)` for an activity a stop broke off - the agent no longer busy -, else none | store; `Advance` |
| T35 | `StepEnd::Failed` of a model call or activity; an error in a move of the turn - taking over what a model call or an activity brought (a call's changes that cannot be taken over fail the call alone, `T39`, `T40`), `plan`, `heard_during_turn` (a prompt, the model request), `next_call`, `collected`, `start_calls`, `end_turn` | given up as `Failed` - while calls run, held instead (`T41`) | tool message of abandoned calls, withdrawals, `TurnGivenUp`; `StateChanged` | store; `Advance` |
| T36 | `advance` at `ExecutingTools`, calls may run (`ToolStep::to_run`) | each marked `Running`; `Calling` | none | store; start a `Step::RunCall` per call; `Await` |
| T37 | `advance` at `ExecutingTools`, every call has its result | step collected: tool message said, what came during the step written after it; what the calls ask of the course taken (`collected`): plan adopted, or `Ending::Done` - a person's call made (`CallStep::Made`), and `Ending::Done` landing where the agent stood | the tool message, `PlanStepStarted`; `StateChanged(Planning)` unless the end is decided | store; `Advance` |
| T38 | `advance` at `ExecutingTools`, nothing to run and not every call with its result - which needs a call stored `Running` while `TurnAt` is `Between`; no path to it is known | `Doing::Nothing` | `StateChanged(WaitingForUser)` | store; `Advance` |
| T39 | `StepEnd::CallDone` of a call, others running | what calls ended brought taken over, in the order the model made them, once no earlier call runs (`Doing::end_call`) - the rest held; then `calls_running`: calls that may run now started beside, unless the end is decided, the run ends, the channel was lowered or the turn failed | none | store; `Advance`, whose move starts `Step::RunCall`s or awaits |
| T40 | `StepEnd::CallDone` of the last call running - a call's step ends so, unless the copy of the state given a call that rewrites the transcript holds no turn under way - no path to it is known - (`StepEnd::Failed`, the turn failed as `T35`) | what is held taken over; `Between`; a failure held gives the turn up as `Failed` | if failed: tool message of abandoned calls, withdrawals, `TurnGivenUp`; `StateChanged`; else `StateChanged(WaitingForUser)` if the step now waits | store; `Advance` |
| T41 | a failure while calls run (`fail_turn`) | the first failure held (`TurnAt::Calling.failed`) | none | break off every call running (`TurnEnded`) |
| T42 | the end of a call not running (`CallEnd::Stale`) - no path to it is known | none | none | `Advance` |

**What could not be told** costs the turn under way (`untold`): a move that started nothing gives
the turn up as failed (`T35`), or holds the failure while calls of earlier moves run (`T41`); the
turn's one step the move started ends as failed (`T19`, `T35`); calls it started never ran - they
are no longer counted as running, what was held is taken over, and the turn is given up for the
failure held, else as `T35`, which answers them as not executed (`K12`). Between turns, for the
first move, and for what the signals taken while a step is awaited could not tell, it is logged
only.

## Level 3: how a turn ends

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Undecided
    Undecided --> DoneAwake: T32 T37
    Undecided --> DoneAsleep: T37 stop or bye
    Undecided --> Cancelled: cancel signal
    Undecided --> Retried: retry signal
    DoneAwake --> TakenOver: T23
    DoneAsleep --> TakenOver: T23 lands asleep
    Cancelled --> TakenOver: T22
    Retried --> GivenUp: T21
    Undecided --> GivenUp: T19 T20 T24 T35 T40 untold
    Undecided --> GivenUp: T1 T3 T46 left
    DoneAwake --> GivenUp: lowered, failed, left
    DoneAsleep --> GivenUp: lowered, failed, left
    Cancelled --> GivenUp: lowered, failed, left
    TakenOver --> [*]
    GivenUp --> [*]
```

An ending, once decided, is kept with the turn (`TurnState::ending`) and stands: a later
decision does not replace it (`TurnState::end_as`). It is stored, so that a turn cut off between
the decision and its end is ended as it resumes. Giving up records its reason (`GivenUpReason`):
`Failed`, `Lowered`, `CallLimit`, `Retried` or `Left` - `Lowered` instead of any other once the
turn no longer flows into its channel (`give_up_in`). Both ways answer every call of the step
without a result as not executed and say the tool message; only taking over commits what the turn
staged. A stop decides nothing: the turn stays where it stands, stored, and resumes.

## Level 4: the course

```mermaid
stateDiagram-v2
    direction TB
    [*] --> Loop
    [*] --> Call: T43
    state "Plan Step(n)" as Step
    state "Plan Finalizing" as Finalizing
    Loop --> Done: C1 answer without calls
    Loop --> Step: C2 plan adopted
    Loop --> Finalizing: C2 empty plan adopted
    Step --> Step: C3 step finished, next step
    Step --> Finalizing: C3 last step finished
    Step --> Step: C4 steps added
    Finalizing --> Done: C1 answer without calls
    Finalizing --> Step: C5 steps added
    Finalizing --> Finalizing: C5 no step added
    Loop --> Done: C6 turn-end tool
    Step --> Done: C6 turn-end tool
    Finalizing --> Done: C6 turn-end tool
    Call --> Done: C7 call made
    Done --> [*]
```

Every state of the course but a person's call runs a loop of its own (`Loop`), which stands at the
step that comes next:

```mermaid
stateDiagram-v2
    direction LR
    [*] --> CallModel
    CallModel --> Tools: T31
    Tools --> CallModel: T37
```

| C | Trigger | Change | Tells |
|---|---|---|---|
| C1 | `T32` in the plain loop or while finalizing | `Ending::Done{Awake}` | none |
| C2 | `T37`, a call's `Steering::Plan`, plain loop | `Course::Plan` at `Step(0)` - `Finalizing` if the plan has no step -, a new inner loop; the step's instruction placed for the model | `PlanStepStarted`, none for an empty plan |
| C3 | `T32` at `Step(n)` | `Step(n+1)` - `Finalizing` after the last -, a new inner loop; instruction placed | `PlanStepFinished`, `PlanStepStarted` |
| C4 | `T37`, `Steering::Plan` at `Step(n)` | steps appended, summary replaced; the step under way goes on | none |
| C5 | `T37`, `Steering::Plan` while finalizing | steps appended; `Step` at the first new one - `Finalizing` again if none was added, the finalize instruction placed again -, a new inner loop | `PlanStepStarted`, none if no step was added |
| C6 | `T37`, a call's `Steering::End{then}` - the last that asks | `Ending::Done{then}` | none |
| C7 | `T37` in a person's call (`Course::Call`) | `CallStep::Made`, `Ending::Done` - no loop, no plan: its one call made, the turn ends | none |

A person's call runs no loop: it stands at the step that makes the call (`CallStep::Making`), then
at its tool step (`Tools`, `T44`), and once that is collected it is made (`Made`) and its turn ends;
no model step is ever taken for it. A call turn found at `Making` as it resumes was cut off before
its call was made, and is given up (`T45`).

A new inner loop begins its count of model calls anew: each step of a plan, and its final answer,
may call the model `MAX_MODEL_CALLS` times. What the turn says while at `Step(n)` is internal. These
are the course's own transitions (`Course::answered`, `Course::collected`): it returns what happened
(`CourseEvent`), which the turn places and tells; where an instruction cannot be worded, nothing of
the course changes, and the turn is given up as `Failed` (`T35`).

## Level 5: the calls of a tool step

```mermaid
stateDiagram-v2
    direction TB
    [*] --> Finished: K1 refused as admitted
    [*] --> WaitingApproval: K2
    [*] --> WaitingAnswers: K2
    [*] --> Ready: K2
    WaitingApproval --> WaitingAnswers: K3 approved, asks questions
    WaitingApproval --> Ready: K3 approved
    WaitingApproval --> Finished: K4 denied, timed out, unapprovable
    WaitingAnswers --> Ready: K5 answered
    WaitingAnswers --> Finished: K6 declined
    WaitingApproval --> Finished: K7 the one asked left
    WaitingAnswers --> Finished: K7 the one asked left
    Ready --> Running: K8 T36 T39
    Ready --> Finished: K9 interrupted alone
    Running --> Finished: K10 its end taken over
    Running --> Finished: K11 resumed
    Running --> Finished: K12 abandoned
    Ready --> Finished: K11 resumed
    WaitingApproval --> Finished: K12 abandoned
    WaitingAnswers --> Finished: K12 abandoned
    Ready --> Finished: K12 abandoned
    Finished --> [*]: T37 collected
```

| K | Trigger | Change | Tells |
|---|---|---|---|
| K1 | `ToolExecutor::admit`: not offered, forbidden, denied by a rule, tool gone, invalid arguments, questions failed | answered before it runs | none |
| K2 | `ToolExecutor::admit` | waits for approval, for answers, or ready | `InquiryPut` (`T31`) |
| K3 | `InquiryDecided` approved, taken while the turn waits (`T7`) | asks its questions, or ready | `InquiryPut` |
| K4 | `InquiryDecided` denied, timed out or unapprovable (`T7`) | result `Denied` (unapprovable too), `TimedOut` | none |
| K5 | `InquiryAnswered` with responses (`T7`) | ready with the answers | `InquiryClosed` |
| K6 | `InquiryAnswered` declined, or a message of one asked in the turn's thread naming them (`ToolStep::spoken`, `T7`) | result `Declined` | `InquiryClosed` |
| K7 | `ParticipantLeft` of the last who could answer (`T7`) | result `NotExecuted`, unanswered | withdrawal |
| K8 | `start_calls` | `Running` since now, stored before the step starts | none |
| K9 | `InterruptCall` signal for a call still to run | result `NotExecuted` (`ToolStep::skip`) | none |
| K10 | `StepEnd::CallDone`, taken over in the order of the calls (`T39`, `T40`) - also a call broken off, which ends with a result | its result recorded; what it changes of the turn taken over | none |
| K11 | `prepare_resume` as the agent is loaded | `Running`: `Interrupted`; `Ready`: `NotExecuted` | none |
| K12 | the turn ends with calls open (`T21` to `T23`, giving up) - also calls `untold` left `Running` that never started | result `NotExecuted`; the tool message said | withdrawal, the tool message |

A call may run once every earlier call it conflicts with has ended (`ToolStep::to_run`). What
settles a call that waits for a person is taken in only while the turn waits (`T7`): while the
turn is worked on, the agent takes in only signals, and before each model call what was said in
the turn's thread (`T25`).

## Signals

A signal (`Signal`) is left by a synchronous method of the actor and taken before anything else, as
the shell's loop begins or while it awaits a step (`AgentMachine::on_signal`). It starts no step;
what it breaks off ends with `StepEnd::Interrupted` or, for a call, with an interrupted result.

| Signal | Reaches (`AgentControl::signal`) | Change | Breaks off |
|---|---|---|---|
| `Cancel(thread)` | a turn under way there, its end not decided | `Ending::Cancelled` for each such turn, worked on or waiting | the step of the turn worked on, or its calls, if it runs (`TurnEnded`) |
| `Retry(turn)` | that turn under way, its answer not done | `Ending::Retried` | as `Cancel` |
| `InterruptCall{turn, call, by}` | a call that runs or is still to run, its turn's end not decided, not interrupted already | still to run: answered as not executed (`K9`) | running in the turn worked on: that call (`ByUser`) |
| `Stop` | always | `Life` at least `Stopping` - leaving stays leaving | every step running (`Stopped`) |
| `End` | always | `Life::Leaving` | every step running (`TurnEnded`) |
| `Wakeup` | a sleeping agent | `asleep = false` (`AgentChannel::wake`) | none |

A preparing step is told to break off like every step, but runs to its end.
