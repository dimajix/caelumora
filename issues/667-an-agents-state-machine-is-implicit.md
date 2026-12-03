# 667 — An agent's state machine is implicit, spread over a flat enum, its turns and its run control

**Status:** open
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

## Done when

- An agent's state is data, one level per concept; what is said, what is asked of it and the end
  of its own work enter it in one place; each rule listed above lives in one place; nothing
  interrupts a step from outside. Behaviour unchanged: the agent's tests hold.

## History

- **2026-12-03** — Opened with the maintainer, from a discussion of why the active parts of the
  core (session, channel, agent) carry so much code for what they do; the agent's inside was not
  part of the architecture review of 2026-11-29. Placed in the epic before 643, whose `Turns`
  facet depends on how the agent's state is cut.
