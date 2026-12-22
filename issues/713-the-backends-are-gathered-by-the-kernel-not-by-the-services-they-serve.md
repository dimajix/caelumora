# 713 — The backends are gathered by the kernel, not by the services they serve

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The kernel gathers the backends of every plugin (`Backends`, `Plugin::backends`), so that the stores cannot register themselves, a plugin that brings a backend of the stores links the kernel, and the stores are opened with whatever policies their opener chooses.

## The problem

Issue [696](696-the-subjects-into-crates-of-their-own.md) has the stores take their registration
into `caelumora-store` once the backends the plugins bring are no longer gathered by the kernel,
and has their service hold the policies before a second service uses them. Today:

- `Backends` lies in `caelumora-kernel`, gathered from the kernel's `Plugin::backends` by
  `KernelPlugin`, and its `built_in` names the kernel's kinds of backend (the local storages, the
  users' backends, the secrets', the stores' memory). `secrets`, `stores`, `locks` and `kernel`
  make theirs of the one gathered.
- `caelumora-store-json`, `-home` and `-postgres` link the kernel for `Backends`, `Plugin` and
  `KernelBuilder` alone; so do the plugins of the models and of the terminal.
- The microkernel gathers nothing that many plugins bring: it wires one provider per interface.
- Whoever has a `Persistence` opens a store with policies of its choice
  (`Persistence::entity_store(&policies)`, `EntityStores::open(&persistence, &policies)`).
- `Params`, `NoParams` and `RegisteredTwice` lie in `caelumora-api`, the interface of the agent
  side, and `TypeMap` in the domain, which does not use it; all are generic.

## Why it matters

As long as the kernel gathers the backends, no service of the platform can be served by a plugin's
backend without the kernel: the stores, then the secrets, whose vaults are backends too, then the
users, the storages and the models.

## Considerations

Decided with the maintainer on 2026-12-22:

- **The services gather their backends by the microkernel's `ServiceDecl::needs`**, the extension
  point of the design (section 3, 7): a plugin that brings backends registers a service providing
  their factories (`dyn BackendFactories<T>`), the service served by `T` gathers them
  (`Wiring::all`), handed to it alone. Rejected: the program building one `Backends` for a service
  `backends` that every service of the platform reaches, which no service owns.
- **The generic machinery is a crate of its own, `caelumora-factory`**, linking nothing of the
  workspace: `Params`, `NoParams`, `RegisteredTwice`, `TypeMap`, `TypeKey`, `Backends<T>`,
  `BackendFactories<T>` and a factory's error. Rejected: `caelumora-api`, the domain-specific
  interface of the agent side; the microkernel, which every library of the agent side would then
  link for `Params`, and with it the wiring of the platform.
- **Named after the factory, not "kinds"**, of which the code has many: the components keep
  `ComponentKind`, the declaration of a kind, `ComponentKinds` and `ComponentFactory`; their
  generic part follows with step 7 of epic 692.
- **A plugin's backends share their state** as today: one service of a plugin makes it once and
  provides the factories of every service it serves, as `home` the stores' and the leases'
  (`SessionLocks`).
- **The stores' service holds the policies**: `Persistence` is made with them and opens each
  store by them, no new type.

The steps and the interfaces are in the plan, `work/2026-12-22-stores.md`.

## Done when

- `caelumora-store` registers the service `stores` by a plugin of its own, holding the policies.
- No crate of a backend links the kernel for registering it, and the kernel's `Plugin::backends`
  is gone.
- CRATES.md, PLUGINS.md, STORAGE.md and CONFIGURATION.md say how a backend reaches its service.

## History

- **2026-12-22** — Opened as the stores' step of
  [696](696-the-subjects-into-crates-of-their-own.md), with what the maintainer decided on the way
  the backends reach their services, the crate of the generic machinery and its name.
- **2026-12-22** — Decided with the maintainer as the work began: `BackendConfig` lies in
  `caelumora-factory`, which the domain links and re-exports it from; a plugin of the kernel
  declares through the service `kernel` what it uses and needs (`Plugin::wired`) and is handed the
  kernel's wiring as it registers, until the components move with step 7 of epic 692. Then, on
  step 2: `Params` says what a valid value is, the component kind what it means, so the remote
  sides a component's parameters name leave `Params` for the kind (`ComponentKind::reaches`),
  and `Params` links nothing of the domain.
- **2026-12-22** — Step 1 done: the microkernel gathers an extension point for its holder
  (`ServiceDecl::needs`, `Wiring::all`, `NotTheHolder`, `Unneeded`).
- **2026-12-22** — Step 2 done: `caelumora-factory`. Decided on step 3: the backends answer a
  `BackendError` of their own, which names the backend, and `ComponentError::Backend` goes.
- **2026-12-22** — Step 3 done: the backends of a service are the factory's (`Backends<T>`,
  `NamedBackends`), the kernel's `Backends` gone.
- **2026-12-22** — Step 4 done: the plugins that bring backends alone are plugins of the
  microkernel, each a service providing its `BackendFactories`, which the service they serve
  gathers after its own; `Plugin::backends` and `Backends::built_in` gone. Decided on the way:
  `TestKernel` owns its parts and builds the service `kernel` through a microkernel, beside the
  plugins of the platform a test names (`platform`). A plugin of the kernel reaches the backends of
  its service through `KernelBuilder::make_named` alone, which gathers those it declared in
  `wired`; it is not handed the kernel's wiring.
- **2026-12-22** — Step 5 done: `caelumora-store` registers the service `stores` by a plugin of its
  own (`StorePlugin`), and `Persistence` is made with the policies, by which it checks every store
  it opens; the kernel checks by the policies of its stores. Decided on the way: a test writes what
  it needs before it runs what it tests through the stores the kernel checks by, in the name of the
  system, not through stores of the same backends opened by other policies; `TestKernel` has the
  policies in its `store` and binds the `memberships` they read, as a program's kernel does. Next,
  each a step of its own: `MicrokernelBuilder::with_platform` takes the plugins of the platform,
  `Reach::SERVICES` and `ServiceDecl::given`/`offers` take the place of what each plugin spells
  out, and `KernelBuilder::new` takes its services from the wiring.
- **2026-12-22** — `MicrokernelBuilder::with_platform` takes the plugins of the platform, owned
  (`Arc<dyn Plugin>`), and `platform` with the builder's lifetime goes.
- **2026-12-22** — `Reach::SERVICES` and `ServiceDecl::given`/`offers` take the place of what each
  plugin spelt out: a service that only hands over values made as it registers, such as a plugin's
  `BackendFactories`, is declared by `given` and `offers`. The names of the services are constants
  of their crates, `pub` where another crate names them (`STORES`); a plugin that brings backends
  alone names its service by its own name.
- **2026-12-22** — `KernelBuilder::new` takes the configuration and the wiring, and takes its
  services from the wiring; `kernel_builder`, which handed them to it one by one, goes.
- **2026-12-22** — Done: the stores register themselves in `caelumora-store`, holding the
  policies; no crate of a backend links the kernel to register it (`caelumora-store-home` and
  `caelumora-open-terminal` link it for the traits of the kernel's storages they implement), and
  `Plugin::backends` is gone.
