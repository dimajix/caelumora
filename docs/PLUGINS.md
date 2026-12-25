# Plugins

A plugin is a crate the program lists in one trust, which registers there what it brings. A plugin
of the platform brings a subject the kernel does not know (a kind of entity, its components, its
views, its routes, a service of its own) or a backend of a service of the kernel or of another
plugin; a plugin of the agent side brings what runs an agent or serves its facets. This document
describes what a plugin is and how it registers, what a plugin of the agent side is, what of the
kernel a component kind outside the kernel may use, and how a plugin answers the kernel when
something fails. How components are declared and built is in [COMPONENTS.md](COMPONENTS.md); the
overall picture, with the plugins there are, in [ARCHITECTURE.md](ARCHITECTURE.md#plugins).

## What a plugin is

A plugin (issue 323) is a crate the program lists in one trust: it registers its services there, and
they provide what it brings, such as backends, component kinds and kinds of agent. The program lists
the plugins of the platform in `platform()` and those of the agent side after them in `agent_side()`
(`MicrokernelBuilder::with_platform`, `with_agent_side`; see
[What a plugin of the agent side is](#what-a-plugin-of-the-agent-side-is)); `caelumora-app` lists
the routes of the plugins that serve some in `plugin_routes()`.

What the kernel or a plugin of either trust registers (a backend of a service, a component kind or a
single, a service, an extension and what commits a kind of staged change, a section of the
configuration or of the seed, a kind of agent) is registered under its key once (issues 521, 635): a
second registration is refused at once, with `RegisteredTwice` naming what was registered and its
registrar each time, and the first is kept (`Registrations`, `Registrar`). What a service collects
it is handed with the registrar the microkernel derives from the provider's trust
(`Wiring::collected`): a plugin of the agent side is named "the plugin X of the agent side". What a
program is built of does not depend on the order its plugins are listed in; a default meant to be
replaced for every agent is the configuration's (`component_defaults`).

### A plugin of the platform

A plugin of the platform brings a subject the kernel does not know (a kind of entity with what keeps
it, its components, its views and its routes, or a service of its own, as `caelumora-model` does,
issue 520) or a backend of a service of the kernel (issue 324) or of another plugin
(`caelumora-model-ollama`). A kind of its own it builds on the machinery beneath the kernel, as the
kernel builds its own (`caelumora-entity`): its `Lifecycle`, the `StoredDocument` its controllers
write. A program gives the stores' section to the `StorePlugin` and the configuration to the
`KernelPlugin`, both plugins of the platform ([ARCHITECTURE.md](ARCHITECTURE.md#the-microkernel)).
The policies (`PoliciesPlugin`), the locks, the secrets (`SecretsPlugin`), the stores
(`StorePlugin`), the users (`UsersPlugin`), the groups (`GroupsPlugin`), the agents
(`AgentsPlugin`), the projects (`ProjectsPlugin`), the session templates (`TemplatesPlugin`), the
components (`ComponentsPlugin`), the workspaces (`WorkspacesPlugin`), the content (`ContentPlugin`),
the decision (`DecisionPlugin`), the sub-agents (`SubAgentsPlugin`), the models (`ModelPlugin`), the
artifacts (`ArtifactsPlugin`), the skills (`SkillsPlugin`), the notes (`NotesPlugin`) and the memory
(`MemoryPlugin`) are made, then the services of the agent side, and then the kernel's services,
managers and component kinds with what the plugins of either trust bring (`KernelBuilder::new`),
with the backends the configuration names; `build` makes the kernel, and with it what goes with what
the plugins brought: the lifecycle of channels with the dependents of channels the plugins provide
(`dyn Dependent<Channel>`), and the `ScopedEntities` over the lifecycles of the kinds that lie in
scopes. The kernel provides the registry of the kinds of components to the service `components`,
which binds it for its builder, and the holders of its scopes to the services `agents`,
`workspaces`, `artifacts` and `skills`, which bind them for their lifecycles.

A plugin of the platform brings what is the kernel's (a backend, a kind of entity with its manager,
views and routes, a component of a channel such as the `ResponderPolicy` of `caelumora-decision`)
and is trusted as the kernel: it is given what the kernel has, the stores, the policies, the
secrets, the controllers, the system's context. What runs an agent or brings components for an
agent's facets is a plugin of the agent side, trusted for its honesty alone (see
[What a plugin of the agent side is](#what-a-plugin-of-the-agent-side-is) and
[ARCHITECTURE.md](ARCHITECTURE.md#principles)). The skills, the artifacts, the memory and the notes
stand on both sides: what an agent's work does with their kind is their part of the API (the faces,
and the errors of their own), their manager and, where they have them, views and routes are the
kernel's, a plugin of the platform that binds the faces (`SkillsPlugin`, `ArtifactsPlugin`,
`MemoryPlugin`, `NotesPlugin`), and their components are those of a plugin of the agent side
(`SkillsAgentPlugin`, `ArtifactsAgentPlugin`, `MemoryAgentPlugin`, `NotesAgentPlugin`). The skills,
the artifacts and the notes are cut into a crate per boundary (issue
[728](../issues/728-the-subjects-on-both-sides-into-a-crate-per-boundary.md), see
[CRATES.md](CRATES.md#what-the-graph-keeps)): the faces in `caelumora-skills-domain`, the service in
`caelumora-skills`, its plugin of the agent side in `caelumora-skills-agent`, the routes in
`caelumora-skills-rest`, and the crates of the artifacts and the notes alike. The memory is cut by
Cargo features (issue [516](../issues/516-the-runtime-trusts-the-agents-linked-into-it.md)): the
faces by `api`, the platform's side by `kernel`, the agent side by `library`. `caelumora-subagents`
is a plugin of the platform alone: its operations are commands of the session, which an agent's
model reaches through `session_operations` (issue 690). Each side builds without the other: the
skills', the artifacts' and the notes' as crates of their own, the memory's as the pre-commit hook
checks, the plugin of the platform without the agents (`kernel` alone), that of the agent side
without it (`library` alone), the entity without either. A program lists both; the plugin of the
agent side alone keeps the kernel from being built, as no plugin binds what its component reaches.

A test builds the kernel with `testing::TestKernel`, naming the plugins, those of the platform
(`platform`) and those of the agent side (`agent_side`) it needs. A test of the agents' logic names
the agents' plugins (`caelumora_agent_internal::testing::InternalAgents`, or `AgentBodyPlugin` with
`ExternalAgentPlugin`); the kernel's own tests name scripted agents (`testing::ScriptedAgents`, a
plugin of the agent side) where an agent takes part, so that they test what the kernel does with an
agent, not what an agent does. A backend's factory is registered in the backends of the service it
serves (`Backends<dyn WorkspaceStorage>`, say) with the struct of its parameters, which implements
`Params` (`NoParams` for a type that takes none), is given them read and checked, one it does not
take refused before it is called, and asks the services it is given (the policies, the
`SecretManager`, the store of the users) with `service_of`. A service of a plugin of the platform

*   opens the store of its kind of the stores it uses (`Persistence::entity_store`), checked by the
    kernel's policies. The configured backend keeps any kind in one storage - whoever asks for the
    kind again is given a store over the same storage - and a kind whose name another kind has is
    refused;
*   uses the services of the platform it needs for its manager - the event bus, the policies, the
    secrets, the groups - and offers its manager as `Services`, which its views read through
    (`Views::service`) and its routes take when they are built - a service of a type offered
    already, by whomever, is refused, not replaced; what an agent's work does with its kind it binds
    to the views of that work (`WorkExtensions`, below);
*   offers its component kinds (`ComponentFactories`), registered through a `ComponentRegistration`;
*   offers its texts for the prompt catalogue (`NamespaceTexts`), under a namespace of their own,
    from a file compiled in, as `subagents` those of its `src/prompts.yaml`, and so does a plugin of
    the agent side. The agents' `agent_body` come from `caelumora-agent-body/src/prompts.yaml` and
    `agent_internal` from `caelumora-agent-internal/src/prompts.yaml`; `skills`, `compaction`,
    `tool_workspace`, `artifacts`, `memory`, `notes`, `tool_image`, `tool_attachment`, `tool_web`
    and `functions` from a `src/prompts.yaml` of their own, and `program` from
    `caelumora-agent-body/src/program_prompts.yaml`. Its component kinds that write for a model use
    the catalogue as a service (see [AGENT-TURN.md](AGENT-TURN.md#the-prompt-catalogue)). A tool
    that names another plugin's tool writes its name as text: it does not know it as a value;
*   is made with its section of the configuration, under `plugins`, which its plugin claims as it
    registers (`PluginBuilder::section`); one that no plugin claims is an error, so that a misspelt
    section is found.

What it asks the `AccessPolicy` about its kind is `AccessQuestions::may`, with the verbs every kind
has or with one it brings (`CustomVerb`, the skills' `access::USE`): a plugin adds no question of
its own (issue [640](../issues/640-views-and-access-questions-are-written-per-kind.md)). What
someone wrote in it is asked as the kernel asks of a message, `ActionType::Authored` with a `what`
of the plugin's - the notes plugin's `note` -, so that the core names no plugin's kind.

The node of its kind is an `EntityView`, reached as the kernel's kinds are (issue
[640](../issues/640-views-and-access-questions-are-written-per-kind.md)): by its id
(`Views::entity`), listed (`entities`, as the kind narrows what is listed: `EntityView::listed`), by
a condition (`entities_where`) and as deleted (`deleted`), answering what is not there with the
views' `NotFound`. What else its views offer is an extension trait on `Views`, built from what
`Views` opens: the `viewer` - their `context` and the place they read from -, whom they are named as
in access lists (`subjects`), the `access_policy` and `confidentiality` policies, its manager as a
`service`, what the directory of names answers - `scope_snapshot`, by which it answers where
something of its kind lies, as every kind answers it, and `access_snapshots`, by which it shows whom
an access list names -, and what the rule of reaching answers: where a channel named by its session
and id leads, there, gone or never (`channel_of`), whether what a place holds may be copied into the
viewer's (`may_copy_from`), and a session's privacy (`privacy_of`). What a channel's view lists of
its kind - the artifacts published in it, say - is an extension trait on `ChannelView`, which opens
its `views`, how its viewer reads it (`reading`), whether an entry of a channel read in part may be
read (`may_read_entry`): whether the viewer reads the channel stays the channel's to decide
(issue 328) - one read in part is reached only where a message of it was released, and what of it a
plugin lists may be empty (issue 655). What lies in a project is listed the same way, by an
extension trait on `ProjectView` (issue 467). What an agent's work does with its kind - loads a
skill, publishes an artifact - the plugin offers as its extensions, a reader and a writer (see
[What a system service offers an agent's work](#what-a-system-service-offers-an-agents-work)). Its
routes come from a `caelumora_rest_server::plugin::PluginRoutes`, which builds a `Router` with the
`AppState` and takes the plugin's manager of the kernel's services; the API serves them behind the
same login as the kernel's (`routes::api`). A plugin that brings backends alone, such as
`caelumora-open-terminal` (issue 327) or `caelumora-store-json` (issue 446), registers one service
that offers the factories of its backends (`ServiceDecl::given`) to each service they serve
(`BackendFactories`), and the service, the collector of that extension point, collects them as it is
made, after its own. So does a plugin that brings component kinds and texts alone, such as
`caelumora-decision` with the kind of a channel `decision_policy` (issue 403) and
`caelumora-subagents` with the session's component `subagents`: its service offers its kinds
(`ComponentFactories`) and its texts (`NamespaceTexts`), which the kernel collects as it is made,
after its own. A plugin whose service is served by backends other plugins bring collects their
factories itself and makes them from its section, as `caelumora-model` (issue 520) makes the models,
served by the backend `ollama` of `caelumora-model-ollama`, `comfyui` of `caelumora-model-comfyui`
(issue 525) and `systemone` of `caelumora-model-systemone` (issue 551), and offers its manager as
`Services`, which the kernel collects into its own: every kind that is not of the agent side, the
views and the routes reach them, and one offered twice is refused. A plugin of the platform with a
kind of its own, as `caelumora-artifacts` (issue 727), opens its store of `Persistence` and makes
its `Lifecycle` itself, guarded by the holders of scopes it binds (`dyn ScopeHolders`) where its
kind lies in scopes, and provides it as a kind they hold (`dyn HeldKind`), which the kernel
collects. Such a lifecycle goes with what holds the scope a document lies in, and puts it there only
while the holder is there: asked before it writes (`require_creatable`) and once it has written
(`create`, `restore`), so that nothing is left in the scope of a holder deleted meanwhile (issue
458). Its documents name groups in their access lists, which it asks of the `GroupManager` it uses
(a `NamedGroups`): whether a group may be named, and whether one is gone, not the store of the
groups. It binds its faces to the work by what it provides as `WorkExtensions`, which the kernel
collects beside its own extensions. What it keeps for each agent or channel it provides as a
dependent of the kind (`dyn Dependent<Agent>`, `dyn Dependent<Channel>`), as `caelumora-notes` and
`caelumora-memory` do: the service `agents` collects those of agents, the kernel those of channels,
and each lifecycle purges them with an entity after its own dependents, in the order of their
plugins, an agent's whether it is purged alone or with its scope, a channel's as its session is
purged; a dependent may follow the entity's deletion and restoring as well (`follow_removal`). A
dependent of agents is made before the agents are, and so uses nothing made of them. A plugin that
keeps documents the seed files hold provides their section (`dyn SeedSection`), named by
`SeedSection::name` at the files' top level, which the kernel collects, as `caelumora-skills` does:
the seed holds what the plugins keep, and no plugin of the agent side brings a section of it, so
that it has nothing to keep apart. A section two plugins bring is refused as the kernel is built,
and one in the files that no plugin brings as they are seeded, so that a misspelt section is found.
A plugin logs the fields a document of its section writes and does not read (`seed::unread_in`), as
the seed logs those of its own sections, so that a misspelt field is found too. A plugin of the
microkernel with a section under `plugins` claims the one of its name as it registers
(`PluginBuilder::section`, as `SubAgentsPlugin` and `ModelPlugin` do) and moves it into the factory
of its service. A plugin claims only as it registers, so that every claim is made before the
microkernel refuses a section nobody claimed, once every plugin registered. A service of the
platform is handed its part of `AppConfig` instead, as `WorkspacesPlugin::new` is, until its section
moves into its crate (issue [696](../issues/696-the-subjects-into-crates-of-their-own.md)). A plugin
may depend on another plugin to bring a backend of that plugin's service, as
`caelumora-model-ollama` depends on `caelumora-model` (issue 520) and `caelumora-open-terminal` on
`caelumora-workspaces`, whose processes its storages are built on, or to build a backend on one of
that plugin's, as `caelumora-store-home` builds its stores on those of `caelumora-store-json`. Where
the faces of a plugin's service lie is decided by whether the service belongs to the platform, not
by which crate brings it: the models the platform offers (language, image and decision models) give
their faces in the kernel's API (`caelumora_api::model`, `image`, `decision`), though a plugin
brings them; an optional feature, which a program may leave out and still be whole (skills,
artifacts, memory, notes), gives them in its own domain (`caelumora-skills-domain`,
`caelumora-artifacts-domain`, `caelumora-notes-domain`) or its crate's feature `api`; sub-agents
give none, being operations of the session. A backend of the stores runs the store suite in its own
tests (`caelumora_store::suite`, feature `test-support`). A plugin's tests use the world of the
security suite, `caelumora_kernel::testing`, as a dev-dependency with the feature `test-support`:
the kernel with the recording ownership policy and three users. That world runs no agent unless a
plugin of the agent side brings them (`World::with(platform, agent_side, …)`).

## What a plugin of the agent side is

A plugin of the agent side (issue
[516](../issues/516-the-runtime-trusts-the-agents-linked-into-it.md)) runs an agent or brings
components for an agent's facets. The crates that run an agent are `caelumora-agent-body` and the
crates of the kinds of agent, `caelumora-agent-internal` with the built-in components only it is
given and `caelumora-agent-external`, the essential ones (issues 370, 720). The crates that bring
components are `caelumora-tool-mcp` (issue 325), `caelumora-tool-openapi` (issue 252),
`caelumora-a2a` (issue 326), `caelumora-tool-workspace` (issue 428), `caelumora-compaction` (issue
464), `caelumora-tool-image` (issue 525), `caelumora-tool-attachment` (issue 533),
`caelumora-tool-web` (issue 544), and `caelumora-functions` (issue 645) with functions for an
agent's tools and a person's commands alike. `caelumora-skills-agent`, `caelumora-notes-agent`,
`caelumora-artifacts-agent` and `caelumora-memory` bring one beside a plugin of the platform
(`SkillsAgentPlugin`, `ArtifactsAgentPlugin`, `MemoryAgentPlugin`, `NotesAgentPlugin`). Such a
plugin is linked into the program as a plugin of the platform is, but trusted for its honesty alone:
the kernel enforces access to its resources in the name of the plugin's actors, and what the plugin
states (the labels and content of what it writes, the bounds it checks on its side, an agent's
transcript) is its word, and it is reviewed as kernel code is (see
[SECURITY.md](SECURITY.md#where-permission-checks-go)). It is designed as if it ran in a process of
its own and reached the kernel through the API alone; what the API offers the agent side has to pass
the test "would this work across a process boundary?" (see
[ARCHITECTURE.md](ARCHITECTURE.md#principles)). A crate of the agent side links the kernel's API
(`caelumora-api`), the domain, the microkernel and other crates of the agent side, never the kernel,
`caelumora-security` or `caelumora-store`. Those are dev-dependencies of its tests alone, which
build the kernel's world, for the agents' crates their `testing` too, under `test-support`.
`scripts/check-library-deps.sh` checks it, run by the pre-commit hook. The programs list these
plugins in `agent_side()`, the agents' first, after the plugins of the platform
(`MicrokernelBuilder::with_agent_side`, `Trust::AgentSide`). Such a plugin may be built with what
only the program knows: `ProgramPlugin` of `caelumora-agent-body` with the file the program logs to,
which a program lists only where it logs to a file (see
[AGENT-TURN.md](AGENT-TURN.md#the-programs-log)). A service of the agent side reaches no interface
of the platform's services, and what it provides reaches the agent side alone (`Reach::AGENT_SIDE`),
but for the collector of an extension point that admits the agent side: the service `kernel`, for
what follows. Nothing of the kernel is handed to it: no store, no policy, no secret, no controller.

The agent as an entity is its document. Its one writer, `AgentController` of `caelumora-agents`, is
the platform's. The service `agents` holds it, and so does the runtime the kernel gives each of its
actors (`AgentRuntime`). The code that runs a turn (`caelumora-agent-body`,
`caelumora-agent-internal`, the components of the agent side) holds no controller. The work hands it
faces of the API instead:

*   readers (`SkillReader`);
*   writers that are handed what the turn staged for them as it completes (`Committing`);
*   writers that decide at once on the platform, in the actor's name (`SkillWriter`).

The setters of a controller take the caller's `SecurityContext`. No method of a face takes a context
or an identity. A controller therefore never reaches the agent side. The agent side links neither
`caelumora-entity`, where the platform shares its controllers (`SharedControllers`), nor the store
nor the policies.

A plugin of the agent side registers its services under names of its own: one named after it
(`agent_internal`), or `<name>_agent` in a crate whose plugin of the platform has that name
(`skills_agent`). A service provides one value of each interface, so that a plugin with two kinds of
agent registers a service for each (`ScriptedAgents` of the kernel's `testing`). What they provide:

*   its component kinds (`dyn ComponentFactories`), registered as the agent side's;
*   its kinds of agent (`AgentKind`): for a kind of personality, what builds its agents' actors (an
    `AgentFactory`, from the agent's `ActorRuntime` and its components, which the kernel built,
    `agent_factory`), which facets their components are asked for and on which defaults they are
    built, and in how many threads of a channel they take part (`Threads`). Kinds of agent are the
    agent side's: the kernel collects them of the agent side alone. Each kind's plugin brings its
    kind (`InternalAgentPlugin`, `ExternalAgentPlugin`); a program without them runs no agent. A
    kind brought again is refused, not replaced;
*   its texts (`NamespaceTexts`), under a namespace of its own, as a plugin of the platform brings
    its, and nothing else of the catalogue: its variants are the configuration's;
*   a service of its own to its own kinds (`Services`), which decides nothing of the kernel's. None
    offers one today (issue 525); a plugin of the agent side whose kinds share a service of their
    own need not become a plugin of the platform for it.

The section of the configuration of a plugin of the agent side lies under the key `libraries`, by
its name, among the sections of the agent side the program gives the microkernel, which the plugin
claims as it registers (`PluginBuilder::section`). None claims one today, so a section written there
is refused as the microkernel is built.

The kernel is not built where a kind of the agent side provides a facet the kernel builds in its own
name, a moderator of a channel or a command of a session, or uses a service that is neither the
agent side's nor the texts (`PromptCatalogue`): the components of the agent side reach nothing of
the kernel but through the interface they are given. A function is no such facet
(`FunctionProvider`, issue 645): it reaches nothing but the arguments of its calls, so one of the
agent side is among a session's commands too, as long as its kind needs no other component, which
would be built in the session owner's name (`CommandExecutor::KERNEL_FACETS` names what the kernel
keeps). A facet a plugin of the agent side brings itself is its own: `caelumora-compaction`
registers its `CompactionStrategy` as a single with its default kind. A plugin whose components
serve an agent's facets tests them with the agents whose model runs here beside it,
`World::with(Vec::new(), vec![Arc::new(InternalAgents), Arc::new(MyPlugin)], …)`
(`caelumora_agent_internal::testing::InternalAgents`, what every agent is given and the internal
kind), whose kernel gives its agents a model that is not to be asked unless a test brings the
models' plugin (`testing::with_unasked_language_model`, issues 370, 373, 520). A plugin of the agent
side may bring a model of its own (a `LanguageModelClient`): what it costs is then the agent's
affair, and its credentials only the secrets the kernel lets it read.

## What a system service offers an agent's work

A service with a manager of its own that extends the kernel is a **system service** (issue
[516](../issues/516-the-runtime-trusts-the-agents-linked-into-it.md)): skills, artifacts, an agent's
notes and its memory, which plugins bring, and the workspace, whose reader and writer the kernel's
extension offers. It runs on the kernel's side, its manager decides and keeps, asking the kernel's
policies about its kind with verbs of its own (the skills' `USE`), never rules of its own, and its
views serve the frontends. What an agent's work does with its kind it offers as **extensions**, by
one pattern:

*   **Two faces.** What the work reads by is a **reader** (`SkillReader`), handed out where it reads
    (`Situation::reader`); what it acts by is a **writer** (`SkillWriter`, `ArtifactPublisher`),
    handed out where it acts (`Turn::writer`). So a prompt part cannot write a skill, as the
    workspace's files are read through the situation and changed through the turn's view. Whether
    there is a writer, without being given it, the situation answers (`has_writer`) - for a tool
    provider that offers what acts by it.
*   **Bound by the plugin, per work.** The plugin - the kernel for its own, the workspace, the
    session's operations an agent invokes (`SessionOperationsReader`, `SessionOperationsWriter`,
    issue 645) and where the stores keep the work's session and channel (`StoreDirectoriesReader`) -
    binds each face to every piece of work (`WorkExtensions::reader`, `writer`), once: a type bound
    already is refused, so that none replaces what another binds. A binding is given the work's
    session as the work reads it (`SessionView`), reached by the kernel asking `GetSession`, makes
    the face from its views - as the plugin's own views are built - so that it acts in the work's
    context, may make it asynchronously, and may answer none where it is not offered - the
    artifacts' writer where no storage of content is configured, the workspace's reader where the
    work may use none, the directories of the stores where their backend tells none. A face reaches
    no running object: the work's `SessionView` gives none out, as a view offers nothing that acts
    ([SECURITY.md](SECURITY.md)). No method of a face takes a context or an identity, and what it
    hands out is data, not an object of the kernel - but for a handle, named as one, that carries a
    right beyond the call: the workspace's files and shell.
*   **Asked for where it is used, never kept.** A face acts in the context of the call that asked
    for it - the rights as they are at each call -, so a component asks for it again each time.
*   **Staged, then committed.** What a turn changes of a service that keeps what a turn changes
    until it completes - the agent's notes, its memory - the turn stages by the kind of the change
    (a `StagedChange`, with the output of a tool's call or a command, `TurnChanges::stage`, issue
    667), kept with its working state; when the turn completes, the kernel hands it, kind by kind,
    to the writer the plugin paired with that kind (`WorkExtensions::commits`, a writer that is
    `Committing`), made for the work as any writer is, which checks every change and applies all or
    none. A kind no writer commits is lost and logged; a turn given up commits nothing.
*   **Declared.** A component kind declares the faces it reads and writes by
    (`ComponentKind::reads`, `writes`); a kernel in which a declared face is bound by no plugin is
    not built. The declaration guards the build alone: a face is handed to whichever component asks
    for it, as the situation and the turn know no kinds.
*   **Named alike.** A reader is a `…Reader`, a writer a `…Writer`, unless what it does names it
    better (`ArtifactPublisher`).

## What a component kind outside the kernel may use

A component kind in a crate of its own uses the kernel through what a component of the kernel uses
too, and nothing else. There is no prelude that re-exports at large, so that it shows which types a
plugin of either trust depends on:

*   **To register it:** `ComponentRegistration::register` or `register_async` for a plugin's kind
    (`ComponentRegistry::register` for the kernel's), `ComponentKind` with the parameters it takes
    (`params`, a struct that implements `Params`, or `extracts` where it names a remote side), the
    facets it `provides`, those of others it `needs`, the services it `uses` and the extensions it
    `reads` and `writes` by, `ComponentFacets`, and `Params::read` to read its `params`. A kind that
    declares no parameters takes none: every one it is given is refused
    ([COMPONENTS.md](COMPONENTS.md#parameters)).
*   **While it is built:** the `ComponentContext`, which holds no name, since the builder plans the
    graph in the name the graph is built in (issue 516); `service::<T>()`, the services of the
    kernel it declared, and `all` and `one`, the facets of others it declared it needs. What a
    container accepts follows from these declarations
    ([COMPONENTS.md](COMPONENTS.md#what-a-container-accepts)). A service that decides for the kernel
    (a policy, one of the kernel's managers, a store) is the kernel's, and a component of the agent
    side does not declare it (the kernel is not built where one does): what it needs decided it asks
    of the kernel, through the turn's view and the `Situation` it is called with
    (`can_keep_content`, `copy_attachment`; the executor's `admit_tool_call`, issue 516), and what
    it reads it reads through the readers (`Situation::session`, `SessionReader`). What it needs of
    another crate it declares as the trait that crate offers for it, or, of a system service, as the
    extension it reads or writes by: a reader its situation hands out (`Situation::reader`), a
    writer its turn's view (`Turn::writer`).
*   **The facets it offers**, with what their signatures name: for tools `ToolProvider`, `Tool` and
    `FixedTools` (or, for tools discovered of its remote side, `DiscoveredTools` over its
    `ToolSource`, with `Undiscovered`), `ToolOutput`, `ToolError` and `ToolResult`, `ApprovalMode`,
    and the `Turn` a call reads its turn through; for functions, which need no host,
    `FunctionProvider`, `Function` and `FixedFunctions`, `FunctionError` and `FunctionResult`, one
    of the agent side among the commands of a session too, as a function reaches nothing but its
    arguments; for an external agent `ExternalAgent`, `OutboundMessage` and `Said`, `ExternalEvent`,
    `ExternalStream`, `ExternalAgentError` and `ExternalAgentResult`; for a user command of a
    session, which only a plugin brings, `CommandProvider` and `ChannelCommand`, the
    `CommandContext` it runs in, and `command_error`, by which what failed is told its issuer. The
    context holds who issued it (`issuer`, `security_context`), the channel a command's argument
    names, or its own (`channel_view_or_named`), the session's views in the issuer's name (`views`),
    the running channel and session it acts on (`channel_loop`, `session_loop`), and `record_call`.
    A command that acts on a running channel is handed the running session by its context
    (`CommandContext::session_loop`, issue 664), as it is the running channel, and reaches the
    channel as a frontend does (`channel_for`). What it changes there that has to hold objects
    against other such changes it carries out as a procedure of its own (issue 593), or as one of
    the kernel's (`session::procedure::thread::Close`, issue 598). Such a procedure is built of what
    the kernel's procedures share (`session::procedure::thread::open`) and the methods of its
    objects (`ChannelLoop::delegate`), given the kernel as the executor hands it over, carried out
    by that executor, which the running session hands out (`SessionLoop::procedures`), and answering
    an error type of the plugin's own (`SubAgentError`), into which it translates what the executor
    fails with (`From<ProcedureError>`), as the sub-agents' start does (`Starting`, issues 558,
    690).
*   **If it talks to a remote system:** the description of a failed request
    (`caelumora_api::error::describe_request_error`, issue 326), what it reads of its remote side
    kept for a time (`caelumora_api::cache::ExpiringCache`), and the `Secrets` its credential is
    read of (`RemoteEndpoint::bearer_token`): the work's, from its `Situation` (`secrets`), or
    handed to an `ExternalAgent` with every call (issue 516). Another error is described with its
    causes by `caelumora_commons::error::describe_chain`, of the crate every crate may link. A
    credential is read for the URL of the request it goes with, which its vault's origins have to
    hold (issue 310). Where that URL is not the endpoint's, as an A2A agent's card may name another,
    the credential is read for that URL. Its kind declares the endpoint its parameters name
    (`ComponentKind::extracts`), so that the credential is asked where its configuration is written
    and built.
*   **The domain's types** of what it handles: `OperationDescription`, `RemoteEndpoint`,
    `Classification`, ...

What a plugin needs beyond that is made visible when a plugin needs it, as part of the kernel's API,
rather than reached around (issue 325).

## Errors: a plugin answers the kernel in the kernel's types

Where the kernel calls a plugin, such as a facet of its component or a `Dependent`, the plugin
answers with an error type of the kernel, never with one of its own inside an `anyhow` (issue 336).
The kernel decides what a person is told of an error by the types it knows -
`caelumora_kernel::error::user_message` for the user of a command and the TUI, and
`From<anyhow::Error> for ApiError` for the REST API -, and a plugin's types are not among them:
inside an `anyhow`, whatever a plugin's error says is shown as a failure that points to the log. The
agents' plugins, which define the facets most plugins serve, are judges of their own in this: what
an agent's owner is told when an answer fails is judged first by the kind of agent that answered,
which knows the error types of its own facets, then by `caelumora_agent_body::error`, which knows
those of the facets every agent has, and by the API's judgement for the rest
(`failure_message_with`, `caelumora_api::error::user_message_with`, issues 370, 516). A registry of
judgements the plugins add is not needed, and would be the registry of downcasts rejected below. A
plugin of the agent side may define a facet in turn that others serve, as `caelumora-compaction`
defines the `KnowledgeRestorer`, which the `skills` and `workspace` components serve (issues 464,
538). They depend on it and answer in its error type, `CompactionError`, as they answer the agents
in theirs; what is shown of it, the defining plugin decides where it answers the agents: the
`compaction` component carries its text into the `ToolError` of its operation `compact`, whether the
agent or a person invokes it.

So the trait names its error type, and the plugin translates its own error into it where it
answers - deciding there what may be shown, what is a refusal and what is a failure:

*   a tool answers `ToolError` - an agent's activity too, which carries out a tool -, an agent's
    command `CommandError`, a knowledge restorer `CompactionError`, an external agent
    `ExternalAgentError`;
*   a prompt provider and a context provider answer `prompt::ContextError`, a message processor
    `message::ProcessingError` - each with `Failed`, a failure in words that may be shown, and the
    view's and the store's errors, judged as those are;
*   a `Dependent` answers `StoreResult` as it is purged (`purge`), such as an artifact's content or
    an agent's memory: a failure to purge what is no document of the store, such as a storage gone
    or failing, is a `StoreError::Backend`;
*   a responder policy answers `moderator::Undecided` when it could not choose, in words for the
    log alone, without anything that was said.

The skills' component turns a `SkillError` into a `ToolError` for its tools, into a
`CompactionError` when the context is compacted and into a `ContextError`
for its catalogue. The compiler asks for the translation, which a `?` into an `anyhow` would let be
forgotten.

The crate's own error type is part of its API (`SkillError`, `ArtifactError`, issue 516): its
manager, what its views do beside reaching and listing its kind - which answer in the views'
`ViewError`, as every kind's (issue 640) - and its routes answer in it - the routes' handlers by a
`From<…> for ApiError` of the plugin's (see [REST-SERVER.md](REST-SERVER.md#errors)) -, and it
reaches the agent side through the faces, whose component translates it as above; it reaches the
kernel no further. `SeedSection::seed` answers `anyhow`: it runs at startup, and what fails there
ends the program and goes to the log.

What is not done instead, and why: a type of the kernel carried as `#[source]` that marks a message
as safe to show, after the pattern of `Refused` - but a refusal is what caused the error carrying
it, and a mark of what may be shown is no cause -; and a trait such as `UserFacing` the kernel finds
in the chain - a `&dyn Error` cannot be asked for a trait of its type, so it would take a registry
of downcasts beside the chain.
