# Step 2 of the service architecture - the microkernel beside the kernel: plan

The plan of step 2 of [the design](2026-12-18-service-architecture.md) (section 11): the
microkernel in a crate of its own, the current kernel registered with it as one service, the
programs built through it, and no change of behaviour. Written against `main` at `e9d0ae29`, after
issue 690. Nothing of it is built yet; the questions at the end are the maintainer's.

## 1. What the step is for

The step brings in the one new concept of the design, the microkernel, before anything moves under
it. What it holds, under question 2 C: the crate, with its tests and the workspace's lints and
rules; a plugin of the kernel, which registers the kernel the program has built as one service;
and the programs, which build the kernel as today, hand it to that plugin, build the microkernel
and take the same kernel back through a frontend they declare. The programs still build the kernel
themselves, so no reach holds after it that did not hold before: what step 2 gives is the
composition in the programs that step 5 extends, a service at a time, and the crate reviewed
before anything moves under it. It changes no behaviour: the kernel is built as today, from the
same configuration, with the same plugins and libraries, and what the programs do with it stays.

It is a refactoring that prepares, a step of its own (AGENTS.md, *Restructure, then extend*): its
users are the programs and the kernel's plugin, and it gains its others in step 5.

## 2. The pattern

*   **The microkernel itself follows no entry of PATTERNS.md.** It is the architecture question
    of epic 692, decided with the design (sections 3 and 6); step 2 adds its entry to PATTERNS.md,
    under *Code*, beside *Services are held*:

    > **Wired by the microkernel.** A service declares the interfaces it provides, each with its
    > reach, and those it uses; the microkernel builds it of what it declared, and refuses a use
    > that was not declared or that its reach does not admit. A frontend is built the same way.
    > **Not:** a service fetched from another past the wiring; a reach checked by convention. The
    > kernel's services are not wired so yet (issue 692).
    > [ARCHITECTURE.md](ARCHITECTURE.md), [PLUGINS.md](PLUGINS.md)

*   **Services are held** (PATTERNS.md): `KernelPlugin` holds the built kernel and hands it out
    once, to what declared it, by a `Wiring` that cannot be kept.
*   **The closest existing thing**, for what has no entry: the microkernel's `Plugin` is built as
    `caelumora_kernel::plugin::Plugin` is, by a `register` that is handed a builder; what is
    registered twice is refused naming what and by whom, as `caelumora_api::error::RegisteredTwice`
    does, and takes its fields and message: the prototype's `second` becomes `again`. A difference
    by intent: it is a variant of `WiringError`, not that type, as the microkernel links no crate
    of Caelumora.

The crate is the prototype's `microkernel` (`work/2026-12-18-service-architecture/microkernel/`),
reduced to what step 2 uses. Taken over: the circles and roles with their reach (`reach.rs`), the
graph of services with the refusal of an undeclared use and of an unreachable one (`graph.rs`),
the declaration of services and the plugin (`plugin.rs`), the frontends and the builder
(`microkernel.rs`), and the errors (`error.rs`), each with its tests. Not taken over yet, since
nothing of step 2 calls it (*Nothing without a user*, held alike for every part):

| What | Comes with |
|---|---|
| `ServiceDecl::uses`, the order of the build, `WiringError::Cycle` | the first service that uses another, step 5 (the event bus, which the kernel then uses; question 1) |
| `Reach::circle`, `Reach::and` | the first reach of more than one role or circle, step 5 |
| `Circle::Agent`, `MicrokernelBuilder::agents`, `Role::Component`, the `compile_fail` example of `Reach::of` (a role the circle lacks: every role is the platform's) | the first plugin of the agent side listed with the microkernel: step 5 for a service of the agent side, step 7 for the components |
| `Role::Procedure`, `MicrokernelBuilder::procedures` | the orchestrator or the sub-agents, step 5 |
| `ServiceDecl::needs`, `Wiring::all`, `NotTheHolder` | the first extension point held across services (`Companion`, `ScopedKind<H>`, `Within`), step 5 |
| the sections (`PluginBuilder::section`, the configuration in `MicrokernelBuilder::new`) | the first section that leaves `AppConfig`, step 5 (question 5) |
| `ComponentKind`, `Container`, `OwnerProvided`, `ComponentDescriptor`, `FacetType` | one container, step 7 |

## 3. The interface

The public interface of `caelumora-microkernel` in step 2. It is the design's section 3, cut to its
users; every signature stays as the design has it, so that the later steps add and change nothing
of what is there, but `MicrokernelBuilder::new`, which gains the configuration with the first
section (question 5).

```rust
/// How far code is trusted - what it may link, build and name; the program gives it.
pub enum Circle { Platform }

/// What a client is within its circle.
pub enum Role { Service, Frontend }

/// The clients - each a circle and a role - an interface may be handed to.
impl Reach {
    /// The roles given, within one circle.
    pub const fn of(circle: Circle, roles: &[Role]) -> Reach;
}

/// A crate the program lists, which registers what it brings.
pub trait Plugin {
    /// The name its registrations are told by in messages.
    fn name(&self) -> &'static str;
    /// Registers its services.
    ///
    /// # Errors
    /// What the builder refuses of them.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError>;
}

/// What a plugin registers with: what it registers is a client of the circle and role the program
/// listed the plugin with.
impl PluginBuilder<'_> {
    /// Registers a service: its interfaces with their reach and how it is made.
    ///
    /// # Errors
    /// `RegisteredTwice` if a service of the name is registered already.
    pub fn service(&mut self, service: ServiceDecl) -> Result<(), WiringError>;
}

/// A service as it is declared: its name and its interfaces - not its circle and role.
impl ServiceDecl {
    /// A service of the name, made by the factory.
    pub fn new(
        name: &'static str,
        factory: impl Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync + 'static,
    ) -> ServiceDecl;
    /// Declares an interface it provides, and whom it reaches.
    pub fn provides<I: ?Sized + 'static>(self, reach: Reach) -> ServiceDecl;
}

/// What a factory made: an `Arc` of each interface it provides.
impl Provided {
    /// Nothing provided yet.
    pub fn new() -> Provided;
    /// Adds an interface, as the `Arc` its clients are handed.
    pub fn with<I: ?Sized + Send + Sync + 'static>(self, value: Arc<I>) -> Provided;
}

/// What a factory is handed while it builds: the interfaces it declared, nothing else.
impl Wiring<'_> {
    /// The interface, if it was declared and its reach admits the factory's circle and role.
    ///
    /// # Errors
    /// `Undeclared`, `Missing` or `Unreachable`, naming client and interface.
    pub fn get<I: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<I>, WiringError>;
}

/// The program's composition: the plugins, each with the circle and role it gives them.
impl<'m> MicrokernelBuilder<'m> {
    /// A composition of no plugin yet.
    pub fn new() -> MicrokernelBuilder<'m>;
    /// Lists a plugin of the platform: its services are the platform's `Service`.
    pub fn platform(self, plugin: &'m dyn Plugin) -> MicrokernelBuilder<'m>;
    /// Checks every declaration and builds the services.
    ///
    /// # Errors
    /// What a plugin's `register` returns; `RegisteredTwice` for an interface two services
    /// provide; `NotProvided` for an interface a factory declared and did not make, or what a
    /// factory returns.
    pub fn build(self) -> Result<Microkernel, WiringError>;
}

/// What a frontend uses, and how it is built of it.
impl<F> FrontendDecl<F> {
    /// A frontend of the name, built once by the factory of what it declared.
    pub fn new(
        name: &'static str,
        factory: impl FnOnce(&Wiring<'_>) -> Result<F, WiringError> + 'static,
    ) -> FrontendDecl<F>;
    /// Declares an interface it uses.
    pub fn uses<I: ?Sized + 'static>(self) -> FrontendDecl<F>;
}

impl Microkernel {
    /// Builds a frontend of the interfaces it declared, each of a reach that admits the
    /// platform's `Frontend`.
    ///
    /// # Errors
    /// What `Wiring::get` refuses, or what the factory returns.
    pub fn frontend<F>(&self, decl: FrontendDecl<F>) -> Result<F, WiringError>;
}
```

`WiringError` keeps of the prototype's variants those step 2 can raise: `Unreachable`,
`Undeclared`, `Missing`, `RegisteredTwice`, `NotProvided` and `Failed`. It implements
`std::error::Error` by `thiserror`, as the errors of `caelumora-api` do, so the programs pass it on
by `?` into their `anyhow::Result`. The crate links no crate of Caelumora; of the others only
`thiserror`.

The kernel's plugin, in `caelumora-kernel` (section 4):

```rust
/// The kernel as a plugin of the microkernel: one service, `kernel`, which hands the built kernel
/// to the platform's frontends.
pub struct KernelPlugin { /* the built kernel */ }

impl KernelPlugin {
    /// The plugin of a kernel built and seeded.
    pub fn new(kernel: Arc<Kernel>) -> KernelPlugin;
}

impl caelumora_microkernel::Plugin for KernelPlugin { /* name "kernel", one service */ }
```

## 4. The kernel as one service

**The kernel's plugin.** `caelumora-kernel` gets a plugin of the microkernel, `KernelPlugin`, in
a module of its own (`kernel/microkernel.rs`): it is made of the built kernel by `KernelPlugin::new`
and registers one service, `kernel`, providing `Kernel` with
`Reach::of(Circle::Platform, &[Role::Frontend])`. Its factory hands out the `Arc<Kernel>` it holds.
The kernel is built as today, before the microkernel, by `KernelBuilder::from_config`, `library`
and `build`, and seeded; the factory builds nothing (question 2).

**Today's plugins and libraries stay the kernel's.** They register with the `KernelBuilder` as
today (`plugin`, `library`), told apart by their origin (`Origin::Plugin`, `Origin::Library`), which
already is the circle the design gives them: a plugin of the platform, a plugin of the agent side.
The program lists one plugin with the microkernel, the kernel's; a plugin of today is listed with
it once its subject leaves the kernel:

| Today | Listed with the microkernel | When |
|---|---|---|
| the kernel | `platform(&KernelPlugin::new(kernel))` | step 2 |
| a plugin (`caelumora_kernel::plugin::Plugin`) | `platform`, or `procedures` for the sub-agents | step 5, as its subject is cut |
| a library (`caelumora_api::library::Library`) | `agents` | step 5 for what it provides (`LibraryBuilder::provide`), step 7 for its component kinds |
| the REST server, the terminal | `Microkernel::frontend` | step 2 |

Until then the program composes in two places, the `KernelBuilder` and the `MicrokernelBuilder`: a
second way of composing, which the design accepts for the time of the steps and which the last of
them retires.

**`Services` and the `ComponentRegistry` stay in the kernel.** The services offered to the component
kinds (`Services`, a `TypeMap`, filled by `KernelBuilder::provide` and `offer`), the registry of the
kinds and the check that keeps the libraries to their side (`libraries_keep_to_their_side`) are not
touched. They are the microkernel's container in step 7 ("one container", the design's section 6);
before, a component is built as it is today.

**The programs are built through it.** `caelumora-app` and `caelumora-tui` build the kernel as
today, list its plugin with a `MicrokernelBuilder`, build it, and take the kernel from a frontend
they declare - `rest server` and `terminal` -, each by `FrontendDecl::new(…).uses::<Kernel>()`,
whose factory returns the kernel it is handed: the frontend's `F` is `Arc<Kernel>`. Each program
builds the microkernel inside its `kernel_of`, which returns that kernel, so that the order of the
start in `main` stays: the `SessionFollower`, the authentication, the work under way, the
`AppState` and the routes take the kernel from `kernel_of` as today, each built where it is built
now. In `caelumora-app`, `kernel_of` and the tests' `kernel_over` list the kernel's plugin with the
microkernel by one function (question 4); the terminal's `kernel_of` is run by its test in
`home.rs` as it is.

## 5. The configuration

The sections stay as they are in step 2 (question 5). `AppConfig` is read whole, as today, and
refuses an unknown key at the top and within a section already (`deny_unknown_fields`); the
plugins' and the libraries' sections are claimed through the `KernelBuilder` (`plugins.x`,
`libraries.x`). Passing the tree through the microkernel now would have the kernel claim every key
of `AppConfig` and check nothing that is not checked. The microkernel takes the tree with the first
section that leaves `AppConfig`, in step 5, and `MicrokernelBuilder::new` then gains the parameter
of the design.

## 6. The checks of the crates

`check-reach.sh` does not come in step 2 (question 6). It checks the circles by crates, while the
subjects on both levels (`caelumora-skills`, `-artifacts`, `-memory`, `-notes`) still hold both
sides by features, which only `library-deps.sh` and the pre-commit hook's builds of each side check.
Two checks of the same boundary would be two ways of doing the same. What step 2 adds is one rule:
`caelumora-microkernel` links no crate of Caelumora, checked by `library-deps.sh` as it checks
`caelumora-api` today. `check-reach.sh` takes the place of `library-deps.sh` and of the lists of
`scripts/crates.sh` with the first subject cut into its crates in step 5.

## 7. Files

| File | Change |
|---|---|
| `caelumora-microkernel/Cargo.toml`, `src/lib.rs`, `src/reach.rs`, `src/graph.rs`, `src/plugin.rs`, `src/microkernel.rs`, `src/error.rs` | new: the prototype's crate, cut to section 3, its lints the workspace's (`[lints] workspace = true`) |
| `caelumora-microkernel/tests/` | new: the prototype's tests of wiring, reach and frontends, rewritten over neutral stand-ins (section 8) |
| `Cargo.toml` | the member; `caelumora-microkernel` in `[workspace.dependencies]` |
| `caelumora-kernel/Cargo.toml`, `src/kernel/microkernel.rs`, `src/kernel/mod.rs` | `KernelPlugin`, the kernel's plugin of the microkernel |
| `caelumora-app/Cargo.toml`, `caelumora-tui/Cargo.toml` | the dependency on `caelumora-microkernel` |
| `caelumora-app/src/main.rs`, `caelumora-tui/src/main.rs` | the microkernel built by the function the tests share, the kernel taken from the frontend |
| `scripts/library-deps.sh` | the microkernel links no crate of Caelumora |
| `docs/CRATES.md` | the crate (commit 1), and its edges from the kernel and the programs (commit 2); `crate-graph.sh --check` in the pre-commit hook checks both |
| `docs/PATTERNS.md` | the entry *Wired by the microkernel* (section 2), in commit 1 |
| `docs/ARCHITECTURE.md`, `docs/PLUGINS.md` | the microkernel beside the kernel; a plugin of the kernel and one of the microkernel |

Found along the way, fixed in the change: the doc comment of `KernelBuilder::extensions`
(`caelumora-kernel/src/kernel/builder.rs:126-127`) begins with a fragment of another,
`The services the libraries provide (LibraryBuilder::provide), which a library's kinds may`, left
by an earlier edit.

## 8. Tests

**What holds the behaviour.** Every test of the workspace builds the kernel as today, by
`TestKernel` (named in 43 files) or `KernelBuilder`, and stays unchanged; `cargo test --workspace`
and `cargo clippy --workspace --all-targets` pass as before. Of the programs' start, the terminal's
`kernel_of` is run by a test of `caelumora-tui` (`home.rs`, issue 609), and the server's by none:
the tests of `caelumora-app` build its plugins and libraries over a memory store (`kernel_over`,
`KernelBuilder::new`). With question 4, `kernel_over` and `kernel_of` of `caelumora-app` list the
plugins with the microkernel by one function, so that its tests hold the composition; the start
itself - the configuration read, the stores opened - is checked by starting both programs, the
server against `examples/config.yaml` and the terminal, and stated so in the report.

**New tests.**

*   `caelumora-microkernel`: the prototype's tests of what step 2 takes over, rewritten over
    neutral stand-ins - a trait and a service of the test's own, since the prototype's tests stand
    on its subjects (users, groups, locks), which the crate does not know: an undeclared use
    refused, a use whose reach does not admit the client refused naming client, interface, circle
    and role, a service registered twice refused naming it and its plugin, an interface provided by
    two refused naming both, an
    interface declared and not made refused, a frontend built of what it declared and refused what
    it did not, a service that provides nothing built too, the `compile_fail` example of `Wiring`.
*   `caelumora-kernel`: `KernelPlugin` hands a frontend that declared the kernel the kernel it
    holds.
*   `caelumora-app`: its tests build their kernel through the microkernel, by the function
    `kernel_of` uses (question 4).

## 9. One step, two commits

Step 2 is one step: reviewed as one and accepted as one. Once accepted, it is committed in two, so
that the crate can be read apart from its use; the crate has no user but its tests until the
second, which is why they are not reviewed apart. AGENTS.md asks one commit per step: the two are
proposed for the maintainer's yes, and are one commit without it.

1.  **The crate.** `caelumora-microkernel` with its tests, the member, its entry in
    `docs/CRATES.md` and `docs/PATTERNS.md`, and the rule of `library-deps.sh`.
2.  **The kernel through it.** `KernelPlugin`, the two programs built through the microkernel,
    the edges in `docs/CRATES.md`, the documents, the fix found along the way. The programs started
    and checked by hand.

## 10. Risks

*   **The server's start is untested.** A mistake in the composition of the server shows only when
    it starts, but for what its tests share with `kernel_of` (question 4); the step is checked by
    starting both programs.
*   **Two names `Plugin`.** `caelumora_kernel::plugin::Plugin` and `caelumora_microkernel::Plugin`
    meet in `caelumora-kernel` and the programs. The code names the microkernel's by its crate,
    `caelumora_microkernel::Plugin` - two segments, as `absolute_paths` allows -, until step 5
    retires today's.
*   **Prototype code into production.** The crate comes from a prototype that was reviewed as one;
    its code is reviewed again as new code of the workspace, by the workspace's lints and rules.
*   **The async start.** Today's start is async (`KernelBuilder::from_config` opens the stores,
    `Kernel::seed`); the microkernel builds synchronously. Step 2 avoids the question by building
    the kernel before the microkernel; step 5 meets it with the first service out of the kernel
    that opens something (question 2).

## 11. Questions for the maintainer

1.  **Step 2 on its own, or with the first move of step 5.** Step 2 alone gains a crate and one
    declared path from the programs to the kernel, and moves nothing.
    *   **A.** As planned: a step of its own, small, reviewed apart from any move.
    *   **B.** Folded into the first service out of the kernel (the event bus), so that the
        microkernel arrives with two services that use each other.

    With A, step 2 brings no use between services, so the order of the build and the refusal of a
    cycle (`ServiceDecl::uses`, `Cycle`) come with the first move (section 2); with B they come
    at once, and are tested on a use the code has. Recommended: **A**. The crate and its rules are
    reviewed without a move beside them, and the first move reviews the move alone.
2.  **How a service that does I/O at start is built.** Today's start opens the stores and seeds,
    asynchronously; the prototype's factories are synchronous.
    *   **A.** Asynchronous factories: `MicrokernelBuilder::build` becomes `async`.
    *   **B.** Two phases: `build` wires synchronously, and what opens - a store, the seed - is a
        phase after it, an extension point of the services that need one (`open`).
    *   **C.** For step 2: the kernel built before the microkernel and registered as built; A or B
        decided before step 5.

    Recommended: **C** now, then **B**: wiring stays a check that cannot wait on a network, and
    what opens names itself.
3.  **Where the kernel's plugin of the microkernel lies.**
    *   **A.** In `caelumora-kernel` (`KernelPlugin`), as the kernel's.
    *   **B.** In each program.

    Recommended: **A**: one place, and the programs list it as they will list every other plugin.
4.  **A test of the programs' composition.** Whether `kernel_over`, the tests' kernel of
    `caelumora-app`, is built through the microkernel as `kernel_of` is, so that the composition
    is held by its tests and not by a start by hand alone. Recommended: **yes**, in step 2: both
    share one function that lists the plugins with the microkernel; the plan is written so
    (sections 4 and 8), and without it the function is `kernel_of`'s alone.
5.  **The configuration through the microkernel in step 2.** Recommended: **no**, with the first
    section that leaves `AppConfig` in step 5 (section 5).
6.  **`check-reach.sh` in step 2.** Recommended: **no**; the microkernel's rule in
    `library-deps.sh` now, `check-reach.sh` in its place with the first subject cut into its crates
    (section 6).
