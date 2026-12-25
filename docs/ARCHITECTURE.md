# Caelumora Architecture

Caelumora is a multi-agent system: people and AI agents talk to each other in channels, and agents
act through tools. This document is the map. It names the parts, how a message travels through
them, and the principles the design follows; every section links the document with the details.
The patterns the parts are built by are in [PATTERNS.md](PATTERNS.md); which document to read
for which work is in [AGENTS.md](../AGENTS.md#documentation).

## Crates

The project is a Rust workspace with a web UI beside it. How the crates depend on each other, and
the rules the graph keeps, is in [CRATES.md](CRATES.md); the modules of each crate, with one
sentence each, are in [MODULES.md](MODULES.md).

| Crate | What it holds |
|---|---|
| `caelumora-factory` | What makes a backend or a component of its configuration, generic in what it makes: `Params`, `TypeMap`, `BackendConfig`, `Backends`, `BackendFactories`, `NamedBackends`, `FactoryError`, `BackendError`, `RegisteredTwice`, and of components their kinds, the registry, the planning of a configuration and the graph (`component`, see [COMPONENTS.md](COMPONENTS.md)). It knows no subject and links no crate of the workspace. |
| `caelumora-domain` | Entities, values with their rules, messages and events, queries, classifications and the flow rule, `AppConfig`. It decides nothing in anyone's name and runs nothing. |
| `caelumora-security` | Who may do what and what may flow where: `SecurityContext`, `ActionType`, the policies (`AccessPolicy`, `ConfidentialityPolicy`, `PrivacyPolicy`, `Policies`); the service `policies`, which makes them as the configuration chooses and binds the memberships of the groups (`PoliciesPlugin`). See [SECURITY.md](SECURITY.md). |
| `caelumora-secrets` | The secrets of a process: its vaults (`Vault`), each over a backend (`SecretBackend`), and the `SecretManager`, which asks the access policy whether a vault may be used (`USE`) before it reads it; the service `secrets`, which makes the vaults the configuration names (`SecretsPlugin`), over the environment, files and the backends the plugins bring. See [SECURITY.md](SECURITY.md#secrets). |
| `caelumora-store` | The stores behind one checked interface (`EntityStore`, the state, history and transcript stores), opened from a backend; the store in memory and the suite every backend runs. See [STORAGE.md](STORAGE.md). |
| `caelumora-entity` | The machinery every kind of entity is built on: its `Lifecycle` with what goes with a document, the writing of its document (`LiveDocument`, `StoredDocument`, `Writing`), the `LiveRegistry` and the shared controllers of a kind (`SharedControllers`). It knows no kind: what it needs of one it asks through a trait the kind's owner answers. The kernel and the plugins of the platform build their kinds on it. |
| `caelumora-commons` | Small generic functions that know no subject of Caelumora, each used by several crates: an error described with its causes (`error`), files on Caelumora's host written whole or not at all (`file`), locks taken also when a panic poisoned them (`sync`). It links no crate of the workspace, and every crate may link it. |
| `caelumora-microkernel` | Makes the services of a program of each other, by type and by reach, and opens them; hands each plugin its section among those of its trust and refuses one none claimed. It knows no subject and links the factory alone. See [The microkernel](#the-microkernel). |
| `caelumora-events` | The event bus: changes of entities, announced to whoever follows them and may read them. See [EVENTS.md](EVENTS.md). |
| `caelumora-locks` | What keeps procedures apart: the trait `Procedure`, the `ProcedureExecutor`, which carries one out while it holds the objects it locks, the proof of a key held that a step takes (`Locked`), and the leases of sessions against the other processes (`SessionLeases`, `SessionLocks`). It holds no subject: the objects it locks and the sessions it leases are named by the domain (`Key`, `SessionId`). See [Managers and controllers](#managers-and-controllers). |
| `caelumora-users` | The users: the sources of their identities (`UserBackend`), the verification of their credentials (`Credential`), their controllers (`UserController`) and the `UserManager`, which asks the backends in their order and keeps the records of the users; the service `users`, which makes the manager over the chain the configuration names (`UsersPlugin`), of files, the acceptance of anyone and the backends the plugins bring. See [SECURITY.md](SECURITY.md#users). |
| `caelumora-groups` | The groups: the teams users make (`GroupManager`, `TeamController`) and the groups that sessions, channels and projects keep of their participants and members, as a dependent part of their lifecycles (`ParticipantGroups`); the service `groups`, which makes them over the one lifecycle of groups and tells the policies who belongs to a group (`GroupsPlugin`). See [SECURITY.md](SECURITY.md#groups). |
| `caelumora-agents` | The platform's agents as entities, with their personalities: the `AgentManager`, which makes, deletes, restores and purges them, their controllers (`AgentController`) and the personalities running agents answer by (`LivePersonality`); the service `agents`, which makes their manager over the lifecycle of agents, collects the dependents of agents and binds the holders of scopes from the kernel (`AgentsPlugin`). The actor that runs an agent in a channel is the agent side's. |
| `caelumora-procedures` | The procedures across services: a session made of a template, moved into a project, given a workspace or rid of it, carried out by `Procedures` (`ProceduresPlugin`). |
| `caelumora-projects` | The projects, which hold the results of sessions, as entities: the `ProjectManager`, which makes shared ones, their controllers (`ProjectController`), which change them and lift a session's own into a shared one, and a session's own project as the session's dependent part (`OwnProject`); the service `projects`, which makes their manager over the lifecycle of projects with the groups of their members (`ProjectsPlugin`). Deleting, restoring and purging a project with its sessions are the kernel's procedures. See [PROJECTS.md](PROJECTS.md). |
| `caelumora-templates` | The service `templates` of the session templates, which makes their lifecycle (`TemplatesPlugin`); the entity is the domain's, which builds a `Session` of it, and the kernel's views read it (`TemplateView`). Making a session of one is a procedure (`caelumora-procedures`). |
| `caelumora-components` | The service `components`, which makes the `ComponentBuilder` and the lifecycle of the component bundles (`ComponentsPlugin`). The builder binds the registry of the kinds the kernel registers, resolves the `ref`s of a configuration in the store of the bundles and asks the `SecretManager` whether its credentials may be used; the factory plans and builds the graph. See [COMPONENTS.md](COMPONENTS.md). |
| `caelumora-workspaces` | The workspaces, the places where files lie and processes run, as entities: the `WorkspaceManager`, which makes, deletes, restores and purges them each with its place, their controllers (`WorkspaceController`), and their storages (`WorkspaceStorage`) with the backends `local` and `directory`; the service `workspaces`, which makes their manager over their lifecycle and the storages the configuration names, and binds the holders of scopes from the kernel (`WorkspacesPlugin`). How sessions use them, and the reaper of their processes, are the kernel's. See [WORKSPACE.md](WORKSPACE.md). |
| `caelumora-content` | Where binary content lies: the storages of content (`ContentStorage`), which keep bytes under keys and ask nothing, with the backend `local` (`LocalContentStorage`); the service `content`, which makes the storages the configuration names over the backends the plugins bring (`ContentPlugin`). See [STORAGE.md](STORAGE.md#content). |
| `caelumora-kernel` | The service `kernel`, where what is left runs until issue 696, [by subject](#the-kernels-modules): sessions with their channels and the actors in them, how they use workspaces, the procedures of projects, and beneath them the registry of the components' kinds and the binding of the procedures to the kernel. Its centre is the `Kernel`, built once by the `KernelBuilder`. |
| `caelumora-api` | What a plugin of the agent side is given and brings: `ActorRuntime`, `WorkRuntime`, the readers, the components, the kinds of agent (`AgentKind`), the facets of the models, and the errors they answer in. It depends on the domain and the factory alone. |
| `caelumora-agent-body` | What every agent is in a channel, of either kind: its body, how it takes in what it hears, the one owner of its state in a channel (`AgentChannel`), the facets of its prompt and its message stages, and the prompt parts any agent may be given. Its plugin (`AgentBodyPlugin`) and those of the kinds are essential; without them the program is a chat between users. |
| `caelumora-agent-internal` | The kind of agent whose model runs here: its actor, the turn, its tools and activities, and the built-in components only it is given (`InternalAgentPlugin`). |
| `caelumora-agent-external` | The kind of agent that runs elsewhere: its actor and the facet it reaches its agent through (`ExternalAgentPlugin`). |
| `caelumora-rest-api` | The wire of the REST API, so that a client reads it without the server. |
| `caelumora-rest-server` | The REST API and the event streams, with authentication. It maps the kernel's answers and decides nothing. See [REST-SERVER.md](REST-SERVER.md). |
| `caelumora-app` | The program: lists the plugins by trust, starts the kernel through the microkernel, serves the API and the web UI. |
| `caelumora-tui` | A terminal frontend that runs the kernel in its own process. |
| `caelumora-web-ui` | The browser frontend (React, TypeScript). See [WEB-UI.md](WEB-UI.md). |
| `caelumora-logging` | The one setup of the `tracing` subscriber, from `AppConfig::logging`. |
| `caelumora-skills/*`, `-artifacts/*`, `-notes/*`, `-memory/*` | A subject of both trusts, cut by boundary: a kind with its manager, views, routes and components. See [SKILLS.md](SKILLS.md), [TOOLS.md](TOOLS.md#artifacts), [MEMORY.md](MEMORY.md). |
| `caelumora-subagents`, `-decision` | Plugins of the platform that bring one component: a session's sub-agents ([COMMANDS.md](COMMANDS.md#sub-agents)), a channel's `decision_policy` ([CHANNELS.md](CHANNELS.md#choosing-by-what-was-said)) with its texts. |
| `caelumora-model`, `-model-ollama`, `-model-comfyui`, `-model-systemone` | The models the platform offers (language, image, decision) and their backends, as plugins of the platform. See [CONFIGURATION.md](CONFIGURATION.md#the-model). |
| `caelumora-store-json`, `-store-home`, `-store-postgres`, `-open-terminal` | Plugins of the platform that bring backends alone: of the stores ([STORAGE.md](STORAGE.md)), of the storages of content ([STORAGE.md](STORAGE.md#content)) and of the storages of workspaces ([WORKSPACE.md](WORKSPACE.md#storages)). |
| `caelumora-tool-*`, `-a2a`, `-compaction`, `-functions` | Plugins of the agent side that bring component kinds alone: tools, external agents, compaction, functions. See [TOOLS.md](TOOLS.md), [AGENT-TURN.md](AGENT-TURN.md#compaction). |

### The kernel's modules

The kernel is cut by subject: `session` holds what sessions have of a manager, controllers, views
and procedures, `workspace` how sessions use workspaces and the reaper of their processes, and
`project` the procedures of projects. What belongs to a session lies in `session`: its channels, the
actors, the moderators, the commands, the attachments and the views from which everything else is
reached.

Beneath the subjects lie `lock`, which binds the executor of the procedures to the kernel, and
`component`. Through `component` a plugin names the registry of the components' kinds, which is the
factory's, and tests a kind it registers through a kernel. `kernel` fills the registry, with the
moderators and commands of `session` first, and provides it once it is built. A procedure across
services lies above the kernel, in `caelumora-procedures`, and takes the steps of `session`.
`kernel` builds it all and is what the rest is reached through (`Kernel`, `KernelPlugin`). A
plugin's crate is cut the same way for its kind.

## The microkernel

A program starts by the **microkernel**: it lists its plugins, each in a **trust** (the platform or
the agent side), which register **services**. A service declares the **interfaces** it provides,
each with the **reach** of the clients it may be handed to (a **role**, `Service` or `Frontend`, of
a trust), and those it uses. An interface a service **collects** is an extension point: any number
of services its collector admits provide it, and it is handed to that service alone
(`Wiring::collected`). Every other interface has one provider and is handed to whom its reach
admits. One a service **binds** is handed to it as a `Binding`, bound once the provider is made,
which may be made of the service: the one cycle between services there may be. Any number of
services may bind one interface. The crate of an interface implements it for its binding, answering
while it is unbound, so that nothing is granted or left behind (the memberships, the holders of
scopes). `build` refuses a reach of the agent side beyond it, a use or a binding no service provides
or whose reach does not admit its client, a provider its collector does not admit, an extension
point another service uses, collects or binds too, and services that use each other, before any is
made; then it makes each after the providers of what it uses and collects, without waiting, and
refuses a factory that asks for what it did not declare. `open` opens what the services open
(`Opens`) in that order, and only the running `Microkernel` builds a **frontend**, which declares
what it uses as a service does.

The services of today are the policies, which bind the groups' memberships (`PoliciesPlugin`), the
event bus (`EventsPlugin`), the locks, the secrets (`SecretsPlugin`), the stores, which open their
backends (`StorePlugin`), the users (`UsersPlugin`), the groups, which provide the memberships
(`GroupsPlugin`), the agents, which bind the holders of scopes (`AgentsPlugin`), the projects
(`ProjectsPlugin`), the session templates (`TemplatesPlugin`), the components, which bind their
kinds (`ComponentsPlugin`), the workspaces, which bind the holders of scopes (`WorkspacesPlugin`),
the content (`ContentPlugin`), the kernel, which loads its seed as it opens and provides what the
services bind (`KernelPlugin`), the procedures across services (`ProceduresPlugin`), and those of
the plugins, which provide their factories to the service they serve (`BackendFactories`), or what
the kernel or the agents collect (`decision`, `subagents`, `model`, which collects the models'
backends, `artifacts`, `skills`, `notes`, `memory`), and those of the agent side. The kernel and the
procedures reach the frontends. What leaves the kernel, and when, is epic
[692](../issues/692-epic-a-service-architecture.md).

## Plugins

A **plugin** is a crate the **program**, of no trust itself, lists in one trust; it registers its
services there, which provide what it brings. One of the platform brings a subject the kernel does
not know: a kind with its manager, components, views and routes, or a service. One of the agent side
runs an agent or serves its facets, and reaches nothing of the platform. A **library** registers
nothing and lies where its links place it: the domain beside the trusts, the entity machinery on the
platform. A **system service** (workspace, skills, artifacts, memory, notes) decides by its manager
and the kernel's policies, and offers an agent's work a reader and a writer. Details:
[PLUGINS.md](PLUGINS.md).

## Backends

Some services are served by one of a choice of **backends**, named in the configuration by their
`type`: the stores, the storages of workspaces and of content, the vaults of secrets, the user
sources, and the models. A backend is made by the factory registered for its type, the service's own
or one a plugin of the platform brings to the service it serves, once, as that service is made. A
backend serves the whole process and lives in no container, which is why it is no component.
Details: [CONFIGURATION.md](CONFIGURATION.md#backends), [STORAGE.md](STORAGE.md#the-entity-store).

## The domain

*   A **session** is one piece of work. It has participants, users and agents, and one or more
    **channels**, chat rooms with their own history and classification.
*   A channel's conversation is held in **threads**: its line, and threads opened at a message.
    Each thread has a **moderator**, which decides who is asked to respond.
*   Everything that takes part in a channel is an **actor**: a user, an agent, an external agent,
    the channel's approver, or a thread's delegate. Actors communicate only through
    **envelopes**, events with their sender and context.
*   An **agent** is an identity with a **personality**, which lists its components and how it is
    introduced. One agent takes part in many channels at once: one actor in each, one state across
    them.
*   Sessions are made from **session templates**, which name the participants and the channels.
*   A session may have a **workspace**, a tree of files. What an agent hands over to keep it
    publishes as an **artifact**, a fixed copy in a version of its own.
*   Every session has a **project**, which its results go to: one of its own, or a shared one that
    outlives its sessions.
*   Sessions and channels hold their participants by reference, not as copies.

Details: [CHANNELS.md](CHANNELS.md), [WORKSPACE.md](WORKSPACE.md), [PROJECTS.md](PROJECTS.md).

## How a message travels

1.  **A user writes.** The frontend hands the text to that user's actor in the channel. Nobody
    writes into a channel but through their own actor, so sender and authority follow from who
    writes.
2.  **The channel routes it.** The `ChannelLoop` resolves mentions, asks the thread's moderator
    whom it goes to and whom to ask, records it in the history and delivers it in the history's
    order. The history is the one record of what every participant received.
3.  **An agent takes a turn.** Its context provider assembles what the model is given; the model
    answers; tool calls are run, after approval where needed, and their results fed back until the
    model answers without a call.
4.  **The answer is published.** Each message is stored in the agent's transcript before it is
    sent. The channel delivers it stripped of what only the owner may see. As the turn ends, what
    it staged for system services is committed and the state stored, before the end is told.
5.  **Observers are told.** Channel events reach the participants' streams; changes of entities
    are announced on the event bus.

A turn that fails ends the turn, not the agent. What was said can be modified or taken back, never
rewritten, and nothing forks. Details: [AGENT-TURN.md](AGENT-TURN.md), [CHANNELS.md](CHANNELS.md),
[EVENTS.md](EVENTS.md).

## Agents are made of components

A personality lists **components**; each offers **facets**, traits through which it takes part in
the turn: tools (`ToolProvider`), prompt text (`PromptProvider`), stages for incoming messages. Of
some facets an agent has exactly one, such as its language model and its `ContextProvider`.
Components are handed to each other by type. Tool calls are run by the agent's `ToolExecutor`, which
is no component, so that what it checks is never a personality's choice; what is the kernel's to
decide it asks the kernel. A command and a tool are the two surfaces of one operation. Details:
[COMPONENTS.md](COMPONENTS.md), [TOOLS.md](TOOLS.md), [APPROVALS.md](APPROVALS.md),
[COMMANDS.md](COMMANDS.md).

## Agents that run elsewhere

An **external agent** is another system with its own model and memory, reached through the one
component that provides `ExternalAgent`; the agents name no protocol. Its actor has no turn: it
gives the remote agent what it has not heard yet and says what comes back. What leaves the system
is decided at the door, by the roles its personality names. Details:
[CHANNELS.md](CHANNELS.md#external-agents),
[CONFIDENTIALITY.md](CONFIDENTIALITY.md#personalities-limit-their-agents).

## What an agent remembers and looks up

An agent's memory has tiers, each with one meaning: the channel's **history**, the agent's
**transcript**, **notes**, **private notes** and **agent memory**. What its model saw for every
message can be reconstructed exactly. A **skill** is a way of working written down, which an agent
loads into its own transcript when a task calls for it. Details: [MEMORY.md](MEMORY.md),
[SKILLS.md](SKILLS.md).

## Reading what is there

What is in the system is read through one navigation, the **views**: from a session to its
channels, from a channel to its history and participants, from an agent to what it saw. Each step
asks its own access question in the reader's name; a node decides nothing, so an act still checks
its own permission. Running and stopped sessions are read alike, and reading starts nothing.
Frontends read through the views; components read through readers, which offer what an agent's work
reads and nothing of the views' policies. Details: [SECURITY.md](SECURITY.md#views),
[MEMORY.md](MEMORY.md#reading-other-channels).

## State and persistence

*   The **`EntityStore`** keeps long-lived documents, one store per kind. The **`StateStore`** keeps
    what changes while a session runs: a channel's history and each agent's state in it.
*   A backend only keeps. Who may do what with an entity is checked once, in `caelumora-store`, for
    every backend alike.
*   Every document and every kind of state has exactly **one writer**. It stores a change, then
    announces it; the announcement is part of its contract. It writes on the revision it read, and
    a write on an outdated one is refused and made again.
*   **State changes go through its controller, and running objects follow it.** The controller
    holds the state and its rules, whether its object runs or not. A running loop decides when it
    calls the controller and follows what it answers, keeping no second account.
*   A session runs in exactly one instance; agents and users may be active in several, kept in step
    by the global events.

Details: [STORAGE.md](STORAGE.md).

## Managers and controllers

What changes an entity is split by what it changes:

*   **Its lifecycle is its manager's**: making, deleting, restoring and purging. The manager adds
    what is its kind's own (the document made from its spec, the rules of its verbs, its error
    type). The rest is the kind's `Lifecycle`, which it holds: it stores and announces, asks ahead,
    guards the holder of the scope, has the dependents follow, takes the dependent parts along, and
    makes a controller's document (`live`, `stored`).
*   **Its attributes are its controller's**: name, description, rules, participants. A controller
    holds its document live where running sessions hold it and as stored elsewhere, and the kind's
    manager hands it out ([STORAGE.md](STORAGE.md#controllers)). The kinds of the configuration
    (personalities, session templates, component bundles) have none, nor a manager: the service
    `agents` provides the lifecycle of personalities, the service `templates` that of session
    templates, and the service `components` that of component bundles.
*   **What runs is no manager's.** The running sessions are the `SessionRegister`'s, which starts,
    finds and stops them, and makes and deletes nothing. Each running session is owned by the task
    it runs in; the register only finds it, so the kernel and a session make no cycle. The
    `SessionManager` holds the `Lifecycle` of sessions and of their channels (`session_lifecycle`),
    the `ProjectManager` that of projects, which the service `projects` provides beside it; their
    procedures carry changes out by these.
*   **Whoever makes a change announces it**, in the method that makes it, at the entity's address
    (`Stored::address`); a running session or channel what it starts, stops and lets in. An undo
    announces what balances what it undoes, so its states in between show. A purge announces
    nothing. No procedure announces anything.

What goes with an entity is said by two families of words. What goes with it unconditionally, in the
system's name, through its `Lifecycle`, has two forms. Its **dependents** (`Dependent`) are what an
owner keeps for it, such as an agent's states, a workspace's place, a plugin's documents or the
registry of its live controllers: they follow its deletion and restoring before it is announced
(`follow_removal`), and are purged with it. The maker of a kind's lifecycle collects its dependents
(`dyn Dependent<T>`), made before it. Its **dependent parts** (`DependentPart`), such as the group
of its participants or members and a session's own project, go and come back with it whole: they are
made and restored before it, deleted right after its mark, purged last, and follow every change of
it. **What a holder holds** goes with the holder (a session, a channel, a project) in the caller's
name, as far as the caller may. The domain says what it holds (`Holding`). What lies in the scopes
it holds is deleted and restored by its kind (`HeldKind`), and what lies within it apart from its
scopes, a project's sessions, through `Within`. What is left keeps the holder (`ScopeNotEmpty`), and
a purge removes all of it in the system's name.

`Lifecycle` does what goes with a document unconditionally: its dependent parts, its dependents,
and the guard of the holder of its scope, which asks before and after a write. Each of its changes
is whole or nothing. What depends on the caller's rights to other objects, holds
objects against other changes, or touches what runs, is a procedure's. The cascade of a holder is
written once (`session::procedure::holder`).

A **procedure** is a guarded structural change: a change of the objects a `Key` names (sessions,
projects, channels, threads, someone's part in a session) that has to hold some of them against
other such changes. The conflict decides whether a change is one, not what it changes.

*   Frontends, commands, a plugin's writer and the session follower make a procedure; the
    `ProcedureExecutor` of `caelumora-locks` carries it out in a task of its own, in the context its
    owner hands it (`Procedure::Context`), and refuses a procedure carried out within another. The
    kernel's procedures are carried out in the kernel: its binding of the executor
    (`KernelExecutor`, `Kernel::procedures`) holds the kernel weakly, as the register does.
    `Procedures` carries out those across services by the same executor.
*   It locks top-down, by keys that name the object's path: exclusively what it changes, shared
    what has to stay, and each key's parents shared with it. An object found locked defers it: it
    lets go of everything, waits and enumerates again, so no order of locks is needed. Who waits
    at an object admits nobody after them. Nothing of a session that does not exist is locked or
    held, but by the procedure that creates it. A procedure for which `run` carries a step out
    holds its objects until `run` answers.
*   Holding its objects, it checks the state and the permissions no single object checks, before
    it asks anything of others. It carries the change out by the objects' building blocks, which
    enforce what they do. Those public on a type plugins and frontends hold take the proof of its
    lock (`Locked`), had of a key held exclusively and covering what lies beneath it: a step
    refuses what it does not cover (`Uncovered`), a fault of the procedure's locks. Those of a
    narrower reach do not yet (issue [706](../issues/706-a-members-reach-is-its-types.md)).
*   It records how to undo each step (`CompensationLog`), or keeps the one a step returns
    (`Compensated`); the executor undoes them if a later step fails.
*   A procedure within a session is an `InSession`, given the session running or stored
    (`SessionAt`). No procedure starts the session to change it but opening it. No procedure runs
    within another.
*   Where several processes share the stores, a session's lease holds it against the others
    ([STORAGE.md](STORAGE.md#several-instances)).

What holds nothing against such changes is no procedure: an attribute its controller writes on the
revision it read, and the ordinary flow of a channel's `run`. A session's attributes are the
exception (`session::procedure::Update`): nothing in another process follows its controller.

## Security and confidentiality

Two questions are kept apart:

*   **Who may do what** is decided by one `AccessPolicy` per process, by the action and the
    entity's owner and access list. By default owners do everything, and an access list grants
    reading, writing or joining to users, roles or groups, never to an agent, which acts with its
    owner's rights. Clients read through the views; frontends never ask the policy.
*   **What may flow where** is decided by classifications: every channel has a level and an
    audience of compartments, and one flow rule decides whether a channel may read another. Parts
    of a message only the agent's owner may see are flagged and given to whoever may read the
    agent's context, and to nobody else.
*   **The model clients** make every call in the name of whoever asked, as the kernel holds it
    then.

Details: [SECURITY.md](SECURITY.md), [CONFIDENTIALITY.md](CONFIDENTIALITY.md).

## Principles

The design repeats a few decisions; new code follows them. Those a sentence can state are entries
of [PATTERNS.md](PATTERNS.md); these need the overall picture.

*   **The kernel decides, frontends map.** What a user may see, which commands exist, whether a line
    is a message or a command: each is decided once, in the kernel or the domain. REST and the web
    UI translate it and repeat no rule.
*   **Reconciled as it starts.** What changes while an object does not run is stored in its
    document and state. As the object starts again, it brings what it derives in line with them,
    as though the change had happened while it ran. The acts are not queued; their order among
    each other is not kept. Details: [CHANNELS.md](CHANNELS.md#building-a-channel),
    [AGENT-TURN.md](AGENT-TURN.md#storing-and-resuming).
*   **The kernel decides, the agent side asks.** The kernel is to the agent side what an operating
    system's kernel is to user space. Its own services are sessions, channels with their history and
    attachments, the approver, actors and their state, persistence, security, the event bus and
    projects. A plugin that brings what is the kernel's (a backend, a kind with its manager, a
    component of a channel) is trusted as the kernel. A plugin of the agent side sees the kernel
    through its API alone: an actor its `ActorRuntime`, a component its `ComponentContext` and
    `Turn`. It builds no `SecurityContext`, asks no policy and holds no manager, store or
    controller. `scripts/check-crate-links.sh` holds what it may link, so the compiler refuses it
    what decides.
*   **The kernel enforces, the agent side is trusted for its honesty.** The kernel enforces access
    to its resources where they are touched, in the name of the actor it gave its API to. Within
    those bounds, what the agent side states and does is its word, and it is reviewed as kernel code
    is. The separation is thought of as a process boundary: every method of the API passes the test
    "would this work across a process boundary?". That boundary is not built (the agent side could
    read the kernel's memory, files and environment), which is why the second level is trust. Which
    check belongs to which level is in [SECURITY.md](SECURITY.md#where-permission-checks-go).
