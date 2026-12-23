# 721 — The agents into a service of their own

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The agents as entities - their manager, controllers, the personalities as running agents answer by them, their specs and errors - lie in the kernel, whose builder makes their lifecycle once its plugins have registered, with their dependents and the guard of their scopes, so that the agents are no service and the kernel's `pub(crate)` reaches into them.

## The problem

Issue [696](696-the-subjects-into-crates-of-their-own.md) moves the kernel's subjects into crates
of their own; the platform's agents come after the groups, in the crate `caelumora-agents`, which
issue [720](720-the-agents-logic-cut-by-its-kinds-of-agent.md) freed. Today:

- The module `agent` of the kernel (`caelumora-kernel/src/agent/`) holds the `AgentManager`, the
  `AgentController`, the `LivePersonality`, `AgentSpec`, `AgentError` and the `AgentView`. All but
  the view use nothing of the kernel's but the holders of its scopes (`scoped::scope_holders`) and,
  in their tests, the `TestKernel`; the view is a node of the kernel's views (`session::view`).
- The `KernelBuilder` makes the lifecycle of agents in `build`, after the plugins registered: with
  the state store and the dependents the plugins add (`KernelBuilder::dependent::<Agent>`, memory
  and notes), guarded by the holders of the kernel's scopes. It hands the lifecycle to the
  manager and, as a held kind, to the scoped entities, which purge what lies in a scope with it.
- The personalities' lifecycle is made among the kinds only the seed makes (`held_kinds`).

## Why it matters

As long as the kernel makes the agents' lifecycle, the agents are no service, and a second service
that needs them reaches them through the kernel.

## Considerations

- The pattern is the groups' ([717](717-the-groups-into-a-service-of-their-own.md)): a crate of
  the subject, whose plugin of the microkernel registers the service, which provides its manager;
  the kernel is handed it by the wiring and offers it to its plugins as before.
- What the lifecycle is made of is the kernel's until later steps: the state store and its
  plugins' dependents, and the holders of its scopes. How they reach a service made before the
  kernel is the plan's question; a binding (`Binding`, 717) holds one value and is bound once its
  provider is made. A purge while what lies behind an agent cannot be reached must not leave it
  behind.
- The `AgentView` is a node of the kernel's views: it stays with them until the views are cut with
  the client API (692, step 6), as the `GroupView` did.
- The kinds of agent (`AgentKinds`) and the `AgentBuilder` stay with the channel: that they become
  the kinds of actors is the persons' step (design of 692, section 8), not this one.
- The seed writes personalities into their store directly; it stays so until the seed's step.

## Done when

- `caelumora-agents` registers the service of the agents by a plugin of its own, and the kernel has
  no module `agent` but what stays with its views.
- The kernel's builder makes no lifecycle of agents and no `AgentManager`.
- CRATES.md, ARCHITECTURE.md and PLUGINS.md say where the agents lie.

## History

- **2026-12-23** — Opened as the platform's agents' step of
  [696](696-the-subjects-into-crates-of-their-own.md), after the groups' and the cut of the agent
  side by its kinds of agent (720).
- **2026-12-23** — The maintainer decided the cut: the service makes the lifecycle of agents and
  hands it to the manager, as the groups' service does, and provides it and that of personalities to
  the services alone, so that no frontend or plugin reaches a lifecycle through the manager.
- **2026-12-23** — The maintainer decided that a binding bound to nothing is answered by the crate
  of its interface, as the memberships are by `caelumora-security`: `caelumora-entity` implements
  the dependents and the holders of scopes for their bindings.
- **2026-12-23** — Done in three steps: dependents in a row are one dependent (`caelumora-entity`);
  the agents are the service `agents` of `caelumora-agents` (`AgentsPlugin`), which provides the
  `AgentManager` and the lifecycles of agents and personalities, and binds the dependents of agents
  and the holders of scopes the kernel provides once its plugins registered; the documents name the
  crate. The `AgentView` stays with the kernel's views.
