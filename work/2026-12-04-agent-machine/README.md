# A prototype of an agent's state machine

The design of issues [667](../../issues/667-an-agents-state-machine-is-implicit.md) (the agent's
state machine) and [668](../../issues/668-the-work-of-a-turn-is-not-composed.md) (the course of a
turn), validated apart from the code base. It is a crate of its own, no member of Caelumora's
workspace, without dependencies; once the design stands it is carried over and this directory is
removed.

    cd work/2026-12-04-agent-machine && cargo test

## What it is made of

| Module | What it holds |
|---|---|
| `state` | What the agent stores: its threads, the turn under way in each, the transcript |
| `course` | How an answering turn works towards its answer: `Loop`, or a `Plan` around loops |
| `machine` | What the agent holds itself and decides: `AgentMachine`, its inputs and its `Act`s |
| `shell` | A deterministic shell: the queue, the state lent to a step, the world a step meets |
| `tests/scenarios.rs` | One or more scenarios for each rule |

Three levels of state:

*   **The machine**, in memory: its life (`Running`, `Stopping`, `Leaving`), whether it sleeps,
    what it does (`Nothing`, a turn with or without a step running, a command), the answering
    turns under way by thread, and what `cancel` or `retry` asked of them. It is all a signal needs,
    since a signal comes while a step holds the stored state.
*   **The stored state**: per thread its turn, the turn given up for a retry, the turn that just
    answered (567). A turn is an answer (its course, its decided ending) or a command.
*   **The course**: `Loop { model_calls, activities_tried, heard, step }` with
    `LoopStep::{CallModel, Activity, Tools(ToolStep)}`, or `Plan { steps, at, inner: Loop }`.
    The calls and what came during their step (`AfterStep`) live in `LoopStep::Tools` alone.

The machine is given the stored state between steps alone. It moves by one at a time (`advance`),
so that its shell offers what it takes between two moves. After every move that changed or told
something the shell commits what the move committed, stores, tells what the move told, and then
runs its step.

Three enums carry decisions, each across one boundary: `Progress` is what a course tells the
machine of how its turn goes on; `Next` is the machine's own decision what to do with the turn it
works on, never leaving it; `Act` is what the machine orders its shell to do.

## Who writes what

A step reads the stored state and writes none of it: the shell lends it as `&AgentState`, which
the compiler holds. What a step brings comes back as data, and the machine writes it - when it
takes the step's end, and so only what it takes. A tool's call is a step of its own: stored as
running before it starts, its result written into the transcript and stored as it ends.

What a tool may change falls into four kinds, each with its writer:

| Kind | Today | Here |
|---|---|---|
| Changes to a system service (notes, memory) | `Turn::stage`, committed with the turn | staged by the call's result (`CallDone::staged`), added to the turn's staged changes as the machine takes it; committed with the turn |
| Changes to the agent's own context (a skill given, an attachment put aside, what was read) | `Turn::give`, `put_aside`, `record_knowledge` - written at once, so that a tool gives only once nothing can fail any more | given by the call's result (`CallDone::given`), written by the machine as it takes it: after the step's results (389) |
| Steering the course (a plan, the turn's end) | `set_plan`, `request_state` | nothing written: the course reads the successful calls once the step is collected |
| Effects in the world (files, processes, the web, sub-agents) | the tool | the tool: not to be undone (issue 20), and why a call that ran as the agent was cut off is told as maybe run |

So staging has two levels: a call's changes, taken by the machine with the call's result, and the
turn's, committed by the kernel with the turn. A call broken off, or failed, leaves nothing. An
activity and a command bring what they change the same way: the compaction its replacement
(`ActivityDone::replacement`), a command what it staged.

## Where each rule lies

| Rule | Place |
|---|---|
| 20: a call cut off is not told as never run | `CallStatus::Running`, stored before the call; `Call::unanswered` |
| 02: a failure ends the turn, not the agent | `StepEnd::Failed`, given up in `step_done` |
| 65, 85, 405: stored before told, stored before a step | `Shell::finish_move`, the one order of a move |
| 141: a lowered turn is neither run nor taken over | `AgentMachine::next` |
| 258: a turn given up is recorded as lowered once it is | `AgentMachine::give_up` |
| 152: what an interruption means is decided once | `on_signal` decides, `take_up_asked` carries out |
| 172: approvals asked again on resume | `AgentMachine::resume` |
| 235: retry | `Signal::Retry`, then `given_up_for` of the thread |
| 276: a user interrupts one call | `on_signal` from `StepCalls`: the one that runs broken off, one still to run skipped |
| 377: stop keeps the turn where it stands | `Life::Stopping` |
| 389: what comes during a tool step goes after it | `ToolStep::after_step`, written as the step is collected |
| 411, 412: the limit of model calls | `next`, from the active `Loop`; a plan step has a loop of its own |
| 431: heard before the next model call | `takes` during a turn at `CallModel`, `Loop::heard` |
| 567: a request right after a turn is answered by it | `ThreadPart::answered_by` |
| 602: a turn waiting for a person | derived: `Turn::runnable`; `takes` lets what settles it in |
| 668: a plan made by `create_plan` | `Course::collected`, after the tool message |

## What it has shown so far

*   **Rule 85 has one place.** The first version stored within the machine, at chosen places, and
    a turn that came to wait for a person was not stored at its tool step: its approval was asked
    for, and a cut-off would have lost the call. With the store after every move, 65 and 405
    follow from the same order. Today's code stores at many places (`settle`, `end_turn`,
    `handle_busy`, `settle_set_aside`, after `take_in_during_turn`).
*   **The machine moves one at a time.** A loop to the next step gives out the model call before
    what was said in the turn's thread could be taken in (431).
*   **Waiting is derived.** No `set_aside` and `resume`: a turn whose tool step has no call to run
    and is not finished waits; once decided, it runs. `RunControl::standing` becomes the machine's
    `publish_between`.
*   **A signal needs the turns under way by thread** (`open`), held by the machine, beside the
    stored turns: `cancel` and `retry` answer without the stored state. `asked` replaces both
    today's interrupt byte and `SetAside::asked`; the first asked wins, a map entry.
*   **The interruption is decided, not found out.** `Interruption::Stopped` or `TurnEnded` comes
    from the machine's `Life`; the check `is_ending() && !has_left()` and the order in which
    tokio-util locks a token are gone.
*   **The races of 667 hold.** A step that ends although an abort was asked
    (`World::ends_despite_abort`) is taken in as it ended, and then what was asked is carried out:
    a final answer cancelled is said and taken over cancelled, retried or left given up, stopped
    kept with its decided end, which resuming takes over; calls waiting for a person have their
    approvals withdrawn; finished calls keep their results; an activity done is not carried out
    again.
*   **Asleep, an ending decided is still carried out.** Taking over a turn cancelled while it waits
    is no work the agent takes up (`runnable`); the scenario fails without it.
*   **What is said as a final answer comes is not taken into the turn.** `takes` asks `next`
    whether a model call follows, not only the step: the turn ends, then what was said is heard,
    and a request after it begins a turn of its own (567).
*   **A step needs to read alone.** Once a call, a command and an activity bring their changes as
    data, the state lent to a step need not be mutable - the compiler said so. A call broken off
    leaves nothing; `Turn::give`'s rule to give only once nothing can fail any more falls away.
*   **One call is one step.** The machine takes each call's changes as it ends, so that a later
    call of the step sees what an earlier one staged, as today. Each result is stored and in the
    transcript as its call ends. A user's interrupt is the machine's to decide: the call that runs
    is broken off, one still to run is skipped - `CallInterrupts` and the shell's confirmation are
    gone.
*   **The course works as an enum.** `in_step` is `LoopStep::Tools`, `in_plan_step` is
    `Course::internal`, `count_model_calls_anew` is a new `Loop`. `create_plan` checks the size of
    the plan and changes nothing; to count the plans of earlier calls of the same step, it reads
    their results.

Where it behaves differently from today's code:

*   A turn's end is no step of its own: `Reflecting` and `Cancelling` are no longer told (the web
    UI's `ANSWERING` and `INTERRUPTIBLE` name them). A cancel decides the ending at once, stored,
    and the turn is taken over by the next move that comes to it: after the turn the agent works
    on, asleep or not.
*   A retry of a turn waiting for a person is taken up before the turn that runs goes on, not after
    it ended.
*   `given_up_for` is stored with its thread and outlives a restart.
*   A command turn is stored as it begins - every move stores - and dropped on resume, as
    `prepare_resume` drops one today.
*   A model call is counted in the state stored before it runs.
*   A call is stored as running before it starts and with its result as it ends. A call that ran
    as the agent was cut off is told as maybe run (`Outcome::Unknown`), not as not executed; a call
    whose result was in today's memory alone at a cut-off no longer becomes "not executed".
*   The transcript holds one result per call, written as it ends, where today one tool message
    holds the step's results; each is told on its own (`Announced::ToolResult`).
*   Tools read the turn and change none of it: `Tool::execute` would take `&Turn`, and what a tool
    changes would come with its output - a change of the interface the plugins implement.

## What it leaves out

The batch of what is taken in at once (the last request answered, the strongest reason), what a
personality hears during a turn, who leaves while a turn waits (482), a retry of a message rather
than a turn, the external agent, classifications beyond one flag, the transcript as a tree, and
how a synchronous answer stays true once control is an input (the lock over the published state).

## Open

*   Whether the model is given consecutive tool messages, one per call, as one (in
    `caelumora-model`), or the results of a step are to be one message as today.
*   Whether a call still to run when the channel stopped runs as the turn resumes, rather than being
    told as not executed as today: it is known not to have run.
*   What the agent tells of where it stands is set at several places (`publish`): it could be
    derived after every move, as the store is.
*   Which of several runnable turns comes first: today, and here, the first by thread.
