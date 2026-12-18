# 697 — One container for services and components

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** Services and an owner's components are resolved by two engines - the microkernel's wiring and the `ComponentRegistry` with its graph -, which declare and resolve alike but are built twice.

## The problem

The prototype showed that one engine carries both lifetimes: the same nodes, the same lookup with
the reach, the same refusal of cycles (the design of epic 692, sections 6 and 10, question 4). Step
7 moves the `ComponentRegistry` into the microkernel's engine, with the singles and fail policies it
has still to carry.

## Why it matters

Two engines that do the same are two ways of doing one thing.

## Considerations

- The `ComponentRegistry` carries what the prototype's engine does not yet: the singles of an
  owner and the fail policies of a kind (the design's section 6); they move with it, not before.
- A library's component kinds register as a plugin of the agent side registers (section 4); their
  `uses` are checked by reach (issue 296, as section 9 reopens it).
- Done last: until then the two engines are the deliberate second way of the time of the steps.

## Done when

- An owner's container is built by the microkernel's engine, singles and fail policies included,
  and the `ComponentRegistry`'s graph is gone.

## History

- **2026-12-18** — Opened as step 7 of epic 692.
