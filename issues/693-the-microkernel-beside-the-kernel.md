# 693 — The microkernel with its first services

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The microkernel that every later step of epic 692 moves code under exists only in its prototype, so no subject can leave the kernel by the pattern the design decided, and the programs compose the kernel by the `KernelBuilder` alone.

## The problem

The wiring of today's kernel is spread over `KernelBuilder`, `Services`, `ComponentRegistry` and
`registration.rs`; a frontend is handed the kernel and reaches what it likes of it. The design of
epic 692 (sections 3, 6 and 11) builds the microkernel the prototype validated as a crate of its
own, `caelumora-microkernel`, with the first services it wires: the first move of step 5. Its plan
is [the plan of the first move](../work/2026-12-18-service-architecture-first-move.md).

## Why it matters

Every later move of epic 692 makes code a service of the microkernel; without it, each would
invent its wiring again.

## Considerations

- Step 2, the microkernel beside a kernel built before it and registered as built, would check
  nothing - one service, one frontend, no use between them -, so it is folded into the first move
  (decided 2026-12-19), after steps 3 and 4.
- Three services: the policies, the event bus moved whole into `caelumora-events`, made of them,
  and the kernel (its service, registered by `KernelPlugin` in `caelumora-kernel`), made of both.
  The service of the policies is registered by `KernelPlugin` beside the kernel, until the groups
  leave the kernel (decided 2026-12-19).
- Made, then opened (decided 2026-12-19): wiring is synchronous; what opens - the kernel's stores
  (`Persistence::open`, issue 447), its seed - is opened after every service is made, in the order
  of the build (`Opens`, `WiredMicrokernel::open`); `build` gives the `WiredMicrokernel`, which
  only opens, and opening gives the `Microkernel`, which alone builds frontends.
- The interface is the design's section 3, cut to what the move calls (the plan, section 3), with
  uses, the order of the build and the refusal of a cycle; the agent side, the sections of the
  configuration, the extension points and the containers come with the steps that call them.
- The configuration is handed by the program to the plugins' constructors; `check-reach.sh` does
  not come yet - `caelumora-events` among the plugins of `scripts/crates.sh`, and the microkernel
  links no crate of Caelumora (`library-deps.sh`).

## Done when

- `caelumora-microkernel` exists with its tests, the bus is in `caelumora-events`, and the
  policies, the bus and the kernel are services wired by it, made, then opened.
- Each program lists its plugins with the microkernel by one function, which its `kernel_of` and
  its tests share; the tests differ only in how their `KernelPlugin` is made.
- No behaviour changes: every test of the workspace passes with its assertions unchanged, and both
  programs start as before.

## History

- **2026-12-18** — Opened as step 2 of epic 692.
- **2026-12-19** — The maintainer decided the six questions of its plan: step 2 folded into the
  first move of step 5, the event bus first; two phases, made, then opened (`Opens`); the kernel's
  plugin in `caelumora-kernel`; one function per program shared with its tests; the configuration
  not yet through the microkernel; `check-reach.sh` not yet. The first move brings three services,
  since the bus is made of the policies. Its title, its description and the name of its plan
  ([work/2026-12-18-service-architecture-first-move.md](../work/2026-12-18-service-architecture-first-move.md))
  are aligned with them.
- **2026-12-19** — Question 7 of the plan decided: the service `policies` is registered by
  `KernelPlugin` beside the kernel, since `caelumora-security` cannot make the `StoreMemberships`
  (`caelumora-store` links it); a deliberate exception to "two subjects, two crates", until the
  groups leave the kernel. The design states what becomes of `KernelPlugin`: it registers one
  service fewer with each move, and once the last has moved it is the sessions service's plugin.
  Question 8, whether `Microkernel::open` guards the order of the start, is open.
- **2026-12-19** — Question 8 of the plan decided: the order of the start is a type. `build` gives
  a `WiredMicrokernel`, which has nothing but `open`, and opening gives the `Microkernel`, which
  alone builds frontends: the running result bears the name. All questions of the plan are
  decided. The move is committed in two: the bus into its crate first, without a change of
  behaviour, then the kernel through the microkernel, which comes with its first user.
