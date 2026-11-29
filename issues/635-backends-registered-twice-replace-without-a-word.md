# 635 — A backend registered twice replaces the first without a word

**Status:** open
**Type:** bug
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `Backends::register` replaces a factory registered before under the same type, so that a plugin can replace the kernel's `local` storage or `memory` store unnoticed, while every other registry refuses a second registration - in one of three different ways.

## The problem

`Backends::register` (`caelumora-kernel/src/backend.rs:158-174`) inserts the factory "in place of
one registered before". Issue [521](521-a-registration-made-again-replaces-the-first.md)
decided that a kind registered twice must not replace the first silently, since the order of
registration must not decide what a program is built of; the backends were left out.

The other registries refuse, but each its own way: a deferred error (`ComponentRegistry::add`,
`single_of`, `registered_twice`), an immediate `bail!` (`KernelBuilder::offer`,
`Extensions::insert`/`commits`, `Sections::claim_value`, `seed_section`, `AgentKinds::register`).
Four `Backends::make_*` methods (`backend.rs:183, 206, 227, 248`) differ only by the shape of the
configuration they walk.

## Why it matters

A plugin that brings a backend of a type the kernel has already replaces the kernel's without
anyone noticing, against 521's reasoning.

## Considerations

- **One small generic registration** - insert once, keep the `Origin`, an error naming both
  registrants - used by components, singles, services, extensions, committers, sections, seed
  sections, agent kinds and backends.
- One `Backends::make` over `(name, &BackendConfig)` pairs, the callers building the pairs.
- Smaller: only `Backends::register` refuses a second factory, the rest stays.

## Done when

- A second registration of a backend's type is refused, naming both registrants, and every
  registry refuses a second registration the same way.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T10).
