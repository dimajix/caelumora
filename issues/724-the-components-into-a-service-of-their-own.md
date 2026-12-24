# 724 — The components into a service of their own

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The machinery of components - the declarations of kinds, the registry, the graph of a container, and the builder that resolves a configuration in someone's name - lies in the kernel and the API, the declarations bound to the domain by the remote sides they name, so that neither the generic part stands without the domain nor the builder is a service.

## The problem

Issue [696](696-the-subjects-into-crates-of-their-own.md) moves the kernel's subjects into crates
of their own; the components come after the templates
([723](723-the-templates-into-a-service-of-their-own.md)). Today:

- A kind is declared by `caelumora_api::component::ComponentKind`, whose parameters name the remote
  sides they reach as the domain's `RemoteEndpoint` (`reaches`, `endpoints_of`), and whose errors
  carry the domain's (`ComponentError::Secret`, `Prompt`, `Bundle`). The configurations
  (`ComponentConfig`, `ComponentDescriptor`) lie in the domain.
- The kernel's `component` module holds the registry of kinds (`ComponentRegistry`), the graph of a
  container (`container`), the environment of a build (`BuildContext`) and the `ComponentBuilder`.
  The registry and the graph compute from declarations alone; the builder resolves a
  configuration's `ref`s to the component bundles and asks whether its credentials may be used,
  in the name of its writer or its owner (issues 310, 321).
- The `KernelBuilder` makes the registry with the kinds of the sessions (`built_in`), which the
  kernel's plugins and libraries add theirs to; `build` makes the builder of it, and the
  lifecycle of the bundles among the kinds held in scopes (`held_kinds`).

## Why it matters

What computes from declarations alone is bound to the domain and the kernel, and what asks in
someone's name, a trust boundary, is no service the others are wired with.

## Considerations

Decided with the maintainer on 2026-12-24:

- **The engine goes to `caelumora-factory`**, not into the microkernel: the declarations of kinds,
  the registry without the kinds of the sessions, the graph, and the configurations. The libraries
  of the agent side link only the declarations, through the API, and would otherwise link the crate
  that wires the platform. Issue [697](697-one-container-for-services-and-components.md) then puts
  the microkernel's wiring on this engine, and the microkernel links the factory.
- **The remote sides become a derivation by type.** Only the builder reads them, before anything
  is built: as a configuration is written, in the writer's name, and as it is built, in its
  owner's; a component's use asks on its own (`bearer_token`). A kind declares what values of a
  type its parameters hold (`ComponentKind::extracts`), and the builder asks for those of
  `RemoteEndpoint` (`extracted`); the factory knows only the type. The kind declares it, as issue
  [713](713-the-backends-are-gathered-by-the-kernel-not-by-the-services-they-serve.md) decided,
  and no name is a convention.
- **`ComponentError` carries the domain's errors as a generic source**, which the domain converts
  into, so that it can lie in the factory; its callers find them by the chain of causes.
- **The builder is the service `components`** of `caelumora-components` (`ComponentsPlugin`): it
  asks in someone's name, with the bundles' store and the `SecretManager`, and provides the
  `ComponentBuilder` and the lifecycle of the bundles. The kinds are its configuration: until the
  kernel's plugins and libraries are plugins of the microkernel, which then offer them as an
  extension point, it binds the registry from the kernel (`Binding`), as the agents bind their
  dependents (issue [721](721-the-agents-into-a-service-of-their-own.md)). The microkernel carries
  a second binding to the kernel: a binding is one per interface and orders no service.
- The kinds of the sessions (`built_in`) and the `Acting` of the kernel stay in the kernel; the
  reach of components is 697's.
- Each step changes no behaviour.

## Done when

- `caelumora-factory` holds the declarations of kinds, the registry, the graph and the
  configurations, and the API and the domain re-export them.
- A kind declares the remote sides of its parameters by `extracts`, and the builder alone names
  `RemoteEndpoint`.
- `caelumora-components` registers the service `components`, which provides the
  `ComponentBuilder` and the lifecycle of the bundles; the kernel's builder makes neither.
- CRATES.md, ARCHITECTURE.md, COMPONENTS.md and PLUGINS.md say where the components lie; 697 and
  the design are aligned.

## History

- **2026-12-24** — Opened as the components' step of
  [696](696-the-subjects-into-crates-of-their-own.md), after the templates' (723), with the
  decisions of *Considerations*.
- **2026-12-24** — Beyond *Considerations*, decided with the maintainer as the steps went: the
  planning of a configuration goes to the factory as well (`Plan`), the bundles a `ref` names given
  by a trait (`Bundles`, `bundle_for`) that the builder implements over their store
  (`StoredBundles`), and a bundle that includes a `ref` is refused by the plan, whatever keeps the
  bundles. The `BuildContext` is a name and services and moves with the builder; the kernel makes
  one in an actor's name with the `Acting` among its services (`Acting::build_context`).
  `component_unavailable` moves with the builder, `component_message` stays in the API. Who calls
  whom is drawn in `work/2026-12-24-components-service.md`.
- **2026-12-24** — Done in six steps:
  - a kind extracts the values of a type its parameters hold (`extracts`, `extracted`), and the
    builder alone names `RemoteEndpoint`;
  - `ComponentError` carries the domain's errors as a source (`Failed`, `Bundle { cause }`);
  - the declarations, the registry, the graph and the configurations lie in `caelumora-factory`
    (`component`), with `Origin` and `Registrations` (`registration`), and the API, the domain and
    the kernel re-export them;
  - a configuration is planned in the factory (`Plan`), and the graph builds a plan;
  - the builder is the service `components` of `caelumora-components` (`ComponentsPlugin`), which
    binds the registry the kernel provides and provides the `ComponentBuilder` and the lifecycle of
    the bundles; the kernel's builder makes neither;
  - the documents name the crates, and 697 and the design say where the engine lies.
