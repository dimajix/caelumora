# 635 — A backend registered twice replaces the first without a word

**Status:** done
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

## Decided

With the maintainer on 2026-11-29: **one registration, refused at once, everywhere.**

- `Registrations<K, V>` (`caelumora-kernel`) keeps what is registered of one sort, each under its
  key once, with its `Origin`; a second registration under a key that is taken is refused and the
  first kept. Every registry uses it: component kinds, singles, services, extensions, committers,
  the sections of the configuration and of the seed, kinds of agent, backends.
- The refusal is `RegisteredTwice`, naming what was registered and both registrants. It lies in
  `caelumora-api`, since a library registers its component kinds through `ComponentKinds` there;
  `Origin` stays the kernel's.
- Every registration answers it at once: `ComponentRegistry::register`, `register_async` and
  `single`, `ComponentKinds` and `LibraryComponents` among them, and `Plugin::backends`. The
  deferred refusal of the component registry (`registered_once`) goes. Deferring it only for the
  component kinds - because their registration answers nothing at about 125 places - was weighed
  and rejected: it gives a user nothing, and leaves one rule with two moments.
- Not part of it: one `Backends::make` instead of four, and the kinds of entities and the
  namespaces of the texts, which refuse in ways of their own in `caelumora-store` and the domain.

Steps: (1) `Registrations` and `RegisteredTwice`, used by every registry but the backends; (2) the
backends refuse a second factory.

## Done when

- A second registration of a backend's type is refused, naming both registrants, and every
  registry refuses a second registration the same way.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T10).
- **2026-11-29** — Decided with the maintainer (see *Decided*). Step 1: `Registrations` and
  `RegisteredTwice`, used by the component kinds and singles, the services, the extensions and
  committers, the sections of the configuration and of the seed and the kinds of agent; each
  refuses a second registration at once. `ComponentRegistry::registered_once` is gone, and with it
  `KernelBuilder::provide_of_library` and the list of the libraries' services, which the origin of
  a service now tells.
- **2026-11-29** — Step 2, done: the backends of each service are a `Registrations` too, and
  `Backends::register` refuses a factory of a type registered for its service already, naming
  the kernel or the plugin that registered it first; `Plugin::backends`, `Backends::built_in` and
  `with_plugins` answer `RegisteredTwice`.
