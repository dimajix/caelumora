# A prototype of the service architecture

The design of [2026-12-18-service-architecture.md](../2026-12-18-service-architecture.md) - a
microkernel that wires services and components by type and by reach, services each with an `api`
and an implementation of their own, the trust boundary kept - validated apart from the code base.
It is a workspace of its own, no member of Caelumora's, with stand-ins for the domain, the stores,
two subjects, the procedures, the agent side and a frontend. Its code is synchronous: nothing it
validates depends on `async`, which the real factories need (`register_async`).

    cd work/2026-12-18-service-architecture && cargo test && ./check-reach.sh

## What it is made of

| Crate | Circle or kind | What it holds |
|---|---|---|
| `microkernel` | Microkernel, linked by every circle | `Circle`, `Role`, `Reach`, `Plugin`, `PluginBuilder`, `ServiceDecl` (with `needs`, for an extension point), `ComponentKind`, `FrontendDecl`, `Wiring`, `MicrokernelBuilder`, `Microkernel`, `Container`, `OwnerProvided`; one engine for services and components (`graph.rs`), an owner's components wired against the process's services and what the owner provides beside them; the sections of the configuration, claimed by the plugins and the program (`section.rs`); links no other crate of the prototype, of crates.io `serde` and `serde_json` alone |
| `domain` | library, linked by Platform and Agent | ids, `Refused`, the contract of the stores - `Stored`, `StoreError` (`store`) - and what a lock names, `LockKey` (`lock`) |
| `store` | Platform | `Store<T>`, the stores of every kind, in `src/api/`; each service makes its own here, where in Caelumora the store service hands them out |
| `entity` | library, linked by Platform | `Lifecycle<T>`, on the stores of `store`; `Compensated<T>` - what a step did with how it is taken back - and the `Compensation` that alone hands its value out (`keep`); `all_or_nothing`, which undoes what was kept where a later step fails |
| `security` | Platform | `SecurityContext`, `AccessPolicy` and `Acting` - in whose name an owner's components act later, which an owner provides its container, of the reach declared beside it (`<dyn Acting>::REACH`) - in `src/api/`, the policy and `SecurityPlugin` in `src/security/` |
| `bus` | Platform | `Events` (read, by frontends and services) and `Publisher` (announced, by services) in `src/api/`; one `pub(crate)` bus behind both and `BusPlugin` in `src/bus/` |
| `locks` | Platform | the one `LockTable` of the process and the proof of a lock held, `Locked<'l, K>`, of a `LockKey` told by its type and its value, in `src/api/`; `LocksPlugin` in `src/locks/` |
| `identity/domain` (`identity-domain`) | library, linked by Platform and Agent | what the identity service says of users in words every circle may name: in its module `agent`, `Directory`, what the agent side is shown of a user |
| `identity/service` (`identity`) | Platform | `Users` (views and acts - `rename` and `delete` lock for their own steps), `UserSteps` (the steps a procedure takes), `UserCompanion` (the extension point of what goes with a user, which other services provide), and `Directory` of `identity-domain`, one `pub(crate)` type behind the three it provides; claims the section `identity` (how long a name may be) |
| `groups` | Platform | `Groups` (views, reading the members' names through `identity`'s `Users`), `GroupSteps` with the key `GroupName`; `UserCompanion` (a user's memberships) as a node of its own; its kind on `entity` |
| `procedures` | Platform, role `Procedure` | the orchestrator - `Procedures`, reaching the frontends alone: renames a user and makes a group of the name, locked in the `LockTable`, asked ahead, each step's undo kept, undone where the second step fails |
| `agent` | Agent | the component kinds `greeter` (uses `Directory`), `catalogue` (needs the other tools), `briefing` (a prompt part); claims the section `agents.greeter` (how it greets); links `identity-domain`, not `identity` |
| `frontend` | Platform, role `Frontend` | declares `Users`, `Groups`, `Procedures` and `Events` (`Frontend::declared`), built of them by `Microkernel::frontend` |
| `scenarios` | program | the program's composition (`compose`, and `configured` of a tree, claiming its own section `server`), and the scenarios: `reach.rs`, `wiring.rs`, `procedure.rs`, `companion.rs`, `configuration.rs`, `owner.rs`, reaching what they set up by a frontend of one interface (`frontend_of`, in `tests/common/`) |
| `measure.sh` | - | the figures the design states about today's code, measured again on any later state of the repository: run from its root, it reads the tree, writes nothing, and prints each figure with the method it is counted by |
| `check-reach.sh` | - | the trust boundary at compile time, over `cargo metadata`: the circles and kinds of `[workspace.metadata.reach]`, and the circles a crate that other circles link names in its own `link` |

## What it showed

*   **The compiler holds the trust boundary, the wiring the reach between the platform's roles
    (question 2).** The prototype first held each interface's reach by a feature of its crate, one
    feature per reach. Features unify across a build of the workspace: a frontend that named
    `identity::api::UserBlocks` - the steps' name then - without enabling `blocks` compiled in
    `cargo build` and failed only in `cargo build -p frontend`, so a feature held a reach by the
    script alone. That is why crates were chosen, and the features are gone. The compiler now holds
    two things: the trust boundary, by crates - the agent side links no crate of the platform, only
    the domain crates it is handed (`identity-domain`), which the `compile_fail` example of `agent`
    shows -, and the implementation, by `pub(crate)` (`UserService`, `GroupService`, the policy).
    What crates give up: a frontend links `identity` whole and could name
    `identity::api::UserSteps`; only the wiring refuses to hand it out (`reach.rs`), and the wiring
    runs as every microkernel is built, in every test.
*   **Two subjects, two crates.** With crates holding the boundary, the crate is what makes the
    wiring the only path between two services: two services in one crate - `security` and `bus` were
    one crate, `foundation` - see each other through `pub(crate)`, past the wiring. A service may
    offer several interfaces, as `identity` offers three, and one subject may register several
    services, as `groups` registers its memberships apart from its views. A subject has a crate for
    each true boundary, in a directory of its own: the service (`identity/service`), its domain -
    what every circle may name of it, the interface the agent side is handed among it
    (`identity/domain`) -, and the agent side's plugin and the routes, which the prototype does not
    need.
*   **With crates, the rule for concrete types no longer held as written.** The bus, a concrete
    `EventBus` reaching services alone, could be made by every crate of the platform, which may all
    link `bus`. Restated: interfaces of different reach are different types, as the wiring tells
    them apart by type, so one implementation of several reaches is handed out by traits; what the
    agent side is given is a trait; a concrete type serves where one type carries one reach. An
    instance built past the wiring by trusted code - a microkernel of its own, as every plugin and
    `MicrokernelBuilder` are public - is a mistake that review holds, not the compiler.
*   **The bus has two reaches, so it is two traits.** The frontends read what changed - the REST
    server's streams of server-sent events, the terminal's display -, and only the services, whose
    objects change, announce it. `Events` reaches `Frontend` and `Service`, `Publisher` `Service`
    alone; one `pub(crate)` bus is behind both, and no crate but `bus` can make one. `identity`'s
    tests hand it a publisher of their own, which keeps what it was told.
*   **The `SecurityContext` is no part of the domain.** The domain is linked by the agent side, and
    the agent side must not build what decides in whose name; it moved into `security`'s `api`,
    which the agent side cannot link. In Caelumora it lies in `caelumora-security` already.
*   **The reach is declared once in the code; a manifest names only who links a crate.** An
    interface's reach is declared where its service is, in `ServiceDecl::provides`, and nowhere
    else. The program gives every crate its circle, or a kind, in two lists of the workspace; a
    crate of a circle is linked by its own circle, and one that other circles link says which in its
    own manifest - `microkernel` all three, `domain` and `identity-domain` the platform and the
    agent side, `entity` the platform -, a library always. Such a crate links only what every circle
    on its list may link: `entity` may link `store`, `domain` may not. The kinds are the program
    (`Program`), which links every crate, and the library (`Library`), which registers nothing.
    `check-reach.sh` refuses an agent that links `identity` or `entity`, the domain linking `store`,
    the microkernel linking `domain`, a crate given neither a circle nor a kind, and a library that
    names nobody; it passes the prototype. What it does not check: that an interface whose reach
    includes the circle `Agent` lies in a crate that circle may link.
*   **Circle and role are two axes** (question 14). The circle says how far code is trusted - what
    it may link, build and name -, and is held by the compiler, by crates; the role says what a
    client is within its circle, and is held by the wiring alone. A client is a pair: `Procedure`
    and `Frontend` of the circle `Platform`, `Service` and `Component` of either - a plugin's
    services and kinds are of the circle the program lists it in (`owner.rs`, `reach.rs`) -; a reach
    names roles within a circle (`Reach::of(Circle::Platform, &[Role::Service])`), every role a
    circle has (`Reach::circle(Circle::Agent)`: its services and components), or both (`and`), as
    `Directory`'s does; a role a circle has not - a procedure or a frontend of the agent side - is
    refused by `Reach::of`: where the reach is a constant (`<dyn Acting>::REACH`) it fails to
    compile, where a plugin builds it as it registers, it panics as the microkernel is built. The
    script knows the circle `Microkernel` too, as the microkernel crate lies in it; `Circle` gains
    it with the first service of that circle, such as a loader of plugins, as no client of it is
    wired yet. The circle Outside has neither: the microkernel wires nothing there. Which roles of
    the platform link which was checked by the script in the first rounds; it was no trust boundary,
    and is gone with them.
*   **Six clients hold the rows of section 5 without an exception** (`reach.rs`): the views, which a
    component of the platform reaches too, the orchestrator, reaching the frontends alone, a
    service's steps, the policies, the locks, the event bus, a subject's API into the agent side
    (`Directory`) and an extension point, which reaches no client but its holder, each reach exactly
    the clients section 5 gives them - `Frontend`, `Procedure`, `Service` and `Component` of the
    platform, `Service` and `Component` of the agent side; a service of the agent side is refused
    what reaches its circle's components alone. Each circle and role is the program's to give, never
    a plugin's to claim (decided after the first round of the prototype):
    `MicrokernelBuilder::platform`, `procedures` and `agents` give what a plugin registers its
    circle and role, a `ServiceDecl` names neither, and the same plugin that uses a service's steps
    is refused where it is listed on the platform and wired where it is listed as carrying out
    procedures.
*   **A frontend declares what it uses, and is built of it once** (question 6).
    `Microkernel::frontend` takes a `FrontendDecl` - a name and how it is made, its uses, as a
    `ServiceDecl` without what it provides -, checks every use against the role `Frontend` before
    the factory runs, and hands the factory a `Wiring` of what was declared alone: an undeclared
    `get` is refused naming the frontend. Its role is `Frontend` always, the frontends being the
    program's own. The frontend keeps what it took, as a service does (issue 229), and no longer the
    microkernel; several are built of one microkernel, as the REST server and the terminal would be.
    A scenario reaches what it sets up the same way, by a frontend of one interface (`frontend_of`).
*   **One engine wires services and components** (`graph.rs`): the same nodes, `provides`, `uses`
    and `needs`, the same lookup with the reach, the same refusal of cycles. What stays the
    containers' own is small - which components the owner's asks accept (`refuse_unaccepted` in
    `microkernel.rs`) - and a component's `uses` is looked up in the services, built already, its
    `needs` in its own graph. Every service is built, one that provides nothing too
    (`a_service_that_provides_nothing_is_built_too`), as the seed's would be. What was left out:
    singles with their defaults, parameters, `ref`s and fail policies, which the service of the
    components resolves before the microkernel is called.
*   **An owner provides its container values of its own** (`owner.rs`, decided as question 9). The
    microkernel knows no domain, so the owner's `Acting` - in whose name its model acts later -
    cannot be a service of the process. The owner provides it as `OwnerProvided`, each value with
    its reach: one more node beside the process's services, without a factory, which the components'
    `uses` are looked up in (`Built::with_owner`). It reaches the components of the platform alone,
    declared once beside it (`<dyn Acting>::REACH`), which every owner passes: a component of the
    platform is handed it and refused one reaching the platform's services alone, as a component is
    no service; the same plugin listed as the agent side's is refused it as `Unreachable`, naming
    the component; an owner that provides nothing leaves the component `Missing` it; and a value the
    owner provides that a service of the process provides too is refused as `Several`, so that
    nothing is shadowed unseen. Each owner provides its own, of one microkernel. The agent side's
    runtime is no such value: a component is not given its actor's runtime as it is built, only the
    `Turn` it is called with (issue 128).
*   **Generic over kinds holds across crates.** `Store<T>` of `store` and `Lifecycle<T>` of
    `entity` keep the users of `identity` and the groups of `groups`, each implementing `Stored` for
    a kind of its own; the orphan rule is no obstacle, since each crate implements a shared trait
    for a type of its own.
*   **The contract of the stores is the domain's** (question 10). The first round put `Stored`
    beside the entity machinery, which held only because the prototype's domain is small: in
    Caelumora the domain implements `Stored` and `State` for the kinds many services name, and
    `Stored` speaks the domain's words (`Secured`, `Classification`, `Removal`), so a crate beneath
    the domain cannot hold it and one above cannot be linked by it. `Stored` and `StoreError` lie
    in `domain::store` now, the stores in a service of their own (`store`), and the entity
    machinery is a library on top of both. A library may link a service then, which the script
    allows where every crate that links the library may link what it links: `entity` is linked by
    the platform alone, and so may link `store`; `domain`, linked by the agent side too, may not.
*   **A service's steps show that they are part of a saga.** Every step of `UserSteps` and
    `GroupSteps` asks for `&Locked<'_, K>`, the proof that what it changes is held, and returns
    `Result<Compensated<T>, E>`, what it did with how it is taken back. A step locks nothing and
    asks nobody; it is whole or nothing by itself and returns `Compensated` only where it succeeded.
    Without the proof it does not compile (the `compile_fail` example of `UserSteps`); with a proof
    of another user it is refused (`NotHeld`), as `Locked::covers` answers; its value comes out only
    into a `Compensation`, which keeps its undo (`keep`, the `compile_fail` example of
    `Compensated`), and its undo, run alone, takes it back - `identity`'s tests do so without a
    procedure. A proof is borrowed from the `LockTable` and lives as long as the lock is held (the
    `compile_fail` example of `locks`). Where a step makes what has no id yet, the lock is taken on
    what names it - `GroupName` - and the step takes its object from the proof (`Locked::key`); a
    step on what exists takes the id and checks it (`covers`). A key is told by its type and its
    value, never by how it reads, so that keys of two kinds that read alike exclude nothing
    (`locks`' tests). A lock covers its own key alone in the prototype; that a session's covers its
    channels and what lies in its scope is not built. Today's Caelumora locks neither users nor
    groups - its `Key` holds the graph of a session and the projects -, so `UserId` and `GroupName`
    exercise the mechanism alone.
*   **The orchestrator is one way to the locks, not the only one.** `procedures` is handed
    `UserSteps`, `GroupSteps`, `AccessPolicy` and the `LockTable`, as it declared them: it locks the
    user and the group's name, asks ahead in the caller's name, keeps the undo of each step, and
    undoes the rename when the group's name is taken (`procedure.rs`). A service's own act takes the
    lock for its own step itself: `Users::rename` locks the user, asks, and takes its step, so
    `identity` is whole without the orchestrator - a microkernel without `procedures` renames
    (`a_service_is_whole_without_the_orchestrator`), and so do `identity`'s tests. A conflict is
    answered `Busy` without waiting; deferring and trying again is not built.
*   **A change through an extension point is its holder's own procedure** (question 13). Deleting
    a user takes what goes with them in other services: `identity` defines `UserCompanion` in its
    `api` and takes every provider of it (`ServiceDecl::needs`, `Wiring::all`); `groups` provides
    it, letting the user go from their groups. `Users::delete` locks the user, takes each
    companion's step and its own under that one lock, and `all_or_nothing` takes back the groups
    left where a later companion fails (`companion.rs`). The dependency is inverted: `identity`
    links no crate of its companions - its `compile_fail` example names `groups` and fails -, and
    is whole without any (its own tests delete without one). No orchestrator is involved; it keeps
    the procedures that call several services directly.
*   **An extension point's provider must not use its holder.** `identity` is built of its
    companions, so a companion built of `Users` is a cycle the microkernel refuses
    (`a_companion_built_of_its_holder_is_a_cycle`). `groups`, whose views read `Users`, registers
    two services sharing the groups it keeps, made once in `register`: the groups service, using
    `Users`, and the memberships, using nothing. A plugin may register several services of one
    subject this way; they share its state, not their implementations' types across crates.
*   **An extension point is provided many times by its nature.** An interface two services provide
    is refused, unless a service needs it (`refuse_provided_twice`): what is used is looked up as
    one provider, what is needed collects all of them. It is handed to its holder alone, the one
    service that needs it: a second service that needs it, and every use of it - by a service, a
    frontend or a component -, is refused as `NotTheHolder`, naming the holder (`companion.rs`). So
    no service but the holder reaches the steps a companion takes, without the role `Procedure`.
*   **The lock table is a service, the saga's types a library.** One table per process, shared by
    the orchestrator and the services' own acts, has to be handed out by the wiring: a service of
    its own (`locks`), reaching `Procedure` and `Service`, and a concrete type, as it carries one
    reach. `Locked` lies beside it, made by the table alone. `Compensated` and `Compensation` hold
    no state of the process: a library (`entity`), whose private field keeps a step's value from
    passing the log. `LockTable::new` is public for the tests of a service alone; a table made
    beside the program's excludes nothing against it - a mistake of trusted code, which review
    holds. `all_or_nothing` carries the steps of a change out whole or not at all, for the
    orchestrator's procedure and a service's own act alike.
*   **The wiring rules hold by the types.** A factory is handed the `Wiring` for the call alone:
    keeping it in what it builds does not compile (the `compile_fail` example of `Wiring`) - refused
    as not `Sync`, as it borrows the graph being built, before its lifetime is asked. A cycle is
    refused naming both services, an interface provided twice naming both providers, a service or a
    component kind registered twice naming what it is and both registrants, an undeclared use naming
    the client. A declaration without its factory does not compile: `ServiceDecl::new`,
    `FrontendDecl::new` and `ComponentKind::new` take it with the name. The microkernel links
    nothing of the prototype, which `check-reach.sh` holds: no crate but its own is linked by the
    circle `Microkernel`.
*   **A service is tested alone.** `identity`'s tests build `UserService` with a stand-in policy, a
    stand-in publisher and a lock table of their own, without the microkernel: its plugin is only
    one more type of its crate.
*   **The layout shows the cut.** `src/api/` beside one directory with the implementation, all
    `pub(crate)` but the plugin the program lists; a subject's domain crate holds what every circle
    may name of it, the API into the agent side in its module `agent`.
*   **Every plugin claims its section, as it registers** (`configuration.rs`). The configuration is
    one tree, given as the composition begins (`MicrokernelBuilder::new`), so that no section is
    claimed before there is one; `identity` reads `identity` as a type of its own crate, the agent
    side's greeter `agents.greeter`, the program its `server` from the `MicrokernelBuilder`. A
    section claimed twice is refused naming both claimants - the program among them -, one none
    claims as the microkernel is built, naming its key, at the top as under `agents`, and one that
    cannot be read naming its key; left out, a section is its type's default. The agent side cannot
    reach the platform's sections: a plugin listed with `agents` that names `identity` is handed
    `agents.identity`, a section of its own, and a plugin of the platform that names `agents` is
    refused (`SectionReserved`), as is a name with a dot. The microkernel needs `serde` for it, no
    domain. A plugin listed twice is now refused at its section, the first thing it registers again.

### What corrects the design

What the rounds of the prototype found is carried into the design, sections 3 to 10. The code holds
what the design leaves to it, such as the variants of `WiringError` (`error.rs`), each naming what
failed and whom it concerns. Three simplifications are not carried: the prototype's locks are
exclusive and flat, where the design's `LockKey` has a parent, locked shared with it; it builds no
executor, so its orchestrator takes its locks from the `LockTable`, which reaches `Procedure` and
`Service` for it, where the design hands the locks through the executor alone; and its ids name
their kind as they read (`user 7`), so that `Stored` has no kind of its own, where Caelumora's
messages take it from `Stored::KIND`, an `EntityKind`.

Two decisions of 2026-12-19 came after the prototype and are not built in it: a service is made,
then opened (`Opens`, `WiredMicrokernel::open`, the design's section 3), and the `ControllerManager`
dissolves into its subjects (section 7). The prototype has no I/O at start and no registry of live
controllers, so neither changes what it shows; the first is built with the microkernel's first move
([its plan](../2026-12-18-service-architecture-first-move.md)), the second with steps 3 and 4.

Its `WiringError::Failed` carries a factory's failure as a message, a string, and the type is
`PartialEq`, which its tests compare it by. The first move carries the cause as a source instead,
as `OpenError` does, so that the start keeps the chain of causes the kernel reports today
([the plan](../2026-12-18-service-architecture-first-move.md), section 3); the prototype is left
as it is, since none of its factories fails for a reason of its own.
