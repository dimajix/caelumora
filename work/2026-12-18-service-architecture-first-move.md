# The microkernel with its first move: plan

The plan of the first move of step 5 of [the design](2026-12-18-service-architecture.md) (section
11), which brings the microkernel: its crate, and the first five services it wires - the policies,
the event bus in `caelumora-events`, the secrets, the stores and the kernel, all but the bus
registered by the kernel's plugin `KernelPlugin` -, made, then opened; the programs built through
it. Step 2, the microkernel beside a kernel registered as built, is folded into it (decided
2026-12-19, question 1). It comes after steps 3 and 4, which do not need the microkernel. Written
against `main` at `81b653bc` and checked again on 2026-12-20 against `aa8be4902`, after steps 3 and
4 (issues 694, 695) and issue 706. The decisions of section 11 are the maintainer's of 2026-12-19
and 2026-12-20.

## 1. What the move is for

The microkernel is the one new concept of the design. Beside a kernel built before it and handed
to it as built, it would check nothing: one service, one frontend, no use between them, and the
program taking back the kernel it has just handed in. So it comes with the first services it
wires: the event bus leaves the kernel, the policies, the secrets and the stores are made by
services of their own, and the kernel is a service made of all four. The uses between services, the
order of the build and the refusal of a cycle have their first user in the code, and the start -
made, then opened, the stores before the seed - is the microkernel's.

It changes no behaviour: the kernel is made of the same configuration, with the same plugins and
libraries, and opens its stores and loads its seed as today; what the programs do with it stays.
The tests hold it by their assertions, unchanged; their helpers build through the microkernel.

## 2. The pattern

*   **The microkernel itself follows no entry of PATTERNS.md.** It is the architecture question
    of epic 692, decided with the design (sections 3 and 6); the move adds its entry to
    PATTERNS.md, the first under *Code*:

    > **Wired by the microkernel.** A service declares the interfaces it provides, each with its
    > reach, and those it uses; the microkernel makes it of what it declared, and refuses a use
    > that was not declared or that its reach does not admit. What a service opens is opened after
    > every service is made. A frontend is built the same way. **Not:** a service fetched from
    > another past the wiring; a reach checked by convention; a factory waiting on a network.
    > [ARCHITECTURE.md](ARCHITECTURE.md), [PLUGINS.md](PLUGINS.md)

*   **Services are held** (PATTERNS.md): the bus and the kernel are handed what they use once, by
    a `Wiring` that cannot be kept, and hold it.
*   **Made, then opened** follows today's start: the kernel makes its stores and opens them once
    its plugins have registered (`Persistence::open`, issue 447), and seeds after its build. The
    microkernel names the two phases (`Opens`), instead of making every factory asynchronous
    (question 2).
*   **The closest existing thing**, for what has no entry: the microkernel's `Plugin` is built as
    `caelumora_kernel::plugin::Plugin` is, by a `register` that is handed a builder; what is
    registered twice is refused naming what and by whom, as `caelumora_api::error::RegisteredTwice`
    does, and takes its fields and message: the prototype's `second` becomes `again`. A difference
    by intent: it is a variant of `WiringError`, not that type, as the microkernel links no crate
    of Caelumora.

The crate is the prototype's `microkernel` (`work/2026-12-18-service-architecture/microkernel/`),
cut to what the move uses. New in it are `Opens`, `WiredMicrokernel` and `OpenError`, and the order
the services were made in: the prototype's `Built` keeps them in the order they were registered, and
the opening needs that of the build. Its members with a reach of their own (`pub(crate)`) become
private or `pub`, as the rule on members asks (issue 706). Taken over: the circles and roles with
their reach (`reach.rs`), the graph of services with the refusal of an undeclared use, of an
unreachable one and of a cycle, and the order of the build (`graph.rs`), the declaration of services
and the plugin (`plugin.rs`), the frontends and the builder (`microkernel.rs`), and the errors
(`error.rs`). Not taken over yet, since nothing of the move calls it (*Nothing without a user*):

| What | Comes with |
|---|---|
| `Reach::circle`, `Reach::and` | the first reach of more than one role or circle |
| `Circle::Agent`, `MicrokernelBuilder::agents`, `Role::Component`, the `compile_fail` example of `Reach::of` (a role the circle lacks: every role is the platform's) | the first plugin of the agent side listed with the microkernel: a later move of step 5 for a service, step 7 for the components |
| `Role::Procedure`, `MicrokernelBuilder::procedures` | the orchestrator or the sub-agents, step 5 |
| `ServiceDecl::needs`, `Wiring::all`, `NotTheHolder` | the first extension point held across services (`Companion`, `ScopedKind<H>`, `Within`), step 5 |
| the sections (`PluginBuilder::section`, the configuration in `MicrokernelBuilder::new`) | the first section that leaves `AppConfig`, step 5 (question 5) |
| `ComponentKind`, `Container`, `OwnerProvided`, `ComponentDescriptor`, `FacetType` | one container, step 7 |
| the bus as two traits, `Events` and `Publisher` (the design's section 3) | the first frontend that takes the events from the microkernel, step 6; until then the frontends read them through the kernel, as today |

## 3. The interface

The public interface of `caelumora-microkernel` in the move: the design's section 3, cut to its
users. Every signature stays as the design has it, so that the later steps add and change nothing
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
    /// Registers a service: its interfaces with their reach, what it uses, how it is made.
    ///
    /// # Errors
    /// `RegisteredTwice` if a service of the name is registered already.
    pub fn service(&mut self, service: ServiceDecl) -> Result<(), WiringError>;
}

/// A service as it is declared: its name, its interfaces and its uses - not its circle and role.
impl ServiceDecl {
    /// A service of the name, made by the factory from the interfaces it declared it uses.
    pub fn new(
        name: &'static str,
        factory: impl Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync + 'static,
    ) -> ServiceDecl;
    /// Declares an interface it provides, and whom it reaches.
    pub fn provides<I: ?Sized + 'static>(self, reach: Reach) -> ServiceDecl;
    /// Declares an interface of another service it uses.
    pub fn uses<I: ?Sized + 'static>(self) -> ServiceDecl;
}

/// What a factory made: an `Arc` of each interface it provides, and what it opens.
impl Provided {
    /// Nothing provided yet.
    pub fn new() -> Provided;
    /// Adds an interface, as the `Arc` its clients are handed.
    pub fn with<I: ?Sized + Send + Sync + 'static>(self, value: Arc<I>) -> Provided;
    /// Adds what the service opens once everything is wired: its stores, a connection, its seed.
    pub fn opens(self, opening: Arc<dyn Opens>) -> Provided;
}

/// What a service opens once every service is made: the I/O its start needs.
#[async_trait]
pub trait Opens: Send + Sync {
    /// Opens it; what the service uses is open already.
    ///
    /// # Errors
    /// Whatever keeps it from opening, told as its service's (`OpenError`).
    async fn open(&self) -> Result<(), Box<dyn Error + Send + Sync>>;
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
    /// Checks every declaration and makes the services, in the order their uses ask for -
    /// synchronously, opening nothing.
    ///
    /// # Errors
    /// What a plugin's `register` returns; `RegisteredTwice` for an interface two services
    /// provide; `Cycle` for services that use each other; `NotProvided` for an interface a factory
    /// declared and did not make, or what a factory returns.
    pub fn build(self) -> Result<WiredMicrokernel, WiringError>;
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

/// The services made and wired, nothing of them opened: what `build` gives, which only opens.
pub struct WiredMicrokernel { /* the services, in the order they were made */ }

impl WiredMicrokernel {
    /// Opens what the services' factories said they open (`Provided::opens`), one after the other,
    /// in the order they were made, and gives the running microkernel.
    ///
    /// # Errors
    /// `OpenError` for the first that fails, naming its service.
    pub async fn open(self) -> Result<Microkernel, OpenError>;
}

/// The running microkernel: its services made and opened, which alone builds frontends.
impl Microkernel {
    /// Builds a frontend of the interfaces it declared, each of a reach that admits the
    /// platform's `Frontend`.
    ///
    /// # Errors
    /// What `Wiring::get` refuses, or what the factory returns.
    pub fn frontend<F>(&self, decl: FrontendDecl<F>) -> Result<F, WiringError>;
}
```

`WiringError` keeps of the prototype's variants those the move can raise: `Unreachable`,
`Undeclared`, `Missing`, `RegisteredTwice`, `Cycle`, `NotProvided` and `Failed`. `OpenError` is a
type of its own - the service and what it reported -, so that a wrong composition and a resource
that could not be reached stay apart. Both implement `std::error::Error` by `thiserror`, as the
errors of `caelumora-api` do, so the programs pass them on by `?` into their `anyhow::Result`. The
crate links no crate of Caelumora; of the others `thiserror` and `async-trait`.

**A factory's failure keeps its cause.** The prototype's `Failed { client, message: String }`
flattens what a factory reports into a string; the kernel's factory reports an `anyhow` chain
today ("Cannot make the vaults of secrets: …", "Cannot register the plugin X: …"), which the
program prints whole. So `Failed` carries its cause as `OpenError` does,
`Failed { client: String, source: Box<dyn Error + Send + Sync> }`, its message
"{client} failed" and the cause as its `source`, and the start prints the same chain behind the
service's name. With it `WiringError` is no longer `PartialEq`: its tests match the variant
(`matches!`), as the prototype's compare it whole.

**`Opens::open` answers an erased error, as a named exception.** CODING-GUIDELINES.md (*Error
handling › Types*) asks a trait method for a specific error type, and names the exceptions: the
traits whose only caller is the top of the program and logs the error whole. `Opens::open` is
one: its one caller is `WiredMicrokernel::open`, which names the service and hands the error on
to the program's start, nothing telling its errors apart. The move adds it to that list
(`Plugin::register`, `Library::register`, `SeedSection::seed`, `Actor::run`, `LibraryBuilder`).

What the move changes of the kernel's builder, and of the bus as it leaves the kernel:

```rust
impl KernelBuilder {
    /// The builder of a kernel over `persistence`, with `secret_manager`, `policies` and `bus`, as
    /// `config` configures it, its backends made of `backends`.
    ///
    /// # Errors
    /// As today.
    pub fn new(
        persistence: Persistence,
        secret_manager: Arc<SecretManager>,
        policies: Policies,
        bus: Arc<EventBus>,
        config: &AppConfig,
        backends: Arc<Backends>,
    ) -> Result<KernelBuilder>;
}
```

`KernelBuilder::from_config` goes (question 9): the secrets and the stores it makes before `new` are
services of their own, and `new` takes what the kernel's factory is wired. The builder has one
constructor then.

The routes of the REST server take the plugins as they are shared with the kernel's (question 10):

```rust
/// The routes of the API: the kernel's and those of `plugins`, ...
pub fn api(state: Arc<AppState>, plugins: &[Arc<dyn RestPlugin>]) -> Router;
```

`caelumora-events` offers what `event.rs` offers today, under the same names - `EventBus` with
`new`, `subscribe`, `subscribe_all`, `subscribe_session` and `subscriptions`, by which the shared
controllers of four kinds follow the bus, `EventSubscription` with `receiver` and `into_receiver`,
`SubscriptionTopic` -, and makes public the four items the session's
subscription uses (section 4):

```rust
impl SubscriptionTopic {
    /// The topic of the events about `participant`: its agent's, or its user's.
    pub fn of_participant(participant: &Participant) -> SubscriptionTopic;
}

/// What more topics of a subscription are followed by (`EventBus::follow`), apart from its
/// receiver; weak, so that the receiver learns once the bus is gone.
pub struct Following(/* … */);

impl EventSubscription {
    /// What more topics of this subscription are followed by, for whoever follows them while the
    /// receiver is elsewhere.
    pub fn following(&self) -> Following;
}

impl EventBus {
    /// Has the subscription of `following` receive the events of `topic` as well, of what the bus
    /// has yet to deliver; nothing for one it follows already, or one that is gone.
    pub fn follow(&self, following: &Following, topic: SubscriptionTopic);
}
```

What the tests read of the bus past its API - `EventSubscription::recv`, `try_recv`, `settled`,
`drain`, `EventBus::publish_past_capacity` - stays behind `cfg(any(test, feature =
"test-support"))`, a feature `test-support` of `caelumora-events`, which the kernel's
`test-support` enables: the tests that build the kernel's world with it (`caelumora-tui`'s read the
bus settled) have them as today.

The plugins of the move:

```rust
/// The event bus as a plugin of the microkernel (`caelumora-events`): one service, `bus`, made of
/// the policies its subscriptions are asked by.
pub struct EventsPlugin;

/// The kernel as a plugin of the microkernel (`caelumora-kernel`): the service `kernel`, its seed
/// loaded as it opens, and beneath it the services `policies`, `secrets` and `stores`.
pub struct KernelPlugin { /* the configuration, the plugins, the libraries, what is given */ }

impl KernelPlugin {
    /// The plugin of the kernel `config` configures, with the kernel's `plugins` and `libraries`.
    pub fn new(config: AppConfig, plugins: Vec<Arc<dyn Plugin>>, libraries: Vec<Arc<dyn Library>>)
        -> KernelPlugin;
}

#[cfg(any(test, feature = "test-support"))]
impl KernelPlugin {
    /// The plugin of a kernel over the stores `persistence` and the policies `policies`, as
    /// `config` configures it, with `plugins` and `libraries`.
    pub fn over(
        config: AppConfig,
        plugins: Vec<Arc<dyn Plugin>>,
        libraries: Vec<Arc<dyn Library>>,
        persistence: Persistence,
        policies: Policies,
    ) -> KernelPlugin;
}

impl caelumora_microkernel::Plugin for EventsPlugin { /* name "events", one service */ }
impl caelumora_microkernel::Plugin for KernelPlugin { /* name "kernel"; four services */ }
```

**The two constructors differ in two services.** Over a given persistence and policies, `stores` and
`policies` provide what is given; otherwise they make them of the configuration. The secrets and the
kernel are made one way, of what they are wired, and everything is opened one way: the stores, then
the seed of `config`, which the tests' configurations leave empty, so that they seed as they do
today.

`KernelPlugin` lies in `caelumora-kernel/src/kernel/plugin.rs` (question 12), as `EventsPlugin` in
`caelumora-events/src/plugin.rs`, where a plugin's registration lies by convention.
`caelumora_kernel::plugin`, the trait the kernel's plugins implement, is another module.

The doc comments above say what each item is for; written into the code they follow the rules on
comments, without asides between dashes.

## 4. The five services, made, then opened

| Service | Provides (reach) | Uses | Made | Opens |
|---|---|---|---|---|
| `policies` | `Policies` (Platform: `Service`) | - | `Policies::configured`, over the `StoreMemberships` the kernel binds | - |
| `bus` | `EventBus` (Platform: `Service`) | `Policies` | `EventBus::new` | - |
| `secrets` | `SecretManager` (Platform: `Service`) | `Policies` | the vaults the configuration names, of the plugins' backends | - |
| `stores` | `Persistence` (Platform: `Service`) | `Policies`, `SecretManager` | the backends the configuration names, which may ask for a secret | `Persistence::open` |
| `kernel` | `Kernel` (Platform: `Frontend`) | `Policies`, `EventBus`, `SecretManager`, `Persistence` | `KernelBuilder::new`, the plugins, the libraries, `build` | the seed |

**The stores open themselves.** Who uses the stores asks for the store of its kind as it is made, so
the stores know every kind once all services are made; opened first, as what others use, they
connect, migrate and make the tables of them all. That the kinds come before the opening, which
`from_config` keeps by its order today, follows from the two phases. It is the target's picture,
where `caelumora-store` is a service of its own (the design's section 8). `KernelPlugin` registers
`secrets` and `stores` for now, as it registers `policies`: both are made of the backends the
kernel's plugins bring, which the kernel gathers (`Backends::with_plugins`). `secrets` leaves with
the step of the secrets, `stores` with a step of its own (issue 696), before which the service holds
the policies itself: whoever is handed a `Persistence` opens a store with policies of its choice,
which holds as long as the kernel alone uses it.

**The bus leaves the kernel whole.** `caelumora-kernel/src/event.rs` (1,178 lines, with its tests,
which use the domain and `caelumora-security` alone) links the domain, `caelumora-security` and
`tokio`, nothing of the kernel, and moves into `caelumora-events` as it is. Four of its items are
crate-private today and used by the session's subscription (`session/mod.rs:320`, `:387`, `:469`,
issue 590): `SubscriptionTopic::of_participant`, `Following`, `EventSubscription::following` and
`EventBus::follow`. They become public in the new crate, the one widening of the move (section 3);
their doc comments say what holds, as theirs do today. The kernel made the bus in
`KernelBuilder::new` (`kernel/builder.rs:259`); it takes it now, as it takes the policies, so
`KernelBuilder::new` gains the bus as a parameter. In the first commit (section 9) `TestKernel` and
`kernel_over` make one of their policies, as the kernel did; in the second, `kernel_over` is
replaced by the program's function, where `EventsPlugin` makes it, and `TestKernel`, which builds by
`KernelBuilder` alone, goes on making it. That the bus is made of the policies the kernel is given,
which `KernelBuilder::new` cannot check, is held by the wiring: both take the one `Policies` of the
process (compare issue 449). `Kernel::event_bus` stays, the route by which the
frontends read the events until step 6. `Kernel` reaches the frontends alone: no service uses it in
the move (*Nothing without a user*), and the reach `Service` comes with the first that does.

**The policies are made before the kernel, as today.** The kernel makes them in `from_config`
over a `StoreMemberships` (`caelumora-store/src/memberships.rs`), which it binds to its store of
groups once that exists: the policy is made before the store it guards. That stays; the service
`policies` makes them, and the kernel binds the same `StoreMemberships`. `policies` is registered
by `KernelPlugin` (question 7), which makes the `StoreMemberships` as it registers and hands it to
both factories: that of `policies` makes the policies over it, that of `kernel` binds it to the
store of groups (`KernelBuilder::entity_stores`) right after `KernelBuilder::new`, before any plugin
registers, as today. Over given policies the store is bound too, where nobody reads it: one way
for both constructors.

**The kernel is made, then opened.** `KernelBuilder::from_config` is asynchronous today only for
its last line, `persistence.open().await`. Its making becomes the factories', synchronous; the
opening is the stores', after which the kernel loads its seed (`Kernel::seed`). So the stores are
opened after the libraries have registered and the kernel is built, where today they are opened
before. Nothing between reads a store: no plugin reads one as it registers, a library cannot reach
one (`LibraryBuilder` has no store), and `build` opens no kind. The one task `build` starts, the
`ProcessReaper`'s where a storage has a shell, checks at once and then by events and by time, but
asks the stores only about processes its storages list, and none runs before a session does. `build`
does read files, the variants of the prompts (`PromptCatalogue::add_variant`), which need no store.
The tests that start the kernel and the start of both programs hold it (section 8). Two things of
the start change, both named in the report: the order of its errors - a database that cannot be
reached failed before an unclaimed section of the configuration or a variant of the prompts that
cannot be read, and fails after them now -, and a `build` that fails leaves no database migrated
behind, since it is not opened yet.

**The plugins and libraries of today stay the kernel's.** They register with the `KernelBuilder` as
today, told apart by their origin (`Origin::Plugin`, `Origin::Library`), which already is the circle
the design gives them. `KernelPlugin` holds them as `Arc`s, since its factory is `'static`; the
server shares its `RestPlugin`s with its routes by the same `Arc`s (question 10). A plugin of today
is listed with the microkernel once its subject leaves the kernel. Until then the program composes
in two places, the `KernelBuilder` and the `MicrokernelBuilder`: a second way of composing, which
the design accepts for the time of the steps and which the last of them retires.

**`Services` and the `ComponentRegistry` stay in the kernel.** The services offered to the component
kinds, the registry of the kinds and the check that keeps the libraries to their side
(`libraries_keep_to_their_side`) are not touched; they are the microkernel's container in step 7.

**The programs are built through it** (question 4). Each program has one function that lists its
plugins with a `MicrokernelBuilder` - `EventsPlugin` and the `KernelPlugin` it is given -, used by
its `kernel_of` and by its tests; the tests differ only in the `KernelPlugin` they give it, made
over their store and their policies. `kernel_of` builds the microkernel, opens it - the
`WiredMicrokernel` that `build` gives has nothing but `open`, so no frontend is built before the
opening (question 8) -, and takes the kernel from a frontend it declares (`rest server`,
`terminal`) by `FrontendDecl::new(…).uses::<Kernel>()`, whose `F` is `Arc<Kernel>`. So the order
of the start in `main` stays: the `SessionFollower`, the authentication, the work under way, the
`AppState` and the routes take the kernel from `kernel_of` as today, each built where it is built
now.

## 5. The configuration

The sections stay as they are (question 5). The program reads `AppConfig` whole, as today, and
hands it to `KernelPlugin::new`; the policies take theirs of it (`security`, `compartments`,
`roles`). The bus has no section. The microkernel takes the tree with the first section that leaves
`AppConfig`, in a later move of step 5, and `MicrokernelBuilder::new` then gains the parameter of
the design.

## 6. The checks of the crates

`check-reach.sh` does not come with the move (question 6). It checks the circles by crates, while
the subjects on both levels (`caelumora-skills`, `-artifacts`, `-memory`, `-notes`) still hold both
sides by features, which only `library-deps.sh` and the pre-commit hook's builds of each side check;
and the bus is the platform's alone, no subject in several circles. What the move adds:
`caelumora-events` in the list `plugins` of `scripts/crates.sh`, a crate that is a plugin whole, and
one rule in `library-deps.sh`, that `caelumora-microkernel` links no crate of Caelumora, as it
checks `caelumora-api` today. That no library reaches the bus holds already: a library links
`caelumora-api` and the domain alone. `check-reach.sh` takes the place of `library-deps.sh` and of
the lists of `scripts/crates.sh` with the first subject in several circles cut into its crates.

The four crates on both levels link `caelumora-events` as they link the kernel: an optional
dependency under their feature `kernel`, so that their library side links no more than today -
`caelumora-events` links `caelumora-security`, which `library-deps.sh` refuses a library side.

**Two rules of CRATES.md change** (*What the graph keeps*). "A plugin links the kernel, which it
extends" holds for a plugin of the kernel; `caelumora-events`, a plugin of the microkernel alone,
links what its service uses - the domain, the policies - and not the kernel. "Nothing but the
programs depends on a plugin" gains an exception: a crate of the microkernel's services is linked
by the crates whose code names its interfaces - the kernel, the kernel side of the four crates on
both levels, the REST server and the terminal -, until they are handed them by the wiring
(step 6). And since an arrow from the box of the plugins is drawn only where every crate in it
has it (`crate-graph.sh`), `plugins --> api` and `plugins --> kernel` become one arrow from each
of the other plugins, as the legend of the graph says.

## 7. Files

| File | Change |
|---|---|
| `caelumora-microkernel/Cargo.toml`, `src/lib.rs`, `src/reach.rs`, `src/wiring.rs`, `src/opening.rs`, `src/plugin.rs`, `src/microkernel.rs`, `src/error.rs` | new: the prototype's crate, cut to section 3, with `Opens` and `OpenError`; the prototype's `graph.rs` is `wiring.rs`, `Opens` lies in `opening.rs`; its lints the workspace's (`[lints] workspace = true`) |
| `caelumora-microkernel/tests/` | new: tests of wiring, reach, order, opening and frontends, over neutral stand-ins (section 8) |
| `caelumora-events/Cargo.toml`, `src/lib.rs`, `src/bus.rs`, `src/plugin.rs` | new: `event.rs` moved whole, `EventsPlugin` |
| `caelumora-kernel/src/event.rs` | gone; its users import from `caelumora-events` |
| `Cargo.toml` | the two members, in `[workspace.dependencies]` |
| `caelumora-kernel/Cargo.toml`, `src/kernel/builder.rs`, `src/kernel/plugin.rs`, `src/kernel/mod.rs`, `src/testing/mod.rs` | `from_config` gone, `new` given the bus; `KernelPlugin` with its four services, of which the stores and the kernel open something; `TestKernel` making its bus; `caelumora-events/test-support` enabled by `test-support`; in `testing`, a function that builds and opens the kernel of a configuration through the microkernel, with `EventsPlugin` and `KernelPlugin::new`, as the programs do |
| `caelumora-kernel/src/plugin.rs`, `src/kernel/builder.rs` | the tests of building from a configuration (section 8) |
| `caelumora-store-postgres/src/tests.rs:848` | `a_kernel_keeps_its_entities_and_its_states_in_postgres` through that function, so that its tables are made by `WiredMicrokernel::open`, where they were made in `from_config`; its assertions stay |
| `caelumora-store/src/lib.rs` (`PersistenceBackend::open`, `Persistence::open`) | their doc comments hold as they are: opened once every kind is opened, before anything reads |
| `caelumora-rest-server/src/routes/mod.rs` (`:211`, `:484`), `caelumora-artifacts/tests/artifacts.rs` (`:588`) | the routes take the plugins as `Arc`s |
| `caelumora-app/Cargo.toml`, `src/main.rs`; `caelumora-tui/Cargo.toml`, `src/main.rs` | the function listing the plugins, shared by `kernel_of` and the tests; the plugins as `Arc`s; the synchronous tests that take the kernel made asynchronous, as they open it (question 8) |
| the plugins that import the bus (`caelumora-artifacts`, `-memory`, `-notes`, `-skills`, `-rest-server`, `-tui`) | the import from `caelumora-events`; for the four on both levels an optional dependency under `kernel` (section 6) |
| `scripts/crates.sh`, `scripts/library-deps.sh`, `.githooks/pre-commit` | `caelumora-events` a plugin; the microkernel links no crate of Caelumora, and the header of `library-deps.sh` and the hook's comment on it say so beside the libraries |
| `docs/CRATES.md` | the two crates and their edges, the two rules of *What the graph keeps* changed (section 6); `crate-graph.sh --check` in the pre-commit hook checks the graph |
| `docs/PATTERNS.md` | the entry *Wired by the microkernel* (section 2) |
| `docs/ARCHITECTURE.md`, `docs/PLUGINS.md` (`:22`), `docs/EVENTS.md` (`:90`) | the two crates in the table, `event` no module of the kernel any longer; the microkernel and its start; a plugin of the kernel and one of the microkernel; where the bus lives |
| `docs/CONFIGURATION.md` (`:60`) | the vaults made by the service `secrets`, the stores' backends by `stores`, which opens them, the others by `kernel` |
| `docs/STORAGE.md` (`:65-68`) | the backends opened by the service `stores` (`WiredMicrokernel::open`), no longer by `from_config`; who makes a kernel of stores of their own still opens them |
| `docs/CODING-GUIDELINES.md` | *Error handling › Types*: `Opens::open` among the named exceptions (section 3); *Testing* (`:424`): `KernelBuilder::new` called by `TestKernel` and `KernelPlugin` alone; a test of the program's kernel builds by `KernelPlugin::over` through the program's function, a test of building from a configuration through the microkernel with `KernelPlugin::new`, as the programs do |

The rulebook stands at 22,207 of its 23,000 tokens; the entry of PATTERNS.md, the lines of
ARCHITECTURE.md and those of CODING-GUIDELINES.md add about 400, so nothing has to go. Comments
that move from `from_config` into `KernelPlugin` lose their issue numbers, as every added line.

## 8. Tests

**What holds the behaviour.** Every test of the workspace keeps its assertions; of two, named
below, the place or the way the kernel is built changes with them. The kernel's own
tests build it by `TestKernel` (named in 46 files) or `KernelBuilder`, which now make the bus of
their policies; `cargo test --workspace` and `cargo clippy --workspace --all-targets` pass as
before. Of the programs' start, the terminal's `kernel_of` is run by a test of `caelumora-tui`
(`home.rs`, issue 609); the server's tests build through the function its `kernel_of` uses, so that
they hold its composition. The start itself - the configuration read, the stores opened, the seed
loaded - is checked by starting both programs, the server against `examples/config.yaml` and the
terminal, and stated so in the report.

**The tests that build from a configuration.** Eleven calls of `from_config` in tests. All but one
go through the microkernel, by the function of `testing` (section 7); the messages they compare are
the whole chain (`{:#}`), which keeps the kernel's behind the service's name:

| Test | Call | Built by |
|---|---|---|
| `a_backend_of_the_stores_is_given_the_secrets` | `plugin.rs:327` | the microkernel |
| `a_backend_of_the_entities_alone_is_no_state_store` | `plugin.rs:380`, `:389` | the microkernel |
| `a_plugin_brings_a_backend_of_a_service_of_the_kernel` | `plugin.rs:406`, `:416` | the microkernel |
| `the_backends_the_configuration_names_are_made_when_the_kernel_is_built` | `builder.rs:1058`, `:1099` | the microkernel; the assertion that the storage of content is there before `build` moves into a plugin of the test, asked as it registers |
| `the_kernel_is_not_built_outside_a_runtime_where_a_storage_has_a_shell` | `builder.rs:1117` | `TestKernel` outside a runtime, no longer from a configuration with its secrets and stores, which it does not concern; making the storages needs no runtime, only `build` does (`ProcessReaper::new`); its message is compared without the chain and stays so |
| `the_variants_of_the_texts_are_read_when_the_kernel_is_built` | `builder.rs:1487`, `:1522` | the microkernel |
| `a_kernel_keeps_its_entities_and_its_states_in_postgres` | `caelumora-store-postgres/src/tests.rs:848` | the microkernel |

**New tests.**

*   `caelumora-microkernel`, over neutral stand-ins - traits and services of the test's own, since
    the prototype's tests stand on its subjects (users, groups, locks), which the crate does not
    know: an undeclared use refused; a use whose reach does not admit the client refused naming
    client, interface, circle and role; a service registered twice refused naming it and its
    plugin; an interface provided by two refused naming both; an interface declared and not made
    refused; services made in the order of their uses, and a cycle refused naming both; what opens
    opened in that order, after every service is made, and the first that fails refused naming its
    service, nothing after it opened; a frontend built of what it declared and refused what it did
    not; a service that provides nothing made too; the `compile_fail` example of `Wiring`.
*   `caelumora-events`: the bus's tests move with it.
*   `caelumora-kernel`: `KernelPlugin` makes a kernel of what it is wired, the stores are opened as
    the microkernel opens and not before, with every kind asked for, and before the seed is loaded;
    a frontend that declared the kernel is handed it.

**Not held by `cargo test` alone.** The Postgres test returns without a database
(`CAELUMORA_TEST_POSTGRES_URL` unset), and it is the one that holds that the tables are made as the
stores open: it is run against the Postgres of `test/docker-compose.yml` before the step is
reported, and the report says so.

## 9. One step, two commits

The move is one step: reviewed as one and accepted as one. Once accepted, it is committed in two
(decided 2026-12-19), where AGENTS.md asks one commit per step.
The bus moves first (question 1), as a refactoring without a change of behaviour, before the
change that builds on it (*Restructure, then extend*); the microkernel comes with its first user,
so that no commit holds a crate nobody uses.

1.  **The bus into its crate.** `event.rs` into `caelumora-events` with its tests, the four items
    made public, its feature `test-support`, the imports and the optional dependencies,
    `KernelBuilder::new` given the bus, `TestKernel` and `kernel_over` making it of their policies,
    `docs/ARCHITECTURE.md`, `docs/CRATES.md` and `docs/EVENTS.md`. The bus is not wired yet: the
    kernel's `from_config` makes it of its policies, as `KernelBuilder::new` did, and the crate is
    one beneath the kernel, as `caelumora-entity`.
2.  **The kernel through the microkernel.** `caelumora-microkernel` with its tests, the member, the
    rule of `library-deps.sh`; `EventsPlugin` and with it the crate among the plugins of
    `scripts/crates.sh`, with the rules of `docs/CRATES.md` this changes; `KernelPlugin` with its
    services and its opening, `from_config` gone, both programs and the tests through the functions
    that build through it, the documents, among them the entry of `docs/PATTERNS.md`. The programs
    started and checked by hand, the Postgres test run against Postgres.

## 10. Risks

*   **The stores opened later than today.** After `library` and `build` instead of before them
    (section 4). Neither reads a store; that nothing they do needs an open one is held by the
    tests that start the kernel, by the Postgres test run against Postgres, and by starting both
    programs, the server against a Postgres store too, where opening creates its tables. What
    changes is the order of the start's errors, named in section 4.
*   **Two names `Plugin`.** `caelumora_kernel::plugin::Plugin` and `caelumora_microkernel::Plugin`
    meet in `caelumora-kernel` and the programs. The code names the microkernel's by its crate,
    `caelumora_microkernel::Plugin` - two segments, as `absolute_paths` allows -, until step 5
    retires today's.
*   **The builder's parameters.** `KernelBuilder::new` takes six, the bus added to five. The
    backends come as `Arc<Backends>`: `secrets`, `stores` and `kernel` make theirs of the one
    gathered as `KernelPlugin` registers, since what makes the backends of a plugin may share
    state (the connections of `caelumora-store-postgres`). A bundle
    of them would be no new concept (*Few generic types*), and `new` has two callers: `TestKernel`
    and `KernelPlugin`.
*   **Prototype code into production.** The crate comes from a prototype that was reviewed as one;
    its code is reviewed again as new code of the workspace, by the workspace's lints and rules.

## 11. Questions for the maintainer

Decided 2026-12-19:

1.  **Step 2 on its own, or with the first move.** *B*: folded into the first move of step 5,
    after step 4, the event bus first. Alone, the microkernel would wire one service of a kernel
    built before it to one frontend, and check nothing; with the bus, the uses, the order of the
    build and the refusal of a cycle come with a use the code has.
2.  **How a service that does I/O at start is built.** *B*: two phases. `build` makes every service
    synchronously; what opens is opened after it, in the order of the build (`Opens`,
    `WiredMicrokernel::open`). It names today's start (`Persistence::open`, issue 447) instead of
    making every factory asynchronous; a wiring error and an error of opening stay apart.
3.  **Where the kernel's plugin lies.** *A*: in `caelumora-kernel` (`KernelPlugin`): making,
    opening and seeding the kernel are the kernel's, not its callers'.
4.  **A test of the programs' composition.** *A*: one function per program lists its plugins with
    the microkernel, used by `main` and its tests; the tests differ only in how their
    `KernelPlugin` is made, over a given persistence and policies. Their assertions stay.
5.  **The configuration through the microkernel.** *A*, not yet: the program hands `AppConfig` to
    the plugins' constructors; the sections are claimed through the microkernel with the first
    that leaves `AppConfig`.
6.  **`check-reach.sh`.** *B*, not yet: `caelumora-events` among the plugins of `scripts/crates.sh`,
    the microkernel's rule in `library-deps.sh`; `check-reach.sh` with the first subject in several
    circles cut into its crates.
7.  **Where the service `policies` is registered.** *A*: by `KernelPlugin`, beside `kernel`, the
    two sharing the `StoreMemberships` it makes - `caelumora-security` cannot make them, as
    `caelumora-store` links it. A deliberate, temporary exception to "Two subjects, two crates"
    (the design's section 5): the policies are `caelumora-security`'s subject, but the groups their
    memberships are answered from are still the kernel's; once the groups leave the kernel, the
    service moves to `caelumora-security` and the groups' service answers the memberships. Not a
    late-bound handle in `caelumora-security` (B), a second late binding whose only client is the
    kernel, nor `caelumora-store` registering it (C), on the wrong object.
8.  **Whether the order of the start is guarded.** *B*, as a type: `build` gives a
    `WiredMicrokernel`, the services made and wired, which has nothing but `open(self)`; that
    gives the `Microkernel`, which alone builds frontends. The running result bears the name, the
    stage before it is named for what it is. A frontend built before the opening and a second
    opening cannot be written, without a check of their own. Its cost: a test that takes the
    program's kernel opens it first, the synchronous tests of `caelumora-app`
    (`no_component_kind_is_named_after_a_facet`) made asynchronous, over an in-memory store whose
    opening does nothing. Not kept by convention alone (A), nor refused at run time (C), an error
    for what the type makes impossible.

The bus is made of the policies, which the kernel made before, so the policies are a service too
(decided 2026-12-19).

Decided 2026-12-20, after the check against the code:

9.  **Who holds the stores and opens them.** *D*: the secrets and the stores are services of their
    own, as in the design's target, registered by `KernelPlugin` for now (section 4). The plan had
    left open where the kernel's opening takes the `Persistence` from. `KernelBuilder::new` takes
    what the kernel is wired, `from_config` goes, and the order of the opening has a user: the
    stores, then the seed. Not `KernelPlugin` making both within the kernel's factory (A), which the
    next steps take apart again; nor the builder handing out its `Persistence` (B) or `from_config`
    answering it beside the builder (C): the one lets every plugin open a store with policies of its
    own, the other ties two values together for one caller.
10. **How the server shares its plugins with its routes.** *A*: both hold them as `Arc`s, and
    `routes::api` takes `&[Arc<dyn RestPlugin>]`. Not the list made twice (B), the same only as long
    as no plugin has a state.
11. **Where the test against Postgres runs.** The maintainer runs the Postgres of
    `test/docker-compose.yml` beside the environment the work is done in.
12. **Where `KernelPlugin` lies.** *A*: in `kernel/plugin.rs`, as every plugin's registration lies
    in a `plugin.rs`. Not in `kernel/microkernel.rs` (B), as planned before.
