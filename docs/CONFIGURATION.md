# Configuration

Both programs - `caelumora-app` and the TUI - read one YAML file, given with `--config`
(`AppConfig`, `caelumora_domain::config`). `examples/config.yaml` is the configuration for local
development, with every section and its default in comments.

The TUI, a program of one person (issue 554), has defaults of its own where it is given no file:
everything allowed (`allow_all`), the user of the system accepted (`accept_any`), the backends
`home` for the stores and the content below `~/.local/share/caelumora`, its definitions and the
vault `local`, `secrets.json`, in `~/.config/caelumora`, and the storage of workspaces `here` of
type `directory` on the directory it was started in, with a shell and the person's environment; and
the commands every session has by default, with `/workspace run` besides (the component `shell`,
issue 587), which its `!` stands for, and `/channel notes` (the component `agent_notes`, issue 607).
In that storage it finds or makes the project and the workspace of the directory, by the directory's
name and a part of an id of its path, in the user's scope, and puts every session of the directory
there. `~/.config/caelumora/config.yaml` lies over these defaults: a mapping key by key, at every
depth, but a backend of another `type` whole; a list and anything else whole - a list of `commands`
of its own has no `shell` unless it names it -; what says nothing (`null`) changes nothing.
`--config` replaces them.

Every section may be left out and then takes its default. A key the configuration does not know is
an error when it is read, at the top as within a section. The sections of the plugins lie under
`plugins`, those of the libraries under `libraries` (`AppConfig::plugins`, `libraries`, issues 323,
516), each by the name of the plugin of the microkernel that claims it and reads it as it registers
(`PluginBuilder::section`), among the sections of its trust, which the program gives the microkernel
as it makes its composition (`Sections`, `microkernel_of`: the plugins' to the platform, the
libraries' to the agent side). No library claims a section today. Once every plugin registered, the
microkernel refuses a section none claimed, so that a misspelt key does not silently fall back to
its default.

Only `true` and `false` are booleans; `yes`, `no`, `on`, `off` and `y` are text (YAML 1.2), in the
configuration as in the seed files. So a value that nothing types until later - the parameters of a
backend, the section of a plugin - is read as it is written, and `shell: yes` is refused rather
than taken for a switch.

### Backends

Where a service is served by one of a choice of backends - a storage of workspaces or of content, a
language model, an image model, the secrets, the users, a store - the backend is named
by its `type`, with its parameters beside it (`BackendConfig`, issues 324, 446):

```yaml
workspaces:
  storage:
    files:
      type: local
      root: "local/workspaces/files"
```

The type names the factory registered for it, the service's own or a plugin's, which reads the
parameters. So a type nobody registers, a parameter its backend does not know or one that does not
fit are not refused when the file is read but as the services are made - still at start-up, before
anything runs, with a message naming the backend: `the storage of workspaces 'files' (local)`, or
for a chain its position, `the user backend 2 (ldap)`. An unknown type is answered with the types
there are.

How backends are made:

*   A factory is registered for a type in the backends of the service it serves
    (`caelumora_factory::Backends`), which that service collects as it is made: the service's own
    first, then those the plugins of the microkernel bring to it (`BackendFactories`), in the order
    the program lists them. A type is registered once per service; nothing registered is replaced. A
    second registration is refused naming both registrars (`Registrar`): the service's own backends
    are its plugin's ("the plugin content"), the others those of the plugins that bring them. A new
    backend is a crate linked into the program, no edit of the kernel. A factory fails with
    `FactoryError`, which the backends answer as a `BackendError` naming the backend.
*   The backends are made once, as the services are made (`KernelPlugin`, `SecretsPlugin`,
    `StorePlugin`, `UsersPlugin`, `ContentPlugin`, `WorkspacesPlugin`, `ModelPlugin`), in this
    order: what holds the sessions against the other processes, which needs nothing; the vaults of
    secrets, which need only the policies; the stores, which may ask for a secret; the user
    backends, which may ask for the store of the users; the storages of content and of workspaces
    and the models, which may ask for a secret too. The stores' backends are opened once every
    service is made, so after the plugins opened the stores of their kinds
    (`PersistenceBackend::open`), and one that cannot be made ready fails the start.
*   The backends a section names by name reach their owner as one `NamedBackends`. The owner uses
    the one named, or the one there is; among several, one has to be named
    (`NamedBackends::chosen`). What is kept names the backend it lies in and finds it by that name
    (`NamedBackends::kept_in`); one since removed from the configuration is `StorageGone`, a failure
    of the server, not of the request.
*   What a plugin keeps beyond documents it keeps in the storages of content, in a key space of its
    own, which the service `content` provides (`NamedBackends<dyn ContentStorage>`).

| Section | What it configures | Default |
|---|---|---|
| `persistence` | Where the `EntityStore` (`entity_store`) and the `StateStore` (`state_store`) keep their data, each a [backend](#backends): `type: json` with a `path`, and optionally `journal_floor`, the size in bytes a journal reaches before it is folded into its snapshot; `type: memory`; `type: postgres` with `url_secret` (the secret holding the URL of the database, `vault/KEY`) and optionally `schema` (`public`) and `max_connections` (10); or `type: home` with `config_dir`, `data_dir`, `definitions` (the kinds kept as files by their names, each with its `dir` and `format`, `yaml` or `markdown` with the field `body` it holds) and `within` (the kinds that lie beside the document of their id of another kind), the TUI's, see [STORAGE.md](STORAGE.md#in-a-home-directory). The two may differ. See [STORAGE.md](STORAGE.md). | `memory` for both - gone when the process ends; `journal_floor` 65536 |
| `seed` | Files of demo data - component bundles, personalities and session templates, and the sections of the plugins, `skills` among them - put into the stores at startup, only what they do not have yet, by id. A directory names every `.yaml` file in it and its subdirectories, in the order of their paths; the example's, `examples/seed`, holds one document per file. A section of a seed file that no plugin brings is an error; a field a document writes and does not read is logged (`unread_fields`). | none |
| `secrets` | The vaults of secrets under `vaults`, by the name a secret is named by (`vault/KEY`): each a [backend](#backends) - `type: file` with a `path` (a flat JSON key/value file), `type: env` - and optionally an `acl`, whom the use of its secrets is granted, as an entity's access list grants reading (without one, the system's alone), `origins`, where its secrets may be sent - the origins of the URLs they go to, `https://api.example` (without, anywhere) -, and a `fallback`, the vault asked for a key it does not have. See [SECURITY.md](SECURITY.md#secrets). | `local` (`local/secrets.json`, falling back to `env`) and `env` (the environment), neither granted to anybody |
| `users` | The chain of user [backends](#backends) under `backends`: `type: file` with a `path`, a YAML file of users written by hand, with their ids, roles by name and Argon2 password hashes; or `type: accept_any`, a development stand-in that accepts any username, with any password - or none, from the TUI; it gives the users named under `roles` their roles and everybody else `default_roles`, by the roles' names. See [SECURITY.md](SECURITY.md#users). | none - nobody can log in |
| `auth` | How the REST server keeps a browser logged in: `jwt_secret` (the secret holding the signing key, `vault/KEY`), `token_lifetime_secs`, `max_session_secs`, `secure_cookie`. See [REST-SERVER.md](REST-SERVER.md#authentication). | `local/CAELUMORA_JWT_SECRET`, 15 minutes, 12 hours, `true` |
| `security` | The access policy: `type: ownership`, or `type: allow_all` for tests and single-user development - it allows every action, but what may flow where still follows `compartments` and `roles`. See [SECURITY.md](SECURITY.md). | `ownership` |
| `roles` | The roles, each with an `id` - what is stored -, a `name` - what is written by hand - and the `clearances` it grants, a `level` and at most one `compartment` - one with a compartment sees what is general of its level too. Roles given by a user backend or named by a seed, and compartments named here, must be configured; the user backend's are checked when it is made. See [CONFIDENTIALITY.md](CONFIDENTIALITY.md#clearances). | none - clearances are not checked |
| `compartments` | The compartments a classification may name, each with a `name` and the compartments it `reads`; the read relation is closed transitively. See [CONFIDENTIALITY.md](CONFIDENTIALITY.md). | none - every classification is general |
| `server` | Where the REST server listens (`address`). | `127.0.0.1:3000` - this machine only, as long as `accept_any` may be enabled |
| `logging` | The log `format` (`text` or `json`) and an optional `file`. What is logged is selected with `RUST_LOG`. The terminal tells its agents the file where a personality wires `program_log` ([AGENT-TURN.md](AGENT-TURN.md#the-programs-log)). See [CODING-GUIDELINES.md](CODING-GUIDELINES.md#logging). | `text`; stderr (REST server) or `tui.log` of the state directory (TUI) |
| `commands` | The user commands every session has, as a list of components; a session template can add its own. An empty list switches them off; the kind `shell` adds `/workspace run`, the notes' `agent_notes` `/channel notes` (issue 607), a component that gives functions its functions - `calculator` `/calculate`, `echo` `/echo` of `caelumora-functions` (issue 645) -, in no default. See [COMMANDS.md](COMMANDS.md). | `help`, `participant`, `agent` and `channel` |
| `approvals` | What the system restricts of tool calls everywhere: `rules`, each with a `matcher` (`tool`, `*` for every one, and optionally `arguments`, per argument a regular expression, `{ "shell": [words] }` for a command line, or `{ "equals": value }` for the whole value), a `decision` (`ask` or `deny` - the system never allows) and optionally `expires_at`. See [APPROVALS.md](APPROVALS.md#rules-of-a-place). | none |
| `workspaces` | Where the files of workspaces lie: `storage`, the storages by name, each a [backend](#backends) - see [Workspace storages](#workspace-storages). A workspace names its storage when it is made. | no storage - no workspace can be made |
| `content` | Where binary content lies - the versions of artifacts, the attachments of messages (issue 282): `storage`, the storages by name, each a [backend](#backends) - `type: local`, a file per key under `root`, or `type: home`, a key with what it names below `data_dir` where its key space is named in `spaces`, each with `destination` (the most what lies there may be classified; no bound unless given). See [STORAGE.md](STORAGE.md#content). | no storage - nothing can be kept |
| `attachments` | What a message may carry besides its text (issue 282): `max_bytes`, the largest attachment and the largest file a tool gives its model (issue 512); `max_per_message`, also the most files one tool result gives; `keep_in`, the storage of content attachments are kept in, needed where there are several; `unclaimed_expire_secs`, how long an upload waits for the message that names it, and how long the kernel remembers what a tool gave its model for the turn that made the call; `cache_bytes`, how much of them the process holds in memory for the models given them along. See [CHANNELS.md](CHANNELS.md#what-a-message-carries). | 50 MiB; 10; the one storage of content there is - none, and nothing can be attached; one hour; 256 MiB |
| `plugins.artifacts` | The section of the plugin `caelumora-artifacts` (issue 328): `max_bytes`, the largest version, and `keep_in`, the storage of content new artifacts are kept in, needed where there are several. An artifact's later versions go where it was made. | 50 MiB; the one storage of content there is - none, and nothing can be published |
| `plugins.model` | The section of the plugin `caelumora-model` (issues 520, 525, 551): the models the platform offers by their kind - the language models under `language`, the image models under `image`, the decision models under `decision` -, each a [backend](#backends) by its name - see [The model](#the-model), [Image models](#image-models) and [Decision models](#decision-models). | no language model - the program offers one; no image model; no decision model |
| `plugins.subagents` | The section of the plugin `caelumora-subagents` (issue 597): `max_open`, how many sub-agents may be open at once in a tree of a channel - a giver, person or agent, and all that descend from it there -, and `max_depth`, how deep they may lie - 1 for sub-agents that start none of their own. Checked as a sub-agent is started; which personalities a sub-agent may be of, a session's component `subagents` lists (issue 690). See [COMMANDS.md](COMMANDS.md#sub-agents). | 5; 1 |
| `prompts` | The variants of the texts given to models, each by its name and the directory of its files - `default` overriding the defaults for every model. See [The texts given to models](#the-texts-given-to-models). | none - the texts compiled in |
| `component_defaults` | Components that replace the default of a facet of which an agent or a channel has exactly one (`LanguageModelClient`, `ContextProvider`; `Moderator`, `ResponderPolicy`), for every personality or channel that does not configure its own, before the default of its kind of agent. One component per such facet; one that provides several is the default of each, built once. See [COMPONENTS.md](COMPONENTS.md#facets-of-which-there-is-exactly-one). | the built-in defaults - for the model, the kind `language_model` ([The model](#the-model)) |

The approval rules and the compartments are checked when the configuration is read; the sections of
the plugins and of the libraries as their plugins register, and one none claimed once all
registered, before any service is made; the backends, `component_defaults` and the variants of
`prompts` when the kernel is built.

### Workspace storages

Every storage takes `max_run_secs` (3600), how long a process in one of its workspaces may run
before it is killed with what it started, `max_file_bytes` (50 MiB), the largest file a person may
put into one of its workspaces - the storage refuses a larger one -, and `destination`, the most a
workspace there may be classified (see [WORKSPACE.md](WORKSPACE.md#storages), which also says how
far each storage keeps its workspaces apart).

| `type` | Workspaces | Parameters |
|---|---|---|
| `local` | a directory per workspace under `root` on Caelumora's host | `shell` (default `false`); `destination` public by default where `shell` is on, else none |
| `directory` | every workspace in `dir`, the directory a program of one person was started in, named by a link under `root` - removing one removes the link, never `dir` | `dir`; `shell` (default `false`); `destination`, which has to be given; `environment` (`isolated` by default, as `local`'s shell; `inherit` hands a process the program's environment, its `HOME` too) |
| `open_terminal_shared` | every workspace in one Open Terminal instance started outside Caelumora (see `examples/docker-compose.yml`) | `endpoint` (as a component's, see [COMPONENTS.md](COMPONENTS.md#remote-endpoints); timeout 10 s by default), `mount` (an absolute path in the instance); `destination` public by default |
| `open_terminal_docker` | a volume and an Open Terminal container per workspace, started by Caelumora | `image` (pin it: the API is 0.x), `network` (`bridge` by default: the Docker network the containers run in and are reached at - it reaches what the agents are meant to reach, not Caelumora's own API), `idle_stop_secs` (900); `destination` public by default |

**`shell: true` runs what an agent's model writes on Caelumora's host, as its user, with nothing
between but the directory, approval and the rules of a place - for development, or for a program of
one person, whose commands are its user's.** A `directory` storage takes a `root` of its own.
The two Open Terminal storages are the plugin `caelumora-open-terminal`, which `caelumora-app` and
`caelumora-tui` list; `open_terminal_docker` needs its feature `docker` (on by default). The stores
in JSON files, `type: json` under `persistence`, are the plugin `caelumora-store-json`, the stores
in Postgres, `type: postgres`, the plugin `caelumora-store-postgres` (see
[STORAGE.md](STORAGE.md#in-postgres)), which both programs list too; `memory` is the kernel's.

**`open_terminal_docker` needs the Docker daemon of Caelumora's environment, whose socket is root on
the host.**

## The texts given to models

What the kernel tells a model in prose - its prompt parts, the descriptions of its tools, what it is
told of a tool call - are the texts of the prompt catalogue (issue 57, see
[AGENT-TURN.md](AGENT-TURN.md#the-prompt-catalogue)), compiled in, one file per namespace: the
kernel's (`caelumora-domain/src/prompts.yaml`), the agents': `agent_body` for the prompt parts any
agent may be given (`caelumora-agent-body/src/prompts.yaml`) and `agent_internal` for an agent whose
model runs here (`caelumora-agent-internal/src/prompts.yaml`), and those of the plugins and
libraries (`skills`, `compaction`, `tool_workspace`, `tool_image`, `tool_attachment`, `tool_web`,
`functions`, `artifacts`, `memory`, `notes`, `subagents`, `decision`, each in its
`src/prompts.yaml`, and `program` in `caelumora-agent-body/src/program_prompts.yaml`). `prompts`
names variants of them:

```yaml
prompts:
  default: prompts/default    # overrides the defaults for every model
  gemma4: prompts/gemma4
```

A variant is a directory with a file per namespace it changes, named after the namespace -
`agent_body.yaml`, `kernel.yaml`, `skills.yaml` - and of the form of the namespace's own file, whose
entries it replaces one by one: a copy of that file, changed where it is to say something else,
or only the entries that differ. What a file leaves out, and a namespace without a file, stay as
they are; other files than `.yaml` ones are not read. A variant falls back to `default`, `default`
to the texts compiled in. A variant's name is lower case letters, digits, `_` and `-`; a path is
read as `seed` is, from where the program runs. Which variant a model is given, its component
names (`prompt_texts` of `language_model`, `a2a_agent` and `decision_policy`): one that is not
configured keeps the component from being built. The example configuration names one, `gemma4`
in `examples/prompts/gemma4`, which the model of Sassy in the example seed is given.

The texts of functions (`functions`, issue 645) are given a person as well as a model, so they are
not varied by model: the variant `default` changes them, a model's variant does not - its
`functions.yaml` is read and checked, but never applied.

The variants are read when the kernel is built, after every plugin and library added its texts, and
checked whole: a file of no namespace, a text the defaults do not have, a template that does not
parse and a value a template names that its default is not given keep the kernel from starting,
named by the variant, the namespace and the key.

## The model

The language models the platform offers are a plugin's, `caelumora-model` (issue 520): its section
`plugins.model` holds the models by their kind, and under `language` names each language model by
its name and a [backend](#backends); every call of one passes the plugin. Without a language model
configured, the program offers one - `caelumora-app` and `caelumora-tui` a local Ollama with the
defaults of the backend `ollama`, of the plugin `caelumora-model-ollama` (issue 329); the kernel
names no model. There is no environment variable for it.

```yaml
plugins:
  model:
    language:
      gemma:
        type: ollama
        endpoint:
          url: "http://127.0.0.1:11434"
        model: "gemma4:26b"
        context_size: 65536
```

| Parameter of `ollama` | Meaning | Default |
|---|---|---|
| `endpoint` | The Ollama server: its `url`, and its `timeout_secs` - how long a request may take to be answered, a streamed one until its stream begins. Ollama is reached without authentication: an `auth` is refused (see [COMPONENTS.md](COMPONENTS.md#remote-endpoints)) | `url: http://127.0.0.1:11434`, no timeout |
| `model` | The model | `gemma4:26b` |
| `tokenizer` | The model whose tokens are read for the model's control tokens: one on the same server that shares its tokenizer and lists them - for a model that lists none, as one Ollama serves from its cloud (see [LLM-MODELS.md](LLM-MODELS.md#models-of-ollamas-cloud)). Whether the two share it is not checked | `model` itself |
| `think` | Whether the model is asked to reason; left out, Ollama's default for the model applies | left out |
| `context_size` | How many tokens the model's context holds, sent to Ollama as `num_ctx`; left out, Ollama's default applies - which may be far below what the model was trained for, and Ollama cuts a longer prompt off without saying so | left out |
| `vision` | Whether the model sees images, which it is then given along with their messages, as many as `max_images` of the component `language_model` says (see [AGENT-TURN.md](AGENT-TURN.md#attachments)); left out, it is asked of the server's `/api/show` as the first agent of it is built - one that cannot say gives none, with a warning | left out |

Before the first call to a model, the backend reads the model's control tokens from the server and
keeps them from being produced by any text it sends; if they cannot be read, the call fails
(`control_tokens` of `caelumora-model-ollama`). They are read of the model's `tokenizer`, if one is
configured. A control token the model writes as text is taken out of what it says and thinks;
what it says or thinks that is blank is none.

An agent is given its model as a component: the kind `language_model` of `caelumora-model`, which
provides the `LanguageModelClient` facet, of which an agent has exactly one, and how the agent's
context is framed for the model (`ModelProfileProvider`). A personality may configure its own; every
other agent gets the one `component_defaults` names, or else the kind `language_model` without
parameters - the one model there is. A library may bring a model of its own; what it costs is then
the agent's affair, and its credentials only the secrets the kernel lets it read.

A personality's own model replaces the default whole. One that is to differ in a few parameters
builds on the default instead, by its `id`, and names only those (`kind: default`, issue 445, see
[COMPONENTS.md](COMPONENTS.md#building-on-a-default)); it follows every other change of the
default. The ids of `component_defaults` are therefore names a seed may refer to: Sassy in the
example seed builds on `model`.

```yaml
component_defaults:
  - id: model
    kind: language_model
    params:
      name: gemma
      reasoning_history: current_turn
      system_messages: only_at_start
      sender_format: prefix
      sender_style: handle
```

| Parameter of `language_model` | Meaning | Default |
|---|---|---|
| `name` | The model of `plugins.model.language`; one not configured keeps the agent from being built | the one there is - needed where there are several |
| `reasoning_history` | Which earlier reasoning the model is given back: `never`, `current_turn` or `always` (see [AGENT-TURN.md](AGENT-TURN.md#reasoning-given-back)) | `current_turn` |
| `system_messages` | Where the model keeps system messages: `only_at_start` - any later one is given as a user message - or `anywhere` (see [AGENT-TURN.md](AGENT-TURN.md#system-messages)) | `only_at_start` |
| `sender_format` | How the model is told who wrote a message of another participant: `none`, `prefix` or `xml` (see [AGENT-TURN.md](AGENT-TURN.md#who-said-what)) | `prefix` |
| `sender_style` | By which name a sender is marked: `handle` or `name` | `handle` |
| `message_times` | Whether the marker says when the message was written, in the session's time zone (see [AGENT-TURN.md](AGENT-TURN.md#who-said-what)) | `true` |
| `prompt_texts` | Which variant of the texts the model is given (see [The texts given to models](#the-texts-given-to-models)); one not configured keeps the agent from being built | the default |
| `max_images` | How many images a model that sees is given along at most, the newest of its context; of the others it is told alone (see [AGENT-TURN.md](AGENT-TURN.md#attachments)). 0: none | 4 |

An unknown parameter is refused: of a model, in `component_defaults` or a key of `plugins.model` it
does not know, the kernel does not start; in a personality, a request that writes it is refused, and
one stored before is not built: its agent does not start. Which values suit which model, as far as
measured, is in [LLM-MODELS.md](LLM-MODELS.md).

A channel may choose who answers by asking a decision model (`decision_policy`, see
[CHANNELS.md](CHANNELS.md#choosing-by-what-was-said)), one of the [decision
models](#decision-models) the platform offers. A template, a request that creates a channel or a
component bundle writes it:

```yaml
component_bundles:               # of the seed: entities, found by name
- id: 6f0d2b84-93c1-4e7a-b5f2-0a8e4c1d7b39
  name: by-content
  components:
  - id: responders
    kind: decision_policy
    params:
      name: nimble
      max_responders: 2
```

Every message the model produces carries the size of the context it was produced in: the configured
`context_size`, or else the size Ollama has the model loaded with, which may be unknown. Ollama
counts in a prompt's tokens all of the prompt, also what it kept from the previous call, so prompt
and answer against the context size say how full the context was.

### Image models

The image models the platform offers are the same plugin's (issue 525): under `image`, its section
`plugins.model` names each image model by its name and a [backend](#backends), and every call of one
passes the plugin, as a language model's does. Without one, no agent can generate images.

```yaml
plugins:
  model:
    image:
      z_image_turbo:
        type: comfyui
        endpoint:
          url: http://127.0.0.1:8188
          timeout_secs: 300
        workflow: examples/comfyui/workflows/z_image_turbo
```

An agent is given an image model as a component of the kind `image_model` of `caelumora-model`,
which names it - `name`, the one there is unless given, needed among several - and provides its
`ImageModelClient`. An agent may have several, and the tool that generates images offers those it
has ([TOOLS.md](TOOLS.md#images)).

### Decision models

The decision models the platform offers are the same plugin's (issue 551): under `decision`, its
section `plugins.model` names each by its name and a [backend](#backends), and every call of one
passes the plugin. Without one, nothing can ask one, and a `decision_policy` is not built.

```yaml
plugins:
  model:
    decision:
      nimble:
        type: systemone
        endpoint:
          url: "http://127.0.0.1:11434"
        model: "nimble:9b"
        keep_alive: 1h
        destination: { level: strictly_confidential }
```

The backend `systemone`, of the plugin `caelumora-model-systemone`, reaches a model through the
contract `/v1/systemone`, which Ollama serves as well as hosted services:

| Parameter of `systemone` | Meaning | Default |
|---|---|---|
| `endpoint` | The server: its `url`, its `timeout_secs`, how long a decision may take, and its credential, resolved for whoever asks (see [COMPONENTS.md](COMPONENTS.md#remote-endpoints)) | `url: http://127.0.0.1:11434`, 5 s |
| `model` | The model the server is asked for | `nimble` |
| `keep_alive` | How long the server keeps the model loaded after a decision | the server's |
| `destination` | What the server is cleared for: what may flow there is all that is sent to it | `public` |

A component is given a decision model as a component of the kind `decision_model` of
`caelumora-model`, which names it - `name`, the one there is unless given, needed among several -
and provides its `DecisionModelClient`; a `decision_policy` names its model itself.

### ComfyUI

The backend `comfyui`, of the plugin `caelumora-model-comfyui` (issues 512, 525), is an image model
that runs one workflow on one ComfyUI server:

| Parameter of `comfyui` | Meaning | Default |
|---|---|---|
| `endpoint` | The ComfyUI server: its `url`, and its `timeout_secs` - how long a whole call may take, its queue, its run and its fetch. ComfyUI is reached without authentication: an `auth` is refused | required; 300 s |
| `workflow` | The path of the workflow's two files without their extension, read as `seed` is, from where the program runs, when the kernel is built | required |

A workflow is two files of one path: `<path>.json`, the graph as ComfyUI exports it with "Export
(API)", unchanged, and `<path>.yaml` beside it, which says what it is for and where the parts of a
request go:

```yaml
description: fast and photorealistic   # as the model describes itself, which the tool lists
parameters:                            # each to <node id>.<input> of the graph
  prompt: 27.text                      # required
  width: 13.width
  height: 13.height
  seed: 3.seed                         # negative_prompt as well, where the workflow takes one
size: { min: 512, max: 2048, multiple_of: 16 }   # optional, 256 to 2048 by 16 when left out
output: 9                              # the node whose images are the result; left out, every one
```

A workflow is checked whole: a file that cannot be read, a parameter mapped to an input the graph
does not have or that holds no value of its kind - a prompt a text, a size or seed a whole number,
never a link to another node -, a width or height of the graph outside its own bounds, an output
node that is not there keep the kernel from starting, named by the model and the parameter
`workflow`. A request for a size outside the bounds is refused before anything is sent, for the
asker to correct. Whether the nodes are ones the server has, and whether the output node gives
images, only the server can tell. The example names one, `z_image_turbo`, after ComfyUI's template
of that name.

A request queues the workflow (`POST /prompt`), follows it in the server's history and fetches the
images of its output node (`GET /view`). What ComfyUI refused or failed with is the model's failure,
in its words - but for the absolute paths on its host they name, each written `<path>`. A request
given up - dropped, its time run out, its server no longer answering - ends its prompt in ComfyUI:
taken from the queue where it waits, interrupted by its id where it runs, so that no other prompt
is hit. The prompt is given its id before it is queued, so that a request dropped meanwhile ends it
too.
