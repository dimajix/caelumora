# 682 — The session manager holds two lifecycles, the register hands out the kernel, and an undo logs no ids

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** After issue 639 the `SessionManager` holds the lifecycles of sessions and channels and nothing else, `SessionRegister::kernel` hands out the kernel only for the undo of a session's creation, and `Compensation` logs an undo that fails by its step's name alone, without the ids that the undos written by hand logged.

## The problem

Left from issue [639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md), step 7:

- The `SessionManager` holds two `Arc<Lifecycle<…>>` with an accessor each and has no verb of
  its own - unlike the `ProjectManager`, which makes shared projects. It is the kind of type that
  only bundles (AGENTS.md, *Few generic types, not many helpers*).
- `SessionRegister::kernel` hands out an owned kernel, for the undo of a session's creation
  (`procedure::session::record_creation`), which repeats procedures and so must hold it: the
  register of running sessions answers a question that is not its own, since a procedure is given
  only `&Kernel`.
- `Compensation` records an undo with a name (`&'static str`); one that fails is logged by the
  procedure's and the step's names alone. The undos that issue 639 moved to it - a workspace's
  place, the workspace made for a session, taking someone into a channel, the marks of the
  cascade - logged the id of what they undid.

## Why it matters

A type that bundles is a concept a reader has to learn for nothing; a method on the wrong object
is glue (AGENTS.md, *Existing cuts are not fixed*); an undo that cannot be done is the one log
line an operator needs the ids in (CODING-GUIDELINES.md, *Logging*).

## Considerations

- The kernel holds the lifecycles of sessions and channels directly, as it holds the register; or
  the `SessionManager` takes the verbs of sessions that no procedure needs.
- The executor hands an undo an owned kernel - it holds the kernel weakly, as the register does -,
  and `SessionRegister::kernel` goes.
- A recorded step carries fields for the log beside its name, or its error names the id.

## Done when

- The `SessionManager` is either gone or has a responsibility of its own; the register answers
  only for the running sessions; an undo that fails is logged with the ids of what it undid.

## History

- **2026-12-05** — Opened from the findings of issue 639.
- **2026-12-18** — Answered in part by the design of epic [692](692-epic-a-service-architecture.md)
  (section 7): a procedure is handed the interfaces its plugin declared in place of `&Kernel`, and
  an undo holds what the work it takes back uses - the services' lifecycles and steps -, neither the
  kernel nor the executor, so that `SessionRegister::kernel` goes; the lifecycles of sessions and
  channels lie within the sessions service, whose inner cut decides what is left of the
  `SessionManager`. The log of ids of an undo that fails is the sessions service's own and waits.
