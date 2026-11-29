# Architecture review - area `components`

Components and facets, plugins and libraries, the kernel/library (api) boundary, commands and
tools, backends, configuration. Read-only review of the working tree at `bdba2710` (main).

## Scope read

**In full (source):**

- `caelumora-api/src/*`: all 19 files - `lib`, `actor`, `runtime`, `reader`, `component`,
  `command`, `library`, `error`, `model`, `image`, `decision`, `places`, `staging`, `terminal`,
  `workspace`, `transport`, `logging`; `cache.rs` and `guard.rs` up to their tests.
- `caelumora-kernel/src/component/{mod,context,container,registry}.rs` (registry and container to
  their test modules; tests skimmed for setup size), `component/testing.rs` (outline).
- `caelumora-kernel/src/{plugin,library,backend,error,scoped,behind}.rs` (to their tests),
  `kernel/builder.rs` (whole non-test part), `kernel/extension.rs`.
- `caelumora-kernel/src/command/mod.rs`, `help.rs` (first half), `agent/{mod,wakeup}.rs`,
  `participant/add.rs`, `workspace/run.rs`, `channel/{mod,list,describe,create,delete,join,
  leave}.rs`.
- `caelumora-domain/src/{component,command,type_map}.rs`, `tool/mod.rs` (non-test part).
- Callers: `caelumora-agents/src/tool/mod.rs` (Tool, ToolProvider, FixedTools, Admission,
  ToolExecutor), `command.rs`, `activity.rs` (trait), `situation.rs` / `turn/mod.rs` (struct and
  method outline), `actor/commands.rs`, `library.rs`; `caelumora-kernel/src/actor/user.rs`
  (`execute_command`, `request_command`), `channel/run.rs` (`admit_command`);
  `caelumora-notes/src/{plugin,library}.rs`; `caelumora-skills/src/component/{command,tool}.rs`
  (the `/skill` and `load_skill` pair); `caelumora-compaction/src/component/{command,activity}.rs`.

**Sampled / outlined only:** `caelumora-domain/src/config.rs` (struct outline, `BackendConfig`),
`prompt_catalogue.rs` (outline), `tool/call.rs` (outline); the other ~15 command files of
`command/{agent,channel,participant}` (I read 9 of 25 and grepped all for what they use of their
context); `caelumora-tui/src/commands/mod.rs` (trait only); `caelumora-kernel/src/procedure/mod.rs`
(trait only); docs CONFIGURATION.md not read, ARCHITECTURE.md read in its sections on crates,
plugins, backends, components and principles.

**Docs read:** COMPONENTS.md, PLUGINS.md, COMMANDS.md, CRATES.md in full; TOOLS.md sections up to
"Content a tool gives its model". **Issues opened:** 28, 269, 323 (cut 1), 324, 516 (tools,
extension pattern, what `ActorRuntime` keeps), 521, 525, 583, 584, 587, OPEN.md.

## Responsibilities inventory

One sentence each; **(+)** marks a type that needs an "and also" or whose methods fall into groups
over separate fields.

### caelumora-api

25 public traits, ~16 structs, ~14 enums, ~16 aliases, ~18 free fns, ~225 methods.

| Item | Responsibility |
|---|---|
| `Actor` **(+)** | A participant as its channel runs it - *and also* everything an agent has under way: tool sets, components, commands, turns per thread, cancelling, interrupting a call, retrying (10 of its methods are defaulted "none for a user, an approver", `actor.rs:67-145`). |
| `Answering` | The event context an actor speaks in, and building/sending envelopes in it. |
| `AgentFactory`/`agent_factory` | Builds an agent's actor from its runtime. |
| `ActorRuntime` **(+)** | The agent actor's interface to the kernel - 27 methods in 7 groups: who/where (9 getters), its stored state (3), attachments/content (4), reading (session, channel, reader_of, writer_of), deciding (admit_tool_call, rule_denying, may_publish, secrets, address_questions), building (build_components, prompts), committing (commit_staged). 14 parameters `initiator: ActorId` (`runtime.rs:116-290`). |
| `CallPermit` | What the kernel decides of a tool call. |
| `SessionReader`, `ChannelReader`, `ParticipantReader` | The parts of the kernel's views an agent's work reads. |
| `ViewError` | Why an edge of the views could not be followed. |
| `ComponentKind` **(+)** | A kind's declaration - name, params, provides, uses, needs, reads/writes, *and also* whether it reaches an endpoint, read from a param by name (`component.rs:285,341,409`). |
| `Params`/`NoParams` | Reading and checking a kind's or a backend's parameters. |
| `ComponentContext` | What a component is built with: declared services and declared facets of others. |
| `ComponentGraph` | The kernel's graph as the API sees it (all_of, one_of, built, components, asked). |
| `ComponentContainer` | What an owner holds of a built graph. |
| `BuiltComponent`/`ComponentImpl<T>` | A built component; one of its facets with id and fail policy. |
| `ComponentKinds`/`LibraryComponents` | The registration seam a library registers its kinds through. |
| `Face` | Reader or writer face of an extension. |
| `ComponentError` **(+)** | What building a component fails with - *and also* what making a backend fails with (`Backend`, `component.rs:81`). |
| `Command` | Gives a command's description. |
| `CommandProvider<C>` | The facet contributing commands of kind `C`. |
| `CommandSet<C>` | The commands of whoever runs them, found by line, none colliding. |
| `CommandError`, `check_arguments` | How a command fails; arity check. |
| `Library`, `LibraryBuilder` | A crate of the agent side, and what it registers with. |
| `LanguageModelClient`, `ModelProfileProvider`, `ImageModelClient`, `DecisionModelClient`, `ModelError` | Facets of the models the plugin `caelumora-model` offers. |
| `TerminalReader`/`Terminal`/`Shell`, `WorkspacePath`, `TerminalError`, `kill_on_drop`, `RUN_COMMAND`, `SHELL_PRESENTATION`, `run_description`, `command_state`, `MAX_OUTPUT_BYTES` **(+)** | The handle to a workspace's files and shell - *and also* the shared shape of a shell call that the workspace tool, `/workspace run` and the frontends read. |
| `WorkspaceReader`/`WorkspaceWriter`/`WorkspaceError` | The workspace's two faces for an agent's work. |
| `StorePlacesReader` | Where the program keeps a work's session/channel on the host. |
| `Committing<C>`, `CommitError` | A writer handed what a turn staged. |
| `EventSender`/`EventReceiver`/`TransportError` | How an actor hears and speaks. |
| `ContentError`, `AttachmentError`, `StorageGone`, `user_message_with`, `describe_chain`, `describe_request_error` | Errors the kernel answers a library in, and how they are told. |
| `ExpiringCache`, `EndOnDrop`, `envelope_span`/`agent_span` | Utilities: a TTL cache, a drop guard, log spans - no boundary role. |

### caelumora-kernel (my part)

| Item | Responsibility |
|---|---|
| `ComponentRegistry` **(+)** | Holds the kinds and singles with their origins - *and also* plans a configuration: resolves `ref` bundles (needs `EntityStore<ComponentBundle>`), merges `default`s, checks params, closure and credentials (needs `SecretManager`) (`registry.rs:110-123`). |
| `Graph` (container.rs) | Builds a planned configuration on demand, with defaults of singles. |
| `BuildContext` | In whose name and with which services a graph is built. |
| `Origin` | Who registered a kind or declared a single. |
| `Plugin` | A subject joined to the kernel: name, `backends`, `register` (3 methods, `plugin.rs:14`). |
| `ForLibrary` (library.rs) | The part of `KernelBuilder` a library registers with. |
| `KernelBuilder` **(+)** | Makes the kernel - *and also* hands trusted plugins 12 kernel internals, takes 5 kinds of contribution, binds per-work extensions and registers lifecycle participation (30 pub methods; groups below). |
| `Extensions` | What plugins bind to an agent's work, and what commits staged changes. |
| `Backends` | Factories of backends per service and type. |
| `NamedBackends<T>` | The backends a section names, by name. |
| `ScopeMember`/`ScopedKind`/`ScopedEntities`/`Unowned`/`ScopeHolders` | What lies in a scope goes with its holder. |
| `KeepsBehind`/`KeptBehind<T>` | What a plugin keeps behind an agent or a channel goes with it on purge. |
| `CommandExecutor` | Finds and runs the session's commands with Show/Execute checks. |
| `CommandContext` | What a channel command runs with: issuing `UserActor`, `ChannelLoop`, executor, thread. |
| `ChannelCommand` | A user command run on the channel. |
| `error::user_message`, `refusal` | The kernel's judge of what a person is told. |

### caelumora-domain (my part)

| Item | Responsibility |
|---|---|
| `ComponentConfig` / `ComponentDescriptor` / `ComponentBundle` | Components as written down; a stored bundle of them. |
| `CommandDescription` **(+)** | A command as users see it - *and also* `owners_only`, "meaningless for a command the session runs" (`command.rs:44-49`). |
| `CommandParameter`/`ParameterKind`, `CommandVisibility`, `CommandOutput`, `parse_input`, `default_commands` | A command's parameters, answer and input rule. |
| `ToolDescription`, `ToolParameters`, `ToolVisibility`, `ToolPresentation`, `ToolSet`, `ToolCall`, `ToolCallResult` | A tool as offered and its calls as recorded. |
| `TypeKey`/`ErasedArc`/`TypeMap` | Values by their type. |
| `BackendConfig` | A backend as configured: `type` (field `kind`) and params. |

### caelumora-agents (callers)

| Item | Responsibility |
|---|---|
| `Tool` | An operation the model may call, carried out in the agent's `Turn`. |
| `ToolProvider`/`FixedTools` | The facet giving tools, as a set (description, offered, destination). |
| `ToolExecutor` | Admits and runs an agent's calls, asking the kernel what is the kernel's. |
| `AgentCommand` | A command a user asks an agent for, carried out in the agent's `Turn`. |
| `ActivityProvider` | Something the agent carries out in its `Turn` of its own accord when due. |
| `Situation`/`Turn` | The work under way, to read / to act; both curry `initiator` and `classification` over `ActorRuntime`. |

## Families and duplications

1. **Operations carried out in an agent's `Turn`, split by who triggers them.**
   `Tool::execute(params, answers, &mut Turn)` (`caelumora-agents/src/tool/mod.rs:590`), the model;
   `AgentCommand::execute(args, &mut Turn)` (`command.rs:17`), a user;
   `ActivityProvider::carry_out(&mut Turn)` (`activity.rs:20`), the agent when `is_due`. Pairs that
   do the same thing twice: `LoadSkillTool` (`caelumora-skills/src/component/tool.rs:281`) and
   `SkillCommand` (`command.rs:88`); `ListSkillsTool` (`tool.rs:252`) and `SkillsCommand`
   (`command.rs:145`); `StartSubagentTool` (`caelumora-subagents/src/component/tool.rs:149`) and
   `SubagentCommand` (`command.rs:121`); compaction's activity and `/compact`, both calling
   `CompactionComponent::compact` (`caelumora-compaction/src/component/mod.rs:101`); the
   workspace's `run_command` tool and `/workspace run` (`caelumora-kernel/src/command/workspace/
   run.rs`), which records a `ToolCall` of `run_command`. 52 tools, 7 agent commands, 3 activities.
2. **Two parallel models of "an operation an actor may invoke"** - born on the same day (issues
   583 and 584): `ToolDescription` / `CommandDescription`; `ToolParameters` (JSON-Schema-like) /
   `CommandParameter` + `ParameterKind`; `ToolVisibility` / `CommandVisibility`; `ToolOutput` →
   `ToolCallResult` / `CommandOutput`; `ToolError` / `CommandError` / `ActivityError`
   (`CommandError::PermissionDenied` of 596 mirrors `ToolError::PermissionDenied`);
   `ToolProviders` / `CommandSet`; `ToolExecutor` / `CommandExecutor` / the channel door's
   `admit_command`; `ToolCallState` / the command turn (`begin_command_turn`,
   `caelumora-domain/src/agent/channel_state.rs:764`). Five policy actions for invoking:
   `ShowCommand`, `ExecuteCommand`, `ShowAgentCommand`, `ExecuteAgentCommand`, `CallTool`
   (`caelumora-security/src/action.rs:131-243`).
3. **Registries with "registered once" - three behaviours.** Deferred error:
   `ComponentRegistry::add` / `single_of` (`registry.rs:297,325`, `registered_twice`).
   Immediate `bail!`: `KernelBuilder::offer` (`builder.rs:552`), `Extensions::insert`/`commits`
   (`extension.rs:69,89,92`), `Sections::claim_value` (`builder.rs:163`), `seed_section`
   (`builder.rs:651`), `AgentKinds::register` (`actor/kinds.rs:55`). **Silent replace:**
   `Backends::register` - "in place of one registered before" (`backend.rs:158-174`), the only
   registry left out of issue 521's rule.
4. **Kind registries** "name → factory with Params": `ComponentRegistry`, `Backends`,
   `AgentKinds`.
   Backends already share `Params`/`NoParams` with components and fail with
   `ComponentError::Backend`.
5. **Four `Backends::make_*`** (`backend.rs:183,206,227,248`): named map, chain, vaults, one -
   differing only in the shape of the configuration they walk.
6. **"Remove what goes with a purged entity"** twice: `ScopeMember::remove_behind`
   (`scoped.rs:131`) and `KeptBehind::remove_behind` (`behind.rs:33`).
7. **`(initiator, classification)` passed into 12 `ActorRuntime` methods** and curried again by
   `Situation` and `Turn` (`situation.rs:34`, `turn/mod.rs:71`).
8. **Agent-only methods on `Actor`** with empty defaults (10, list above).
9. **Four dependency declarations on `ComponentKind`** (`uses`, `needs`, `reads`, `writes`,
   `component.rs:376-403`) - one concept "a dependency by type", differing by where it is resolved
   (kernel service / container facet / per-work reader / per-work writer).
10. **`register`/`register_async`/`single`** on both `ComponentRegistry` and `LibraryComponents` -
    deliberate (the trust seam), not a finding.
11. **Error judges** in three crates (`caelumora_api::error::judged`, `caelumora_kernel::error::
    judged`, `caelumora_agents::error::user_message`) - deliberate, see rejected ideas.

## Glossary (concept names; `~` suspected overlap, `!` collision)

| Name | Meaning here | Overlap |
|---|---|---|
| component, component kind, `ComponentDescriptor` (a.k.a. "entry", "node" in code), `ComponentConfig` (field `component_nodes`) | a configured part of an owner | `!` "…Config" is the configuration file's by COMPONENTS.md's own rule, yet `ComponentConfig` is a personality's list |
| facet | trait a component serves | `~` "face" (extension) |
| single, default (of a single), `default` kind, `ref` kind, bundle | | |
| service (`Services` TypeMap) | kernel/plugin/library singleton by type | `!` "system service" (skills, artifacts …) |
| extension, face, reader, writer, binding, `Committing`, `StagedChange` | per-work faces of a system service | `!` "reader" also = `SessionReader` (view subset) and `TerminalReader` (file handle) |
| plugin, library, origin (`Origin`) | | `!` `Origin` also `ThreadOrigin`, vault `origins` (URLs) |
| backend, `NamedBackends`, `BackendConfig` (`type`) | process-wide implementation of a service | `~` component kind (`kind` + `params`); `!` "…Provider" for backends (`TerminalProvider`, `SecretProvider`, `UserProvider`, `LanguageModelProvider`) vs facets (`ToolProvider` …), AGENTS.md says "…Provider for a facet" |
| `Terminal`, `TerminalReader`, `TerminalProvider` | workspace file handle / storage | `!` the terminal frontend (`caelumora-tui`, `TerminalCommand`) |
| command (user), command group, short form/alias, `CommandSet` | | `!` shell command (`RUN_COMMAND = "run_command"`, `CommandState`, `CommandReaper`, `kill_command`); `/workspace run` runs a command |
| tool, tool set, `ToolProviders`, presentation | | `~` command (family 2) |
| activity | | `~` tool, agent command (family 1) |
| kind | component kind, `EntityKind`, `PersonalityKind` (= agent kind), `StagedChange::KIND`, `ParameterKind`, backend type in field `kind` | `!` |
| actor runtime / `AgentRuntime` / `ParticipantRuntime` / `ChannelRuntime` | | |
| work, `Work`, situation, turn | | `~` `ActorRuntime`'s `(initiator, classification)` |
| executor (`ToolExecutor`, `CommandExecutor`, `ProcedureExecutor`) | | |
| `Acting` | handle building a context per call | given to one plugin component as a service |

## Change-history analysis

`caelumora-api` was created by `54545c86` (2026-11-01); 58 commits touch it since (4 weeks).
Per file since then (`git log` without `--follow`): `runtime.rs` 12, `reader.rs` 11, `actor.rs`
10, `command.rs` 10, `component.rs` 9, `terminal.rs` 8, `library.rs` 5, `model.rs`/`error.rs`/
`workspace.rs` few, `staging`/`places`/`image`/`guard`/`decision` 1 each (created). Methods
added/removed on `ActorRuntime` and `Actor` since creation (`git diff 54545c86 HEAD`):
`+threads`, `+origin_of`, `cancel()` → `cancel(thread) -> bool`, `turn_under_way()` →
`turn_under_way(thread)`, `+answering_in`, `+takes_part_in_several_threads`, `+commit_staged`
(replacing `agent_state`, `reserve_memory_id`, `apply_agent_state`), `create_media` →
`create_content`, `+can_keep_content`, `-may_copy_information`, `-may_reclassify`,
`-announce_channel_state_changed`.

| Cause | Commits (examples) | Single caller? |
|---|---|---|
| New feature needed a method/parameter | 602 ×6 (threads on `Actor`/`ActorRuntime`), 611 (`cancel -> bool`), 553 (`can_keep_content`), 577 (`places.rs`), 587 ×4 (shell-call shape in `terminal.rs`), 551 (`decision.rs`), 525 (`image.rs`), 596 (`CommandError::PermissionDenied`) | `can_keep_content`: web_fetch only; `copy_attachment`: attachment tool only; `transcript_message`: external agent only; `admit_tool_call`/`rule_denying`/`address_questions`: `ToolExecutor` only; `load_attachments`: turn context only |
| Ownership moved | 518 (memory out of the runtime → `commit_staged`), 607 (notes out; `AgentMember` → `KeptBehind<T>`, `7a63bdcc`), 520 (models a plugin), 517 (stores, security crates) | - |
| Security tightened | 549 (copy names the attachment), 310 step 4 (`reaches`), 521 (once-only), 516 | - |
| Rename / type | 522, 525, 583 (`Command` → `CommandDescription`), 584 (`Tool` → `ToolDescription`), 592 (ids) | - |

`kernel/builder.rs`: 228 commits with `--follow`; its recent growth is plugin-driven (518
`keeps_behind`/`commits`, 516 `extend_readers`/`extend_writers`, 577 places, 607 `KeptBehind<T>`).
`component/registry.rs`: changes since 515 are new declarations (`params` 515, `reads`/`writes`
516, origins 521, `reaches` 310) - the kind grows a flag per concern.

**What a better generalization would have avoided:** 583 and 584 were two refactorings of the same
shape done in parallel, and 596's refusal variant was added to `CommandError` beside the existing
`ToolError` one - one operation model (findings 1, 2) would have been one change. The six thread
changes of 602 and 611 widened `Actor` for every actor kind although only agents implement them
(finding 5). 607 step 3 generalised `AgentMember` into `KeptBehind<T>` reactively, beside
`ScopeMember` which already had `remove_behind` (finding 10). The `ActorRuntime` changes are mostly
legitimate new kernel decisions; a work-scoped runtime (finding 4) would not have prevented them,
but each would have changed one narrower trait without the `initiator, classification` pair.

## Findings (ranked)

### 1. Tools, agent commands and activities are one concept: an operation in an agent's turn

**Where:** `caelumora-agents/src/tool/mod.rs:590` (`Tool`), `caelumora-agents/src/command.rs:17`
(`AgentCommand`), `caelumora-agents/src/activity.rs:20` (`ActivityProvider`),
`caelumora-agents/src/actor/commands.rs` (the command turn), `caelumora-kernel/src/channel/
run.rs:832-860` (`admit_command`), `caelumora-kernel/src/actor/user.rs:730-870`
(`execute_command`, `request_command`).

**What is wrong:** all three are "do X in this agent's turn", given the same `&mut Turn`, differing
only in who triggers them - the model, a user, or the agent when due. The same operation is written
twice where both a person and the model should trigger it (family 1: `/skill`↔`load_skill`,
`/skills`↔`list_skills`, `/subagent`↔`start_subagent`, `/compact`↔compaction's activity), with
two error translations each (PLUGINS.md: the skills component translates `SkillError` into
`ToolError`, `CommandError`, `CompactionError`, `ContextError`). The command turn is a second
mechanism beside a tool call: its own turn kind (`begin_command_turn`), its own events
(`CommandStarted`/`Executed`/`Failed`), its own admission (`ShowAgentCommand`/
`ExecuteAgentCommand` at the door) - and its answer is **not classified or withheld** as a tool's
result is (COMMANDS.md:319, "Nothing withholds its answer as a tool's result is withheld"), so the
safety of `/memory` or `/private-notes` rests on each command reading only through readers.

**Proposal:** one trait for operations in a turn (keep the name `Tool`, or rename to `Operation`
once, everywhere). `ToolDescription` gains who it is offered to (`model`, `users` - typed as
`/name @agent args` -, both) and optional short forms. A user's request becomes a `ToolCall` made
in the request's context, whose initiator is the issuer (the precedent is issue 587: "a person's
call is described as an agent's" - `/workspace run` already records a `ToolCall`), run by the
`ToolExecutor` with the same classification/withholding of its result, rendered as text for the
person. An activity becomes a trigger (`is_due`) that invokes one of the component's tools,
not a second way of carrying something out. The policy asks one action of invoking an operation,
with the invoker (person or the agent's own model) in the context - `owners_only` becomes "may be
invoked by a person who answers for the agent".

**Replaces:** `AgentCommand`, `CommandProvider<dyn AgentCommand>`, `ActivityProvider::carry_out`,
`ActivityError`, the command turn kind and its three events, `ShowAgentCommand`/
`ExecuteAgentCommand` (folded with `CallTool`), the duplicate tool/command pairs (≥4) and their
double error translations.

**Cost:** 7 agent commands and 3 activities rewritten; `ToolExecutor` gains the person-initiated
path (no approval asked when the invoker answers for the agent - to be decided); `/help` and the
completion read `ToolDescription`s offered to users; stored history entries `CommandExecuted` of
agent commands become tool calls (stored data break, allowed); web UI and wire types change.
Mostly inside `caelumora-agents` and the plugins' library sides; the kernel's door admission
simplifies.

**Conflicts with recorded decisions:** issue 28 (`28-user-commands.md:71`): "Commands are for
users, tools for agents" - but its first reason, "No `TurnContext`", does not hold for agent
commands, which run in a turn since issue 269; issue 269 chose a separate facet because the
channel's `CommandProvider` was given the session, not because of tools; issue 583
(`583-...md:55`) left "commands and tools stay different, with the reason named" open, and no
reason was recorded. **Confidence:** high on the diagnosis, medium on the exact shape (approval
semantics of a person's call need a decision).

### 2. One description of an invocable operation for tools and commands

**Where:** `caelumora-domain/src/tool/mod.rs:23,316,423` vs `caelumora-domain/src/command.rs:32,
160,178,247,256`; `caelumora-api/src/command.rs:18,97` vs `caelumora-agents/src/tool/mod.rs:68`,
`tool/providers.rs`.

**What is wrong:** family 2 - seven pairs of near-identical types. The differences are surface
syntax (a line with positional/keyword arguments vs a JSON object) and audience (a person vs a
model), not concept. `ToolParameters::String` already carries a hint the model is not told of
(`language`, `tool/mod.rs:36`); `ParameterKind` is the same kind of hint. `CommandDescription.
owners_only` is meaningful for one of the three command kinds only.

**Proposal:** one description - name, short forms, description, typed parameters (the
`ToolParameters` tree with an optional `kind` hint beside `language`, the order and keyword of
each parameter for the line form), policy flags (approval, visibility, owners). A generic parser
turns a command line into the argument object by the parameters (generalising
`check_arguments`); `/help`, completion and the model's tool list are written from the same data.
One `…Set` finds by name and refuses collisions (`CommandSet` and `ToolProviders` today).

**Replaces:** `CommandDescription`, `CommandParameter`, `ParameterKind` as a separate enum,
`CommandVisibility` (≈ `ToolVisibility` with the result for the issuer alone), `CommandSet` vs
`ToolProviders`' duplicate check. **Cost:** medium-large (23 channel commands, 13 terminal
commands, 7 agent commands describe themselves anew; the REST wire and the web UI's `usageOf`).
Can be done without finding 1 or 3, and makes both cheaper. **Confidence:** medium-high.

### 3. Channel commands could be offered to agents; the blocker is narrower than issue 28 says

**Where:** `caelumora-kernel/src/command/mod.rs:75-84`
(`CommandContext { issuer: &UserActor, … }`), `:205` (`ChannelCommand`).

**What is wrong:** the context names `UserActor`, and "only `UserActor` issues commands"
(COMMANDS.md) - the one place where users and agents are not interchangeable by design. But what
the 23 channel commands use of the issuer is actor-neutral: `security_context()` 19×, `id()` 3×,
`request_response` (`/participant nudge`), `send_call` (`/workspace run`) - each "acts in its own
name", which an agent's actor does too. What they use of the channel are operations already
checked by the passed context (`wakeup`, `cancel`, `update_name`, procedures `Create`, `Delete`,
`TakeIn`, `LetGo`). The real blockers: (a) the trust boundary - an agent's tools run on the library
side, channel commands are kernel code, so an agent needs a kernel entry to invoke one (as users
send `CommandRequested`, an agent would send a request to its channel, or `ActorRuntime` gets one
generic `invoke`); (b) a command's text reads the channel and session and would have to be
classified before it reaches a model (finding 2's result model provides this); (c) a model
invoking `/channel delete` must go through approval (machinery exists); (d) issue 28's decision.

**Proposal:** direction, after 1 and 2: `CommandContext.issuer` becomes the acting participant
(id, security context, sender in its own name); the kernel offers the session's channel commands
to an agent as a tool set through one extension (a writer bound per work, as the workspace's), so
the kernel keeps running them. Tools whose effect is kernel-side can conversely be offered to
people (`/workspace run` is the first). Channel commands are thin text front-ends over the
kernel's procedures (as the REST handlers are), which is why they port well.

**Cost:** large; touches `UserActor`, the channel's admission, approvals, policy actions.
**Conflicts:** issue 28 (decision quoted above; its "would re-open every question about approvals
that tools already answer" is the argument *for* routing them through the tool executor).
**Confidence:** medium on feasibility, low on priority.

### 4. `ActorRuntime` hides the concept "the work": a work-scoped runtime

**Where:** `caelumora-api/src/runtime.rs:54-296` - `initiator: ActorId` at lines 116, 143, 153,
169, 184, 196, 203, 217, 225, 233, 256, 265, 279, 290, most with `classification` beside it;
`caelumora-agents/src/situation.rs:34`, `turn/mod.rs:71`; `caelumora-kernel/src/kernel/agent.rs`
(16 occurrences).

**What is wrong:** 27 methods in 7 groups over different concerns (inventory); 12 of them take the
same pair that names one piece of work, which the agent side curries back into `Situation`/`Turn`.
`caelumora_domain::work::Work` exists and is what `Situation` holds. Several methods have exactly
one caller (history table).

**Proposal:** `ActorRuntime` keeps identity, threads, state store, `build_components`, `prompts`;
`fn work(&self, work: &Work) -> Arc<dyn WorkRuntime>` (or the pair, once) returns the per-work
interface: `session`, `channel`, `reader_of`/`writer_of`, content (`load_attachments`,
`create_content`, `can_keep_content`, `copy_attachment`), decisions (`admit_tool_call`,
`rule_denying`, `may_publish`, `secrets`, `address_questions`), `commit_staged`. `Situation` and
`Turn` hold it instead of re-passing the pair.

**Replaces:** 12 repeated parameter pairs on both sides of the boundary; one trait of 27 methods
by two of ~10 and ~15, each describable in one sentence. **Cost:** medium (kernel `AgentRuntime`,
agents' `Situation`/`Turn`/external actor, the security suites). **Conflicts:** none - consistent
with 516's own grouping ("What `ActorRuntime` keeps"). **Confidence:** high.

### 5. `Actor` mixes the participant with what an agent has under way

**Where:** `caelumora-api/src/actor.rs:46-178`; defaulted methods at 67, 79, 86, 94, 106, 112, 122,
129, 135, 145.

**What is wrong:** ten methods are an agent's (tool sets, components, commands, turns per thread,
cancel, interrupt a call, retry) with "none for a user, an approver" defaults; 6 of the 10 commits
to `actor.rs` since the API exists changed them (`2683001d`, `c42fa550`, `a1e62a0a` of 602 -
`turn_under_way` changed shape twice in a row -, `a967fcf7` of 595, `2c4c7440` of 611, `f5dc9196`
of 583), and of the kernel's actors only the delegate implements one of them (`heard`,
`actor/delegate.rs:339`) - `heard` belongs to the core. Meanwhile a user's long-running
operation - a `/workspace run` - is ended by the terminal locally (COMMANDS.md, Ctrl-C), not by the
`cancel` that ends an agent's turns.

**Proposal:** keep `Actor` to what every participant is (id, name, describe, event filter, run,
heard, state, wakeup, stop, leave) and give what is under way its own facet (`fn work(&self) ->
Option<&dyn Working>`: tool sets, components, operations, turns per thread, cancel, interrupt,
retry). Generalised that way, a person's running call could be "work under way" too and be
cancelled the same way - users and agents alike.

**Cost:** medium (channel code that asks actors; scripted agents in tests). **Conflicts:** none
found. **Confidence:** medium (overlaps the channels/actors area).

### 6. One rule for "registered once", and `Backends` breaks it

**Where:** family 3; `caelumora-kernel/src/backend.rs:158-174`.

**What is wrong:** seven registries implement "a second registration is refused" separately, with
three behaviours; `Backends::register` silently replaces an earlier factory - a plugin can replace
the kernel's `local` storage or `memory` store by registering the same type, against issue 521's
reasoning (order of registration must not decide what a program is built of). Four `make_*`
methods differ only by the configuration shape (family 5).

**Proposal:** one small generic `Registrations<K, V>` (insert once, keep the `Origin`, an error
naming both registrants) used by components, singles, services, extensions, committers, sections,
seed sections, agent kinds and backends; `Backends::register` refuses a second factory. One
`Backends::make` over `(name, &BackendConfig)` pairs; the callers build the pairs.

**Replaces:** 7 hand-written duplicate checks, 4 make methods. **Cost:** low. **Conflicts:**
extends 521 to backends. **Confidence:** high (the inconsistency is in the code); medium that the
generic type pays for itself.

### 7. `ComponentRegistry` is a registry and a planner

**Where:** `caelumora-kernel/src/component/registry.rs:110-123` (fields), `:501`
(`require_acceptable`), `:522` (`plan`), `:626` (`require_usable`), `:729` (`resolve`).

**What is wrong:** two groups of methods over disjoint fields - registration (`kinds`, `singles`,
`origin`, `registered_twice`, `defaults`) and planning a configuration (`bundles`, `secrets`, plus
`plan`, `resolve`, `on_default`, `require_params`/`asked`/`usable`, `closure`, `kind_of`). Every
test that builds a registry has to make an `EntityStore<ComponentBundle>` and a `SecretManager`
(`component/context.rs` tests, `component/testing.rs:31`) though it only registers kinds.

**Proposal:** `ComponentRegistry` (kinds, singles, defaults; read-only once built) and a planner
holding the registry, the bundles' store and the secrets, which plans, checks and builds
(`require_acceptable`, `build`, `build_with_defaults`, `kind_of`).

**Cost:** low-medium, kernel-internal (callers of `build`/`require_acceptable` move to the
planner). **Conflicts:** none. **Confidence:** medium-high.

### 8. `ComponentKind::reaches` is a hook for one concern, read by a parameter's name

**Where:** `caelumora-api/src/component.rs:285` (`Reached`), `:341` (`endpoint_of`), `:409`
(`reaches`); registry `require_usable` (`registry.rs:626`).

**What is wrong:** whether a kind's credential may be used is found by declaring a flag and then
reading a parameter that must be called `endpoint`. A kind with two endpoints, or one nested
elsewhere, cannot say so; the knowledge of the params' shape is duplicated between the kind's
`…Params` struct and `Reached`.

**Proposal:** `Params::endpoints(&self) -> Vec<&RemoteEndpoint>` (default none), next to the
existing `Params::check`; the registry reads the declared params struct (it already does for
`check`) and asks it. **Replaces:** `reaches`, `Reached`, `endpoint_of`, the name convention.
**Cost:** low (`ComponentKind` stores a second fn pointer). **Conflicts:** none with 310's
intent. **Confidence:** medium.

### 9. The kernel's API crate is three things

**Where:** `caelumora-api/src/lib.rs`; `model.rs`, `image.rs`, `decision.rs`; `cache.rs`,
`guard.rs`, `logging.rs`, `error.rs::describe_request_error` (pulls `reqwest` into the API).

**What is wrong:** besides the trust-boundary interface it holds (a) the facets of a plugin's
service - the models of `caelumora-model` ("A model is no part of the kernel", issue 520) - while
skills, notes, memory and artifacts put their faces in their own crate's `api` feature; (b)
utilities with no boundary role. 58 commits in four weeks, most caused by one feature each.

**Proposal:** the model facets follow the plugin-and-library pattern (`caelumora-model` with an
`api` feature that the agents link), so the models' changes stop touching the kernel's API;
utilities into a small support crate (or the agents, their main user). The API then holds what the
kernel implements and a library is given, and nothing else. **Cost:** low-medium (imports).
**Conflicts:** 520 step 1 decided "the model's facet in the API". **Confidence:** medium; value
modest.

### 10. "What goes with an entity" is two concepts with the same method

**Where:** `caelumora-kernel/src/scoped.rs:115-134` (`ScopeMember`), `caelumora-kernel/src/
behind.rs:13-34` (`KeepsBehind`, `KeptBehind<T>`); `KernelBuilder::scope_member`/`keeps_behind`
(`builder.rs:611,617`).

**What is wrong:** both register a plugin's participation in another entity's lifecycle; both
remove "what lies behind" on purge (`remove_behind` in both). `ScopeMember` additionally deletes
and restores with its holder. `KeptBehind<T>` came from generalising `AgentMember` for one caller
(notes needing channels, commit `7a63bdcc`).

**Proposal:** one concept "a dependent of entity kind `H`" with purge (always) and delete/restore
(where it lies in the holder's scope); the holders are the scope holders, agents and channels.
`KernelBuilder` gets one hook instead of two. **Cost:** medium (lifecycle code is subtle;
issue 593's procedures call it). **Conflicts:** none found. **Confidence:** medium-low - the
delete/restore part may justify two shapes; worth a closer look by the storage reviewer.

### 11. The plugin "hook list" is `KernelBuilder`, not `Plugin`

**Where:** `caelumora-kernel/src/plugin.rs:14` (3 methods), `kernel/builder.rs:192-680`.

**What it is:** `Plugin` is general (Bevy-style `register(&mut builder)`). The growing list is
`KernelBuilder`'s 30 public methods, in five groups: trusted access to kernel internals (12:
`entity_store(s)`, `scope_holders`, `event_bus`, `policies`, `access_policy`, `confidentiality`,
`secret_manager`, `controller_manager`, `content_storages`, `service`, `make_named`);
contributions (`components`, `prompts`, `provide`, `config`, `seed_section`); per-work extensions
(`extend_readers`, `extend_writers`, `commits`); lifecycle (`scope_member`, `keeps_behind`);
composition (`new`, `from_config`, `plugin`, `library`, `build`). Each group is coherent; the
growth is real but mostly earned. Findings 6 and 10 remove three hooks' worth of special handling;
the getters could be one `services()`-style access if the managers were registered as services
(they partly are). **Confidence:** this is an assessment, not a refactoring proposal.

### 12. Naming collisions

**Where:** glossary `!` rows.

**Proposals** (each a rename across code and docs, leaving `issues/` alone): `Terminal`/
`TerminalReader`/`TerminalProvider` → `WorkspaceFiles`/`WorkspaceFilesReader`/
`WorkspaceStorage` (the terminal is the frontend); the workspace's "command" → "shell command"
or `Process` in type names (`CommandState`, `CommandReaper`, `RUN_COMMAND`'s constant name), so
"command" means a user command; backends' `…Provider` → `…Backend` (`SecretBackend`,
`UserBackend`, `LanguageModelBackend`), so `…Provider` means a facet as AGENTS.md says;
`ComponentConfig.component_nodes` → `Components.descriptors` (serde-transparent, no stored-data
change); `BackendConfig.kind` written `type` vs a component's `kind` - one word. **Cost:** low
per rename, wide. **Confidence:** medium-high on the first three.

### 13. Things without a user

- **Component tags** (`caelumora-domain/src/component.rs:33`, `ComponentContainer::get_all(tag)`
  at `caelumora-api/src/component.rs:700`): every caller passes `None`; COMPONENTS.md:312 "nothing
  reads them yet". No recorded decision found - delete (stored descriptors keep a field serde
  ignores, or `deny_unknown_fields` decides).
- **`LibraryBuilder::section`/`provide_erased`** (`caelumora-api/src/library.rs:63,71`): no user
  since issue 525, kept "by the maintainer's decision" (`525-...md:119`, PLUGINS.md:167) - flagged
  only, as a conflict with "Nothing without a user".

## Rejected ideas / justified specialisations

- **Backends as components** (issue 324, option C): justified. A backend is made once per process,
  in an order (vaults → stores → storages and user providers) before any container exists; a
  component is built per owner in its name. I propose only sharing the vocabulary (finding 6, and
  moving `Params`/`ComponentError::Backend` out of "component" naming), not merging. A process-wide
  container for the kernel's services was considered and left as an open question.
- **The executors are not components** (issues 127, 280): justified - what is checked must never be
  a personality's choice. Unifying operations (finding 1) keeps one executor, not a pluggable one.
- **Reader/writer split of extensions:** justified - the compiler keeps a prompt part from writing;
  the symmetric `extend_readers`/`extend_writers` pair is the price of that guarantee.
- **Plugin vs library:** justified by the trust boundary (516). Letting a `Plugin` carry its library
  was rejected: the library side must build without the kernel, which the pre-commit hook checks.
- **`ChannelCommand` vs operations in a turn:** the run context differs (channel and session vs an
  agent's turn) - issue 28's "No `TurnContext`" holds here. Findings 2 and 3 unify the description
  and the issuer, not the context.
- **Three model clients** (`LanguageModelClient`, `ImageModelClient`, `DecisionModelClient`):
  justified - different inputs and outputs; they already share `ModelError` and the initiator rule.
- **Error judges in three crates:** justified as PLUGINS.md argues (`&dyn Error` cannot be asked for
  a trait; a registry of downcasts would be worse).
- **`uses`/`needs`/`reads`/`writes` as four builder methods:** kept - each names who resolves the
  dependency and so who decides; at most their storage in `ComponentKind` could be one list.
- **`CommandProvider<C>`, `Sections`, `TypeMap`/`ErasedArc`:** already the generic form; good
  examples of the pattern.

## Open questions

1. Should the agent's model be a per-work extension rather than a component that keeps `Acting` -
   the one exception to "no component is given an identity" (COMPONENTS.md:328,
   `component/context.rs:32`)?
2. For finding 1: is a person's call of an agent's operation approved by being made by someone who
   answers for the agent, or does it go through the approver like a model's call?
3. Should channel commands, REST handlers and kernel-side agent tools all map onto one catalogue of
   kernel operations (procedures with descriptions), so that "what an actor may invoke" exists once
   in the kernel and each frontend - line, HTTP, model - only maps it?
4. Is the `owners_only` distinction a property of the operation or of the policy (finding 1 assumes
   the policy decides it with the invoker in the context)?
