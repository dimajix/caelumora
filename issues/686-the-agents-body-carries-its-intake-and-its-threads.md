# 686 — The agent's body carries its intake and its threads beside what the agent is

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `AgentBody` holds what an agent is, how it takes in what reaches it, which threads it follows and the way to the turn under way in each, in one type of some 70 methods over two files, and `AgentMachine` keeps what it works on (`Doing`) in the same file as the machine.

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
  own, each describable in one; `Doing` and its types are a module of their own.
- No behaviour changes: the agent's tests hold.

## History

- **2026-12-09** — Opened with the maintainer, after 667 was merged, from a look at what is left in
  `AgentBody` and `AgentMachine`. 668 shrinks neither: it was carried out within 667.
