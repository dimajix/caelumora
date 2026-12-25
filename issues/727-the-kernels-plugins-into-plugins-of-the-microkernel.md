# 727 — The kernel's plugins into plugins of the microkernel

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The kernel's plugins and the libraries register with the kernel's builder (`Plugin`, `Library`, `KernelBuilder`, `LibraryBuilder`), not with the microkernel, so that what they bring - component kinds, texts, sections of the seed and of the configuration, readers and writers of a work - reaches the other services only through the kernel, and the texts and the seed cannot become services.

## The problem

A program joins its parts in two ways:

- **Services** register with the microkernel (`caelumora_microkernel::Plugin`, `PluginBuilder`).
  They declare what they use, bind and collect, and are made of each other by type and by reach.
  The events, the policies, the secrets, the stores, the users, the groups, the agents, the
  projects, the content, the templates, the components, the workspaces and the backends'
  plugins are joined this way.
- **The kernel's plugins and the libraries** register with the kernel's builder:
  - The plugins are `caelumora-artifacts`, `-decision`, `-memory`, `-model`, `-notes`, `-skills`
    and `-subagents`. They implement `caelumora_kernel::plugin::Plugin` and register through the
    `KernelBuilder`.
  - The libraries implement `caelumora_api::library::Library` and register through the
    `LibraryBuilder`, the part of the builder a library may use. They are the agents' crates,
    the tools, `caelumora-a2a`, `-compaction`, `-functions`, and the library side of skills,
    artifacts, memory and notes.
  - What they register:
    - component kinds;
    - kinds of agent;
    - the texts given to models;
    - sections of the configuration and of the seed;
    - services they offer;
    - the readers and writers a work is given;
    - the stores, lifecycles and dependents of their kinds.

So everything these parts bring passes through the kernel:

- The kernel collects the component kinds, and provides the registry that the service
  `components` binds: a cycle broken by a binding.
- The kernel's builder completes the catalogue of the texts as the last part registers, so the
  texts cannot be a service that is made before the kernel
  ([715](715-the-texts-into-a-service-of-their-own.md)). The seed's sections wait the same way.
- The rule that a library keeps to the agent side (`libraries_keep_to_their_side`) is checked
  by the kernel, not by the microkernel's reach.
- The `KernelBuilder` carries some 40 methods. Most of them serve what the plugins and libraries
  register, not the kernel's own subject.

## Why it matters

Issue [696](696-the-subjects-into-crates-of-their-own.md) waits on this step: the texts (715) and
the seed come after it. The registry of the components (724) dissolves only once the kinds reach
their service through an extension point of the microkernel (epic 692, History 2026-12-24). As
long as the kernel's builder takes what the plugins bring, the kernel cannot shrink to the
sessions service, the end of 696.

## Considerations

- **The extension points.** What a plugin brings becomes an extension point of the service that
  owns it, which collects it:
  - the component kinds, collected by the service `components`;
  - the texts, collected by the texts' service once 715 makes it;
  - the sections of the seed, collected by the seed;
  - the readers and writers of a work, and what a turn commits, collected by the kernel as long
    as it runs the sessions.
  - Which of these come with this issue, and which with the step of their owner, is decided
    with the plan.
- **The sections of the configuration.** A service of the microkernel is handed its section by
  the program (`WorkspacesPlugin::new(WorkspacesConfig)`); a kernel's plugin claims its section at
  the builder (`KernelBuilder::config`), which also finds sections nobody claims. One way for
  both is decided here.
- **The libraries.** A library is trusted for its honesty alone (issues 516, 656). The
  microkernel has no circle of the agent side yet (epic 692, step 6). There are two options, and
  the choice is an architecture decision:
  - The libraries stay behind the `LibraryBuilder` for now, as an extension point the kernel
    collects.
  - The circle comes with this issue, and the libraries become plugins of the microkernel too.
- **The order.** The mechanism, one extension point at a time, each with its first user; then the
  plugins one by one, each a step without a change of behaviour. `caelumora-model`, which serves
  backends of other plugins, and the crates on both levels may need steps of their own.
- **The words.** The renames of the kernel's `Plugin` and `Library` traits and of
  `LibraryBuilder` are taken where the plugins move
  ([725](725-the-words-of-the-cut.md), *Collisions*).
- **One container** ([697](697-one-container-for-services-and-components.md)) stays apart: this
  issue joins the parts through the microkernel; 697 merges the engines that resolve them.

## Done when

- The kernel's plugins are plugins of the microkernel, and `caelumora_kernel::plugin::Plugin` is
  gone.
- The libraries are joined as decided under *Considerations*.
- The `KernelBuilder` keeps only what makes the kernel itself, but for the component kinds, which
  issue 697 takes; the texts and the seed can be made as services of their own.

## History

- **2026-12-24** — Opened as the step of [696](696-the-subjects-into-crates-of-their-own.md) that
  the texts ([715](715-the-texts-into-a-service-of-their-own.md)) and the seed wait on, after
  [726](726-the-workspaces-into-a-service-of-their-own.md).
- **2026-12-24** — The maintainer agreed with the plan: one step per crate, each bringing the
  extension points it needs first; the configuration's sections handed by the program, and the
  libraries plugins of the microkernel in the step before the last, with the circle of the agent
  side.
- **2026-12-24** — Step 1 done: `caelumora-decision` is a plugin of the microkernel. Its service
  offers its component kinds (`ComponentFactories`) and its texts (`NamespaceTexts`), which the
  kernel collects for now, after its own (`ComponentRegistry::collect`, `PromptCatalogue::collect`,
  whose error names the plugin). A plugin registers its kinds through `LibraryComponents`, as a
  library does, never the whole registry. The registry stays bound by the service `components`
  until it collects the kinds itself.
- **2026-12-25** — Step 2 done: `caelumora-subagents` is a plugin of the microkernel, made with its
  section of the configuration. The program makes the sections of the plugins (`Sections`, moved
  from the kernel's builder into the domain's `config::sections`); a plugin of the microkernel
  claims its own as the program makes it (`SubAgentsPlugin::configured`), and the program hands the
  rest to the kernel (`KernelPlugin::new`), whose plugins claim theirs as they register, so that one
  check still finds a section nobody claims. `Sections` lies in the domain for the transition: the
  cleanup step moves the one check out of the kernel and removes the `plugin_sections` parameter of
  `KernelPlugin::new`, and decides there where the check ends up, in the program's composition or in
  the microkernel, as the prototype has it
  (`work/2026-12-18-service-architecture/microkernel/src/section.rs`). A section is claimed by the
  name of its claimant, whose origin its kind gives: a plugin's section is never a library's. The
  app's `kernel_of` takes the configuration, as the terminal's does. `TestKernel`, `World` and
  `testing::kernel_of` take the plugins of the microkernel as made of the sections the kernel is
  handed, as a program makes them. One behaviour changes: an unreadable `plugins.subagents` is
  refused before the microkernel is built, as "Cannot read the section 'plugins.subagents' …", no
  longer wrapped as "Cannot register the plugin subagents". That `LibraryBuilder::config` repeats
  how `Sections::claim` reads a section is left to step 7.
- **2026-12-25** — Step 3 done: `caelumora-model` is a plugin of the microkernel, made with its
  section (`ModelPlugin::configured`). Its service `model` collects the backends of the three kinds
  of model itself and makes the models, as `content` makes its storages, and offers the kernel its
  kinds (`ComponentFactories`) and its manager. Decided: the extension point of the manager is the
  kernel's `Services` itself, not a type of its own. A plugin of the microkernel provides a
  `Services` with what it offers, and the kernel collects them into its own, each value with the
  plugin as its origin, one offered twice refused naming both (`TypeMap::values`). A type of its own
  would have hidden whom they reach: every kind that is not a library's, as the decision's
  `decision_policy` uses the manager, the views and the routes. With no plugin of the kernel left
  that needs backends, `Plugin::wired` and `KernelBuilder::make_named` are gone, and with them the
  builder's lifetime; the kernel no longer re-exports `BackendFactories`. Four behaviours change: an
  unreadable `plugins.model` is refused before the microkernel is built, as "Cannot read the section
  'plugins.model' …"; a model that cannot be made fails the service `model` ("the service model
  failed: …"), no longer the registration of the plugin; the models are made before the service
  `kernel` is, not as it registers its plugins; and the models' kinds and singles are registered
  with those of the plugins of the microkernel, before the plugins of the kernel, the libraries and
  a test's own, so that in a double registration the other side is refused now. The sequence
  "collect the backends, build what they may ask for, make them" is repeated at seven sites, the
  models' now among them; the reviewer found it no single concept the factory could own, so the
  copies stay aligned. Left to the maintainer: whether what a backend may ask for is a concept of
  its own.
- **2026-12-25** — Step 4 done: `caelumora-artifacts` is a plugin of the microkernel, made with its
  section (`ArtifactsPlugin::configured`). Its service `artifacts` opens the stores of artifacts and
  projects of `Persistence`, makes the lifecycle of artifacts itself, purging their content with
  them and guarded by the holders of scopes it binds, as `workspaces` does, and makes the
  `ArtifactManager` of its parts, no longer of the `KernelBuilder`. It provides the kernel its
  manager (`Services`), its lifecycle as a kind the holders hold (`dyn HeldKind`), and its publisher
  as the first `WorkExtensions`: what a plugin of the microkernel binds to the work, its readers and
  writers and what its writers commit, which the kernel collects into its extensions with the plugin
  as their origin, as the plugins of the kernel bind theirs. Its routes are a type of their own
  (`ArtifactRoutes`): `RestPlugin` is no longer a plugin of the kernel but the routes a plugin
  serves, renamed `PluginRoutes`, so that the program lists the plugins of the kernel and the routes
  apart (`plugins()`, `plugin_routes()`). The app lists the skills and the notes twice, as routes
  and as plugins of the kernel, until they move in steps 5 and 6; that departs from decision 10 of
  the plan of the first move and is harmless while both are unit structs. `WorkExtensions` binds by
  `reader`, `writer` and `commits`, after the form of `ServiceDecl::uses` and `provides`. Decided: a
  plugin of the platform makes its own lifecycle (`lifecycle_of_artifacts`) and hands the kernel its
  `dyn HeldKind`. That departs from issue 703's "a plugin is given its lifecycles by the builder",
  accepted because the plugins of the platform are trusted as the kernel, after the precedent of the
  services ([726](726-the-workspaces-into-a-service-of-their-own.md)). With no plugin of the kernel
  left that keeps content, `KernelBuilder::content_storages` is gone. Five behaviours change: an
  unreadable `plugins.artifacts` is refused before the microkernel is built, as "Cannot read the
  section 'plugins.artifacts' …"; a `keep_in` that names no storage, or none among several, fails
  the service `artifacts`, no longer the registration of the plugin; the manager is made before the
  service `kernel` is; the artifacts are deleted, restored and purged with their holder before the
  kinds of the plugins of the kernel, the skills', so that where both are left `ScopeNotEmpty` lists
  "artifact" before "skill", a text that reaches clients in `409 scope_not_empty`; and the publisher
  and the manager are registered before what the plugins of the kernel bind and offer, so that in a
  double registration the other side is refused now.
- **2026-12-25** — Step 5 done: `caelumora-skills` is a plugin of the microkernel. Its service
  `skills` opens the store of skills of `Persistence`, makes their lifecycle itself, guarded by the
  holders of scopes it binds (`lifecycle_of_skills`), and makes the `SkillManager` over it with the
  `GroupManager` as the groups its lists name. It provides the kernel its manager (`Services`), its
  lifecycle (`dyn HeldKind`), its reader and writer (`WorkExtensions`) and the section `skills` of
  the seed files. That section is the new extension point: a plugin provides a `dyn SeedSection`,
  which names itself (`SeedSection::name`), and the kernel collects them, so that the seed service
  of issue 696 can collect them as they are. A section two plugins bring is refused as the kernel
  is built, a section of the files nobody brings as they are seeded, as before. With no plugin of
  the kernel left that seeds, keeps a kind in scopes or names groups, `KernelBuilder::seed_section`,
  `scoped_lifecycle`, `named_groups` and `confidentiality` are gone. The routes stay on
  `SkillsPlugin`, a unit struct, which the app lists in its platform and among its routes, as the
  harmless doubling of step 4 the notes keep until step 6. Both rules of the seed's sections lie in
  `seed`: one is brought once (`seed::sections`), and one in the files is brought by a plugin. Five
  behaviours change: a store of skills that cannot be opened fails the service `skills`, no longer
  the registration of the plugin; the store, the lifecycle and the manager of skills are made
  before the service `kernel` is; a section of the seed brought twice is refused without "Cannot
  register the plugin …" in front, as "The section 'skills' of the seed is registered by the plugin
  … and again by the plugin …"; a section of the files no plugin brings is refused as "The seed has
  a section '…' that no plugin brings", no longer "claims"; and the manager, the reader, the writer
  and the section are registered before what the plugins of the kernel bring, so that in a double
  registration the other side is refused now.
- **2026-12-25** — Step 6 done: `caelumora-notes` and `caelumora-memory` are plugins of the
  microkernel. Their services `notes` and `memory` open their stores of `Persistence`, make their
  lifecycles and managers themselves, and provide the kernel their readers, writers and commits
  (`WorkExtensions`); `notes` also its manager (`Services`) and the kind `agent_notes`
  (`ComponentFactories`). The dependents of the kernel's kinds are collected by the service that
  makes the kind's lifecycle, not by the kernel as the plan said: the interface `dyn Dependent<T>`
  is the extension point itself, so that no type of its own is needed. The service `agents` collects
  the dependents of agents, which it bound of the kernel before, and purges an agent's states in the
  state store itself (`lifecycle_of_agents`, the one place of the order), after its controller and
  before the plugins' dependents, as the kernel did; the kernel collects those of channels, after
  its own. A dependent of agents is made before the agents are and uses nothing made of them, which
  the microkernel refuses as a cycle. `KeepsBehind`, `KernelBuilder::dependent`, `lifecycle` as a
  public method, `commits`, `service`, `entity_stores`, `event_bus`, `policies`, `access_policy` and
  `secret_manager` are gone with their last callers, and so is the `Dependent` of a `Binding`. The
  programs list both services in their platform and no plugin of the kernel; `World::with` takes
  plugins of the microkernel, and `World::configured` no plugins of the kernel. Four behaviours
  change: a store of notes or memories that cannot be opened fails the service, no longer the
  registration of the plugin; the managers are made before the services `agents` and `kernel` are;
  the terminal purges an agent's notes before its memory, as the app does; and what `notes` and
  `memory` bring is registered before what the plugins of the kernel bring, so that in a double
  registration the other side is refused now. Left for step 8, having no user outside tests now: the
  kernel's `Plugin`, the `plugins` of `KernelPlugin::new` and of `Composition`,
  `KernelBuilder::plugin`, `config`, `entity_store` and `extend_readers`, `extend_writers`,
  `TestKernel::plugins`, and the documents that still describe the plugins of the kernel as a path
  programs use. Found for the maintainer: a `dyn Dependent<T>` provided for a kind whose lifecycle
  nobody collects dependents of (a workspace, a session, a project) is accepted by the microkernel
  and never purged, which `KeepsBehind` made a compile error; a sharper rule would have the
  microkernel refuse an interface provided to the services alone that no service uses, binds or
  collects. No plugin does it today.
- **2026-12-25** — Step 7 done: the libraries are plugins of the microkernel of the agent side. The
  microkernel knows a second trust, `Trust::AgentSide`, which a program gives the plugins it lists
  by `MicrokernelBuilder::with_agent_side`. Each path has one check. A service of the agent side
  whose provision reaches a client of another trust is refused as it registers (`ReachesBeyond`,
  `Service::require_reach_within_its_side`), so that the libraries declare `Reach::AGENT_SIDE`, and
  a use or a binding of the platform is kept from what they provide by its reach alone; this is the
  cut of the design (work/2026-12-18-service-architecture.md, section 9), where the prototype
  refused a service of the agent side whose interfaces reach past it (`ReachesBeyond`). A collector
  names the trusts it takes an extension point from (`ServiceDecl::collects::<I>(from: &[Trust])`),
  and a provider of another trust is refused (`NotAdmitted`, `Collection::require_admits`); a
  collection crosses trusts by `from` alone and asks no reach of its providers. `Wiring::collected`
  hands each `Contribution` with its plugin and trust. The kernel collects the component kinds
  (`dyn ComponentFactories`), the texts (`NamespaceTexts`) and the services (`Services`) of both
  trusts, and the kinds of agent (`AgentKind`, in `caelumora-api`) of the agent side alone; it
  derives each one's `Origin` from its trust, a library's as `Origin::Library`, so that what holds
  the libraries to their side holds as before, and `Backends::collect` takes the `Origin` too. The
  extensions of the work, the kinds held in scopes, the sections of the seed, the dependents of
  channels and agents and the backends are the platform's alone, which a test holds for each. Each
  library registers its services under a name of its own, `<name>_library` in the four crates on
  both levels; a service provides one value of each interface, so that a library of two kinds of
  agent registers two services (`ScriptedAgents`). `Library`, `LibraryBuilder`,
  `KernelBuilder::library`, `register_agent_kind`, `prompts`, `library_section`,
  `Sections::claim_value` and the `libraries` of `KernelPlugin::new` and of `Composition` are gone.
  A library's section of the configuration (`AppConfig::libraries`) stays, claimed in the program as
  it makes the library (`Sections::of_libraries`), as a plugin of the microkernel claims its own;
  `LibraryBuilder::config`, which read it again as the library registered, went with the builder. No
  library claims one, so `libraries()` is given no sections, and the two programs and
  `testing::kernel_of` refuse one written as they start; where that check lives is left to step 8.
  Six behaviours change: what the libraries bring is registered before the kernel's plugins and a
  test's component kinds, so that in a double registration the other side is named; a library's
  failures are no longer wrapped as "Cannot register the library X: ", and a kind of agent
  registered twice reads "The kind of agent Internal is registered by the library first and again by
  the library second"; the error of the texts names the library through its `Origin` ("the texts the
  library X brings cannot be added"); a kind of agent a plugin of the platform brings, which no
  builder offered it before, is refused by the microkernel as it is wired; a section of a library
  none claims is refused before the microkernel is built, no longer as the service `kernel` fails,
  and a kernel built otherwise (`KernelPlugin`, `TestKernel`) no longer refuses one; and the reach
  of a provider of an extension point is no longer asked whether it admits the collector. Left for
  step 8: the words of issue 725 (library, the services `<name>_library`, the types `…Library`).
- **2026-12-25** — Step 8, the cleanup, in part: the kernel's plugins are gone with
  `caelumora_kernel::plugin::Plugin`, and so are the `KernelBuilder`'s methods only they used
  (`plugin`, `registering_as`, `entity_store`, `components`, `extend_readers`, `extend_writers`,
  `config`), its field of the sections and the list of plugins of `KernelPlugin::new`, which takes
  the configuration alone; the builder's `provide` is the kernel's own, and a test registers its
  component kinds through `register_test_kinds`. The tests that registered a plugin of the kernel
  bring the same through plugins of the microkernel: the kinds, singles, services and extensions
  registered twice, and a kind that needs an extension none binds. Dropped are the tests of the
  kernel's `Plugin` itself, whose cases the plugins of the microkernel hold now (a kind with its
  manager, component and section: the notes, the artifacts; a section claimed twice or unreadable:
  `Sections`; a kind named as another: `Persistence::entity_store`), and the case of a section
  claimed by a plugin of the kernel after one of the microkernel. The sections of the configuration
  are one `Sections` (`Sections::of`), the plugins' and the libraries', which the program makes,
  hands to the constructors of its plugins and then checks once (`require_all_claimed`), as
  `TestKernel` and `testing::kernel_of` do, once every plugin and library is made; the check left
  the kernel (E1) and stays in each composition, so that whether the microkernel owns the sections,
  as in the prototype, or a combinator composes the platform once, is left to the maintainer. A
  registry relabels what is registered as a test's only in a test (`register_as_test`), and the
  `KernelBuilder` is the kernel crate's alone. Four behaviours change: a section of a plugin none
  claims is refused before the microkernel is built, no longer as the service `kernel` fails, and a
  `KernelPlugin` built otherwise no longer refuses one; where a plugin's and a library's section are
  both unclaimed, the plugin's is named; a plugin's section that is unreadable or claimed twice is
  reported before a library's unclaimed one, where the programs checked the libraries' first; and
  `TestKernel` refuses a library's section none claims again, which step 7 had left to the programs
  and `testing::kernel_of`. The component kinds are still collected by the kernel and the registry
  bound by the service `components`: moving the collection there needs the kernel's own kinds, the
  configuration's `component_defaults` and a test's kinds and model, registered after the plugins',
  made outside the kernel, which is left to the maintainer. The words of issue 725 are not renamed.
  One point of *Done when* does not hold yet: the `KernelBuilder` still collects the component
  kinds; the texts and the seed are collected as it is made, nothing added to them later, so that
  they can become services of their own.
- **2026-12-25** — Step 9: the microkernel owns the sections of the configuration, as in the
  prototype. The maintainer changed E1 on 2026-12-25: the order "make what claims, then check" is
  held by the structure, not by each composition, and it is the end state of
  [696](696-the-subjects-into-crates-of-their-own.md), where each service claims its section. A
  `MicrokernelBuilder` is made of the sections of each trust (`MicrokernelBuilder::new(Sections)`,
  `platform` under `plugins`, `agent_side` under `libraries`), so that no composition is built
  without them; the program gives them by `caelumora_kernel::kernel::microkernel_of`, a test with
  no configuration `Sections::default()`. A plugin claims the section of its own name alone, among
  those of its trust, as it registers (`PluginBuilder::section::<C>()`, with no name), and `build`
  refuses a section none claimed once every plugin registered. `SectionError` is gone: its cases
  are `WiringError::SectionUnclaimed`, `SectionUnreadable` and `RegisteredTwice`. `Sections` left
  the domain for the microkernel, which links `serde` and `serde_json` now. `SubAgentsPlugin`,
  `ModelPlugin` and `ArtifactsPlugin` are units again and read their sections in `register`; their
  `configured` constructors are gone, and so is `ArtifactRoutes`: the routes are
  `ArtifactsPlugin`'s as the skills' and the notes' are their plugins'. `testing::Platform`, the
  closure that made a test's plugins of the sections, is gone: the programs,
  `testing::kernel_of`, `TestKernel` and `World` hand the plugins as they are and check nothing
  themselves. Behaviour changes: a section none claims is refused by `MicrokernelBuilder::build`,
  after every plugin registered and before any service is made, where the program refused it
  before building the microkernel, so that what a plugin's registration refuses (a service
  registered twice) is now told first; an unreadable section is refused as its plugin registers,
  no longer as the program makes the plugin; the messages are the microkernel's, in its style:
  "the configuration has a section 'plugins.x' that nobody claims" (no longer "The … that no plugin
  claims" or "no library claims"), "cannot read the section 'plugins.x' of the configuration" and
  "the section 'plugins.x' of the configuration is registered by the plugin x and again by the
  plugin x"; a plugin of the agent side can claim a section under `libraries`, which none does; a
  plugin's unclaimed section is named before a library's. Since a plugin claims only its own name,
  two claim one section only as two plugins of one name and trust, which the microkernel does not
  refuse of its own. The keys of the file stay (`plugins.x`, `libraries.x`) until 696 moves every
  service's section into its crate and changes them at once (`x`, `agents.x`); the typed sections
  of `AppConfig` are still handed to their plugins' constructors until then. Open for 696: in the
  end state the platform's sections lie at the top level, so that the key of the platform's
  sections, `plugins` today and fixed in the microkernel (`Sections`), changes its form then: a
  platform's section is named by its plugin's name alone.
- 2026-12-25 — Findings of the steps recorded where they belong: the collectors of backends and the
  `Registrar` in [725](725-the-words-of-the-cut.md); the crates on both sides cut per boundary in
  [728](728-the-subjects-on-both-sides-into-a-crate-per-boundary.md); a dependent of a kind whose
  lifecycle collects none, and the keys a kind is to declare, in
  [729](729-a-kind-declares-what-it-is-keyed-by-and-goes-with-it.md).
- 2026-12-25 — Done. With the maintainer, the component kinds stay collected by the kernel and the
  registry bound by the service `components`: moving the collection there is taken by
  [697](697-one-container-for-services-and-components.md), whose engine changes the registry anyway,
  and the kernel's own kinds leave with the subjects of
  [696](696-the-subjects-into-crates-of-their-own.md). *Done when* says so; its other points hold.
