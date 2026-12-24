# A service architecture for Caelumora - design

Decided 2026-12-18 with the maintainer, the design of epic
[692](../issues/692-epic-a-service-architecture.md): today's kernel cut into services that find
each other through a microkernel, with the boundary between the platform and the agent side kept.
It is validated by a prototype apart from the code base,
[2026-12-18-service-architecture/](2026-12-18-service-architecture/), whose README says what it
showed; this document is corrected by it. Measured on `78cd3541b`, with issue
[690](../issues/690-sub-agents-as-operations-of-the-session.md) landed, by the prototype's
`measure.sh`, which says how each figure is counted and measures it again on any later state.

## 1. What it is about

**The goal.** Every logical block of the system is a service with a public interface and a private
implementation; a new service is integrated, and an existing interface implemented anew, by one
pattern - the one the plugins follow today, generalised to the kernel's own services. What the code
gains is a cut that can be seen in the directory tree and in `Cargo.toml`, one way of wiring
instead of several, and services that are built and tested alone.

**What stays.** The levels of trust (issues 516, 517, 656), named anew as circles (section 4): the
*platform* decides, the *agent side* asks and is trusted for its honesty alone; beneath both the
*microkernel*, which gives all code its circle, and beyond them the *outside*, trusted for nothing
but the identity of a user. One process, linked at compile time (issue 323); every design keeps
several instances possible. The concepts of today's kernel that the review of 2026-11-29 kept -
procedures, views, controllers, components - stay concepts; what changes is where they live and how
they are reached.

**What it is not.** No process boundary is built, and no service is reached over a network. The
sessions service - sessions, channels, threads and actors - is not rebuilt: it is one service today
and stays one (section 2).

## 2. Where the code stands

**The kernel holds one service already.** The modules of `caelumora-kernel` that reference each
other in a cycle - `channel`, `procedure`, `view`, `controller`, `actor`, `session`, `command`,
`moderator` - hold some 53,000 of its 75,000 lines, tests included, and 27,500 of its 39,000 lines
of production code. Epic [632](../issues/632-epic-architecture-of-the-core.md) is done for the most
part (38 of the 55 issues that name it as their epic, 2 more rejected): the cycle is what is left
after it, and what is still open of it does not cut it. Crates admit no cycles, so the cycle stays
one service - the *sessions service* -, or every edge gets a trait of its own with one
implementation - against *Nothing without a user*.

**The kernel is cut by layer, a service by subject.** What belongs to one subject lies in several
directories of the kernel, one per layer: the groups in `group/` (the manager),
`controller/team.rs`, `view/group.rs`; the projects in `project/`, `controller/project.rs`,
`view/project.rs`, `procedure/project.rs`; the workspaces in `workspace/`,
`controller/workspace.rs`, `view/workspace.rs`. A service cut transposes this: the subject becomes
the unit, and the layers - manager, controller, view, procedures - its inner structure.

**Few subjects are free of the rest.** Measured in production code, imports of the kernel's own
modules; the generic machinery below is left out where it is a module of its own, as are `error`,
`registration` and `testing`, which serve every subject, and counted where it lies in a module
beside other code - `controller`, `event`, `backend` -, as an import does not say which part of the
module it uses:

| Subject | Uses | Used by |
|---|---|---|
| users | `backend` | `backend`, `kernel` |
| groups | - | `controller`, `kernel` |
| projects | `procedure::ProcedureError` | `procedure`, `controller`, `kernel` |
| attachments | `content`, `backend` | `channel`, `view`, `kernel` |
| workspaces | `session::SessionLoop`, `view`, `controller`, `event`, `backend`, `local_file` | `controller`, `view`, `kernel`, `template`, `backend` |

The generic machinery they share - `Lifecycle`, `StoredDocument` and `Writing`, the `LiveRegistry`
of the controllers, `Compensation`, `scoped`, `Dependent`, `Backends` - is neither the microkernel
nor a service: it is shared code beneath the services (section 4). The `EventBus` they share too
becomes a service of its own, `bus` in `caelumora-events` (section 8), the first the microkernel
wires (section 11). The workspace is
the one subject that reaches into the sessions service, through `SessionLoop` and the views; it is
the last of these to be cut.

**The agent side already follows the pattern.** A component kind declares the services it uses
(`ComponentKind::uses`); the kernel is not built where a library's kind declares one of the
kernel's; `scripts/library-deps.sh` refuses a library that links what decides. What is implicit is
the rule itself: everything of `caelumora-kernel` is the kernel's, everything of `caelumora-api`
the agent side's. The service architecture makes it a declaration: of every interface by its
reach, of every crate by its role.

## 3. The microkernel's interface

The microkernel knows services, interfaces, circles, roles and components - by type, never by
subject. It links no crate of Caelumora, not the domain either. Its public interface, as the
prototype builds it, with `Opens` and `WiredMicrokernel` decided after it (2026-12-19):

```rust
/// How far code is trusted - what it may link, build and name; the program gives it.
pub enum Circle { Platform, Agent }

/// What a client is within its circle.
pub enum Role { Service, Procedure, Frontend, Component }

/// The clients - each a circle and a role - an interface may be handed to.
pub struct Reach;
impl Reach {
    /// The roles given, within one circle; a role the circle has not fails to compile in a
    /// `const`, and stops the program as the microkernel is built otherwise.
    pub const fn of(circle: Circle, roles: &[Role]) -> Reach;
    /// Every role the circle has.
    pub const fn circle(circle: Circle) -> Reach;
    /// What either reach admits.
    pub const fn and(self, other: Reach) -> Reach;
}

/// A crate the program lists, which registers what it brings: its services and component kinds.
pub trait Plugin {
    /// The name its registrations are told by in messages.
    fn name(&self) -> &'static str;
    /// Registers its services and component kinds.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError>;
}

/// What a plugin registers with: what it registers is a client of the circle and role the program
/// listed the plugin with.
impl PluginBuilder<'_> {
    /// Registers a service: its interfaces with their reach, what it uses, how it is made.
    pub fn service(&mut self, service: ServiceDecl) -> Result<(), WiringError>;
    /// Registers a component kind: the facets it provides and needs, the interfaces it uses.
    pub fn component(&mut self, kind: ComponentKind) -> Result<(), WiringError>;
    /// Claims the section `name` of the configuration for what the plugin registers and reads it
    /// as `C`; left out, it is `C::default()`. A plugin of the agent side claims under `agents`.
    pub fn section<C: DeserializeOwned + Default>(&mut self, name: &str) -> Result<C, WiringError>;
}

/// A service as it is declared: its name, its interfaces, its uses and needs - not its circle and
/// role.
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
    /// Declares an extension point it holds: every service providing it, by `Wiring::all`, handed
    /// to it alone.
    pub fn needs<I: ?Sized + 'static>(self) -> ServiceDecl;
}

/// What a factory made: an `Arc` of each interface it provides.
impl Provided {
    /// Nothing provided yet.
    pub fn new() -> Provided;
    /// Adds an interface, as the `Arc` clients are handed.
    pub fn with<I: ?Sized + Send + Sync + 'static>(self, value: Arc<I>) -> Provided;
    /// Adds what the service opens once everything is wired: its stores, a connection, its seed.
    pub fn opens(self, opening: Arc<dyn Opens>) -> Provided;
}

/// What a service opens once every service is made: the I/O its start needs.
#[async_trait]
pub trait Opens: Send + Sync {
    /// Opens it; what the service uses is open already.
    async fn open(&self) -> Result<(), Box<dyn Error + Send + Sync>>;
}

/// A kind of component: the facets it provides and needs, the interfaces it uses.
impl ComponentKind {
    /// A kind of the name, made by the factory.
    pub fn new(
        name: &'static str,
        factory: impl Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync + 'static,
    ) -> ComponentKind;
    /// Declares a facet its components provide.
    pub fn provides<F: ?Sized + 'static>(self) -> ComponentKind;
    /// Declares a facet of other components of its graph it needs.
    pub fn needs<F: ?Sized + 'static>(self) -> ComponentKind;
    /// Declares an interface of a service it uses.
    pub fn uses<I: ?Sized + 'static>(self) -> ComponentKind;
}

/// What a factory is handed while it builds: the interfaces it declared, nothing else.
impl Wiring<'_> {
    /// The interface, if it was declared and its reach admits the factory's circle and role.
    pub fn get<I: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<I>, WiringError>;
    /// Every other node of its graph providing the facet or extension point it declared it needs:
    /// a component's of its owner's graph, a service's of the process's.
    pub fn all<F: ?Sized + Send + Sync + 'static>(&self) -> Result<Vec<Arc<F>>, WiringError>;
}

/// The program's composition: the plugins, each with the circle and role it gives what the plugin
/// registers.
impl<'m> MicrokernelBuilder<'m> {
    /// A composition of no plugin yet, of the configuration read from the program's file, a tree
    /// whose sections are claimed.
    pub fn new(configuration: serde_json::Value) -> MicrokernelBuilder<'m>;
    /// Lists a plugin of the platform: its services are the platform's `Service`, its components
    /// the platform's `Component`.
    pub fn platform(self, plugin: &'m dyn Plugin) -> MicrokernelBuilder<'m>;
    /// Lists a plugin that carries out procedures across services - the platform's orchestrator,
    /// or a subject's own: its services are the platform's `Procedure`, which alone reach the
    /// steps, its components the platform's `Component`.
    pub fn procedures(self, plugin: &'m dyn Plugin) -> MicrokernelBuilder<'m>;
    /// Lists a plugin of the agent side: its services are the circle `Agent`'s `Service`, reaching
    /// no other circle, its components the circle `Agent`'s `Component`.
    pub fn agents(self, plugin: &'m dyn Plugin) -> MicrokernelBuilder<'m>;
    /// Claims a section for the program itself - the server's, the log's - and reads it as `C`;
    /// by `&mut self`, as it hands back the section, where listing the plugins chains.
    pub fn section<C: DeserializeOwned + Default>(&mut self, name: &str) -> Result<C, WiringError>;
    /// Checks every declaration and that every section was claimed, and makes the services, in
    /// the order their uses ask for - synchronously, opening nothing.
    pub fn build(self) -> Result<WiredMicrokernel, WiringError>;
}

/// What a frontend uses, and how it is built of it.
impl<F> FrontendDecl<F> {
    /// A frontend of the name, told by it in messages, built once by the factory of what it
    /// declared.
    pub fn new(
        name: &'static str,
        factory: impl FnOnce(&Wiring<'_>) -> Result<F, WiringError> + 'static,
    ) -> FrontendDecl<F>;
    /// Declares an interface it uses.
    pub fn uses<I: ?Sized + 'static>(self) -> FrontendDecl<F>;
}

/// The services made and wired, nothing of them opened: what `build` gives, which only opens.
impl WiredMicrokernel {
    /// Opens what the services' factories said they open (`Provided::opens`), one after the
    /// other, in the order they were made, and gives the running microkernel; refused for the
    /// first that fails, naming its service.
    pub async fn open(self) -> Result<Microkernel, OpenError>;
}

/// The running microkernel: its services made and opened, which alone builds frontends.
impl Microkernel {
    /// Builds a frontend of the interfaces it declared, each of a reach that admits the platform's
    /// `Frontend`.
    pub fn frontend<F>(&self, decl: FrontendDecl<F>) -> Result<F, WiringError>;
    /// A container of an owner's components, given the facets it asks for and what it provides.
    pub fn container(&self, config: &[ComponentDescriptor], asks: &[FacetType],
        owner: OwnerProvided) -> Result<Container, WiringError>;
}

/// A component of an owner's configuration: its id and its kind.
impl ComponentDescriptor {
    /// The component of the id, of the kind.
    pub fn new(id: &str, kind: &str) -> ComponentDescriptor;
}

/// A facet an owner asks its container for.
impl FacetType {
    /// The facet of the type.
    pub fn of<F: ?Sized + 'static>() -> FacetType;
}

/// What an owner provides the components of its container: values of its own, each with its reach.
impl OwnerProvided {
    /// Nothing provided.
    pub fn new() -> OwnerProvided;
    /// Provides the value as the interface `I`, to the components whose circle and role `reach`
    /// admits.
    pub fn with<I: ?Sized + Send + Sync + 'static>(self, value: Arc<I>, reach: Reach)
        -> OwnerProvided;
}

/// The facets an owner asked for, built of its components.
impl Container {
    /// Every component's facet of the type, in the order of the configuration.
    pub fn all<F: ?Sized + Send + Sync + 'static>(&self) -> Result<Vec<Arc<F>>, WiringError>;
}
```

The prototype found two gaps in it (section 10). A frontend declared nothing it used -
`Microkernel::frontend` handed it whatever reaches `Frontend`, for as long as it held the
microkernel -: it declares its uses now, as a service does (decided 2026-12-18, question 6). And an
owner's container needed what its owner provides, which the process's services cannot be (decided
2026-12-18, question 9): instances of interfaces for the container's lifetime, each with its reach
(`OwnerProvided`), resolved by a component's `uses` beside the process's services. Today that is
`Acting`, the handle by which a plugin's model builds the context of each call in the agent's name
(issue 520), which `BuildContext` slips among the services; it reaches the platform's `Component`
alone, declared once beside it (`<dyn Acting>::REACH`, decided 2026-12-18) and passed by every
owner, so that no component of the agent side is given it - held by the wiring, where today no
library can name it. An interface both the owner and a service of the process provide is refused
(`Several`), so nothing is shadowed unseen. In whose name the `ref`s of a configuration are resolved
is not the microkernel's: the components service resolves them, defaults and parameters with them,
before it hands the microkernel the descriptors. The agent side's runtime is no part of it: a
component is not given its actor's runtime as it is built, only with the `Turn` it is called in
(issue 128).

**A service is made, then opened** (decided 2026-12-19). Wiring is synchronous: `build` checks
the declarations and makes every service, and no factory waits on a network. What the start does
by I/O - a store opened, the seed loaded - is a phase after it: a factory hands what opens with
what it made (`Provided::opens`), and `WiredMicrokernel::open` opens it in the order of the
build, so that what a service uses is open before it. The order is a type: `build` gives the
`WiredMicrokernel`, which can do nothing but open, and opening gives the `Microkernel`, which
alone builds frontends, so that no frontend is built before the opening and nothing is opened
twice. It is today's start named: the kernel makes its stores
and opens them once its plugins have registered (`Persistence::open`, issue 447), and seeds after
its build. A wiring error and an error of opening stay apart: the one says the composition is
wrong, the other that a resource could not be reached. A service's opening starts the following
of its kinds too (`SharedControllers::follow`), which until step 5 the `ControllerManager` starts
with the first controller it hands out (issue 694). Closing has no counterpart yet: it comes with
its first user.

**A circle and a role are given by the program, never claimed** (decided 2026-12-18). What a plugin
registers is a client of the circle and role the program lists the plugin with: `platform` gives the
platform's `Service`, `procedures` its `Procedure`, `agents` the agent side's `Service`, and the
components of each the `Component` of its circle (decided 2026-12-18); the frontends are the
program's own and are built by `Microkernel::frontend` of what they declare. Nothing a plugin
declares changes it - a `ServiceDecl` names neither -, as a library's components are the agent
side's today because the program lists it as a library. So the one interface that changes every
service's objects past their own acts - the steps (section 7) - is reached by what the program
decided carries out procedures, a line of the program that changes seldom and is reviewed as such,
and a plugin that reaches for the steps is refused as it is wired, not only in review. It guards
against mistakes, not against a plugin meaning harm: the platform's code runs in the process and
could read its memory (issue 656).

Interfaces of different reach are different types, since the wiring tells them apart by type: one
implementation behind several interfaces is handed out by traits - the prototype's `UserService` as
`dyn Users`, `dyn UserSteps` and `dyn Directory`, each with its reach. What the agent side is given
is a trait in its subject's domain crate, which it may link, implemented by the platform (section
5). A concrete type serves where one type carries one reach. The event bus is one implementation of
two reaches - the frontends read what happens, the services alone publish it -, so it is handed out
as two traits, `Events` and `Publisher`, and no other crate can build one. Where a crate of the
platform could build an instance of its own past the wiring - by a public constructor, or a
microkernel of its own, as `MicrokernelBuilder` and every plugin are public -, it is a mistake of
trusted code, which review holds, not the compiler.

## 4. The concepts

| Concept | What it is | Today |
|---|---|---|
| **Microkernel** | finds the services and components and wires them; checks the reach; knows no subject | part of `KernelBuilder`, `Services`, `ComponentRegistry` |
| **Service** | one subject with a private implementation and one or more interfaces; decides and keeps what is its subject's, asking the policies in the caller's name | the managers with their controllers and views; a plugin's manager; a "system service" |
| **Interface** | what a service offers one kind of client, with its reach | the `pub` methods of a manager, `pub(crate)` building blocks, a plugin's extensions |
| **API** | a service's interfaces into one circle: into its own the module `api` of its crate, into the agent side the module `agent` of its subject's domain crate, to the outside its wire | the module `api` of a crate, `caelumora-api`, `caelumora-rest-api`, a plugin's `extension` and `wire` |
| **Step** | what a service offers a procedure across services: given the proof of a held lock (`Locked`), whole or nothing, returning how it is taken back (`Compensated`) | a building block |
| **Orchestrator** | what carries out procedures across services, a client of the role `Procedure`: the platform's (`caelumora-procedures`), or a subject's own | the procedures |
| **Circle** | how far code is trusted - what it may link, build and name: `Microkernel`, `Platform`, `Agent`, the outside | the two levels: the kernel and the libraries |
| **Role** | what a client is within its circle: `Procedure`, `Frontend` on the platform, `Service` and `Component` on both | the rows of *Layers* in PATTERNS.md |
| **Reach** | the clients - each a circle and a role - an interface may be handed to | implicit: kernel crate or API crate, `pub` or `pub(crate)` |
| **Client** | whatever is handed interfaces: a service, the procedures, a frontend, a component | - |
| **Component** | a client built per owner, offering facets, of the circle its plugin is listed in: the agent side's, or the platform's (`language_model`, `caelumora-decision`) | unchanged |
| **Facet** | an extension point many components contribute to | unchanged |
| **Backend** | an implementation of what a service is served by, chosen by the configuration | unchanged |
| **Platform** | the circle of the services, the procedures, the frontends and the components of its plugins: code trusted as the kernel is today, which decides and enforces | the kernel and the plugins |
| **Agent side** | the circle `Agent`, of the services and components of its plugins: code trusted for its honesty alone, which asks the platform | the libraries |
| **Plugin** | a crate the program lists in one circle, which registers what it brings there: services, component kinds, or both | a plugin, a library, or a crate that is both |
| **Library** | code linked and called by others, registering nothing: the domain, the entity machinery, a subject's domain crate | the domain; parts of the kernel |

**In whose name stays the services'.** The microkernel answers *which code may reach which
interface*, once, as it wires; a service answers *who may do what*, at every call, by the
`SecurityContext` of the call and the policies. The two are the two levels of issue 656: the
microkernel's reach is the compile-time and wiring half of "the kernel decides, the agent side
asks", the services' checks the half that holds in the actor's name.

**A plugin is called, a library is called upon** (decided 2026-12-18). The two names no longer
tell the platform from the agent side - a plugin is a pattern either side uses -, but how code is
bound in: a plugin is listed by the program and called by the microkernel, which wires what it
registered; a library is linked and called by whoever needs it, and registers nothing. Which side
what a plugin registers is on, the program says as it lists the plugin (section 3); a subject on
both sides - the skills, with their manager and their component - brings a plugin of each side,
in crates of their own (section 5), and a program without agents leaves the agent side's out.
Today's libraries become plugins of the agent side, today's plugins plugins of the platform, and
the documents and issues say so as the work renames them.

**Circles and roles** (decided 2026-12-18, question 14). Two concepts were one word before. A
*circle* is how far code is trusted - what it may link, build and name -, held by the compiler, by
crates; a *role* is what a client is within its circle, held by the wiring. They are two axes: a
client is a circle and a role, and the role `Service` is found in more than one circle. The
circles, by trust:

| Circle | What makes it | How the others reach it | Its roles |
|---|---|---|---|
| **Microkernel** | gives all code its circle and role, builds the wiring; knows no domain | the crate `microkernel`, linked by every circle, whose privacy holds the boundary: `Wiring` cannot be built, is `!Sync` and only borrowed | none yet: a service of its own - a plugin loader would be one -; the program, which does its work today, is a crate of no circle |
| **Platform** | decides and enforces, in someone's name (`SecurityContext`) | a service's module `api` | `Service`, `Procedure`, `Frontend`, `Component` |
| **Agent** | asks, trusted for its honesty alone | a subject's domain crate, its module `agent` | `Service`, `Component` |
| **Outside** | trusted for nothing but the identity of a user: the REST clients, the web UI, remote agents, MCP servers | a wire protocol, served by a frontend; its types the module `wire` of a domain crate, `caelumora-rest-api` for the sessions service | none: the microkernel wires nothing there |

One principle runs through them: a circle reaches a more trusted one only by an API whose vocabulary
it may hold. The crate `microkernel` is one already - it speaks no word of the domain, and what only
the microkernel builds no other circle can -; a subject's domain crate is one for the agent side and
the outside. The program does the microkernel circle's work today, though a crate of no circle
itself: it gives the circles and roles, statically, by the list of its plugins. A plugin loader
would be its dynamic form, and could give only a circle it can check - by a signature for the
platform, a sandbox for the agent side -, since the compiler holds the boundary only for what is
built in the workspace. The code knows `Circle::Platform` and `Circle::Agent` alone: `Microkernel`
comes with its first service, and the outside has no value, as the microkernel wires nothing there.
Besides the circles, two kinds of crate are no client: the program, which links every crate, and a
library, which registers nothing.

**"Manager" names a service's maker of a kind again** (issue
[678](../issues/678-manager-names-several-roles.md)): the service is the unit, its manager the
owner of a kind's lifecycle within it. The `UserManager` is the identity service's; the
`ControllerManager`, which carries several roles for every kind, dissolves into its subjects
(decided 2026-12-19, section 7).

**The domain is the vocabulary.** It says what the system is about - actors, agents and users who
talk in channels -: ids, values, messages, classifications, `SecurityAttributes`, the contract of
the stores, where an object of the session graph lies (`ChannelAddress`, `SessionAddress`) and what
a lock names (`LockKey`), both section 7. A service's own entities move to its crate where no other
service names them (the group, the project); those many name stay. `caelumora-rest-api` keeps
depending on it alone (issue 323).

**The contract of the stores stays the domain's** (decided 2026-12-18, question 10): what it is to
be stored (`Stored`, `EntityKind`, `StoreRecord`, `Revision`, `ParentKind`), what a state tells of
its changes (`Journaled`, `state`), how a store fails (`StoreError`) and what a query asks
(`query`). The domain implements it for the kinds many services name - `Stored` for sessions,
channels, users, agents and the rest, `State` for a channel's state, the transcript and the
standing -, which the orphan rule allows only in the crate of the trait or of the type; and it
speaks the domain's words (`Secured`, `SecurityAttributes`, `Classification`, `Removal`), so that
no crate beneath the domain could hold it, and the domain could link none above it. A service's
own kinds implement it in the service's crate. The layers are so: the domain, the vocabulary with
the contract; the stores, a service (`caelumora-store`); the entity machinery, a library on both;
each subject's service on all three. `state.rs` - chain parts, folds - is more mechanics than
vocabulary, and stays while the domain's kinds implement `State`.

**Content beneath, attachments within** (decided 2026-12-18, question 15). Where binary content
lies is a service of its own (`caelumora-content`): a storage keeps bytes under keys and asks
nobody, a backend the configuration names (`content.storage`), as a store keeps documents - beside
the store service, not in it, since "documents and also bytes" is two subjects. Its owners lie
above it: the attachments and the artifacts. An attachment has no document of its own; it is a
reference a message carries (`ContentRef`), and every rule of it is the message's and its
channel's - uploaded by a participant, admitted by the channel's classification, claimed by one
message of its uploader, expiring unclaimed, purged with the channel. So the attachments are part
of the sessions service, a module of their own within it, which their tests hold alone as today;
the REST server reaches them by the sessions service's client API, the tool of the agent side by
`caelumora-api`. Proposed, not decided, as it changes what an owner may do: each owner's key space
(`attachments/…`, `artifacts/…`) becomes the content service's to give, registered once, as a
section of the configuration is claimed, so that an owner is handed a storage confined to its own
space and `remove_under` reaches no other's; today each keeps to its prefix by convention.

**The entity machinery is a library.** `Lifecycle`, `StoredDocument` and `Writing`, the registry of
live controllers (`LiveRegistry<K, C>`), the shared controllers of a kind (`SharedControllers`) -
made by the kind's loader (`ControllerLoader`), following its kind's events, and handed out only to
a context that may read what each shows -, `Compensation`, `scoped`, `Dependent`: public there,
generic, knowing no kind (`caelumora-entity`, issue 694). Every service with a kind of its own
builds on it, on the stores and the policies it links, the kernel's as the plugins'. The registry is
everybody's; the memory and the notes keep their controllers in a `LiveRegistry` of their own once
their reservations are stored, a step of its own after 694 that answers issue
[684](../issues/684-plugins-keep-their-controllers-past-the-kernels-registry.md).

## 5. Reach

The rows of *Layers* (PATTERNS.md) that are clients of other parts become circles and roles; the
rows that are layers within one service - running objects, managers and controllers, stores - do
not: within a service its own layers see each other, as the modules of a crate do.

| Interface (example) | Frontend | Procedure | Service | Component (platform) | Service (agent side) | Component (agent side) |
|---|---|---|---|---|---|---|
| a service's views | yes | yes | yes | yes (the models', the agents') | - | - |
| a subject's API for frontends (`Sessions`), provided by its service or by `caelumora-procedures` | yes | - | - | - | - | - |
| the executor of procedures (`caelumora-locks`) | - (by its subject's API) | yes | yes (an owner of procedures, a follower) | - | - | - |
| a service's steps (`…Steps`, section 7) | - | yes | its own | - | - | - |
| the locks (`LockTable`) | - | - (by the executor) | - (by the executor) | - | - | - |
| an extension point of a holder (the prototype's `UserCompanion`, section 7) | - | - | the holder alone | - | - | - |
| a shared controller of one act (agent, user, workspace, project) | yes | yes | yes | - | - | - |
| the stores, the policies, the `SecretManager` | - | yes (to read, to ask) | yes | - | - | - |
| the events, read (`Events`) | yes | - | yes | - | - | - |
| the events, published (`Publisher`) | - | - | yes | - | - | - |
| what an owner provides in the agent's name (`Acting`, section 3) | - | - | - | yes | - | - |
| a subject's API into the agent side (module `agent`, `Directory`) | - | - | yes | - | yes | yes |
| the actor's runtime, readers and writers | - | - | - | - | - | yes |
| the texts (`PromptCatalogue`) | - | - | yes | yes | yes | yes |

The table reads PATTERNS.md *Layers* by interface, and adds what *Layers* does not name: the events,
the locks, the steps, the extension points, the components of the platform and what an owner
provides them. The prototype holds its rows with the circles and roles (`reach.rs` of its scenarios,
`owner.rs` for `Acting`) - the views, the orchestrator, the steps, the locks, the policies, the
events, an extension point, and an API into the agent side (`Directory`) -, not those of the
executor, the shared controllers, the stores, the `SecretManager`, the actor's runtime and the
texts, which it does not build; each role is given by the program (section 3): the same plugin that
uses the steps is refused where the program lists it on the platform and wired where it lists it as
carrying out procedures.

**The wiring holds the reach, the compiler the trust** (decided 2026-12-18). The microkernel
refuses, as it wires, an interface whose reach does not admit the client's circle and role, naming
both; every program and every test that builds a microkernel runs it, so a client handed what it
does not reach fails at once. A client that can name an interface gains nothing by it: an instance
comes from the wiring alone, where its constructor is its crate's. The compiler is needed where
something does not come through the wiring. The agent side must not link what could decide - a
policy, a `SecurityContext`, a store -, since it could build those itself (issue 517): the
`SecurityContext` lies in the security service's crate, not in the domain, as it does today, where
the agent side links it for its tests alone. And only the program builds a service, which
`pub(crate)` holds: a crate offers its interfaces and its plugin, not its implementation. So the
compiler holds the trust boundary, by crates: a crate of the agent side links the crates of its
circle, the subjects' domain crates and the libraries made for it, never a service of the platform.
The wiring alone holds the fine reach between the roles of the platform, such as the steps reaching
`Procedure` alone.

**Why no features.** The first round of the prototype held every reach at compile time, by a
feature of the service's crate per reach (its identity had three: `api`, `directory`, `blocks`),
checked by a script over `cargo metadata`. Features unify in a build of the workspace: a feature
that one crate enables is enabled for every crate built with it. A frontend naming `UserBlocks`
without enabling `blocks` built in `cargo build` and failed only in `cargo build -p frontend`, so a
feature is held by the script and by a build of each crate alone - as the pre-commit hook builds
each side of the crates on both levels today -, a crate by the compiler. Held by crates, the trust
boundary leaves without a use the features of the crates on both levels, the list of a library
side's files in `scripts/crates.sh` and the builds of each side.

**Which crate may link which.** One place of the workspace, the table `[workspace.metadata.reach]`
of its manifest, gives each crate its circle, or a kind of crate that is no client: the program
(`Program`), which links every crate whole, and a library (`Library`) - the domain, the entity
machinery, a subject's domain crate. The circles are given there as the program gives them to its
plugins, in one place - as `scripts/crates.sh` lists the libraries today -, never in a crate's own
manifest; a crate given none is refused. A crate is linked by its own circle. One that other circles
link says so in its manifest (a library always, and the crate `microkernel`, linked by every
circle), and links only what every circle that links it may link: the entity machinery, linked by
the platform alone, the stores and the policies; the domain, linked by the agent side too, no
service. Between the roles of one circle the compiler holds nothing, the wiring does. A script over
`cargo metadata` checks it, which takes the place of `scripts/library-deps.sh`.

**Declared once.** The fine reach of an interface stands in the code alone
(`ServiceDecl::provides`); the table names a crate's circle, not an interface's reach. What is left
is one fact on both sides: an interface reaching the agent side must lie in a crate it may link, a
subject's domain crate. It needs no check of its own (decided 2026-12-18, question 8). An interface
the agent side cannot name it cannot be handed - `uses`, `Wiring::get`, `Wiring::all` and
`Container::all` all ask for the type -, so a reach declared for it is without effect, a dead
declaration that fails to compile the first time a component asks for it; and what would give the
agent side power - a `SecurityContext`, a store, a `Locked` in a signature - cannot lie in a domain
crate, whose links the script holds.

**Two subjects, two crates** (decided 2026-12-18). Two services in one crate see each other's
implementations through `pub(crate)`, and one could hold the other's past the wiring - the steps
without the role `Procedure`. With the fine reach held by the wiring alone, the boundary of the
crate is what makes the wiring the one way between services. A service may offer many interfaces,
each with its reach: what seems two things of one crate is mostly one service with two interfaces,
and two services of two subjects are two crates. Not limited by it are the services of one subject,
which see each other's implementations as one subject's parts do - the prototype's groups register
their dependent part of users apart from their views (section 7) -, a service's own backends, the
component kinds of one plugin - the tools of `caelumora-tool-web`; a component is a client, not a
service - and the libraries, which register nothing. The prototype's `foundation`, with the security
and the event bus, was split for it.

**A subject is one crate per boundary** (decided 2026-12-18, question 14). A subject with a part in
several circles is cut where only a crate can hold a boundary, and nowhere else: into up to four
crates, in a directory of the subject that Cargo takes as members by a pattern. For the skills:

| Crate | Directory | Circle | What it holds |
|---|---|---|---|
| `caelumora-skills` | `caelumora-skills/service/` | Platform | the service - `manager`, `controller`, `view`, `access`, `plugin` -, and its module `api` for its own circle |
| `caelumora-skills-domain` | `caelumora-skills/domain/` | a library, linked by every circle | the subject in words every circle may name: the entity (`Skill`), the API into the agent side (module `agent`: `SkillReader`, `SkillWriter`, `SkillError`), the wire (module `wire`) |
| `caelumora-skills-agent` | `caelumora-skills/agent/` | Agent | the component, the plugin that registers it, its texts |
| `caelumora-skills-rest` | `caelumora-skills/rest/` | Platform, a frontend | the routes (section 7) |

Each cut is a boundary only a crate holds. The agent side names nothing of the service (issue 517),
which a component in the service's crate could. A service does not link its frontend - axum,
`caelumora-rest-server` -, which only features could have kept apart. And the platform, which
implements the API into the agent side, does not link the agent side's components and runtime.
Between the entity, the API into the agent side and the wire runs no such boundary: all three are
words, not powers, and the outside has no code in the process. So they are one crate, linking the
domain, `caelumora-rest-api` and, where an API needs it, `caelumora-api`. The general domain knows
nothing of a subject that extends it: the subject's vocabulary is its domain crate, built on the
domain as its wire is on `caelumora-rest-api`. A subject has the crates it needs - one without
routes or without a part on the agent side three, one without both two -, and one of a service alone
is one crate, flat, without a directory. The service is named by its subject, the other crates by
their part, as their directories are; the directory keeps the prefix `caelumora-`, so that it reads
as code. Checked otherwise - by features and a build of each crate alone, by visibility (`pub(in
…)`), by a test over the `use` paths, by a lint of its own -, the separation would be a convention a
step holds, while within one crate a component can name all of the service: fine within a circle,
not for the trust boundary.

## 6. Wiring

**One container, two lifetimes.** Services live as long as the process, one provider per interface,
built once in the order their uses ask for. Components live as long as their owner, many providers
of a facet, built on demand. Both are declared alike - what is provided, what is used, what is
needed - and resolved alike: by type, cycles refused naming both, everything registered once. An
owner's container has the process's as its parent: a component's `uses` is resolved there, its
`needs` in its own graph. One engine carries both in the prototype (`graph.rs`): the same nodes, the
same lookup with the reach, the same refusal of cycles; what is the owner's container's alone is
small - which components the facets its owner asks for accept. Left out there: singles with their
defaults, parameters, `ref`s and fail policies. The `ref`s, defaults and parameters the components
service resolves before the microkernel builds (section 8); singles and fail policies the engine has
still to carry. Today they are two, `Services` and the `ComponentRegistry` with its graph. The
components' engine lies in `caelumora-factory` (decided 2026-12-24, issue 724): the registry, the
plan of a configuration and the graph, which the components service builds an owner's container on;
the consolidation after step 7 makes the two one mechanism on it where they differ only in it.

**Held, not fetched.** A factory is handed a `Wiring` for as long as it builds, and keeps what it
took as fields (issue 229); no client is handed the microkernel, nor a registry to look up later. A
procedure is no exception any longer (issue 593, section 7). The types hold it: the `Wiring` borrows
the graph being built and is not `Sync`, so nothing a factory builds can keep it - a `compile_fail`
example of the prototype. A frontend is no exception either (question 6): it declares what it uses,
and `Microkernel::frontend` builds it of that once, refusing a use undeclared or of a reach that
does not admit `Frontend`. The program builds its frontends after the microkernel, as many as it
runs - the tests build several against one microkernel.

**The microkernel links no domain.** It knows type ids, names, roles and the order of building.
What a component is configured with - a `ComponentDescriptor` - is data the microkernel reads by
kind name and parameters, as the `ComponentRegistry` does, without knowing a personality: which
container an owner builds, and from which configuration, is the owner's service's.

**Every plugin claims its section** (decided 2026-12-18, question 16). The configuration is one
tree, read by the program from its file; each plugin claims its section by name as it registers
(`PluginBuilder::section`) and reads it as a type of its own crate, and the program claims its own -
the server's, the log's - from the `MicrokernelBuilder`, before it builds. A section claimed twice
is refused naming both claimants (`RegisteredTwice`), one none claims is refused as the microkernel
is built (`SectionUnclaimed`), and one that cannot be read names its key (`SectionUnreadable`): the
rule of the plugins' sections today (issue 323), now the one way for every service. `AppConfig`
leaves the domain, which knew every service's section: a service's section is the service's, and a
new service changes nothing but itself; what is checked as the configuration is read today - the
compartments, the roles, the approvals - is checked as it is claimed, still at startup. The trust
holds here too: a plugin the program lists as `agents` claims under the section `agents` alone, as a
library claims under `libraries` today, so that nothing of the agent side reads the secrets' or the
policies' sections. A section of the agent side named as one of the platform's is a section apart
(`skills`, `agents.skills`), not a conflict; `agents`, and every name with a dot, the platform
cannot claim (`SectionReserved`). The files change: `plugins.model` becomes `model`, a library's
`libraries.x` becomes `agents.x`, and the configurations in use, `examples/` and CONFIGURATION.md
with them.

## 7. The concepts of today's kernel in this picture

**A service is whole alone; procedures orchestrate across services** (decided 2026-12-18). Every
service offers two interfaces. Its main interface - views and complete acts - is usable alone: an
act asks in the caller's name and is whole or nothing, and where it changes several of its own
objects it is a procedure of the service's own, which takes its locks as any procedure does. Its
*steps* (`…Steps`, which take the place of the building blocks) are what a procedure across
services is made of. They solve the problem of a saga, and their signatures say so:

```rust
/// What a procedure changes of a user, step by step.
pub trait UserSteps: Send + Sync {
    /// Renames the user `locked` covers; taken back, the name before is restored.
    fn rename(&self, locked: &Locked<'_, UserId>, id: UserId, name: &str)
        -> Result<Compensated<()>, IdentityError>;
}

/// What a step did, with how it is taken back: its value comes out into a `Compensation` alone.
#[must_use]
pub struct Compensated<T> { /* value, undo */ }

impl Compensation {
    /// Keeps the step's undo, run if the procedure fails, and hands out what the step did.
    pub fn keep<T>(&mut self, step: Compensated<T>) -> T;
}
```

`Locked<'l, K>` is the proof that an exclusive lock covering the object is held - its isolation;
`Compensated<T>` is how the step is taken back - its atomicity. A step locks nothing and asks
nobody: the holder of the lock asked ahead. It is whole or nothing by itself and returns
`Compensated` only when it succeeded, having undone itself where it failed, so that nothing is left
half done where a caller lets its failure pass - the reason issue 639 kept the `Compensation` out of
the interface of `Lifecycle`, which this keeps. A step on an object checks that the lock covers it
(`Locked::covers`); a step that makes an object locks the name it is made by and takes it from the
proof (`Locked::key`). Whoever holds the lock may take the steps - a procedure of the orchestrator,
or a service's own act -, and the locks are had through the executor alone (decided 2026-12-18),
which hands a procedure its locks as `enumerate` asks for them: tried, deferred on a conflict, never
waited for while something is held. Each step can be taken back alone in the tests of its service,
without a procedure.

**Locks and leases are one service** (decided 2026-12-18). A lock keeps other procedures of the
process from what one works on, shared or exclusive, for as long as the procedure runs; a lease
keeps the other processes that share the stores from a whole session, for as long as anyone here
needs it - the session's run, or a procedure locking something within it (issues 554, 659). A lock
on a session is not whole without its lease, which is why the lock table leases a session as it
locks a key within it (`Locks::lease` today), and so no procedure can forget it. The lock service
(`caelumora-locks`) holds both - the lock table, and the leases of this process, one per session,
shared by their holders (`SessionLeases`) -, and the executor, which defers a procedure on a
conflict. The leases' backend is the lock service's, no longer the store service's - `SessionLocks`,
which `caelumora-store-home` implements by a lock of the file system per session that ends with the
process, and registers with the lock service as it registers its storage of content with the content
service. The session's run takes its lease from the lock service, by an interface reaching
`Service`. Such a lease does not expire as leases elsewhere do: it ends as its last holder lets it
go, or with the process; a backend without such an end - a database - would need one.

**Where an object of the session graph lies is its address** (issue 556, decided 2026-12-18). Today
an object is passed on by its id alone, and a backend that lays out what encloses it (`home`)
searches for it. The sessions service holds the session of every channel it touches, and its stores
are its own (section 7, issue 685), so they take the address where they took the id, without a
change of 21 methods beside them:

```rust
/// Where a channel lies: its session, and itself.
pub struct ChannelAddress { session: SessionId, channel: ChannelId }

/// An object of the session graph by its path from the top.
pub enum SessionAddress {
    Session(SessionId),
    Channel(ChannelAddress),
    Thread { channel: ChannelAddress, thread: ThreadId },
    Participant { session: SessionId, actor: ActorId },
}

impl SessionAddress {
    /// The address it hangs under; `None` for a session.
    pub fn parent(&self) -> Option<SessionAddress>;
    /// The session it lies in, whose lease a lock within it takes.
    pub fn session(&self) -> SessionId;
}
```

A channel's address is taken by its document (as `Address<Channel>`, where the events took a tuple),
its states (`StateKey`: a `ChannelAddress` and a holder in it), its history and transcripts, the
notes of an agent in it - today below the data directory, apart from the session's, now with the
channel -, the origin of what an agent remembers (today a channel and its session's privacy) and the
keys of its attachments; `home` derives `sessions/<s>/channels/<c>` from it, and the directory of
channels without a document goes. A thread and a participant have no document of their own: their
addresses are what a lock names. `Stored::Parent` stays as it is, and `Address<T>` the address of a
kind, now of a type with a name. What is referenced by id across subjects and lies in a scope - a
session's project, an agent or a personality in a scope - carries no address: its scope is a value
of its document and changes as a project is lifted out, and ids that carried their place could not
be kept by what moves (issue 335). It is searched as today, on the first touch and then remembered;
an index of the backend that only hints, checked against the document found, is the remedy once a
measurement asks for one. The stores take the address as the sessions service's are cut (section 11,
step 5), not before.

**A lock names what it holds by its key** (`LockKey`, decided 2026-12-18):

```rust
/// What a lock names: told apart from another key by its type and value, never by how it reads.
pub trait LockKey: Clone + Eq + Hash + Display + Send + Sync + 'static {
    /// The key it hangs under, locked shared with it; `None` at the top.
    fn parent(&self) -> Option<Self> {
        None
    }
}
```

Keys of two kinds never meet however they read, and the lock service knows none of them. Today the
keys are one enum of the procedures (`Key`), of the session graph and the projects alone; it gives
way to the sessions service's address (`SessionAddress`) and the projects' id (`ProjectId`). No
procedure locks users, groups or agents today. A key is no part of the contract of the stores, whose
kinds stay `EntityKind`; it lies in the domain's vocabulary all the same, where `ProjectId` can
implement it.

This reopens step R1 of issue 593, which took `Admitted` out of the signatures: *"what holds the
objects lies around them, in the executor"*. Three arguments are new. `Admitted` proved that a
building block was called in carrying a procedure out, not which object was held; `Locked` proves
the object, and the step checks it. `Admitted` failed by its spread, over building blocks within
the loops and managers that passed a call on; `Locked` is asked by the steps alone, the interface a
service offers past its crate. And past a crate the signature is the one place a precondition can
be stated and held.

**What another service registered goes with the holder, in the holder's procedure** (decided
2026-12-18, question 13). Most changes across services today run through an extension point of the
holder's kind: the groups of who belongs to a session, a channel or a project, and a session's own
project, as dependent parts of its lifecycle (`DependentPart`); what lies in a scope (`HeldKind`,
which becomes generic in its holder as the others are, `HeldKind<H>`, so that the sessions and the
projects each hold their own; decided 2026-12-18); a project's sessions (`Within`). Such a change is
the holder's own procedure. The holder's service defines the extension point, in its `api`; the
other service implements it and registers it, and the holder's service links nothing of it - the
dependency is turned round, so the commands of a session, which take participants in and let them go
and so change their groups, stay within the sessions service and have no orchestrator above them to
call. An extension point is a step: it takes the proof of the holder's lock, which covers what goes
with it, and returns how it is taken back. What lies in a scope is deleted and restored whole or not
at all thereby, which today it is not - what was deleted before stays deleted -: a change of
behaviour. The holder's service gathers the providers by `ServiceDecl::needs`, as a component
gathers the providers of a facet. An interface many services provide is no error where a service
gathers it so. It is handed to that one service alone (decided 2026-12-18): the microkernel refuses
a second service that gathers it and any client that `uses` it, naming the holder (`NotTheHolder`),
since whoever reaches it takes steps on the objects of its providers without the role `Procedure`. A
provider must not use its holder's service, or the two cannot be built one before the other - the
microkernel refuses it as a cycle -; the prototype's groups register their dependent part of users
(`UserCompanion` there) as a service apart from their views, which read the users, the two sharing
one store. One subject may so register several services in its crate: two subjects, two crates
(section 5) counts subjects. That the holder's crate links no crate of its providers is held by
Cargo, which refuses a cycle of crates, not by the script, by which a service may link any service.

The orchestrator (`caelumora-procedures`) holds what is left: the procedures that call several
services directly and are no one subject's - making a session of a template, with the agents and the
workspace it names (`session::Create`), moving a session to a project of its own or a shared one
(`Move`), attaching and detaching a workspace -, some 840 lines today, with the resolution of what a
template names (`template.rs`), whose one caller is `session::Create`. It reads the template by the
views of the templates service (`caelumora-templates`, decided 2026-12-18): what a session can
become before there is one is a subject of its own, which the sessions service does not use. It is
the platform's general client of role `Procedure`, not the only one (question 5); its clients are
the frontends, and no service. A procedure is handed, in place of `&Kernel`, the interfaces its
plugin declared (issue [682](../issues/682-what-is-left-of-the-session-manager.md)); an undo holds
what the work it takes back uses - the services' lifecycles and steps -, not the kernel, and not the
executor: it runs within the procedure, under its locks. Whoever carries procedures out - the
orchestrator, a subject listed with `procedures`, a frontend, a follower - hands them to the
executor (decided 2026-12-18), which defers one on a conflict; a procedure under way is never handed
it, as it would wait for another while it holds its own locks, and would no longer be whole or
nothing. The types hold most of it - a procedure is given its locks and the steps as it runs, never
the executor -; where one carries an `Arc` of it all the same, the executor refuses a run asked for
within another (`ProcedureError::Nested`, by the procedure its task carries out), as it does today.

**Views are each service's.** A service offers the node of its kind and its edges; an edge to
another service's node is an extension trait over that service's views, as a plugin extends the
kernel's today (`ChannelView`, `ProjectView`). `Views` as one type holding fourteen services goes
(issue [664](../issues/664-views-hand-out-running-loops.md), part 2): each service's views hold what
they read. The store a node reads by is the service's own (issue
[685](../issues/685-the-views-find-each-kinds-store-by-hand.md)), not handed out through its manager
and not found in a directory of the stores.

**The `ControllerManager` dissolves into its subjects** (decided 2026-12-19). Today
`controller/manager.rs` bundles five things for every kind: a `LiveRegistry` per kind - agents,
personalities, users, workspaces, projects, sessions, channels, channel states, the users' channel
states - with typed accessors; one follower, one subscription to everything reloading four of them
(`Follows`, `follower.rs`; since step 3 a subscription per kind, `SharedControllers::follow`); the
check on handing out (`require_readable`); what the controllers are built of - the stores, the bus,
the policies, the storages, the state and history stores, the participants' groups -; and reads
across kinds (`agent_exists`, `read_channel_state`, an actor's name). It knows every controller type
because it carries all these roles for all kinds. Each goes to its owner:

| Today, in the `ControllerManager` | Then |
|---|---|
| a registry per kind, typed accessors | each service holds the registry of its own kind, its manager hands its controllers out typed: the agents service agents and personalities, the identity service users, the workspaces, the projects, the sessions service sessions, channels and their states; the groups service makes a team anew at every hand-out, as today |
| one follower of everything | a follower per service, each following its kind's events by `SharedControllers::follow`, started as it opens: four subscriptions instead of one - since step 3 already -, the bus is what is shared, the following its owner's |
| the check on handing out | the entity machinery's, applied by every manager |
| what the controllers are built of | each service's own uses |
| reads across kinds | their owners: `agent_exists` the agents service's, `read_channel_state` and an actor's name the sessions service's, which holds the kinds of actors (section 8) |
| a typed central lookup | the microkernel's, by interface type, knowing none of the types: one service reaches another's controllers through that service's interface, a declared use whose reach is checked |

The REST server's eight uses of it go to each service's interface, the sessions service's with its
client API (step 6, issue [673](../issues/673-the-rest-routes-act-on-running-loops.md)). No facade
is kept for them in the meantime: a layer that only forwards would be a second way to the same
controllers.

**The sessions service's client API replaces the running loops.** A frontend is handed no
`SessionLoop` or `ChannelLoop`: what it changes it changes by a procedure or an operation of the
sessions service in the participant's name, what it shows it reads through the views (issue
[673](../issues/673-the-rest-routes-act-on-running-loops.md), for the REST server and the terminal
alike). *Layers* allows frontends the running channel they opened today; that row changes. The
frontends reach far past their row today - in production code the REST server the
`ControllerManager` 8 times, the managers of workspaces, groups and agents 13, those of attachments
and projects once each and the entity stores 2, the terminal the entity stores 2 and the
`ControllerManager` and three managers once each -, and each such use, once declared, is refused by
the wiring: the frontends' declarations are the measure of what the sessions service's client API
has to offer, and they hold it once it does.

**A frontend is handed one API per subject** (decided 2026-12-21). What a frontend does with
sessions it does by `Sessions`, a trait in the module `api` of the sessions' crate, with projects by
`Projects`, and so on. Whether an act is an operation of the subject's service or a procedure across
services is its implementation's to decide, not the frontend's to know. A subject whose acts are all
its own provides its API itself, as the plugins' subjects do (skills, artifacts, notes, memory). One
with acts across services has it provided by `caelumora-procedures`, which forwards what is the
service's own and carries the rest out as procedures; each interface has one provider, and which it
is the wiring decides. The forwarding draws the frontends' boundary, a list of grants, and repeats
no logic. Not the sessions service providing it and gathering the acts across services by an
extension point: their provider uses the sessions' steps, a cycle (section 7). `Procedures` is then
no interface: the procedures are the inside of their crate. The crate keeps its name, which says
what it is made of; `caelumora-api` stays the general API into the agent side, and *API* names the
concept of section 4, which the subjects' traits are, not the layer that implements them.

**A person's actor is a kind of actor of its own** (decided 2026-12-18, question 11). The actor of a
user (`UserActor`) speaks the actors' protocol already, as an agent's does - what it says it sends
as `ActorEvent`s in `Envelope`s, of the domain, and what an actor is stands in
`caelumora_api::actor` -, and an agent's actor lies past the sessions service already, built by the
kind its plugin registered (`AgentKinds`, issue 370). The person's goes the same way, into a crate
of its own (`caelumora-persons`): `AgentKinds` becomes the kinds of actors, an extension point of
the sessions service that the persons and the agents register with, and the channel knows no actor
by name - issue 649 in the structure. Four couplings are cut for it, each a use of today's
`pub(crate)`, none a boundary: the channel builds it by name (`ResolvedKind::User`); it reads the
running channel (mentions, classification, the threads taken part in, the naming of attachments),
which the `ParticipantRuntime` offers instead, its methods public and its constructor the sessions
service's, as `Locked`'s is; two commands send in the person's name (`person()`, by `/nudge` and
`/workspace run`), by an interface of the sessions service the person's actor implements; and the
frontends, which take it by a downcast (`ChannelLoop::user_actor`), link its crate. Its public
methods - say, change, revoke, reclassify, ask again, run a command, answer, follow (`watch`) - are
what a person does in a channel: the core of the sessions service's client API for persons, built
with it (section 11, step 6). It stays on the platform, of role `Service`: what only the platform
may say - a call's result as what the person did (`send_call`) - stays its. The internal actors, the
approver and a thread's delegate, stay the sessions service's: their rules are the channel's. What
only persons may do hangs on the actor's identity (issue 649 b), not on where its code lies, and the
circle of the agent side keeps its name: a circle names how far code is trusted, not in whose name
it acts.

**A subject's routes are a frontend of their own** (decided 2026-12-18). Today a plugin brings its
routes by the feature `server` (`RestPlugin`): the service's crate links its frontend, and the
routes fetch the service from the kernel (`kernel.services().get::<SkillManager>()`), past what a
frontend declares (question 6) and against issue 229. A subject's routes are a crate of their own
(section 5), built as a frontend: they declare what they use (`FrontendDecl`), are built by
`Microkernel::frontend`, and hand the REST server their router.

```rust
/// What serves routes of its own in the API, built as a frontend of its own.
pub trait RestRoutes {
    /// Its routes, below the path the API is served at.
    fn routes(&self) -> Router;
}
```

The program builds them and gives them to the REST server, as it lists `rest_plugins` today; the
microkernel needs no extension point for it, and the reach of each subject's routes is measured on
its own. A plugin the program adds still brings its routes (issue 323).

**Extension points stay facets, alternative implementations stay backends.** Many components
contribute to a facet; one backend per configured name serves a service. A service whose whole
implementation may be replaced - the identity of users by a directory (issue 27) - is a service
another plugin registers in its place, under the same interface: the microkernel refuses two.

## 8. The services and their crates

A first cut by the rules of section 5, decided 2026-12-18 as the cut to begin with, and with
questions 13 to 16 of section 10; what is still uncertain stands in the last column.

**The microkernel and the libraries.**

| Crate | What it holds | From |
|---|---|---|
| `caelumora-microkernel` (new) | the microkernel, the crate of its circle: wiring, circles and roles, reach, registration | parts of `KernelBuilder`, `Services`, `ComponentRegistry`, `registration.rs` |
| `caelumora-domain` | the vocabulary: ids, values, messages, classifications, `SecurityAttributes`, the addresses of the session graph, `LockKey` | stays, smaller, without `AppConfig` |
| `caelumora-entity` (new) | the entity machinery: `Lifecycle`, `StoredDocument` and `Writing`, the registry of controllers, `Compensation`, `scoped`, `Dependent` | the kernel |
| `caelumora-rest-api` | the wire of the sessions service, on which the subjects' wires build | stays |
| `caelumora-logging` | the setup of the log | stays |

**The services of the platform.**

| Crate | Service | From | Uncertain |
|---|---|---|---|
| `caelumora-sessions` | the sessions service: sessions, channels, threads, the internal actors - approver, delegate - and the kinds of actors the others register as, moderators, the session's commands, outboxes, transport, the attachments of messages, and its own procedures - of sessions, channels, threads and participants, their cascades among them - some 43,000 lines, 21,000 of production code, without the person's actor and the leases, with the orchestrator's 690 lines of `procedure/session.rs` | `session/`, `channel/`, `actor/`, `moderator/`, `command/`, `transport/`, `attachment/`, their parts of `controller/`, `view/` and `procedure/` | - |
| `caelumora-procedures` | the orchestrator: the procedures that call several services directly - creating a session of a template, with the resolution of what the template names, moving it, attaching a workspace -, and the APIs for frontends of the subjects whose acts cross services | some 690 lines of `procedure/session.rs`, the 150 of `template.rs` | - |
| `caelumora-templates` | the session templates: kept, read as far as a user may start a session of them (issue 106), taken from the seed; the entity stays in the domain, as it builds a `Session` and the wire names it | `EntityStores::session_templates`, the reading of `routes/templates.rs` | - |
| `caelumora-locks` | the lock table, the executor that defers on a conflict, the proof `Locked`; the leases of sessions against the other processes that share the stores, and their backend (`SessionLocks`, section 7) | `procedure/locks.rs`, `executor.rs`, `session/leases.rs`, `caelumora-store/src/sessions.rs` | - |
| `caelumora-store` | persistence: the entity, state, history and transcript stores | stays | - |
| `caelumora-security` | the policies - access, confidentiality, privacy -, `SecurityContext` | stays, without the secrets | - |
| `caelumora-secrets` | the `SecretManager` and the vaults | `caelumora-security`, the kernel's `secret/` | a subject of its own: "the policies and also the secrets" |
| `caelumora-events` | the event bus: `Events` to read, `Publisher` to publish | `event.rs` | - |
| `caelumora-identity` | users, authentication, the user backends | `user/`, `controller/user.rs` | - |
| `caelumora-persons` | the actor of a person in a channel, a kind of actor the sessions service builds by the kinds registered with it: what a person says, changes, revokes, runs and answers, and how a frontend follows the channel for them | `actor/user.rs`, `actor/user/` | built with the client API (step 6) |
| `caelumora-groups` | teams | `group/`, `controller/team.rs`, `view/group.rs` | - |
| `caelumora-agents` | agents as entities, personalities; the name taken from the agent side's runtime, which becomes `caelumora-cognition` | `agent/`, `controller/agent.rs` and `personality.rs`, `view/agent.rs` | - |
| `caelumora-projects` | projects, and their procedures - deleted, restored and purged with the sessions within them, which the sessions service registers (`Within`) | `project/`, `controller/project.rs`, `view/project.rs`, `procedure/project.rs` | - |
| `caelumora-workspaces` | workspaces, their storages, processes, the reaper | `workspace/`, `controller/workspace.rs`, `view/workspace.rs` | reaches into the sessions service (`SessionLoop`): cut last |
| `caelumora-content` | where binary content lies: the storages, their backends (`local` here, `home` a plugin's), the key spaces of their owners; beneath the sessions service and the artifacts | `content/`; `local_file.rs` went to `caelumora-commons` (issue 726) | the key spaces as the service's (section 4) |
| `caelumora-components` (new) | containers built of configurations: the component bundles a `ref` names, the check of endpoints; the `ref`s, defaults and parameters planned by the factory's `ComponentPlan` (issue 724) | the part of `component/` that knows the domain | the gap the prototype found (section 6) |
| `caelumora-seed` | demo data at startup; the sections of its files, an extension point the services register with (`SeedSection`) | `seed.rs` | - |
| `caelumora-model` | the platform's models | stays | - |

The plugins of the platform that bring backends or components alone stay as they are:
`caelumora-store-json`, `-home` and `-postgres`, `caelumora-model-ollama`, `-comfyui` and
`-systemone`, `caelumora-open-terminal` and `caelumora-decision`, a component of the channel.

**The subjects in several circles**, one crate per boundary (section 5), each in a directory of
its own:

| Subject | Service | Domain: entities, API into the agent side, wire | Agent side | Routes |
|---|---|---|---|---|
| sessions | `caelumora-sessions` | the general ones: `caelumora-domain`, `caelumora-api` (`ActorRuntime`, `WorkRuntime`, `Situation`, the readers), `caelumora-rest-api` | `caelumora-cognition`, the agent side's runtime | the REST server's own |
| skills | `caelumora-skills` | `caelumora-skills-domain` | `caelumora-skills-agent` | `caelumora-skills-rest` |
| artifacts | `caelumora-artifacts` | `caelumora-artifacts-domain` | `caelumora-artifacts-agent` | `caelumora-artifacts-rest` |
| notes | `caelumora-notes` | `caelumora-notes-domain` | `caelumora-notes-agent` | `caelumora-notes-rest` |
| memory | `caelumora-memory` | `caelumora-memory-domain` | `caelumora-memory-agent` | - |
| sub-agents | `caelumora-subagents`, of role `Procedure` (question 5) | `caelumora-subagents-domain` | `caelumora-subagents-agent` | - |
| workspaces | `caelumora-workspaces` | `caelumora-workspaces-domain`: files, shell | `caelumora-workspaces-agent`, today `caelumora-tool-workspace` | the REST server's today |
| texts | `caelumora-prompts`: the catalogue built of the texts and variants the plugins bring | `caelumora-prompts-domain`: the catalogue, its rendering (decided 2026-12-18) | - | - |
| models | `caelumora-model` | `caelumora-model-domain`: the clients of language, image and decision models | - (the component `language_model` is the platform's) | - |

The sub-agents bind their writer to every session today (`extend_writers`): a provider of an
extension point of the sessions service that uses the sessions service's steps, a cycle by the rule
of section 7. Cut in step 5, the component would take its session from the `Turn` instead.

`caelumora-api` and `caelumora-rest-api` stay as they are, the general API into the agent side and
the wire of the sessions service; whether they follow the pattern is seen as the sessions service is
cut.

**The plugins of the agent side alone** stay as they are: `caelumora-compaction`, `caelumora-a2a`,
`caelumora-functions` and the tools of `caelumora-tool-attachment`, `-image`, `-mcp`, `-openapi`
and `-web`. **The frontends and programs** stay too: `caelumora-rest-server`, a frontend;
`caelumora-app` and `caelumora-tui`, programs, the terminal a frontend as well; `caelumora-web-ui`.

Some 67 crates in place of 34: the microkernel, the entity machinery and fourteen services out of
the kernel, the secrets and the texts out of the security and the domain, and one to three crates
more for each subject in several circles. The kernel of some 75,000 lines, tests included, is gone;
its largest heir is the sessions service, of some 43,000, and 21,000 of production code.

## 9. Decisions this reopens

| Decision | What changes | The new argument |
|---|---|---|
| The crate cut (review of 2026-11-29, Appendix B) | the kernel transposed from layers to subjects, its subjects to crates | one pattern for the kernel's services and the plugins'; a cut that the directory tree and the manifests show |
| Kernel and library (516, 517) | kept, held by crates: the circles say which crate may link which, checked by a script over `cargo metadata` in place of `library-deps.sh`; the fine reach is the wiring's | the implicit rule "the kernel's crate is the kernel's" cannot hold once the kernel is several crates |
| Services for components (296) | `uses` checked by reach, not by origin | the same rule for services and components |
| Services held (229) | kept, held by the wiring: no lookup after build | - |
| Procedures handed `&Kernel` (593) | handed the interfaces they declared | nothing is left to hand once today's kernel is cut into services |
| No store as a service (685) | a store is a service's own; a plugin's store reaches as far as any service's | reach answers what 685 rejected on reach |
| A library's `provide` and `config` (525) | a library's `provide` is a service of the agent side, registered as every plugin's and reaching the agent side alone (`ReachesBeyond`); its `config` a section claimed under `agents` (question 16) | a library is a plugin of the agent side (section 4): what it registers and claims is what every plugin does |

## 10. Open questions

1. **The names of the crates** - decided 2026-12-18: the microkernel is `caelumora-microkernel`
    for good, its types `Microkernel` and `MicrokernelBuilder`; the sessions service is named by
    its subject (`caelumora-sessions`). "Kernel" names today the circle that decides - "the kernel
    decides, the agent side asks" (issue 656), the platform now -, which the microkernel is not,
    and some 690 issues, never rewritten, mean today's kernel by `caelumora-kernel`: the name goes
    with today's kernel, whose last part becomes the sessions service.
2. **Reach at compile time: crates or features** - decided 2026-12-18: the compiler holds the trust
    boundary by crates, without features; the wiring holds the fine reach; two subjects, two
    crates (section 5).
3. **Traits only where there is a reason** - answered by the prototype: an interface is a trait
    where one implementation is handed out with several reaches, where the agent side is given it,
    or where it has several implementations; a concrete type otherwise (section 3).
4. **One container** - answered by the prototype: one engine carries both, with the gaps of section
    6.
5. **Several roles for one client** - decided 2026-12-18: one role per client; `Procedure` is a
    role several plugins may be given, not one crate. Of the cases today, the commands of a session
    and the session follower run the sessions service's own procedures (question 13), a frontend
    runs a command by the sessions service's API, and the terminal is a frontend alone (question
    6). What is left are the sub-agents, whose writer makes an agent and opens a thread with it
    (`Starting` in `caelumora-subagents`): a subject whose own acts cross services, listed with
    `procedures` beside the orchestrator, providing what it offers others whatever its role. A
    subject that needs both what `Service` alone reaches and the steps brings two plugins, one per
    role; none does today.
6. **What a frontend declares** - decided 2026-12-18: what it uses, as a service does; the program
    builds it once by `Microkernel::frontend` (sections 3 and 6).
7. **Trust between the roles of the platform** - decided 2026-12-18: every role is given by the
    program, `Procedure` included (section 3).
8. **One declaration of the reach** - decided 2026-12-18: the fine reach is declared in the code
    alone, the workspace's table naming a crate's circle (question 2); that an interface reaching
    the agent side lies in a crate it may link is checked by nothing of its own, as a reach
    declared otherwise is without effect and what matters the compiler holds (section 5).
9. **What an owner gives its container** - decided 2026-12-18: what it provides for the
    container's lifetime, each value with its reach, as a parameter of `container`
    (`OwnerProvided`, section 3); the agent side's runtime is none of it (issue 128).
10. **Where the contract of the stores lies** - decided 2026-12-18: in the domain, as today
    (section 4); the prototype, which had put `Stored` beside the entity machinery, follows.
11. **A user's actor** - decided 2026-12-18: a kind of actor of its own, in `caelumora-persons`, on
    the platform, registered with the sessions service as the agents' kinds are; the circle of the
    agent side keeps its name, as a circle names the trust in code, not the identity of an actor;
    the enforcement is alike for every actor already (`ParticipantRuntime`, `Acting`, issue 516)
    (section 7).
12. **A side of a plugin left out** - answered by question 14: a subject on both sides brings a
    plugin of each side, in crates of their own, and a program without agents lists the platform's
    alone.
13. **Which procedures cross services** - decided 2026-12-18: a service's own procedures are its
    own, those that call several services directly the orchestrator's, by steps; a change through
    an extension point of the holder's kind is the holder's own procedure (section 7). Measured on
    today's procedures: of some 5,500 lines of production code, the executor and the locks left
    out, about 690 call several services directly; the rest changes another service's objects
    only through `DependentPart`, `HeldKind` and `Within`, or not at all. Counted as the
    orchestrator's, those would have made the commands of a session clients of the orchestrator
    above it, a cycle.
14. **The names** - decided 2026-12-18: circles (`Microkernel`, `Platform`, `Agent`, the outside)
    and roles within them, two axes (section 4); an API is a service's interfaces into one circle;
    a subject is one crate per boundary, in a directory `caelumora-<subject>/` - the service named
    by the subject, `-domain`, `-agent`, `-rest` (section 5); a subject's routes are a frontend of
    their own (section 7); the platform's agents are `caelumora-agents`, the agent side's runtime
    `caelumora-cognition` (section 8).
15. **Attachments and content** - decided 2026-12-18: two subjects. The content is a service of
    its own beneath the sessions service; the attachments are part of the messages, and so of the
    sessions service (section 4).
16. **The sections of the configuration** - decided 2026-12-18: a concept of the microkernel's,
    free of the domain; every plugin claims its section, the agent side under `agents`, and
    `AppConfig` leaves the domain (section 6).

## 11. The way there

Not a rebuild: the microkernel and the pattern are new, built from nothing in the prototype; the
code moves into them in steps, each without a change of behaviour unless it names one. A small
service whose inside does not carry may be written anew behind its new interface, its tests
holding what it did.

0.  **Before.** Issue 690 has landed and `main` is merged into this work's branch (`78cd3541b`), the
    measurements taken again on it; no other work runs beside this until the plan is decided. Then,
    from the open issues of epic 632: 681 is closed (its step 2 goes with 685 into this design); the
    leaks across future boundaries are closed - 664 parts 1 and 3, now that 690 has decided what is
    left of `SubAgentWriter`; 556 is decided with this design (section 7), since its answer changes
    the stores' interface.
1.  **The prototype**, and the decisions of section 10.
2.  *Folded into step 5* (decided 2026-12-19): the microkernel comes with the first service it
    wires, not beside a kernel registered as built, which would check nothing - see step 5.
3.  **The entity machinery** out of the kernel into a library, `caelumora-entity` (issue 694):
    `LiveRegistry` and the shared controllers of a kind made public there (`SharedControllers`,
    made by a `ControllerLoader`), with the following and the check on handing out. After it, a
    step of its own: the memory's and the notes' reservations stored (issue 684).
4.  **The kernel transposed within its crate**, from layers to subjects: `group/` holding its
    manager, controller and views, and so for every subject. No crate moves yet, and the cut can be
    seen before it is made. The `ControllerManager` dissolves completely (section 7): each subject's
    module holds its registry and its follower, and every caller, the REST server included, is
    changed to its subject's manager - no facade kept until step 6.
5.  **The subjects into crates of their own**, as section 8 cuts them, one step each. The first
    brings the microkernel ([its plan](2026-12-18-service-architecture-first-move.md)): its
    crate, and five services wired by it, made, then opened (section 3) - the policies, the event
    bus in `caelumora-events`, the secrets, the stores, which open themselves, and the kernel, which
    uses the four and loads its seed as it opens; all but the bus are registered by the kernel's
    plugin `KernelPlugin` (decided 2026-12-20) -; the programs listing their
    plugins by one function their tests share. Then the locks, the secrets, the texts, the seed,
    the users, the groups, the platform's agents - the agent side's runtime renamed
    `caelumora-cognition` first -, the projects, the content, the templates, the components, the
    orchestrator, then the workspace; each subject in several circles into its crates, one per
    boundary (section 5), its features removed and its routes a frontend of their own; each
    service's section of `AppConfig` into its crate, claimed by its plugin, the files changed with
    the last. Each move takes its subject's module with it: its registry, its follower and its
    manager (step 4). `KernelPlugin` holds today's kernel as one service while it is cut: it
    registers one service fewer with each move, the kernel wired what it made before - the
    policies too, which it registers beside the kernel until the groups leave it (the plan's
    question 7). The stores need a step too, whose place in this order is open: before a second
    service uses them, they hold the policies their stores check by. With the last move, what is
    left of today's kernel is the sessions service (`caelumora-sessions`, section 10), and
    `KernelPlugin` its plugin, named by its subject.
6.  **The sessions service's client API** (673, for the REST server and the terminal), and *Layers*
    changed: the frontends declare their uses, which measure what the API offers (section 7). With
    it the person's actor into `caelumora-persons`, `AgentKinds` into the kinds of actors.
7.  **One container**: the `ComponentRegistry` into the microkernel's engine (question 4), with the
    singles and fail policies it has still to carry (section 6). Since issue 724 the registry, the
    plan and the graph lie in `caelumora-factory`, and the microkernel's wiring is put on them
    instead (decided 2026-12-24).

What of epic 632 is open and does not cut a boundary - 660, 661, 662, 665, 669, 670, 675, 676, 683
and 682's log of ids - is the sessions service's own or the REST server's and waits, or is taken by
priority, outside these steps; 678, 684, 685 and 682's other parts are answered by this design.
