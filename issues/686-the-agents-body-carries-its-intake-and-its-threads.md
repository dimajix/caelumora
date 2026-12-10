# 686 — The agent's actor parts are not cut by what they own

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `AgentBody` holds what an agent is, how it takes in what reaches it and which threads it follows in one type of some 70 methods, `AgentMachine` keeps what it works on (`Doing`) in the file of the machine, `AgentActor` holds its model call beside running its steps, and `tool/mod.rs` holds the tool's errors, output, trait and executor in one module.

## The problem

- **`AgentBody`** (`caelumora-agents/src/actor/body.rs`, `intake.rs`; some 920 lines without
  tests) is described only with several "and also"s:
  - what the agent is - its id, name, description, components, its runtime, its state;
  - how it takes in what reaches it - `take_in`, `take_in_during_turn`, `take_in_said`,
    `perceive`, `between_turns`, `waits_with_turn`, `drop_answered`, `next_between_turns` -, with
    its perceive processors and what it hands over of a change its transcript did not take
    (`hand_over`);
  - which threads it follows, as far as it has taken in - `followed`, `own_change`, `leaves`,
    `follow`, `is_unfollowed` -, and its parts brought in line as it starts (`stale_threads`,
    `renew`, issue 659);
  - the way to the turn under way in a thread (`turn`, `turn_under_way`), its work, context and
    telling (`work_for`, `situation`, `current_context`, `store`, `standing_in`,
    `tell_recorded`).

  The fields show the cut already: what `intake.rs` reads of the body is almost only
  `perceive_in_processors`, `hand_over` and the followed threads, which nothing else reads.
- **`AgentMachine`** (`machine.rs`, some 1250 lines without tests) keeps what it works on and how
  far its step is (`Doing`, `TurnAt`, `Preparing`, `CallEnd`, some 170 lines with methods of their
  own) in the file of the machine.

- **`AgentActor`** (`agent.rs`) holds, beside running its steps, how the agent asks its model and
  makes what the model produces its own - its client and emit processors, `call_model`, `respond`,
  `stamp`, `label` -, a task with data of its own.
- **`tool/mod.rs`** (some 1200 lines without tests) holds the tool's errors and their conversions,
  its output, its interruption, the trait `Tool` and `ToolProvider`, `ApprovalMode` and the
  `ToolExecutor` in one module.

## Why it matters

Since [667](667-an-agents-state-machine-is-implicit.md) both kinds of agent move by a machine on
one shell, and the body is what both share. A reader who wants to know how an agent takes in what
reaches it, or which threads it is in, reads a type that is also everything else; a change of the
intake touches the type every part of the agent uses.

## Considerations

- **An `Intake` of its own:** its perceive processors, its `hand_over`, and the methods that take
  in. The shell and both machines call it through the body.
- **The agent's threads of their own (`Threads`):** the threads it follows, its own join or leave
  of one, its parts brought in line as it starts, and the turn under way in each (`turn`,
  `turn_under_way`), as the maintainer proposed. The intake needs them - what happens in a thread
  it does not follow is not taken in, its own join or leave changes them -, and so do the machines,
  for the turn they work on. Who owns them:
  - the intake owns them, and the body gives the way to them (`AgentBody::threads`): one owner,
    no shared ownership; the threads change only by what is taken in, but the way to a turn then
    reads as part of the intake's;
  - the body owns them and the intake shares them (`Arc`): both reach them directly, at the price
    of a part owned twice;
  - the body owns them and passes them to each method of the intake: a parameter passed only to be
    passed on.
- **`Doing` and its types into a module of their own** (`actor/doing.rs`), the machine staying one
  type.
- **Not:** the commands of the body (`commands.rs`) as a type of their own - their three methods
  need the turn, the work and the telling of the body, which a type of their own would be handed;
  splitting the machine into files of `impl` blocks, which makes no type smaller.

## Done when

- `AgentBody` is described in one sentence; the intake and the agent's threads are types of their
  own, each describable in one; `Doing` and its types are a module of their own; the model call is
  a type of its own; `tool/` holds a module per concept.
- No behaviour changes: the agent's tests hold.

## History

- **2026-12-09** — Opened with the maintainer, after 667 was merged, from a look at what is left in
  `AgentBody` and `AgentMachine`. 668 shrinks neither: it was carried out within 667.
- **2026-12-09** — Laid out with the maintainer, in place of the considerations above: the
  threads an agent follows are a type of their own (`Threads`: the followed threads, its own join
  or leave of one, `is_unfollowed`), held by the `Intake` alone, which holds its perceive
  processors and `hand_over` and takes in; the way to a thread's turn and the reconcile as the
  agent starts stay with the body, as they read no followed thread. Not shared ownership (`Arc`):
  the followed threads are read and changed by the intake alone. Steps, each a refactoring
  without behaviour changes, put before the maintainer one at a time: 1. `Threads` and `Intake`;
  2. `Doing` and its types into a module of their own; 3. the model call of the `AgentActor` a
  type of its own (`ModelCall`: its client and emit processors, asking the model and making what
  it produces the agent's); 4. `tool/mod.rs` cut into modules of one concept each - errors,
  output, executor. With it the rule "A large type orchestrates its parts" in `AGENTS.md`, as the
  maintainer asked.
- **2026-12-09** — Step 1 done, a refactoring without behaviour changes: the threads an agent
  follows are a type of their own (`threads.rs`: `Threads`, with `OwnChange`), held by its intake
  alone; the intake is a type of its own (`Intake`, `intake.rs`: its perceive processors, its
  `hand_over` - with `HandOver` -, its threads, and the methods that take in, `next_between_turns`
  among them), held by the body (`AgentBody::intake`). What the intake read of the body before -
  the agent's id, how its personality hears during a turn - it reads of its runtime
  (`ActorRuntime::actor_id`, which `AgentBody::id` takes too); `AgentBody::hears_during_turn` is
  gone with its last reader. The way to a thread's turn and the reconcile as the agent starts stay
  with the body. The tests of the intake build an `Intake` alone (`Intake::detached`, `hearing`,
  `taking_part_also_in`) and assert through what it takes in, not its fields; `Threads` is tested
  alone - what is not followed, a join followed, a leave letting go of the thread or, of one it
  still takes part in, of nothing -; the test of a leave stored with the state stays with the body,
  which it needs, built without perceive processors (`AgentBody::detached()`). The actors' module
  has its module docs.
- **2026-12-09** — Step 2 done, without behaviour changes: what an agent run here works on and how
  far its step is - `Doing`, `TurnAt`, `Preparing`, `CallEnd` and what a call brings (`Brought`) -
  is a module of its own (`actor/doing.rs`), with its unit test, the machine using it.
- **2026-12-09** — Decided with the maintainer, from the review of step 2: a step 2b before the
  model call, so that `Doing` stands as a part of its own - constructors for what the machine
  builds of it by hand (`TurnAt` then no longer visible outside its module), and tests of its own
  for what is tested only through the machine (the order in which `end_call` hands over what calls
  bring, the failure it holds, `standing`, `waiting`). Fixed along the way: the machine asked
  whether calls run by a `match` on `TurnAt` rather than `Doing::calling`.
- **2026-12-09** — Step 2b done, decided with the maintainer, without behaviour changes: `Doing`
  stands as a part of its own. The turn it works on is a type with private fields
  (`Doing::Turn(TurnWorkedOn)`), so that `TurnAt` and `Preparing` are private to their module;
  the machine builds it by constructors (`Doing::between`, `Doing::begun`), and the end of a step
  hands back what preparing held back as the request and what its beginning told. Its own tests
  hold what was tested only through the machine: the order in which what calls bring is handed
  over, three calls ending out of their order, the failure held while calls run, a stale end,
  where the agent stands, and which turns wait - no command turn. Beside the agreed parts: the
  constructor of a turn being prepared is named `begun`, as the query keeps `preparing`, beside
  `stepping`, `calling` and `failing`.
- **2026-12-09** — Step 3 done, the interface agreed with the maintainer, without behaviour changes:
  the model call of an agent run here is a type of its own (`ModelCall`, `actor/model_call.rs`),
  holding its client, its emit processors, the `ToolExecutor` - shared with the actor, which runs
  the tool calls and prepares turns with it (`Arc`) - and the runtime, so that it is asked with
  what changes at every call alone: the request, the turn's copy, how it is broken off, where it
  shows. It reads who sees the agent's reasoning at every call, as the body did
  (`AgentBody::reasoning_visibility` gone); `stamp`, `label` and their tests moved with it. It is
  tested alone with a scripted model: what streams shown, the agent's message with its calls
  admitted, broken off, a stream that ends unanswered - the last with a model of the test's own,
  as the scripted one never ends a stream without an answer -, and with emit processors, as the
  review of the step asked: a message they drop admits no call, a call they make one of another
  tool carries that tool's labels, one failing closed fails the call. The renaming processor this
  needs is shared with the agent's channel tests (`message::testing::RenamingCalls`).
- **2026-12-09** — Step 4 done, without behaviour changes, decided with the maintainer: `tool/`
  holds a module per concept - what a tool call fails with (`error`), what a tool gives back
  (`output`), and the `ToolExecutor` (`executor`), as laid out, and beyond the plan, as `mod.rs`
  held them too, what the model is given as a call's result (`result`: what a tool gave, marked
  where the channel does not see it, or what happened instead, `Interruption`, `TurnEnd`), how a
  tool reads its arguments (`arguments`) and how it is described by the prompt catalogue
  (`described`). `mod.rs` keeps the trait `Tool`, `ToolProvider`, `FixedTools`, `ApprovalMode` -
  which of a provider's calls require approval, part of its configuration, read by no executor -,
  what tools share (`workspace_reader`, `workspace_writer`, `NOTE_PRESENTATION`) and
  `register_all`, and re-exports what the modules offer, so that no path outside `tool/` changes;
  each module's tests went with it. Fixed along the way: the test of how a `ToolCallResult` is
  written and read back is with the domain type (`caelumora-domain`, `tool/call.rs`). With it the
  issue is done.
