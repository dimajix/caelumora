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
| `machine` | What the agent decides: `AgentMachine`, its inputs and its `Act`s |
| `access` | What a tool's call reads and writes (`Accesses`), and when two calls conflict |
| `shell` | A deterministic shell: the queue, the steps that run, the world a step meets |
| `tests/scenarios.rs` | One or more scenarios for each rule |

The machine always holds the agent's stored state. A step is given its input as data and brings
its output as data, which the machine writes as it takes the step's end:

| Step | Input | Output |
|---|---|---|
| Model call | its context (`Act::RunModel`) | the answer, its calls admitted |
| Activity | the branch it works on | what it says, and what replaces the branch (a compaction) |
| Tool call | what it reads of its turn (`TurnView`), shared by the calls that start with it | its result, what it stages, what it gives to read |
| Command | the command | what it staged, or why it failed |

Of its own the machine holds only its life (`Running`, `Stopping`, `Leaving`), what it does
(`Nothing`, a turn and the steps of it that run, a command) and where it last told it stands.
Everything else is the stored state:

*   **Per thread** its turn, the turn given up for a retry, the turn that just answered (567).
*   **A turn** is an answer - its course, and its ending once decided (`Done`, `Cancelled`,
    `GivenUp`) - or a command.
*   **The course**: `Loop { model_calls, activities_tried, heard, step }` with
    `LoopStep::{CallModel, Activity, Tools(ToolStep)}`, or `Plan { steps, at, inner: Loop }`.
    The calls and what came during their step (`after_step`) live in `LoopStep::Tools` alone.

The machine moves by one at a time (`advance`), so that its shell offers what it takes between two
moves. After every move that changed or told something the shell commits what the move committed,
stores, tells what the move told, and then starts the steps it asked for.

Three enums carry decisions, each across one boundary: `Progress` is what a course tells the
machine of how its turn goes on; `Next` is the machine's own decision what to do with the turn it
works on, never leaving it; `Act` is what the machine orders its shell to do.

## Who writes what

A step writes none of the stored state; the machine writes what it brings, when it takes the step's
end, and so only what it takes. What a tool may change falls into four kinds:

| Kind | Today | Here |
|---|---|---|
| Changes to a system service (notes, memory) | `Turn::stage`, committed with the turn | staged by the call's result (`CallDone::staged`), added to the turn's staged changes as the machine takes it; committed with the turn |
| Changes to the agent's own context (a skill given, an attachment put aside, what was read) | `Turn::give`, `put_aside`, `record_knowledge` - written at once, so that a tool gives only once nothing can fail any more | given by the call's result (`CallDone::given`), written by the machine as it takes it: after the step's results (389) |
| Steering the course (a plan, the turn's end) | `set_plan`, `request_state` | nothing written: the course reads the successful calls once the step is collected |
| Effects in the world (files, processes, the web, sub-agents) | the tool | the tool: not to be undone (issue 20), and why a call that ran as the agent was cut off is told as maybe run |

So staging has two levels: a call's changes, taken by the machine with the call's result, and the
turn's, committed by the kernel with the turn. A call broken off, or failed, leaves nothing.

Each call is stored as running before it starts and with its result as it ends. The results of a
step go into the transcript as one tool message, in the order the calls were made, once the step
ends in any way: collected, cancelled, given up, or resumed after a cut-off.

## Calls of one answer

What a model asks for in one answer cannot depend on another call's result - it has seen none - but
it may count on the order of their effects. So each call says what it reads and writes
(`Call::accesses`, as its tool says of a call with its arguments): resources named by patterns in
the form of a URI, with placeholders - `workspace://w1/src/a.rs`, `workspace://w1/**`,
`notes://**`, `turn://plan` -, each read or written (`Access`, `ResourcePattern`). Two calls
conflict where one writes what both name; a call that says nothing (`Accesses::Unknown`) conflicts
with every call, as if it wrote everything, and runs in order as today.

A call starts once every call made before it that it conflicts with has ended
(`ToolStep::startable`): running, still to run, or waiting for a person. So reads run beside
reads, writes to different files beside each other, a call past an earlier one it does not touch -
and never past one it does, also not past one that waits for an approval. The machine starts the
calls that may start whenever one ends, while others still run.

Each call reads a view of the turn as it stood when it started. Calls that run together never
conflict, so none of them reads what another writes; a call after one it conflicts with - a
listing of notes after a note - starts once that has ended, and reads what it staged.

The special cases fall to the same rule: two `create_plan` calls conflict on `turn://plan`, so the
second checks the size of the plan with the first's steps; the turn-end tools write `turn://**`.

## Where each rule lies

| Rule | Place |
|---|---|
| 02: a failure ends the turn, not the agent | `StepEnd::Failed`, given up in `step_done` |
| 20: a call cut off is not told as never run | `CallStatus::Running`, stored before the call; `Call::unanswered` |
| 65, 85, 405: stored before told, stored before a step | `Shell::finish_move`, the one order of a move |
| 141: a lowered turn is neither run nor taken over | `AgentMachine::next` |
| 258: a turn given up is recorded as lowered once it is | `AgentMachine::give_up` |
| 152: what an interruption means is decided once | `on_signal` decides the turn's ending, the first wins; carried out once no step of it runs |
| 172: approvals asked again on resume | `AgentMachine::resume` |
| 235: retry | `Ending::GivenUp(Retried)`, then `given_up_for` of the thread |
| order of the calls of one answer | `ToolStep::startable`, by `Accesses::conflict` |
| 276: a user interrupts one call | `interrupt_call`: the call that runs broken off, one still to run skipped |
| 377: stop keeps the turn where it stands | `Life::Stopping` |
| 389: what comes during a tool step goes after it | `ToolStep::after_step`, written as the step ends |
| 411, 412: the limit of model calls | `next`, from the active `Loop`; a plan step has a loop of its own |
| 431: heard before the next model call | `takes` during a turn at `CallModel`, `Loop::heard` |
| 567: a request right after a turn is answered by it | `ThreadPart::answered_by` |
| 602: a turn waiting for a person | derived: `Turn::runnable`; `takes` lets what settles it in |
| 668: a plan made by `create_plan` | `Course::collected`, after the tool message |

## What it has shown so far

*   **Rule 85 has one place.** Storing within the machine at chosen places missed a turn that came
    to wait for a person. With the store after every move, 65 and 405 follow from the same order.
*   **The machine moves one at a time.** A loop to the next step gives out the model call before
    what was said in the turn's thread could be taken in (431).
*   **Waiting is derived.** A turn whose tool step has no call to run and is not finished waits;
    once decided, it runs. No `set_aside`, no `resume`.
*   **A step needs its input, not the state.** Given as data, nothing is lent: the machine holds
    the state while steps run, writes each call's result as it ends, and decides a signal on the
    state as it is. What a lent state needed is gone: the machine's copy of the turns under way, of
    what was asked of them, of the calls a user may interrupt, and of whether it sleeps. A cancel
    or a retry decides the turn's ending - giving up included -, the first wins, and the turn is
    ended by the move that next comes to it.
*   **The input is small.** A model call and a compaction build their request from the transcript
    today already; a tool's call reads no transcript - what it reads is the turn's staged changes,
    plan and calls, and for the workspace's file tools the knowledge last known of a place
    (`AgentChannelState::last_known`), which is a list of digests.
*   **The interruption is decided, not found out.** `Interruption::Stopped` or `TurnEnded` comes
    from the machine; the check `is_ending() && !has_left()` and the order in which tokio-util
    locks a token are gone.
*   **The races of 667 hold.** A step that ends although it was broken off
    (`World::ends_despite_abort`) is taken in as it ended, and then what was decided is carried
    out.
*   **One call is one step, and calls run together.** Each call's changes are taken as it ends.
    A user's interrupt breaks off the call that runs or skips one still to run - `CallInterrupts`
    is gone.
*   **What calls touch decides their order, not the tool.** A flag per tool ("may run beside
    others") was both too strict and too loose: it kept a read from running beside a write to
    another file, and let it run beside a write to the same one. Accesses per call, from its
    arguments, serialize exactly what conflicts, and the special cases of `create_plan` and the
    notes need no code of their own.
*   **Today a call can overtake an earlier one that waits for an approval.** `ToolCalls::to_run`
    gives every call that may run, also after an earlier one still waiting for its approval
    (`turn/tool_calls.rs:238`): of two writes of one file, the second may run first. Here it waits.
*   **What a retry answers is not what it decided.** The channel delivers a request to answer again
    only to an agent whose turn it found under way (`ChannelLoop::record_and_route`): a retry after
    a cancel answers that the turn was under way, though the cancel decided its end.
*   **The course works as an enum.** `in_step` is `LoopStep::Tools`, `in_plan_step` is
    `Course::internal`, `count_model_calls_anew` is a new `Loop`.

Where it behaves differently from today's code:

*   A turn's end is no step of its own: `Reflecting` and `Cancelling` are no longer told (the web
    UI's `ANSWERING` and `INTERRUPTIBLE` name them). A cancel or a retry decides the ending at once,
    stored, and the turn is ended by the next move that comes to it: after the turn the agent works
    on, asleep or not.
*   `given_up_for` is stored with its thread and outlives a restart.
*   A command turn is stored as it begins - every move stores - and dropped on resume, as
    `prepare_resume` drops one today.
*   A model call is counted in the state stored before it runs.
*   A call is stored as running before it starts and with its result as it ends. A call that ran
    as the agent was cut off is told as maybe run (`Outcome::Unknown`); a call whose result was in
    today's memory alone at a cut-off no longer becomes "not executed". A call that was still to
    run when the channel stopped is told as not executed, as today.
*   Calls that do not conflict run together; a call no longer runs before an earlier one it
    conflicts with that waits for an approval.
*   Tools read the turn and change none of it: `Tool::execute` would take a view of the turn, and
    what a tool changes would come with its output - a change of the interface the plugins
    implement, left for later.

## What it leaves out

The batch of what is taken in at once (the last request answered, the strongest reason), what a
personality hears during a turn, who leaves while a turn waits (482), a retry of a message rather
than a turn, the external agent, classifications beyond one flag, the transcript as a tree, and
how a synchronous answer stays true once control is an input (the lock over the published state).

## Open

*   How the real tools say what they touch: a method of `Tool` beside `matcher` and `questions`,
    `accesses(params)`, by default what its description declares, `Unknown` if it declares
    nothing; the workspace's file tools, `shell`, the notes, the memory, `create_plan` and the
    turn-end tools first. Whether the schemes map to the entity kinds that
    `KnowledgeSource::Entity` records what was read by (issue 538).
*   What a view costs in the real code, measured: the transcript-heavy steps copy into their request
    already; a call's view holds no transcript.
*   What the agent tells of where it stands is set at several places (`publish`): it could be
    derived after every move, as the store is.
*   Which of several runnable turns comes first: today, and here, the first by thread.
