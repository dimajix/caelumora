# 636 — A procedure is defined as a change of a lifecycle, and its steps are written out by copy

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The documents define a procedure as "a change of a lifecycle", which a third of the procedures are not; ten of them open their session by the same copied lines, which hide that they may start it; entry points spell out `procedures().run(...)` 33 times beside a facade only the tests have; and the session's workspace is changed on the running loop instead of by a procedure or a controller.

## The problem

- **The definition.** ARCHITECTURE.md and `caelumora-kernel/src/procedure/mod.rs:104` say "one
  change of a lifecycle across the objects it touches". `channel::Reclassify` and `session::Move`
  change attributes, `channel::Start`, `session::Open` and `Stop` change what runs,
  `participant::Follow` is a reaction. The criterion the code applies is that a change conflicts
  structurally with another; that is the right one, and the documents do not say it. They also say
  a procedure "checks the permissions, once", while building blocks enforce on purpose (593 R5r).
- **The steps.** Of 24 procedure types, 11 begin `enumerate` with `lock_to_open`
  (`procedure/session.rs:421`) and 10 begin `carry_out` with `session::open(kernel, &context, …)`,
  often followed by `channel_for`: a convention held by copy.
- **The facade.** REST and the terminal write `kernel.procedures().run(procedure::…::new(..))` 33
  times; the tests have built a facade of 11 methods for it (`caelumora-kernel/src/testing/mod.rs`).
  The managers that are building blocks of procedures alone (`project_manager`, `group_manager`,
  `agent_manager`) are public accessors of `Kernel` (31 accessors).
- **The workspace.** `SessionLoop::update_workspace` (`session/mod.rs:541`) asks the policy, stores
  and shares on the loop - against CODING-GUIDELINES, *Running objects*: "a loop does not act on
  other resources for its callers" -, while moving the session's project is a procedure.

## Why it matters

A definition the code does not keep is argued about at every new procedure; a convention held by
copy is forgotten once. The kernel's surface makes a test build a whole kernel for what one
procedure needs.

## Decided

In the architecture review, with the maintainer's answers of 2026-11-29: procedures stay the one
mechanism for structural conflicts, revisions the one for attribute conflicts; nothing else of the
mechanism changes here.

## Considerations

- The definition becomes "a guarded structural change", in ARCHITECTURE.md, CODING-GUIDELINES.md
  and the module docs; "checks once" says decision and enforcement apart.
- A step type for procedures within a session or a channel (`InSession<P>`, `InChannel<P>`) locks
  and opens once; the step brings its own locks and work. A wrapper composes, it does not nest, so
  593's rule holds. With [659](659-procedures-start-a-session-to-change-it.md) the opening goes.
- A crate-private lifecycles context handed to procedures, and a small public facade of verbs that
  build and run them, replacing the test facade and the spelled-out calls.
- `update_workspace` becomes a procedure (it shares across objects, as `Move` does) or a method of
  the `SessionController`.

## Done when

- The documents define a procedure by the criterion the code applies.
- No procedure opens its session by copied lines; entry points use the facade; procedure-only
  managers are no public accessors of `Kernel`.
- No running loop changes the session's workspace.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T7.1,
  T7.2, T7.6, T7.7).
