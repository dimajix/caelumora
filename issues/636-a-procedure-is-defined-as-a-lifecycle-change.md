# 636 — A procedure is defined as a change of a lifecycle, and its steps are written out by copy

**Status:** done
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

With the maintainer on 2026-11-30, as the issue was looked at against answers 8 and 9 of the
review:

- **The step type goes to [659](659-procedures-start-a-session-to-change-it.md).** A wrapper
  `InSession<P>` that locks and opens once would fix the hand-over of the running session to every
  step, which 659 takes away: once no procedure starts a session, locking it is a key's path and
  reaching it a controller's, and no copied lines are left. The copies differ besides, which the
  wrapper would have to carry as variants: `TakeIn` opens in a match arm, with `open_to_take_in`
  beside it; `thread::Close` needs the running session in `enumerate`; `channel::Delete` reaches
  its channel by `listed_channel_for`; `session::Move` opens without `lock_to_open`.
- **The workspace goes to 659 as well.** Done now as a procedure, attaching it would open the
  session as the REST handler does today (`ensure_session`), and be built twice. Once the
  session's controller is reached whether the session runs or not, it changes the document, the
  workspace's controller shares it, and the running loop holds the new one as it reconciles.
- **What stays here:** the definition, in ARCHITECTURE.md, CODING-GUIDELINES.md,
  PERMISSION-CHECKS.md and the module docs; and the facade, not decided yet (History,
  2026-11-30).
- **No public facade** (2026-11-30, as proposed in the History): the entry points keep naming their
  procedure by its constructor and running it by `ProcedureExecutor::run`, which stays public for
  the plugins' own procedures; a facade of verbs beside it would name every procedure twice. The
  test facades stay, for their own reason (601, 633). The lifecycles context goes with
  [639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md), which moves the
  `SessionManager`'s lifecycles. The point of *Done when* on the managers is void: none of those
  named is a building block of procedures alone, and `Kernel::session_manager` and the lifecycles
  are `pub(crate)` already.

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
- No procedure opens its session by copied lines (taken over by 659); entry points use the facade;
  procedure-only managers are no public accessors of `Kernel`.
- No running loop changes the session's workspace (taken over by 659).

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T7.1,
  T7.2, T7.6, T7.7).
- **2026-11-30** — Looked at against section 12 of the review: the step type and the workspace
  moved to 659 (*Decided*). Two findings on the rest, not decided yet. The managers named under
  *The facade* are no building blocks of procedures alone: `GroupManager` and `AgentManager` keep
  lifecycles of one object, which the REST server calls (`routes/groups.rs`, `routes/agents.rs`),
  and `ProjectManager` makes projects - no procedure (593) - for the REST server and the terminal
  (`routes/projects.rs`, `caelumora-tui/src/here.rs`); `Kernel::session_manager` and the
  lifecycles are `pub(crate)` already, so that point of *Done when* is met or void. And a facade of
  verbs would be a method for each procedure and each of its constructors, beside
  `ProcedureExecutor::run`, which stays public since plugins carry out procedures of their own
  (`caelumora-subagents`): every procedure named twice. The entry points name their procedure by
  its constructor and answer its typed error; the three test facades (`testing`,
  `session::testing`, `channel::testing`) have a reason of their own (601, 633). A crate-private
  lifecycles context in `Procedure::carry_out` would shut the plugins' procedures out, and waits
  for 639, which moves the `SessionManager`'s lifecycles. Proposed: no public facade, the test
  facades stay, the lifecycles context with 639.
- **2026-11-30** — Step 1 implemented, not committed yet: a procedure is defined as a guarded
  structural change - a change of objects of the session and project tree that has to hold some of
  them against other such changes; an attribute that conflicts only with another write of it is
  kept apart by its revision - in ARCHITECTURE.md, CODING-GUIDELINES.md, SECURITY.md,
  PERMISSION-CHECKS.md, the module docs of `procedure` and the doc comments of `Procedure` and
  `Kernel::procedures`. "Checks the permissions, once" says instead that a procedure checks those
  of its act before it asks anything of others, and that the building blocks ask again what they do
  themselves.
- **2026-11-30** — Step 1 revised after its review: SECURITY.md and PERMISSION-CHECKS.md keep
  "an action across objects" as who enforces (593, step 5r) - what a procedure is and who enforces
  are two questions -, so a procedure checks the permissions of what no single object does; the
  objects a procedure holds are named as those a `Key` names; the list of procedures is complete,
  and `ScopeHolders` is named as the guarded structural change that stays beside the procedures
  (639). REST-SERVER.md, PLUGINS.md, the field of `Kernel` and the first sentences of the
  procedures' modules no longer speak of lifecycles where they mean procedures.
- **2026-11-30** — Done: the definition in step 1; no public facade, the lifecycles context with
  639, the step type and the workspace with 659 (*Decided*).
