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
| `shell` | A deterministic shell: the queue, the state lent to a step, the world played from a script |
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

What a step brings comes back as data - the model's answer, the results of the calls - and the
machine writes it into the state; through the lent state a step writes only what a tool does to its
turn (staging, being given something to read).

## Where each rule lies

| Rule | Place |
|---|---|
| 02: a failure ends the turn, not the agent | `StepEnd::Failed`, given up in `step_done` |
| 65, 85, 405: stored before told, stored before a step | `Shell::finish_move`, the one order of a move |
| 141: a lowered turn is neither run nor taken over | `AgentMachine::next` |
| 258: a turn given up is recorded as lowered once it is | `AgentMachine::give_up` |
| 152: what an interruption means is decided once | `on_signal` decides, `take_up_asked` carries out |
| 172: approvals asked again on resume | `AgentMachine::resume` |
| 235: retry | `Signal::Retry`, then `given_up_for` of the thread |
| 377: stop keeps the turn where it stands | `Life::Stopping` |
| 389: what comes during a tool step goes after it | `AgentState::note`, by `LoopStep::Tools` |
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

## What it leaves out

The batch of what is taken in at once (the last request answered, the strongest reason), what a
personality hears during a turn, who leaves while a turn waits (482), a retry of a message rather
than a turn, the external agent, classifications beyond one flag, the transcript as a tree, and
how a synchronous answer stays true once control is an input (the lock over the published state).

## Open

*   Who writes what a step brought: here the machine, from the step's data; today the step itself
    (`turn.say`, `ToolCalls::record`).
*   What the agent tells of where it stands is set at several places (`publish`): it could be
    derived after every move, as the store is.
*   Which of several runnable turns comes first: today, and here, the first by thread.
