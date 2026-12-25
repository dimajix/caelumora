# Components

An agent's behaviour is assembled from components: what tools it has, what its prompt contains, how
its context is built and how its tool calls run. A session's user commands and a channel's moderator
are components too. This document describes how components are declared, registered and built as a
graph, and lists the built-in ones. The tools and commands that components contribute are described
in [TOOLS.md](TOOLS.md) and [COMMANDS.md](COMMANDS.md); how the agent uses its components during a
turn is in [AGENT-TURN.md](AGENT-TURN.md).

## Configuration, registry and container

*   **`ComponentConfig`** declares the components of a personality, of a session (its commands) or
    of a channel (its moderator), as a list of descriptors. Their order matters: it is the order in
    which they are handed out.
*   **`ComponentDescriptor`** configures one component: its `id`, `kind`, `params` and
    `fail_policy` - `FailOpen`, the default, skips a failing component, `FailClosed` fails the turn.
    Params left out count as `{}`. They are an object, and a parameter is given a value or left out,
    never `null`. A parameter its kind does not take is refused, naming the component and the
    parameter, whether the kind takes parameters or not ([Parameters](#parameters)).
*   **`ComponentRegistry`** holds a factory per kind, together with the parameters that kind takes,
    the facets it provides and those of others it needs, and the singles with their defaults. It is
    filled while the kernel is built and only read once it is, and the kernel provides it then
    (`Kernel::component_registry`). The `KernelBuilder` registers the kernel's own kinds
    (`session::register_all`) and applies `component_defaults`; the plugins of either trust bring
    their kinds (`ComponentFactories`), which the kernel collects after its own in the order the
    plugins are listed, and a test its own after them (`TestKernel::components`). The registry keeps
    who registered each kind and declared each single (`Registrar`), so that those of the agent side
    are known as such. A kind is registered under its name once, and a single declared once: one
    registered or declared again, by a plugin, the kernel or a test alike, is refused at once and
    the first kept, as everything registered is (see [PLUGINS.md](PLUGINS.md#what-a-plugin-is)). A
    test's kernel registers a model that is not to be asked after its plugins, where none of them
    declares one. A test that builds components without a kernel starts from
    `caelumora_kernel::testing::test_registry`, or the agents'
    `caelumora_agent_internal::testing::test_registry`, with a model that is not to be asked as the
    default, and builds them with `caelumora_components::testing::builder_of`, which the plugins
    name as `caelumora_kernel::component::testing::builder_of`.
*   **`ComponentPlan`** is a configuration planned against the registry and checked before anything
    is built: each entry resolved to what it stands for, a `ref` to the components of the bundle it
    names (`Bundles`), with their ids, kinds, singles and params, and what its owner asks for. The
    graph (`Graph`) builds a plan.
*   **`ComponentBuilder`** builds the container of a configuration: it plans it with the bundles of
    their store, read in the name it is built in (`StoredBundles`), asks the secrets whether its
    credentials may be used, and has the graph build the plan. The service `components` makes it
    (`ComponentsPlugin`, `caelumora-components`) and binds the registry the kernel provides; the
    kernel uses it and holds it (`Kernel::component_builder`).
*   **`ComponentContainer`** holds the components of a `ComponentConfig` the `ComponentBuilder`
    built for an owner (`ComponentBuilder::build`) - an agent, an external agent, a channel, a
    session's commands - and hands out the facets that owner declared it asks for, and no other
    ([What a container accepts](#what-a-container-accepts)).

What a plugin of the agent side declares and is given of components (a kind, `ComponentKind`, and
its factory, the context a component is built with, `ComponentContext`, the container its owner
holds, a component as one of its facets, `ComponentImpl`) is the kernel's API
(`caelumora_api::component`, issue 516), typed over the graph (`ComponentGraph`). It is the
factory's (`caelumora_factory::component`), which the API re-exports, and so are the registry, the
planning of a configuration and the graph. Only the builder knows the domain: the bundles in their
store and the secrets.

A descriptor of the reserved kind `ref` builds no component of its own: its `params` name a
component bundle (`ComponentBundle`) - an entity like a personality, with an owner, an access list
and a name unique in its scope - by its `name`, and `scope` where it lies in another than the global
one; it stands for all of the bundle's components, in their order, where it is written. The bundle
is found by its name in exactly that scope, afresh every time the `ref` is built, in the name the
container that refers to it is built in (`BuildContext`), so secrets are resolved as that caller and
a bundle the caller may not read cannot be built. The price is that the components are not shared
between references: an `mcp_server` of a bundle discovers its tools on its own for every personality
that uses it.

A descriptor of the reserved kind `default` builds on one of the defaults of the singles, with
params of its own over the default's ([Building on a default](#building-on-a-default)).

### Sharing components between personalities

What many personalities should have alike - the channel's context, the tools every agent needs - is
kept once, as a component bundle, and each personality includes it with a `ref`:

```yaml
component_bundles:               # of the seed: entities, found by name
- id: 3b1f7e52-6a0c-4d8e-9f21-5c7a2b9d4e10
  name: channel-context
  components:
  - { id: channel-participants, kind: channel_participants }
  - { id: channel-language, kind: channel_language }
personalities:
- name: jonathan-assistant
  components:
  - { id: system-prompt, kind: system_prompt, params: { ... } }
  - { id: channel-context, kind: ref, params: { name: channel-context } }
  - { id: memory, kind: agent_memory }
```

*   An addition to a bundle reaches every personality that includes it the next time its agents are
    built - not a running agent, as a change of its own personality does not either.
*   Ids are unique across a `ComponentConfig` and the components its `ref`s stand for. A component
    of an included bundle written again - beside the `ref` or through a second one - is a
    configuration error naming the `ref`, not an override; a personality that wants a component
    otherwise does not include the bundle, or includes a finer one.
*   A bundle cannot include a `ref` itself: there is no depth and no cycle. The plan refuses one
    that does, naming the `ref` that names the bundle and the one within it.
*   A bundle that cannot be read - gone, deleted, or a share withdrawn - fails as unavailable. An
    agent whose personality includes it is left out of its channel, as one whose personality was
    withdrawn is; the channel runs with everyone else ([CHANNELS.md](CHANNELS.md)). A channel whose
    own components include it is left out of its session as it opens, and the session opens with
    its other channels. A session whose own components include it does not start: its commands are
    built whole as it starts. A store that fails while the bundle is looked for is no bundle
    missing: nobody is left out, and building fails as on any failure of a store - the channel, or
    the session being opened, does not start.
*   What an agent was built from is recorded, not computed again: the configuration with every
    `ref` resolved is kept by its actor and shown to the agent's owner (`ReadComponentsAgent`).
*   Only components are shared. A personality's kind, roles, introduction and reasoning visibility
    are its own.
*   It serves every `ComponentConfig` alike - a channel's components and a session's too.
*   A `ref` is read in the name the graph is built in, and also in the name of whoever names it,
    where that is someone else: a channel's components are built in its owner's name, so whoever
    creates the channel may name only bundles they may read themselves
    (`ComponentBuilder::require_acceptable`, issue 321).

## Facets

A component offers one or more *facets*: traits it implements to take part in the agent loop. Each
facet trait lives next to the code that uses it, not among the implementations - or in the API
(`caelumora-api`), where a plugin of the agent side or the kernel that does not link the code using
it provides it.

| Facet | What it contributes | Where the trait lives |
|---|---|---|
| `ToolProvider` | tools the model may call, and those a person may invoke of the agent, each a `Tool` declaring who may invoke it (`Invokers`, issue 645) | `crate::tool` |
| `CommandProvider` | user commands run on the channel (`ChannelCommand`) | `session::command` of the kernel |
| `FunctionProvider` | operations that need no host (`Function`, issue 645): an agent's model is offered them as tools, a person gives them as commands - each host takes them where it takes its own kind | `caelumora_api::function` |
| `ActivityProvider` | when an operation of a component is due of the agent's own accord, before a model call - compacting its context -, and which operation that is (a `Tool`, issue 645) | `crate::activity` |
| `PromptProvider` | prompt parts, of agents and external agents alike | `crate::prompt` |
| `ContextProvider` | what the model is given | `crate::prompt` |
| `LanguageModelClient` | the language model the agent talks to | `caelumora_api::model` |
| `ModelProfileProvider` | how the agent's model is given its context, of agents and external agents alike | `caelumora_api::model` |
| `ImageModelClient` | an image model the agent's tools generate images with, of which it may have several | `caelumora_api::image` |
| `DecisionModelClient` | a decision model, asked typed questions about a text | `caelumora_api::decision` |
| `ExternalAgent` | the remote agent an external personality's agents are | `crate::external` |
| `PerceiveInProcessor` | filtering of incoming messages, of agents and external agents alike | `crate::message` |
| `EmitOutProcessor` | filtering of the messages an agent emits | `crate::message` |
| `Moderator` | whom a channel's events go to, who is asked to respond, what it tells of its own | `session::moderator` of the kernel |
| `ResponderPolicy` | whom the `policy_moderator` asks when nobody was mentioned | `session::moderator` of the kernel |
| `CompactionStrategy` | what stands in the place of the older part of an agent's context when it is compacted | `caelumora_compaction` |
| `KnowledgeRestorer` | what the agent knew of a component's - a skill loaded, a file read -, given again after a compaction | `caelumora_compaction` |

`PerceiveInProcessor` and `EmitOutProcessor` have no built-in implementation; they are extension
points. A processor returns what is to be processed - it may drop, change or add messages - and
records nothing: what the actor was offered is in its channel's history, and what passes in its
transcript.

## The graph

The components a container is built of are a graph (`Graph`, a `ComponentGraph`): the graph hands
them to each other by type, as Spring Boot wires beans.

*   **A kind declares what it provides** (`ComponentKind::provides`). The components providing a
    facet are thus known before any of them is built, and the container checks that each factory
    kept to what its kind declared.
*   **A kind declares the services it uses** (`ComponentKind::uses`). Its factory is given those
    services of the kernel and no other, and keeps them as fields; one it does not declare is
    refused, naming it.
*   **A kind declares the facets of others it needs** (`ComponentKind::needs`), as the
    `policy_moderator` needs a `ResponderPolicy`. Its factory may ask for those and no other; one
    it does not declare is refused, naming it (`ComponentError::Undeclared`).
*   **A kind declares the extensions it reads and writes by** (`ComponentKind::reads`, `writes`):
    the faces of a system service a plugin binds to the work a component serves, which it is handed
    while it works, not while it is built (issue 516, see
    [PLUGINS.md](PLUGINS.md#what-a-system-service-offers-an-agents-work)). A kernel in which a
    declared one is bound by no plugin is not built; unlike `uses` and `needs`, it refuses nothing
    to a component that did not declare it.
*   **A kind declares the remote sides its parameters name** (`ComponentKind::extracts`, the
    `RemoteEndpoint`s among them, [Remote endpoints](#remote-endpoints)): the `ComponentBuilder` has
    them extracted of the parameters (`ComponentKind::extracted`) and asks whether their credentials
    may be used and sent there - where a configuration is written, in the writer's name, and where
    it is built, in its owner's (issue 310). The parameters (`Params`) say what a valid value is,
    the kind what it means. A kind that reaches one and does not declare it is asked as its
    credential is read alone, and so is the default of a single, which is built as it is first asked
    for and only the operator configures.
*   **A component asks for what it needs, by type** (`context.all::<dyn PromptProvider>()`, or
    `one`). This builds the components that provide the facet on demand, recursively, and returns
    every *other* one in the order of the configuration.
*   **What is asked for is kept as it comes.** Whoever holds a component keeps the `ComponentImpl`
    that `one` or `all` returned, not just its facet. It dereferences to the facet, and its id and
    fail policy are at hand when a call fails.
*   **Nothing is handed over by hand.** There are no `deps`: `needs` names facet types, as
    `provides` does, never components, and the container finds who provides them. A `needs` that is
    forgotten is refused the first time the factory asks, naming the facet and the kind, as a
    forgotten `uses` is.
*   **Cycles are refused.** If a component still being built provides what is asked for, that is a
    real cycle, refused naming both components.
*   **The order of the configuration counts.** The components no other one asks for are built in
    that order, and handed out in it.

`uses` and `needs` are two declarations, built alike: a service comes from the kernel, is the same
for every graph and is always there; a facet comes from the container's own graph, is built on
demand and may be missing. Only `needs` decides what a container accepts.

### What a container accepts

A component is built in its owner's name and reads what it reads with its owner's rights - a
secret, a connection opened. What a configuration can set off follows from what its owner does with
it (issue 337):

*   **The owner declares the facets it asks for**, as a constant it keeps, and builds its container
    with them (`ComponentBuilder::build`). The container refuses `one` and `get_all` of any
    other facet, so that the declaration stays true.
*   **The container accepts their closure**: the components that provide one of those facets - and,
    for a facet of which there is one that no component provides, its default -, then those that
    provide a facet one of these needs, in turn, until nothing is added. It is taken over the
    configuration, not over the registry: a channel accepts what its moderator needs, not what any
    moderator kind might.
*   **A component that provides no facet of the closure is refused before anything is built**,
    named by the entry that brings it - a `ref` too -, so that no secret is read and no connection
    opened for it: a tool in a channel, a moderator in an agent.
*   **Whoever writes a configuration is refused before the verb.** What a container would accept is
    known without building anything (`ComponentBuilder::require_acceptable`, which also reads the
    `ref`s in the writer's name): a channel is refused a tool before it is created
    (`SessionError::InvalidComponents`).
*   **A kind is accepted if one of its facets is in the closure.** `notes` provides a tool and a
    prompt part; an external agent asks for the second alone, and the first is built but never
    called. What a kind does as it is built, it does for all its facets: a facet that reads secrets
    or connects belongs to a kind of its own.
*   **How many does not count.** The closure says which facets are accepted, not how many
    components provide them; that a facet of which there is one has at most one stays as it is.

| Owner | Asks for | Declared as |
|---|---|---|
| agent | `ContextProvider`, `LanguageModelClient`, `ModelProfileProvider`, `PerceiveInProcessor`, `EmitOutProcessor`, `ToolProvider`, `FunctionProvider`, `ActivityProvider` | `AgentActor::COMPONENT_FACETS`, registered for its kind (`AgentKinds::facets`) |
| external agent | `ExternalAgent`, `ModelProfileProvider`, `PerceiveInProcessor`, `ContextProvider` - no `ToolProvider`: it has no turns and no tools here, so it carries out no operation a person invokes | `ExternalAgentActor::COMPONENT_FACETS`, registered for its kind (`AgentKinds::facets`) |
| channel | `Moderator` | `ChannelLoop::COMPONENT_FACETS` |
| session | `CommandProvider`, `FunctionProvider` | `CommandExecutor::COMPONENT_FACETS`, built with the global commands (`Kernel::new_command_executor`) |

An agent's closure thus holds the `PromptProvider`s its kind's default `turn_context` needs, and,
if it lists `compaction`, the `CompactionStrategy` and the `KnowledgeRestorer`s that component
needs - its default strategy `summary_compaction` - and the `LanguageModelClient` that one needs in
turn.

### Facets of which there is exactly one

Of some facets an agent has exactly one: the `ContextProvider`, the `LanguageModelClient`, the
`ModelProfileProvider` and the `CompactionStrategy`; an external agent exactly one `ExternalAgent`
and one `ModelProfileProvider`; a channel exactly one `Moderator` and one `ResponderPolicy`, built
for each of its threads (see [CHANNELS.md](CHANNELS.md#its-threads)). They are registered with
`ComponentRegistry::single` by the module that holds the default kind, if there is one: the
`LanguageModelClient` and the `ModelProfileProvider` by the plugin `caelumora-model`, whose kind
`language_model` is the default of both (issue 520); the `ExternalAgent` by `ExternalAgentPlugin`
and the `ContextProvider` by `AgentBodyPlugin`, without one. Each kind of agent gives its
`ContextProvider`'s default as it is brought (`AgentKind::defaults`); an `ExternalAgent` has none.

The `ModelProfileProvider` says how the agent's model is given its context (issue 57): the
`ModelProfile` - which reasoning it is given back, how senders are marked, how many images it is
given along (issues 282, 465). It is the facet of its own of what the model's component, or an
external agent's, declares beside its `LanguageModelClient` or its `ExternalAgent`, so that what
writes for the model learns how without asking the model itself. The agent's body takes it once, as
its components are built, and keeps it with every turn.

*   Two components of one container that provide such a facet are refused before anything is built.
*   If none does, a default is built the first time the facet is asked for. A container that never
    asks - a session's, say - never builds one.
*   A single may have no default where none makes sense: the remote agent of an `ExternalAgent` is
    always named. A container asked for it that provides none fails then; nothing is checked
    beforehand.
*   What a container's single is, is known without building it (`ComponentRegistry::kind_of`) -
    unless the container refers to a component bundle, which might provide it, or the default is the
    container's own, which only its builder is given.
*   The default comes from, in this order: the container's own component; the configuration
    (`AppConfig::component_defaults`, see [CONFIGURATION.md](CONFIGURATION.md)); the defaults the
    container was built with, those of its owner's kind (an agent's `ContextProvider`, which is
    `turn_context` for an agent run here and `external_context` for an external one, registered with
    its kind, `AgentKind::defaults`); and finally the kind it was declared with. The configuration
    comes before the code's defaults, since the operator writes it. A single is declared once: a
    default for every container is replaced by the configuration, never by a plugin declaring the
    single again.
*   A default may provide several singles - a model, its client and its profile (issue 57) - as
    long as no other default provides one of them too. It is built once for all of them: a
    container keeps its defaults by the component, not by the facet asked for.
*   The ids of the configuration's defaults are unique: by its id a component builds on one.

#### Building on a default

A personality that wants one parameter of its model changed - the variant of the texts, say - does
not write out a model of its own with every parameter of the default, which would no longer follow
a change of the default (issue 445). It writes a descriptor of the reserved kind `default`, as a
`ref` is written: its `params` name the default it builds on, by its `id`, and give the params that
differ.

```yaml
component_defaults:              # of the configuration
  - id: model
    kind: language_model
    params: { name: gemma, sender_format: xml }
personalities:                   # of the seed
- name: sassy-assistant
  components:
  - id: model
    kind: default
    params:
      id: model                  # the default it builds on
      params: { prompt_texts: gemma4 }
    fail_policy: FailClosed
```

*   The component is of the default's kind, with the default's params and its own over them. Its
    id and fail policy are its own.
*   The params are merged one level deep: each it gives replaces the default's of its name whole.
    An `endpoint` given takes nothing of the default's along - not its `timeout_secs`, and not an
    `auth`, so that a secret the default sends to its server is never sent where a personality
    points it.
*   The default is found among the configuration's first, then among the defaults the container was
    built with (those of an agent's kind). One that is not configured keeps the component from being
    built, with a message that names it: a seed that builds on `model` needs a configuration whose
    default has that id.
*   It may stand in a component bundle as well; there it builds on the defaults of the container
    that includes the bundle. A default cannot build on a default itself.
*   What the container was built from (`ComponentContainer::components`) shows the component as it
    is built, its params merged; `ComponentRegistry::kind_of` tells the default's kind, if it is the
    configuration's.

### Parameters

A kind declares the parameters it takes as one struct (`ComponentKind::params`, or
`ComponentKind::extracts` for parameters that name a remote side), which implements `Params` and
which its factory reads with `Params::read`; a kind that declares none takes none. The plan
(`ComponentPlan`) reads a component's params as its kind's struct before a container builds
anything - of a component a `ref` brings too, and of one that builds on a default, with the
default's params merged -, the registry the defaults of the singles as they are set, and each has
the struct check its values (`Params::check`): a parameter misspelt, set on the wrong component or
moved to another kind, or a value its kind finds wrong, is refused before anything is built, and a
request that writes it is refused before the verb. That every kind of the program refuses a
parameter it does not take - that no struct of parameters lacks `deny_unknown_fields` - a test of
`caelumora-app` checks.

### Factories

*   **Factories may wait.** `register_async` takes a factory that returns a future - for a remote
    system, or for other components; `register` takes one that does not.

## What a component may reach

A container is built in a `BuildContext`, and each of its components with a `ComponentContext`;
between them they hold:

*   in whose name the graph is built, which the `BuildContext` holds - never a `ComponentContext`,
    so that no component is given it (issue 516) - for an agent's components the agent's own, with
    its owner's rights, as the controllers hold them when the graph is planned, before its actor is
    built (`AgentBuilder::build`); for a channel's components and a session's commands the owner's,
    given once, with their roles as they are when it is built (`acting::owner_context`). The builder
    resolves every `ref` and checks every credential in it; a component is not given it: what it
    asks it asks in the context of the act it serves - a tool in its turn's, a moderator in the
    event's it routes -, one context per piece of work. One component of a plugin is the exception:
    the agent's model (`language_model` of `caelumora-model`, issue 520) is given the `Acting` as a
    service and keeps it, a handle that builds the context of each of its calls when the call is
    made, one no plugin of the agent side can name, since it does not link the kernel. The kernel
    puts it among the services of the `BuildContext` it makes (`Acting::build_context`);
*   the services of the kernel its kind declares it uses - for a component of the kernel the
    policies, the `SecretManager`, the `AgentManager`; the prompt catalogue - by type, not as fields
    of the context, so that a new service needs no new field and no component is given one it does
    not declare. They are the kernel's `Services`, its own and those a plugin of the platform offers
    as `Services`, such as the models' manager, which every kind that is not of the agent side, the
    views and a plugin's routes reach. A component of the agent side declares no policy and no
    manager of the kernel: what it needs decided, or a secret, it asks of the kernel through the
    view of the turn it is called in (`Turn`) and the `Situation` it is called with (issue 516, see
    [PLUGINS.md](PLUGINS.md#what-a-component-kind-outside-the-kernel-may-use));
*   nothing of the session: what a component reads of it - other channels, their notes and
    histories, what its agent may recall - it reads through the `Turn` it is called with (see
    [MEMORY.md](MEMORY.md#reading-other-channels));
*   and, internally, the graph being built, through which each component reaches the others -
    those that provide a facet its kind needs.

Components are not given their actor's `ActorRuntime`: through it they could store the actor's state
or act as the actor past the `Turn` they are called with. What a component may use is exactly what
its context holds, and a service it needs is declared by its kind, which is where it shows who may
use what. A service of the kernel that acts in someone's name takes the security context with each
call; a component of the agent side asks the kernel through its `Turn` and its `Situation`, which
name only the initiator of the work, and the kernel builds the context of the call (issue 516).

## Writing a component

The built-in components live **one file per component kind**, named after the kind (`ask_user.rs`,
`planning.rs`, ...), in the module of the facet that is their purpose. Those of `command/` and
`moderator/` are the kernel's own, in `caelumora-kernel/src/session/` (`session::register_all`); the
others are an agent's, in `caelumora-agent-body/src/` and the crate of each kind
(`caelumora-agent-internal/src/`, `caelumora-agent-external/src/`), registered by the agents'
plugins: the prompt parts any agent may have by `AgentBodyPlugin`, each kind's own by the plugin of
its kind. That module's `mod.rs` holds the facet trait and `register_all`; beside the components'
files stand the modules of what goes with the facet, what consumes it among them, such as the
`ToolExecutor` (`tool/executor.rs`):

| Module | Components |
|---|---|
| `tool/` | components that give tools (`ask_user`, `sleep`, ...), and what tools share - the bridge by which functions are tools among it (`functions.rs`) |
| `command/` | command providers (`help`, and the command groups `participant`, `agent` and `channel`) |
| `prompt/` | prompt providers (`system_prompt`, `channel_participants`, ...) and the context providers (`turn_context`, `external_context`), with what their parts share (`Prompt`) |
| `moderator/` | the moderator and its responder policies |
| `external/` | the facet through which an external agent is reached, and no kind: each protocol is a plugin of the agent side (`a2a_agent` in `caelumora-a2a`) |
| `components/` | everything else, and every component that offers several facets |

A component that offers several facets - `planning`, `channel_history` - stays in `components`,
because it cannot be sorted by one facet. Each file holds its component, its `register` function and
its tests; each module's `register_all` registers its kinds and the singles it holds the default
for. A component that contributes a group of commands (issue
[560](../issues/560-commands-are-not-grouped-by-what-they-act-on.md)) is a directory named after its
kind instead - `command/participant/` -, the component in its `mod.rs` and a file per command, since
the commands of a group share nothing but their component. A new component gets a file of its own
and a line in its module's `register_all`; `components` holds components only.

A crate of its own that brings a kind, a plugin of either trust, names the module after the kind's
part in it, since the crate already names the subject: a component that contributes lies in the
module `component`, beside `plugin.rs` or `agent_plugin.rs`; a struct that is what a facet asks for
lies in a module named after that role (`policy.rs` of `caelumora-decision`, `summary_compaction.rs`
beside the `component` of `caelumora-compaction`).

A crate that brings several kinds that contribute gives each a child of `component`, named after
the kind, which is laid out as the module `component` of a crate with one kind is - its `mod.rs`
then only declares them and registers each (`caelumora-tool-web`, issue 544).

The module `component` keeps what a kind is apart from what it does (issue 534), as in
`caelumora-tool-attachment`. Its `mod.rs` holds what the kind is configured with and built of: its
constant, its `…Params`, its `…Component` with its `new`, where it has one, `register`, and what
several of its facets share, with the tests of these. Each facet the component serves is a child
module of it, named after the facet - `tool.rs` for its tools, `prompt.rs` for the `PromptProvider`,
`command.rs` for its commands -, which holds the facet's `impl` for the `…Component` - or, for tools
and commands, their types, and the `ToolProvider` of a component that decides what it offers -, what
only that facet uses - the tools' and commands' names and arguments, the helpers of its `impl` - and
its tests; it may have children of its own, as the `tool` of `caelumora-tool-workspace` has `files`
and `shell`. A group of tools too large to read in one file is a directory instead, a file per tool
named after it (`files/read_file.rs`), each tool made by its `new`, and its `mod.rs` holds what
several of them share, their names and the `tools` that makes them all (issue 584). A child, not a
module beside it, so that it reaches the private fields of the `…Component` without their being
opened to the crate. The module `component` is public only where the kind's name is used outside the
crate - by a program, or by the crate's tests in `tests/` - and then with nothing public but that
name and the names and presentations of its tools and commands that those tests use
(`caelumora-tool-mcp`, `caelumora-skills-agent`, `caelumora-artifacts-agent`,
`caelumora-notes-agent`).

Components follow one convention:

*   **Kind:** named after what the component gives, never after a facet it serves (issue 532):
    `calculator`, `planning`, `current_time`, `help`, not `calculator_tool`,
    `current_time_prompt_provider` or `help_command`. A component is built whole, and its owner
    takes every facet it asks for, so a name after one facet would hide the others - `skills` gives
    tools, a prompt part, commands and a `KnowledgeRestorer`. A suffix that says what the component
    is - `policy_moderator`, `round_robin_policy`, `language_model` - names no facet. A test of the
    program refuses a kind ending in `_tool`, `_prompt_provider`, `_context_provider` or
    `_command`.
*   **Kind constant:** the kind in capitals with `_KIND` (`CALCULATOR_KIND`). Only the command
    kinds live in the domain, because `AppConfig`'s default names them.
*   **Struct:** a struct that only contributes - to facets whose consumer collects them from every
    component, such as tools, prompt parts, commands, activities or knowledge to restore - is the
    kind in CamelCase with `Component` (`NotesComponent`, `WorkspaceComponent`). A struct that is
    what a facet asks for - the moderator, a responder policy, the compaction strategy, a model's
    client, the external agent, the context provider - is named after that role, never with
    `Component` (`PolicyModerator`, `RoundRobinPolicy`, `SummaryCompaction`, `A2aAgent`,
    `TurnContextProvider`), even where it contributes beside it. A kind that gives nothing but
    commands has no struct: it contributes the list of them (`help`, `participant`, `agent`,
    `channel`, `shell`); one that gives nothing but tools neither: it contributes them as
    `FixedTools` (`web_fetch`), or, discovered of its remote side, as a `DiscoveredTools` over the
    remote side as its `ToolSource` (`mcp_server`, `openapi_server`) - or over the kernel's
    operations of the session (`session_operations`); one that gives nothing but
    functions contributes them as `FixedFunctions` (`calculator`).
*   **Commands:** each command is a type of its own (issue 583), named after it with `Command`
    (`HelpCommand`, `NotesCommand`), which holds its `OperationDescription`, made in its `new`,
    and what it needs to be carried out - the `…Component` it belongs to, a service
    (`Arc<AgentManager>`); its component contributes them as a list, made as it is built
    (`CommandProvider` for `Vec<Arc<dyn ChannelCommand>>`).
*   **Tools:** each tool is a type of its own (issue 584), named after it with `Tool`
    (`WriteNoteTool`, `FetchPageTool`), which holds its `OperationDescription` and what it needs to
    be carried out - its parameters, its texts, a client, the server it calls. The tools of a
    component are made together, as struct literals in the one function that makes them all
    (`tools`), where their descriptions share what builds them; a tool has a `new` only where that
    function lies in another module than the tool. Its component gives them as `FixedTools`, or,
    discovered of its remote side or of the kernel, as a `DiscoveredTools`, or, where it decides
    which of them a turn is offered, as a `ToolProvider` of its own that holds each with what it is
    offered by.
*   **Functions:** each function is a type of its own (issue 645), named after it with `Function`
    (`CalculateFunction`, `EchoFunction`), which holds its `OperationDescription` and what it needs
    to be carried out; its component contributes them as `FixedFunctions`, made together in one
    function (`functions`). A function needs no host, so it lies in a crate that links neither the
    agents nor the kernel (`caelumora-functions`).
*   **Names:** every tool and command name is a constant (`SLEEP_TOOL_NAME`).
*   **Texts:** what a prompt part says is a text of the prompt catalogue, its key a constant
    (`TEXT`), rendered from the texts the component takes when it is made, in the variant of its
    model (`prompt::texts_of`, its kind `prompt::writing_for_the_model`,
    [AGENT-TURN.md](AGENT-TURN.md#the-prompt-catalogue)); so are the descriptions of its tools,
    rendered when it is made (`new`, which fails if one is missing) and kept with its tools
    ([TOOLS.md](TOOLS.md)). Functions are the exception: a person gives them as commands, where no
    model is, so their texts are the defaults - with the variant `default` - and never a model's
    variant, whose `functions.yaml` is read but not applied
    ([CONFIGURATION.md](CONFIGURATION.md#the-texts-given-to-models)).
*   **Construction:** the factory builds the struct literally; there is a `new` only where building
    can fail - a text that cannot be had -, or where the struct holds state of its own that starts
    empty, which neither the factory nor a test should have to know of: the tools an `mcp_server`
    discovered, whether `compaction` told that no context size is known. A `new` that can fail fails
    with the error of what it does itself, such as the `PromptError` of a text, never with a
    `ComponentError` (issue 534): whether the configuration holds is said by `…Params::read` and its
    `check` in `register`, which translates what `new` reports with `?`.
*   **Params:** what a kind takes is a struct named after the kind with `Params`
    (`CompactionParams`, `WorkspaceParams`), `#[serde(deny_unknown_fields)]`, declared with
    `ComponentKind::params`, or `extracts` where it names a remote side; it implements `Params`, and
    a check beyond its fields' types is its `Params::check` (`CompactionParams`), which
    `Params::read` runs. Prompt providers that take only their position share `PositionParams`.
    `…Config` is what the configuration file holds - a section or a backend (`ArtifactsConfig`,
    `OllamaModelConfig`) -, never what a component's `params` hold.
*   **Parameters:** the turn is always the parameter `turn`.

What components share lives beside the facet: `tool::text_argument` and `id_argument` for tool
parameters; and in the API `caelumora_api::reader::ViewError`, which a tool passes on with `?`,
and what describes an operation a model is offered - a tool or a function - by the texts of the
catalogue (`caelumora_api::operation::described`, `tool_text`).

## Plugins

A component kind can come from a plugin of the platform, a crate of its own that brings a subject
the kernel does not know, or from a plugin of the agent side, which runs an agent or serves its
facets. How each registers its kinds, and what of the kernel such a kind may use, is in
[PLUGINS.md](PLUGINS.md).

## Built-in components

### Remote endpoints

A component that talks to a remote system names it in its `params` as `endpoint`, the same
`RemoteEndpoint` for every one of them - and so does a storage of workspaces reached over the
network (`workspaces` in [CONFIGURATION.md](CONFIGURATION.md)). The name is a convention for whoever
writes a configuration; the builder learns what a component reaches from its kind, which extracts it
of its parameters (`ComponentKind::extracts`):

```yaml
endpoint:
  url: https://agent.example
  auth:
    type: bearer
    secret: agents/AGENT_TOKEN
  timeout_secs: 30
  refresh_secs: 300
```

`auth` names a secret by its vault and key, resolved for whoever acts on every use - its vault has
to grant them its use and let it be sent to the endpoint's origin (see
[SECURITY.md](SECURITY.md#secrets)). What `timeout_secs` bounds, and how long a component waits
without it, the component says. So does it for `refresh_secs`: how long what it reads of its remote
side - an MCP server's tools, an A2A agent's card - is kept before it is read again. That is read
when it is first needed, in the name of whoever needs it, never while the component is built, and a
read that fails is not kept (`ExpiringCache`, issue 126). A kind whose components reach their
endpoint declares it (`ComponentKind::extracts`), so that whether its credential may be used and
sent there is asked before anything is built, where the configuration is written and where it is
built, without reading it. An unknown field is refused, and so is a `url` that is no `http` or
`https` URL, as the `params` are read and without naming it. In messages the endpoint is shown
without credentials, query or fragment. A component that reaches paths below the endpoint's URL
builds them with `RemoteEndpoint::url_of` - each segment encoded as one, the query kept -, never as
text.

### The components

| Kind | Facets | Params | What it does |
|---|---|---|---|
| `attachments` | `ToolProvider` | - | Of `caelumora-tool-attachment` (issue 533). The tools `view_attachment`, `read_attachment`, `copy_attachment` - always asked - and `attach`, with which an agent reaches the attachments it heard by their numbers ([TOOLS.md](TOOLS.md#attachments)); offered from the first turn on. |
| `echo` | `FunctionProvider` | - | Of `caelumora-functions` (`FunctionsPlugin`, issue 645). The function `echo`, which gives back what it is given, for testing: an agent's tool, or a person's command where it is configured among the commands. |
| `session_operations` | `ToolProvider` | `operations` (required: the names a model calls them by, `channel_create`, … - none unless named) | The session's operations its personality names, as tools of the agent's model, carried out by the kernel in the agent's context, reading from its place (issue 645); one for persons alone - `help`, `agent wakeup`, `agent cancel`, `participant nudge`, `workspace run`, `channel notes` - is offered to no model, and one that changes the session needs approval ([COMMANDS.md](COMMANDS.md#the-sessions-operations-for-agents)). |
| `sleep` | `ToolProvider` | `seconds` (5), `requires_approval` (`false`) | The tool `sleep`, which waits - the model may ask for at most 60 s -, for testing what happens while a tool runs. |
| `calculator` | `FunctionProvider` | - | Of `caelumora-functions` (`FunctionsPlugin`, issue 645). The function `calculate`, which evaluates an arithmetic expression: an agent's tool, or a person's command - `/calculate 2 + 2` - where it is configured among the commands. |
| `turn_end` | `ToolProvider` | - | The tools `stop`, `bye` and `silence`, with which the agent ends its turn: asleep after `stop` and `bye`, idle and without an answer after `silence` ([TOOLS.md](TOOLS.md#built-in-tools)). |
| `ask_user` | `ToolProvider` | - | The tool `ask_user`, with which the agent asks users of its channel and waits for their answers. |
| `planning` | `ToolProvider`, `PromptProvider` | `position` (`start`) | The tool `create_plan` and a prompt part telling the model when to plan. |
| `mcp_server` | `ToolProvider` | `endpoint` (timeout 10 s, per call or discovery; the tools kept for 300 s), `requires_approval` (`true`; `false`, or `"unless_read_only"` for all but the tools the server marks read-only), `classification` (the channel's), `description` (the server's `instructions`), `destination` (`public`), `keep_whole_above_bytes` (none: nothing is kept) | Of `caelumora-tool-mcp`, registered where it is joined. The tools of a remote MCP server. `classification` is how their results are classified, `description` what they are for, as their tool set tells it, `destination` what the server is cleared for - its tools are not offered in a channel that may not flow there; what lies above `keep_whole_above_bytes` is kept whole beside a preview ([TOOLS.md](TOOLS.md#mcp-servers)). |
| `openapi_server` | `ToolProvider` | `endpoint` (timeout 10 s, per call or reading the document; the document kept for 300 s), `spec_path` (`openapi.json`) or `spec_file`, `operations` (required: each by its `operationId`, with its own `requires_approval`, `true` or `false`), `requires_approval` (`true`; `false`, or `"unless_read_only"` for `GET` and `HEAD`), `classification` (the channel's), `description` (the document's `info.description`), `destination` (`public`), `keep_whole_above_bytes` (none: nothing is kept) | Of `caelumora-tool-openapi` (issue 252), registered where it is joined. The chosen operations of a server described by OpenAPI 3.x, as `mcp_server` offers the tools of an MCP server; a `spec_file` is read once, relative to the working directory ([TOOLS.md](TOOLS.md#openapi-servers)). |
| `image_generation` | `ToolProvider` | `requires_approval` (`false`), `destination` (`public`), `description` (the catalogue's) | Of `caelumora-tool-image` (issue 525). The tool `generate_image`, which generates an image with one of the agent's image models - those of its `image_model` components, the first the default - and gives it the agent's model to see ([TOOLS.md](TOOLS.md#images)). Not built where the agent has no image model. |
| `web_fetch` | `ToolProvider` | `requires_approval` (`false`), `description` (the catalogue's), `keep_whole_above_bytes` (none: no text is kept whole) | Of `caelumora-tool-web` (issue 544). The tool `fetch_page`, which fetches a page of the web by its URL and gives it as Markdown or text, a page at a time - through the proxy of the environment, never from an address inside the network - one written in the URL always, a name where it resolves it itself; through the proxy, a name reaches what the proxy's rules let it; offered in public channels alone. What lies above `keep_whole_above_bytes` is kept whole beside a preview, and of HTML its body as it came beside every result of a page asked for whole, where it can be kept ([TOOLS.md](TOOLS.md#pages-of-the-web)). |
| `web_search` | `ToolProvider` | `provider` (required, `tavily`), `endpoint` (required, with its key in `auth`; timeout 15 s), `requires_approval` (`false`), `destination` (`public`), `description` (the catalogue's) | Of `caelumora-tool-web` (issue 544). The tool `search_web`, which searches the web with the provider and gives the title, the URL and a snippet of each page found ([TOOLS.md](TOOLS.md#searching-the-web)). Not built where the endpoint names no key. |
| `notes` | `ToolProvider`, `PromptProvider` | `position` (`before_turn_input`) | Of the plugin of the agent side of the notes (`NotesAgentPlugin` of `caelumora-notes-agent`), registered where it is joined. Public notes of the agents in a channel: `write_note`, `update_note`, `revoke_note`, `read_notes`, `reclassify_note` (asks for approval) and a prompt part ([MEMORY.md](MEMORY.md)). |
| `private_notes` | `ToolProvider`, `PromptProvider` | `position` (`before_turn_input`) | Of the plugin of the agent side of the notes. The agent's private notes: `write_private_note`, `update_private_note`, `revoke_private_note`, `reclassify_private_note` (asks for approval), all `HIDDEN`, a prompt part, and the operation `/private-notes`, a person's, `HIDDEN` too, seen by whoever invokes it ([MEMORY.md](MEMORY.md)). |
| `agent_memory` | `ToolProvider`, `PromptProvider` | `position` (`before_turn_input`) | Of the plugin of the agent side of `caelumora-memory` (`MemoryAgentPlugin`), registered where it is joined (issue 518). What the agent remembers across channels and sessions: `remember`, `update_memory`, `forget`, `reclassify_memory` (asks for approval), all `HIDDEN`, a prompt part, and the operation `/memory`, a person's, `HIDDEN` too, seen by whoever invokes it ([MEMORY.md](MEMORY.md)). |
| `skills` | `PromptProvider`, `ToolProvider`, `KnowledgeRestorer` | `position` (`start`), `requires_approval` (`true`, for writing) | Of the plugin of the agent side of the skills (`SkillsAgentPlugin` of `caelumora-skills-agent`), registered where it is joined. Skills: the catalogue of those the agent may load, `list_skills`, `load_skill`, `create_skill`, `update_skill`, a person invoking the first two as `/skills` and `/skill` ([SKILLS.md](SKILLS.md)). |
| `channel_history` | `ToolProvider` | - | The tool `read_history` for other channels of the session ([MEMORY.md](MEMORY.md)). |
| `workspace` | `ToolProvider`, `PromptProvider`, `KnowledgeRestorer` | `max_wait_secs` (60, at most 300), `max_output_bytes` (64 KiB, of a command's output or a file), `requires_approval` (`true`; `false`, or `"unless_read_only"` for all but `list_files`, `read_file` and `grep_files`; `command_output`, `kill_command` and `publish_file` never ask), `description` (built in), `position` (`start`), `instruction_files` (`["AGENTS.md", "CLAUDE.md"]`) | Of `caelumora-tool-workspace`, registered where it is joined. The session's workspace, where the agent's channel may use it: its files - `list_files`, `read_file`, `grep_files`, `write_file`, `replace_in_file`, `move_file`, `delete_file`, `publish_file` - and a shell in it - `run_command`, `command_output`, `kill_command` ([TOOLS.md](TOOLS.md#the-workspace)) -, each its model's alone. What it can do is what the workspace's storage gives; a turn is offered what its access list lets the agent call there. A prompt part tells the agent the workspace it may use in its channel, and which instruction files lie at its root, to be read first - or that there is none ([AGENT-TURN.md](AGENT-TURN.md#its-workspace)). After a compaction, it gives again the files the agent read or wrote whole in the part replaced, as they are now. |
| `artifacts` | `ToolProvider` | `requires_approval` (`true`; `false` - `"unless_read_only"` asks too, since publishing changes what is kept), `description` (built in) | Of the plugin of the agent side of the artifacts (`ArtifactsAgentPlugin` of `caelumora-artifacts-agent`), registered where it is joined. `publish_artifact`: a file of the session's workspace published as a version of an artifact, kept beyond the workspace ([TOOLS.md](TOOLS.md#artifacts)). Offered where the turn may use a workspace in its channel and a storage of content is configured. |
| `system_prompt` | `PromptProvider` | `prompt` (required), `title` (none; required at `given`), `position` (`start`), `classification` (public) | A fixed prompt part, under `[title]` if one is named. |
| `channel_briefing` | `PromptProvider` | `position` (`start`) | Tells the agent the names and ids of its session and channel and what they are for, as their owners wrote it ([AGENT-TURN.md](AGENT-TURN.md#the-session-and-channel)). |
| `program_log` | `PromptProvider` | `position` (`start`) | Of `ProgramPlugin` in `caelumora-agent-body`, which a program lists with the file it logs to - the terminal does: tells the agent that file, what it holds, and the ids of its session and channel to look for there ([AGENT-TURN.md](AGENT-TURN.md#the-programs-log)). |
| `store_directories` | `PromptProvider` | `position` (`start`) | Tells the agent the directory the program keeps its data below and those of its session and channel, where a backend beside the stores tells where they keep what lies in a scope - `home` has one -, else nothing ([AGENT-TURN.md](AGENT-TURN.md#where-the-program-keeps-its-data)). Reads the kernel's `StoreDirectoriesReader`. |
| `channel_language` | `PromptProvider` | `position` (`start`) | Tells the agent the language its channel's conversation is held in ([AGENT-TURN.md](AGENT-TURN.md#the-channels-language)). |
| `current_time` | `PromptProvider` | `position` (`before_turn_input`) | Tells the agent the current date and time in its session's time zone ([AGENT-TURN.md](AGENT-TURN.md#the-current-time)). |
| `request_reason` | `PromptProvider` | `position` (`before_turn_input`) | Tells an agent only the responder policy chose that nobody mentioned it, and that with nothing to add it stays silent - by `silence` where it is offered; nothing to an agent asked for another reason ([AGENT-TURN.md](AGENT-TURN.md#why-the-agent-was-asked)). |
| `channel_participants` | `PromptProvider` | `position` (`start`) | Tells the agent its own name and handle and who else is in its channel, with their introductions, and when to write an @handle and when a name ([AGENT-TURN.md](AGENT-TURN.md#who-is-in-the-channel)). |
| `channel_mentions` | `PromptProvider` | `position` (`before_turn_input`) | Reminds the agent, where another agent is in its channel, to write an @handle only for an answer or an action needed now, and a name everywhere else ([AGENT-TURN.md](AGENT-TURN.md#when-to-mention)). |
| `tool_sets` | `PromptProvider` | `position` (`start`) | Tells the model which of its tool sets are unavailable and why, nothing while all are available ([TOOLS.md](TOOLS.md#tool-sets)). |
| `turn_context` | `ContextProvider` | - | The default context provider of an agent run here: joins the prompt parts by position around the transcript, and gives those at `given` each on its own into it ([AGENT-TURN.md](AGENT-TURN.md#parts-and-their-position)). |
| `external_context` | `ContextProvider` | - | The default context provider of an external agent: each prompt part on its own, for its actor to give the remote agent when it changed, and the withdrawal of a part it was given that holds nothing now ([CHANNELS.md](CHANNELS.md#external-agents)). |
| `a2a_agent` | `ExternalAgent`, `ModelProfileProvider` | `endpoint` (the agent's base URL, or its card's own; timeout 30 s per request, a streamed one until its stream begins; the card kept for 300 s), `classification` (the channel's), `sender_format` (`prefix`), `sender_style` (`handle`), `message_times` (`true`), `prompt_texts` (the default) | Of `caelumora-a2a`, registered where it is joined. An external agent reached over A2A 1.x by JSON-RPC: streams where its agent card offers it, otherwise asks for the task until it ends or asks back. A card it cannot read, or one without JSON-RPC of A2A 1.x, fails when the agent is asked, not when it is built; an agent not reached where its card said has its card read again at the next request. A2A has no sender, so who said what is told in the content ([AGENT-TURN.md](AGENT-TURN.md#who-said-what)). |
| `language_model` | `LanguageModelClient`, `ModelProfileProvider` | `name` (the one model of `plugins.model.language`; needed among several), `reasoning_history` (`current_turn`), `system_messages` (`only_at_start`), `sender_format` (`prefix`), `sender_style` (`handle`), `message_times` (`true`), `prompt_texts` (the default), `max_images` (4: how many images a model that sees is given along at most, the newest) | Of the plugin `caelumora-model`, registered where it is joined; the default model of an agent: a model the platform offers (`plugins.model.language`, [CONFIGURATION.md](CONFIGURATION.md#the-model)), asked through a client built for the agent alone, which makes every call in the agent's name as the kernel holds it then; how the agent's context is framed for it, and whether it sees images, as the model says (issue 520). |
| `decision_model` | `DecisionModelClient` | `name` (the one model of `plugins.model.decision`; needed among several) | Of the plugin `caelumora-model`, registered where it is joined (issue 551): a decision model the platform offers ([CONFIGURATION.md](CONFIGURATION.md#decision-models)), asked through a client built for whoever it is a component of alone, which sends nothing that may not reach its server. |
| `image_model` | `ImageModelClient` | `name` (the one model of `plugins.model.image`; needed among several) | Of the plugin `caelumora-model`, registered where it is joined (issue 525): an image model the platform offers ([CONFIGURATION.md](CONFIGURATION.md#image-models)), asked through a client built for the agent alone, which makes every call in the agent's name as the kernel holds it then. An agent may have several, which a tool that generates images offers. |
| `policy_moderator` | `Moderator` | `mentions_replace_policy` (`anyone`; `agents`), `on_undecided` (`none`; `all`), `max_agent_hops` (`3`), `max_span_depth` (`100`), `context_messages` (`10`) | The default moderator of a channel: routes as every channel does, asks the agents and the users a message mentions - no other agent for a message to people alone, unless `agents` - and else asks its `ResponderPolicy` whom to ask, told the last `context_messages` messages heard before - if it could not choose, whom `on_undecided` says, and tells the watchers - those that take in the whole channel - when that is no agent ([CHANNELS.md](CHANNELS.md#moderators)); ends a chain between agents after `max_agent_hops` hops, and asks no agent to respond to an event `max_span_depth` deep ([CHANNELS.md](CHANNELS.md#chains-between-agents)). |
| `broadcast_policy` | `ResponderPolicy` | - | Asks every agent. |
| `round_robin_policy` | `ResponderPolicy` | - | The default policy: the agents take turns. |
| `random_policy` | `ResponderPolicy` | - | Asks one agent, chosen at random. |
| `mentions_only_policy` | `ResponderPolicy` | - | Asks nobody: agents answer only when mentioned. |
| `user_driven_policy` | `ResponderPolicy` | - | Asks every agent if a user wrote, nobody if an agent did. |
| `decision_policy` | `ResponderPolicy` | `name` (the one model of `plugins.model.decision`; needed among several), `threshold` (`0.3`), `max_responders` (`1`) | Of the plugin `caelumora-decision`, registered where it is joined. Asks a decision model whom to ask ([CHANNELS.md](CHANNELS.md#choosing-by-what-was-said)). |
| `compaction` | `ActivityProvider`, `ToolProvider` | `threshold` (0.8, how full the context may be, as a share of the model's context size), `keep` (0.25, how much of the context is kept as it stands, as a share of the model's context size, less than `threshold`) | Of `caelumora-compaction`, registered where it is joined. Compaction of the agent's context: on its own before a call once the context is that full, as measured, and by a person's call of its operation `compact`, `/compact`, which no model is offered. Cuts the transcript, has its `CompactionStrategy` replace the older part, and the agent's `KnowledgeRestorer`s give again what it knew there, within half of the room between `keep` and `threshold`; tells the channel what it did ([AGENT-TURN.md](AGENT-TURN.md#compaction)). An agent whose personality does not list it does not compact. |
| `summary_compaction` | `CompactionStrategy` | - | Of `caelumora-compaction`, registered where it is joined. The default strategy: the agent's own model summarises the older part of its context, and answers after the summary which of what can be given again it still needs ([AGENT-TURN.md](AGENT-TURN.md#compaction)). For agents run here only: it takes the agent's `LanguageModelClient`. |
| `help` | `CommandProvider` | - | The user command `/help` ([COMMANDS.md](COMMANDS.md#built-in-commands)). |
| `participant` | `CommandProvider` | - | The command group `participant`: `/participant list`, `add`, `remove` and `nudge` ([COMMANDS.md](COMMANDS.md#built-in-commands)). |
| `agent` | `CommandProvider` | - | The command group `agent`: `/agent list`, `create`, `delete`, `wakeup`, `cancel` and `usage`. Uses the `AgentManager`. |
| `channel` | `CommandProvider` | - | The command group `channel`: `/channel list`, `describe`, `create`, `delete`, `join`, `rename`, `summary` and `briefing`. |
| `shell` | `CommandProvider` | - | The command group `workspace`: `/workspace run`, a shell command a person runs in the session's workspace ([COMMANDS.md](COMMANDS.md#a-command-run-in-the-workspace)). In no default set of commands. |
| `subagents` | `CommandProvider` | `personalities` (required: the personalities a sub-agent may be of in the session, for everyone in it; a person's line names one by a word, so one whose name holds a space is started by a model alone) | Of the plugin `caelumora-subagents` (`SubAgentsPlugin`), registered where it is joined (issues 558, 690); a component of the session. The operations `start subagent` (`/subagent`), `ask subagent` and `end subagent`: an agent of a listed personality started on a brief in a thread of its own hung at the call, asked again and ended, what it answers given back to its giver to read ([COMMANDS.md](COMMANDS.md#sub-agents)) - given by a person as commands, by an agent's model where its `session_operations` names them. Uses the `AgentManager`; its texts are the catalogue's, in the default variant. |

`position` is `start`, `before_turn_input`, `end` or `given`
([AGENT-TURN.md](AGENT-TURN.md#parts-and-their-position)); the default is given in parentheses.
Every tool is `SHOWN` unless its row says otherwise. This table is the one list of what comes with
Caelumora; the commands are described with their arguments and answers in
[COMMANDS.md](COMMANDS.md#built-in-commands).
