# 722 — The projects into a service of their own

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The projects - their manager, controllers, specs and errors - lie in the kernel, whose builder makes their lifecycle with the group of their members and the registry of their controllers, so that the projects are no service and a second service that needs them reaches them through the kernel.

## The problem

Issue [696](696-the-subjects-into-crates-of-their-own.md) moves the kernel's subjects into crates
of their own; the projects come after the platform's agents
([721](721-the-agents-into-a-service-of-their-own.md)). Today the module `project` of the kernel
(`caelumora-kernel/src/project/`) holds:

- the `ProjectManager`, which makes shared projects and hands out their controllers, the
  `ProjectController`, `ProjectSpec` and `ProjectError`;
- `OwnProject`, a session's own project, which the lifecycle of sessions keeps as its dependent
  part;
- the procedures of a project (`project::procedure`), which delete, restore, purge and lift a
  project with the sessions in it and what lies in its scope;
- the `ProjectView`, a node of the kernel's views.

The `KernelBuilder` makes the lifecycle of projects with the group of their members as its
dependent part (`ParticipantGroups`, provided by the service `groups`) and the registry of their
controllers as its dependent, and hands it to the manager and to `OwnProject`. The procedures reach
the lifecycle through a module function of the manager (`manager::lifecycle`).

`ProjectError` is the error of the manager, the controllers and the procedures alike. It converts
what the executor of procedures answers by way of the session's error (`SessionError`), which is
the kernel's.

## Why it matters

As long as the kernel makes the projects' lifecycle, the projects are no service, and a second
service that needs them reaches them through the kernel.

## Considerations

- The pattern is the groups' ([717](717-the-groups-into-a-service-of-their-own.md)) and the
  agents' (721): a crate of the subject, whose plugin of the microkernel registers the service,
  which makes the lifecycle and the manager over it; the kernel is handed both by the wiring and
  offers the manager to its frontends and plugins as before.
- Unlike the agents' lifecycle, the projects' has no dependent the kernel or its plugins add, and
  guards no holder: what it is made of the service is handed by the wiring already.
- The procedures of a project lock and change sessions: they are procedures over several subjects
  and stay in the kernel, as does `OwnProject`, the sessions' dependent part, whose methods make
  and discard projects in the system's name. Neither may reach a frontend or a plugin.
- The `ProjectView` stays with the kernel's views until the views are cut with the client API
  (692, step 6), as the `AgentView` did.
- `ProjectError` is the project's error of its public interface, which the REST server maps; how
  it converts what the executor answers without the session's error is the plan's question.
- The holders of scopes keep reading the projects' store (`StoredHolders<Project>`), until the
  sessions' step hands the composition that answers them the holders of each kind (696).

## Done when

- `caelumora-projects` registers the service of the projects by a plugin of its own, and the
  kernel's module `project` holds only what the kernel's procedures and sessions need of projects.
- The kernel's builder makes no lifecycle of projects and no `ProjectManager`.
- CRATES.md, ARCHITECTURE.md and PLUGINS.md say where the projects lie.

## History

- **2026-12-23** — Opened as the projects' step of
  [696](696-the-subjects-into-crates-of-their-own.md), after the platform's agents' (721).
