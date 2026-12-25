# 731 — The procedures across services into a crate of their own

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The procedures that call several services directly (a session made of a template, moved into a project, a workspace attached or detached) lie in the kernel and are carried out in it, so that the kernel, which is to become the sessions service, holds what is no one subject's and reaches the agents, the workspaces and the projects for them.

## The problem

Issue [696](696-the-subjects-into-crates-of-their-own.md) moves the kernel's subjects into crates
of their own, and leaves the kernel the sessions service alone. The procedures over the sessions
and other subjects lie in `caelumora-kernel/src/procedure/`: `template.rs` makes a session of a
template (`Create::from_template`), with the resolution of what the template names; `project.rs`
moves a session into a project (`Move`); `workspace.rs` attaches and detaches a workspace
(`AttachWorkspace`, `DetachWorkspace`). Each is carried out in the kernel (`type Context =
Kernel`) and reaches the agents, the workspaces, the projects and the policies through it.

## Why it matters

As long as the kernel carries them out, it holds a subject that is not its own and is wired with
every service they use. Once they lie apart, the kernel offers them only the steps of the sessions,
and what they use of the other services is declared, not reached through the kernel.

## Considerations

- The design ([work/2026-12-18-service-architecture.md](../work/2026-12-18-service-architecture.md),
  section 7) gives them `caelumora-procedures`. Its "orchestrator" is no type: every procedure
  carries itself out. The type is `Procedures`, what they are carried out in and by: it holds the
  services they declare and the process's one `ProcedureExecutor`, so that they share the table of
  locks with the kernel's, and runs them (`Procedures::run`). Not `ProcedureExecutor`, which is the
  executor of `caelumora-locks` it uses.
- What they take of the sessions is no building block of PATTERNS.md: it locks, finds or records an
  undo, across the session's objects. It is a step several procedures take, a function of
  `session::procedure` as `thread::open` is, which the sub-agents' procedure takes from another
  crate. The steps become `pub` the same way: `establish`, `record_creation`, `lock_if_there`,
  `refused`, `in_session::found`, `participant::take_in` with `Entry`, and `ChannelAt`.
- The template is read by the stores as before (`EntityStores::session_templates`), as a procedure
  may: the templates' service offers its views with the sessions service's client API (692, step 6,
  issue [673](673-the-rest-routes-act-on-running-loops.md)).
- The kernel's unit tests cannot link the new crate. Those that move a session or attach a
  workspace only to set a case up do it by the session's controller; the security suite and the
  tests of other crates take the helpers of the world from `caelumora-procedures`.

## Done when

- `caelumora-procedures` holds the four procedures, registered as the service `procedures`, and
  the REST server and the terminal carry them out by `Procedures`.
- The kernel holds no procedure that calls another service directly.
- CRATES.md, ARCHITECTURE.md, PLUGINS.md and GLOSSARY.md say where they lie.

## History

- 2026-12-25 — Opened as the orchestrator's step of
  [696](696-the-subjects-into-crates-of-their-own.md), after the workspaces'
  ([726](726-the-workspaces-into-a-service-of-their-own.md)), as the maintainer decided: the type is
  `Procedures`, and the steps of the sessions are `pub` as `thread::open` is.
- **2026-12-25** — Done in two steps, with two refactorings between them:
  - the steps of the sessions the procedures take are `pub` (`establish`, `record_creation`,
    `lock_if_there`, `refused`, `found` with `SessionAt`, `participant::take_in` by the channel's
    id with `Entry`); `ChannelAt` stays the kernel's, as `take_in` finds the channel itself. The
    kernel's tests that moved a session or attached a workspace only to set a case up do it by the
    session's controller (`lay_in`, `hold_workspace`);
  - between them: the loop of a session requires that every channel of it runs
    (`require_channels_running`), and a kernel of a test provides itself and takes a plugin of the
    platform beside its stores;
  - the four procedures lie in `caelumora-procedures`, carried out by `Procedures`, which the
    service `procedures` (`ProceduresPlugin`) makes of the kernel, the agents, the workspaces, the
    projects, the policies, the stores and the process's executor and provides to the frontends;
    the REST server and the terminal carry them out by it. A test reaches it as a program does, by
    the wiring: the plugin `TestProcedures` of its kernel hands out what its service made, as the
    test kernel captures the kernel; the world of the kernel is never opened. The two tests of a
    lock's proof alone, which test the kernel's steps, stay in the kernel.
