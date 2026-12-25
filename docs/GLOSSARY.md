# Glossary

The words of the project, one sense each, by subject: what each means, the types that carry it and
the section that describes it. A word here is used in this sense in the code and the documents. A
second word for the same concept, one word for two, and two entries whose meanings come close are
findings: the concepts may be one ([AGENTS.md](../AGENTS.md#design-principles)). A new concept gets
its entry in the change that makes it. The words for what an agent remembers are in
[MEMORY.md](MEMORY.md#terms); where each module lies, in [MODULES.md](MODULES.md).
`scripts/check-glossary.sh` finds a type or a section named here that does not exist.

## Sessions and channels

| Term | Meaning | Types | Described in |
|---|---|---|---|
| session | One piece of work: its participants, users and agents, and one or more channels. | `Session`, `SessionManager` | [CHANNELS.md](CHANNELS.md#sessions) |
| session template | What a session is made from: it names the participants and the channels. | `SessionTemplate` | [CHANNELS.md](CHANNELS.md#sessions) |
| participant | A user or an agent a session or channel holds, by reference, not as a copy. | `ParticipantGroups` | [CHANNELS.md](CHANNELS.md#participants) |
| channel | A chat room of a session, with its own history and classification. | `Channel`, `ChannelController`, `ChannelLoop` | [CHANNELS.md](CHANNELS.md#channels) |
| thread | Where a channel's conversation is held: its line, and threads opened at a message. | `Thread`, `ThreadId`, `ThreadSpec` | [CHANNELS.md](CHANNELS.md#its-threads) |
| line | The thread every channel has, whose id is derived from the channel's. | `ThreadId::line` | [CHANNELS.md](CHANNELS.md#its-threads) |
| circle | Whether who takes part in a thread may grow, open or closed, fixed as it is opened. | `Circle` | [CHANNELS.md](CHANNELS.md#its-threads) |
| founders | Those a thread is opened with. | `ThreadSpec` | [CHANNELS.md](CHANNELS.md#its-threads) |
| draw in | What a thread with an open circle does with whoever speaks there or is mentioned by name: take them in. | `ChannelLoop::draw_in` | [CHANNELS.md](CHANNELS.md#its-threads) |
| moderator | What decides, for a thread, who is asked to respond. | `Moderator`, `PolicyModerator` | [CHANNELS.md](CHANNELS.md#moderators) |
| actor | Everything that takes part in a channel: a user, an agent, an external agent, the approver, a delegate. | `ActorId`, `UserActor`, `AgentActor` | [CHANNELS.md](CHANNELS.md#actors-and-envelopes) |
| internal actor | An actor that belongs to the channel itself, such as its approver and its delegates; no participant. | `Channel::internal_actors` | [CHANNELS.md](CHANNELS.md#building-a-channel) |
| kind of agent | What runs the agents of a kind of personality: the factory of their actor, the facets and defaults of their components, the threads they take part in; brought by a plugin of the agent side, which the kernel collects. | `AgentKind`, `AgentKinds`, `PersonalityKind` | [CHANNELS.md](CHANNELS.md#actors-and-envelopes) |
| agent builder | What builds an agent's actor and its components as its kind of agent was registered, made as the kernel is built; the one place that builds them while the kernel runs. | `AgentBuilder` | [CHANNELS.md](CHANNELS.md#the-channel-and-actor-runtime) |
| envelope | An event with its sender and context, the only way actors communicate. | `Envelope`, `EventContext` | [CHANNELS.md](CHANNELS.md#actors-and-envelopes) |
| door | What decides whether what an actor sends may enter a running channel, and as what; the one way to a moderator. | `Admitted`, `Rejection` | [CHANNELS.md](CHANNELS.md#acting-in-a-channel) |
| inbox | An actor's bounded queue of the envelopes its channel delivers live, with the channel's history behind it. | `Inbox` | [CHANNELS.md](CHANNELS.md#actors-and-envelopes) |
| inquiry | What waits for a user's answer: an approval a call waits for, or a question put to them. | `UserActor::inquiries_to_answer` | [CHANNELS.md](CHANNELS.md#what-waits-for-a-user) |
| concerns | Whether an envelope is shown to a user wherever they look, such as an approval or a question. | `Envelope::concerns` | [CHANNELS.md](CHANNELS.md#its-threads) |
| brief | What a giver has a recipient work on in a thread opened at the giver's, and is given back what came of it. | `ChannelLoop::delegate` | [CHANNELS.md](CHANNELS.md#delegating-into-a-thread) |
| giver, recipient | The participant who delegates a brief, and the agent who works on it. | | [CHANNELS.md](CHANNELS.md#delegating-into-a-thread) |
| delegate | The internal actor of a thread delegated into, which carries the brief out. | `DelegateActor`, `ActorId::Delegate` | [CHANNELS.md](CHANNELS.md#delegating-into-a-thread) |
| approver | The internal actor of a channel that decides the approvals its agents ask for. | `ApproverActor` | [APPROVALS.md](APPROVALS.md#approvals) |
| mention | Naming a participant in a message with `@`, which the channel resolves to its actor. | `Message::mentions` | [CHANNELS.md](CHANNELS.md#-mentions) |
| attachment | What a message carries besides its text. | `AttachmentManager` | [CHANNELS.md](CHANNELS.md#what-a-message-carries) |
| workspace | A tree of files of a session, which several channels edit. | `Workspace` | [WORKSPACE.md](WORKSPACE.md#what-a-workspace-is) |
| artifact | What an agent hands over to keep: a fixed copy, in a version of its own. | `Artifact` | [TOOLS.md](TOOLS.md#artifacts) |
| project | Where a session's results go: one of its own, or a shared one that outlives its sessions. | `Project`, `ProjectManager` | [PROJECTS.md](PROJECTS.md#what-a-project-is) |

## Agents and their turns

| Term | Meaning | Types | Described in |
|---|---|---|---|
| agent | An identity with a personality; one actor in each of its channels, one state across them. | `Agent`, `AgentActor` | [ARCHITECTURE.md](ARCHITECTURE.md#the-domain) |
| personality | What lists an agent's components and how it is introduced. | `Personality` | [ARCHITECTURE.md](ARCHITECTURE.md#the-domain) |
| external agent | Another system with its own model and memory, reached through the component that provides `ExternalAgent`. | `ExternalAgent`, `ExternalAgentActor` | [CHANNELS.md](CHANNELS.md#external-agents) |
| agent channel | An agent's part of one channel: its state there and the rules by which it is kept. | `AgentChannel`, `AgentChannelState` | [AGENT-TURN.md](AGENT-TURN.md#the-turnunderway) |
| agent machine | The states an agent's actor moves through and their transitions, driven by the shell. | `AgentMachine`, `ExternalMachine` | [AGENT-STATES.md](AGENT-STATES.md) |
| turn | One answer of an agent: the model is called, tool calls are run and fed back, until it answers without a call. | `Turn`, `TurnUnderWay` | [AGENT-TURN.md](AGENT-TURN.md#in-a-turn) |
| course | How a turn works towards its answer: the loop of model and tools, a plan worked through, or a call. | `Course` | [AGENT-TURN.md](AGENT-TURN.md#what-leaves-the-agent) |
| call turn | A turn that carries out a person's call of one of the agent's operations, without a model call. | `Course::Call` | [AGENT-TURN.md](AGENT-TURN.md#a-call-turn) |
| end of a turn | What is decided once the turn has its answer, failed or was given up; no step of its own. | `Ending`, `StepEnd` | [AGENT-TURN.md](AGENT-TURN.md#beginning-and-ending-a-turn) |
| situation | Where a piece of an agent's work stands and what it sees from there: who works, in which channel and session, in whose name, bound by which classification. | `Situation` | [AGENT-TURN.md](AGENT-TURN.md#the-turnunderway) |
| context provider | The one facet that assembles what the model is given for a turn. | `ContextProvider` | [AGENT-TURN.md](AGENT-TURN.md#the-contextprovider) |
| prompt part | Text given besides the conversation, such as the system prompt and notes. | `PromptProvider` | [AGENT-TURN.md](AGENT-TURN.md#prompt-parts) |
| texts | What a model is told in prose, kept as templates by namespace apart from the code that fills them in, each crate bringing its own. | `PromptCatalogue`, `NamespaceTexts` | [AGENT-TURN.md](AGENT-TURN.md#the-prompt-catalogue) |
| what an agent saw | The context a model was given for a message, reconstructed exactly. | `ContextRef` | [AGENT-TURN.md](AGENT-TURN.md#what-an-agent-saw) |
| compaction | Shortening a transcript that grows too long for the model. | | [AGENT-TURN.md](AGENT-TURN.md#compaction) |
| skill | A way of working written down, which an agent loads into its transcript when a task calls for it. | `Skill` | [SKILLS.md](SKILLS.md#what-a-skill-is) |
| sub-agent | An agent a session starts for another's task: an operation of the session, not a tool. | | [COMMANDS.md](COMMANDS.md#sub-agents) |

## Components, tools and commands

| Term | Meaning | Types | Described in |
|---|---|---|---|
| component | What a personality, a session or a channel lists, built per owner and configured by its kind and parameters; it offers facets and is of the trust of the plugin that brings its kind. | `ComponentRegistry`, `ComponentFactories`, `ComponentBuilder`, `ComponentContainer` | [COMPONENTS.md](COMPONENTS.md#configuration-registry-and-container) |
| services of the kernel | What the kernel offers by type, its own and those the plugins of the platform offer: every kind that is not of the agent side declares those it uses, and the views and the routes reach them. | `Services` | [COMPONENTS.md](COMPONENTS.md#what-a-component-may-reach) |
| facet | A trait through which a component takes part in the turn, named `…Provider`. | `ToolProvider`, `PromptProvider` | [COMPONENTS.md](COMPONENTS.md#facets) |
| graph | The components of one owner, handed to each other by type and built on demand, in the order they are configured. | `Graph`, `ComponentGraph` | [COMPONENTS.md](COMPONENTS.md#the-graph) |
| component bundle | Component descriptors kept as an entity, which personalities, templates and channels include by name. | `ComponentBundle` | [STORAGE.md](STORAGE.md#component-bundles) |
| plan of a configuration | A configuration of components resolved and checked against the registry before anything is built: what its entries stand for, a `ref` resolved to the components of its bundle, and what its owner asks for. | `ComponentPlan`, `Bundles` | [COMPONENTS.md](COMPONENTS.md#configuration-registry-and-container) |
| operation | What an agent can do, described once, with two surfaces: a command and a tool. | `Operation` | [TOOLS.md](TOOLS.md#one-description-of-an-operation) |
| tool | An operation as a model calls it; its calls are run by the agent's `ToolExecutor`, which is no component. | `ToolProvider`, `ToolExecutor` | [TOOLS.md](TOOLS.md#running-tool-calls) |
| tool set | The tools of one provider, named after its component. | `ToolSet` | [TOOLS.md](TOOLS.md#tool-sets) |
| function | An operation that needs no host, given its call's arguments alone. | `Function`, `FunctionProvider` | [TOOLS.md](TOOLS.md#functions) |
| call visibility | Whether a tool's call, its arguments and its result are published to the channel or seen by the owner alone. | `CallVisibility` | [TOOLS.md](TOOLS.md#call-visibility) |
| command | An operation as a person gives it in a channel. | `CommandContext` | [COMMANDS.md](COMMANDS.md#user-commands) |
| approval | A person's decision whether a tool call may run, which the turn waits for. | `ApproverActor` | [APPROVALS.md](APPROVALS.md#approvals) |
| question | What a tool asks a person while its call waits. | | [APPROVALS.md](APPROVALS.md#questions) |

## The program and its parts

| Term | Meaning | Types | Described in |
|---|---|---|---|
| microkernel | What hands each plugin's services the trust the program lists it in and wires them by type, knowing no subject: it makes them of each other and opens them. | `Microkernel`, `MicrokernelBuilder`, `Wiring` | [ARCHITECTURE.md](ARCHITECTURE.md#the-microkernel) |
| trust | How far code is trusted: the platform or the agent side, in which the program lists the plugins; the microkernel trusts itself, and what is outside reaches only the wire. Held by what the crates of each may link. | `Trust` | [ARCHITECTURE.md](ARCHITECTURE.md#the-microkernel) |
| role | What a client is within its trust, a service or a frontend; held by the wiring. | `Role` | [ARCHITECTURE.md](ARCHITECTURE.md#the-microkernel) |
| service | One subject with a private implementation and its interfaces, which a plugin registers and which uses other services. | `ServiceDecl` | [ARCHITECTURE.md](ARCHITECTURE.md#the-microkernel) |
| interface | What a service offers one kind of client, a trait handed by type, with its reach. | `ServiceDecl::provides` | [ARCHITECTURE.md](ARCHITECTURE.md#the-microkernel) |
| reach | The clients an interface may be handed to, each a trust and a role. | `Reach` | [ARCHITECTURE.md](ARCHITECTURE.md#the-microkernel) |
| collects | An interface a service collects: an extension point, provided by any number of the services whose trust its collector admits, each handed to it with its registrar. | `Wiring::collected` | [ARCHITECTURE.md](ARCHITECTURE.md#the-microkernel) |
| registrar | Who registered something: the kernel, a plugin of the platform or of the agent side, or a test; what is registered under a key is kept with it, and a refusal names it. | `Registrar`, `Registrations` | [PLUGINS.md](PLUGINS.md#what-a-plugin-is) |
| binds | An interface a service is handed once its provider is made, which may be made of the service: the one cycle between services. | `Binding`, `Wiring::binding` | [ARCHITECTURE.md](ARCHITECTURE.md#the-microkernel) |
| frontend | What carries the program to its users, built only by the running microkernel and declaring what it uses as a service does: the REST server, the terminal. | `FrontendDecl` | [ARCHITECTURE.md](ARCHITECTURE.md#the-microkernel) |
| kernel | The service `kernel`: what is left of where everything ran, until its subjects are services in crates of their own. | `Kernel`, `KernelBuilder`, `KernelPlugin` | [ARCHITECTURE.md](ARCHITECTURE.md#the-kernels-modules) |
| plugin | A crate the program lists in one trust, which registers its services there; they provide what it brings, such as backends, component kinds and kinds of agent. | `caelumora_microkernel::Plugin`, `Trust` | [PLUGINS.md](PLUGINS.md#what-a-plugin-is) |
| program | The composition root, of no trust itself: it lists the plugins by trust and starts the microkernel, as `caelumora-app` and `caelumora-tui` do. | `MicrokernelBuilder::with_platform`, `MicrokernelBuilder::with_agent_side` | [ARCHITECTURE.md](ARCHITECTURE.md#plugins) |
| library | A crate that is given nothing and registers nothing, which others link and call: the domain, the kernel's API, the factory, a subject's domain, commons. It lies where what it links places it: within a trust if it links a crate of that trust, as the entity machinery lies on the platform, beside the trusts otherwise. | | [CRATES.md](CRATES.md#the-graph) |
| agent side | The trust of what runs an agent or serves its facets, its plugins and what they are given of the kernel: it sees the kernel through its API alone. | `Trust::AgentSide`, `ActorRuntime`, `WorkRuntime`, `ComponentContext` | [PLUGINS.md](PLUGINS.md#what-a-plugin-of-the-agent-side-is) |
| system service | A service on the kernel's side offered to an agent's work by a reader and a writer: workspace, skills, artifacts, memory, notes. | `WorkExtensions` | [PLUGINS.md](PLUGINS.md#what-a-system-service-offers-an-agents-work) |
| section | A part of the configuration or of a seed file; those under `plugins` and `libraries` are each claimed by the plugin of its name among those of its trust as it registers, those of a seed file brought by one plugin, and one nobody claims or brings is an error. | `PluginBuilder::section`, `Sections`, `SeedSection` | [CONFIGURATION.md](CONFIGURATION.md) |
| backend | One of a choice of implementations of a service, named in the configuration by its `type`. | `Backends`, `BackendFactories` | [ARCHITECTURE.md](ARCHITECTURE.md#backends) |
| view | A read-only view of state, in the reader's name: the views are the one navigation through what is in the system, each step asking its own access question. | `ChannelView`, `SessionView` | [SECURITY.md](SECURITY.md#views) |
| event bus | What announces the changes of entities to whoever follows them and may read them. | `EventBus` | [EVENTS.md](EVENTS.md#the-event-bus) |

## Documents and their changes

| Term | Meaning | Types | Described in |
|---|---|---|---|
| entity | A long-lived document of a kind, kept in the entity store. | `EntityStore` | [STORAGE.md](STORAGE.md#the-entity-store) |
| state | What changes while a session runs: a channel's history and each agent's state in it. | `StateStore` | [STORAGE.md](STORAGE.md#the-state-store) |
| scope | What an entity lies in, such as a session, a channel or a user; a project is a scope and lies in one. | | [STORAGE.md](STORAGE.md#names-and-scopes) |
| spec | An entity as asked for, from which its manager makes the document. | `GroupSpec` | [PATTERNS.md](PATTERNS.md#spec) |
| one writer | The one place that writes a document or a kind of state: it stores a change first and announces it after. | | [PATTERNS.md](PATTERNS.md#one-writer) |
| manager | Whose an entity's lifecycle is: making, deleting, restoring, purging. | `SessionManager`, `ProjectManager` | [PATTERNS.md](PATTERNS.md#manager) |
| controller | Whose an entity's attributes are; the one writer of its document, live or as stored. | `ChannelController`, `TeamController` | [PATTERNS.md](PATTERNS.md#controller) |
| state controller | The one writer of a kind of a channel's state. | `ChannelStateController` | [PATTERNS.md](PATTERNS.md#state-controller) |
| lifecycle | What goes with a document unconditionally, which a manager holds: storing, announcing, its dependents and dependent parts. | `Lifecycle` | [ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers) |
| dependent | What an owner keeps for an entity, which follows its deletion and restoring. | `Dependent` | [ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers) |
| dependent part | What goes and comes back with an entity whole, such as the group of its participants. | `DependentPart` | [ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers) |
| holder | A session, a channel or a project: what lies in the scopes it holds goes with it, in the caller's name. | `Holding`, `HeldKind`, `Within` | [ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers) |
| procedure | A guarded structural change of the objects a key names, which holds them against other such changes. | `Procedure`, `ProcedureExecutor`, `KernelExecutor`, `Procedures` | [PATTERNS.md](PATTERNS.md#procedure) |
| key | What names an object a procedure locks, by its path. | `Key`, `Locked` | [ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers) |
| building block | A step of a procedure on one object, which enforces what it does. | | [PATTERNS.md](PATTERNS.md#building-block) |
| compensation | How a procedure undoes a step when a later one fails. | `CompensationLog`, `Compensated` | [ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers) |
| session register | What starts, finds and stops the running sessions, and makes and deletes nothing. | `SessionRegister` | [ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers) |
| follower | What reacts to what another object announced. | `SessionFollower` | [PATTERNS.md](PATTERNS.md#follower) |
| reconciled as it starts | What an object does as it starts again: it brings what it derives in line with its document and state. | | [PATTERNS.md](PATTERNS.md#reconciled-as-it-starts) |
| lease | What holds a session against the other processes that share the stores. | `SessionLeases` | [STORAGE.md](STORAGE.md#several-instances) |

## Security and confidentiality

| Term | Meaning | Types | Described in |
|---|---|---|---|
| security context | In whose name something is done. | `SecurityContext` | [SECURITY.md](SECURITY.md#who-acts-for-whom) |
| action | What is asked to be done to an entity, which the access policy decides. | `ActionType` | [SECURITY.md](SECURITY.md#the-security-model) |
| access policy | The one decision per process of who may do what, by the action, the owner and the access list. | `AccessPolicy`, `Policies` | [SECURITY.md](SECURITY.md#the-security-model) |
| owner | Who an entity belongs to, and who may do everything with it by default. | | [SECURITY.md](SECURITY.md#ownership) |
| access list | What grants reading, writing or joining an entity to users, roles, groups or everyone; by the default policy no entry names an agent, which acts with its owner's rights. | | [SECURITY.md](SECURITY.md#access-lists) |
| group | A list of actors that access lists name as one subject, such as a team a user makes or a session's participants. | `Group`, `GroupManager`, `TeamController` | [SECURITY.md](SECURITY.md#groups) |
| classification | A channel's level and audience of compartments, which decide what may flow where. | `Classification` | [CONFIDENTIALITY.md](CONFIDENTIALITY.md#classification) |
| compartment | A part of the audience a classification names, configured for the program. | `Compartment` | [CONFIDENTIALITY.md](CONFIDENTIALITY.md#compartments-are-configured) |
| flow rule | The one rule that decides whether one classification may read another. | | [CONFIDENTIALITY.md](CONFIDENTIALITY.md#the-flow-rule) |
| clearance | A level and at most one compartment a participant is cleared for. | `Clearance` | [CONFIDENTIALITY.md](CONFIDENTIALITY.md#clearances) |
| only the owner sees | Parts of a message flagged for the agent's owner, given to whoever may read the agent's context alone. | | [CONFIDENTIALITY.md](CONFIDENTIALITY.md#what-only-the-owner-sees) |
| user | A person known to the program, from one of the sources of identities. | `UserManager` | [SECURITY.md](SECURITY.md#users) |
| vault | Where a process's secrets are read, over a backend, used only as the access policy allows. | `Vault`, `SecretManager` | [SECURITY.md](SECURITY.md#secrets) |
