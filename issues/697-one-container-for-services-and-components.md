# 697 — One container for services and components

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** Services and an owner's components are resolved by two engines - the microkernel's wiring and the `ComponentRegistry` with its graph -, which declare and resolve alike but are built twice.

## The problem

The prototype showed that one engine carries both lifetimes: the same nodes, the same lookup with
the reach, the same refusal of cycles (the design of epic 692, sections 6 and 10, question 4). Since
issue 724 the components' engine lies in `caelumora-factory`: the declarations of kinds, the
`ComponentRegistry` with the singles and fail policies, the plan of a configuration (`Plan`) and its
graph (`Graph`), beneath the microkernel and the agent side alike; the service `components` builds
an owner's container on it. Step 7 puts the microkernel's wiring on this engine, and the microkernel
links the factory (decided in 724).

## Why it matters

Two engines that do the same are two ways of doing one thing.

## Considerations

- The `ComponentRegistry` carries what the prototype's engine does not yet: the singles of an
  owner and the fail policies of a kind (the design's section 6); the wiring put on the factory's
  engine keeps them.
- A library's component kinds register as a plugin of the agent side registers (section 4); their
  `uses` are checked by reach (issue 296, as section 9 reopens it).
- Done last: until then the two engines are the deliberate second way of the time of the steps.
- The epic's consolidation (692, 2026-12-24) makes the two one mechanism on the factory's engine
  where they differ only in it, keeping the services' and the components' lifetime and trust apart.

## Done when

- An owner's container is built by the microkernel's engine, singles and fail policies included,
  and the `ComponentRegistry`'s graph is gone.
- The service `components` collects the component kinds and provides their registry, which nothing
  binds; the kernel brings its own kinds as a plugin brings its kinds.

## History

- **2026-12-18** — Opened as step 7 of epic 692.
- **2026-12-24** — Issue 724 moved the components' engine into `caelumora-factory` and its builder
  into the service `components`, and decided that the microkernel's wiring is put on the factory's
  engine; the problem and the considerations say so. *Done when* still names the microkernel's
  engine, which the maintainer decides on as the step begins.
- **2026-12-25** — Issue [725](725-the-words-of-the-cut.md) brings forward the microkernel's link to
  the factory, with the `Registrar` the microkernel derives from a provider's trust: this step
  finds both.
- **2026-12-25** — Takes from [727](727-the-kernels-plugins-into-plugins-of-the-microkernel.md) the
  collection of the component kinds by the service `components`, decided with the maintainer: the
  kernel collects them and `components` binds the registry until then. Moving it needs the kernel's
  own kinds made outside it, which become fewer as the subjects of
  [696](696-the-subjects-into-crates-of-their-own.md) leave with their kinds; the configuration's
  `component_defaults`; and a test's kinds and fallback model registered after the plugins'.
  *Done when* says so.
- **2026-12-25** — From step 1b of [725](725-the-words-of-the-cut.md), where `Backends` takes its
  owner as it is made (`Backends::new(owner)`), since each service owns its own backends: when the
  service `components` collects the kinds, the registry takes its owner as `Backends` does, the
  plugin of `components`, in place of beginning with the kernel. That also ends the fixed return of
  `register_as_test` to the kernel.
