# 668 — The work of a turn is not composed: planning and activities are special cases of the agent's steps

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** How a turn works towards its answer - the plain loop of model calls and tools, a plan worked through step by step, an activity such as compacting the context - is decided inside the agent's steps by checks of its own each, so that a new way of working changes the steps instead of being composed with the existing ones.

## The problem

- **Planning** lives in the turn (`caelumora-agents/src/turn/plan.rs`: where a plan stands, the
  instruction for each step, the final answer once every step is done) and is offered by the
  `planning` component (`create_plan`, a planning prompt). But the agent's steps know it by name:
  `handle_planning` ends a step of a plan on an answer without tool calls (`plan_converged`), and
  whether a message is shown depends on `Turn::in_plan_step`. `ActorState::Planning` covers
  everything from research to proposing a plan, executing its steps and the plain loop of a
  personality without planning.
- **Activities** ([284](284-automatic-context-compaction.md)) are a facet (`ActivityProvider`:
  `is_due` before the next model call, `carry_out` on the turn), checked in `handle_planning`
  (`due_activity`), carried out as a step of their own (`ActorState::Busy`).
- **The limit of model calls** (`MAX_MODEL_CALLS`) is a check in `handle_planning` as well.

Each way of working is a check at a place in the steps; how they combine - an activity before a
model call in a step of a plan - follows from the order of those checks, not from a structure.

## Why it matters

A further way of working - a review of its own answer before it is given, a plan revised as it
goes, a different strategy per personality - would add another check to the steps. With the
agent's steps made a machine ([667](667-an-agents-state-machine-is-implicit.md)), the work of a
turn is the part that decides what the turn asks for next; it can be composed instead.

## Considerations

- **A strategy without I/O.** The work of a turn as something that is told what was observed - the
  model's answer, the results of tools, a person's decision - and says what comes next: call the
  model, run tools, ask a person, or the answer is done. It returns effects of the machine of 667
  and awaits nothing, so that it composes and is stored as data.
- **Composed by wrapping.** A plan worked through is a strategy around the plain loop: for each
  step of the plan it runs the inner one to its answer, then moves on. An activity may wrap the
  strategy of the turn: before a model call it asks whether it is due. The limit of model calls is
  a wrapper too, or a rule of the machine.
- **Trait or enum.** Activities come from components, so their set is open: a trait. Whether
  planning stays a component that brings a strategy, or becomes a closed set of strategies, decides
  whether the strategy of a turn is a trait object or an enum. Either way every level keeps its
  state in the turn's stored state (`TurnState`), so that a turn resumes after a restart
  ([85](85-turn-state-in-agent-channel-state.md)).
- **The closest patterns:** `turn/plan.rs` for a way of working kept in the turn, and
  `ActivityProvider` for one brought by a component.
- **Nothing without a user:** only the strategies there are today - the plain loop, the plan,
  activities -; no strategy is added for its own sake.

## Done when

- The plain loop, planning and activities are strategies composed for a turn, each holding its
  own part of the turn's state; the agent's steps know none of them by name. Behaviour unchanged.

## History

- **2026-12-03** — Opened with the maintainer, together with
  [667](667-an-agents-state-machine-is-implicit.md), on which it builds: the effects of its
  machine are what a strategy asks for.
