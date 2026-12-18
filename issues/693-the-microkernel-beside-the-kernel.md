# 693 — The microkernel beside the kernel

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The microkernel that every later step of epic 692 moves code under exists only in its prototype, so no subject can leave the kernel by the pattern the design decided, and the programs compose the kernel by the `KernelBuilder` alone.

## The problem

The wiring of today's kernel is spread over `KernelBuilder`, `Services`, `ComponentRegistry` and
`registration.rs`; a frontend is handed the kernel and reaches what it likes of it. Step 2 of the
design of epic 692 (sections 3, 6 and 11) builds the microkernel the prototype validated as a crate
of its own, `caelumora-microkernel`, and registers the current kernel with it as one service. Its
plan, with six questions for the maintainer, is the
[plan of step 2](../work/2026-12-18-service-architecture-step-2.md).

## Why it matters

Every later step of epic 692 moves code into a service of the microkernel; without it, each
would invent its wiring again.

## Considerations

- The interface is the design's section 3, cut to what step 2 calls (the plan, section 3): the
  platform's circle with the roles `Service` and `Frontend`, `Reach::of`, `Plugin` and
  `PluginBuilder::service`, `ServiceDecl` without uses, `Provided`, `Wiring`, `MicrokernelBuilder`,
  `FrontendDecl` and `Microkernel::frontend`. The uses between services, the agent side, the
  sections of the configuration and the containers come with the steps that call them.
- The kernel is built and seeded as today, before the microkernel, and registered as built by
  `KernelPlugin` (the plan's question 2 C); the programs (`caelumora-app`, `caelumora-tui`) take it
  back through a frontend they declare. No change of behaviour, and no reach holds after it that did
  not hold before.

## Done when

- `caelumora-microkernel` exists with its tests, the kernel is one service of it, and the
  programs are built through it - whether by one function the tests of `caelumora-app` share is
  the plan's question 4, still open.
- No behaviour changes: every test of the workspace passes, and both programs start as before.

## History

- **2026-12-18** — Opened as step 2 of epic 692.
