# 720 — The agents' logic cut by its kinds of agent

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** `caelumora-agents` holds both kinds of agent in one crate: what every agent has in a channel - its body, intake, shell, state there and the facets of its prompt and messages - beside the machinery that only an agent run here uses - its machine, turn, tools and model calls - and what only an external agent uses, so that the crate is described only with "and also", and its name is wanted for the platform's agents.

## The problem

`caelumora-agents` is what an agent does in a channel (issue
[370](370-agent-logic-in-a-crate-of-its-own.md)), some 38,600 lines with their tests. By what its
modules use of each other, it holds three parts:

- What both kinds share, some 7,400 lines: the body (`actor/body.rs`), the intake, the shell every
  machine runs on, the threads, the control from outside (`agent_control`), the telling, an agent's
  part of a channel (`agent_channel`), the situation, and the facets of the message stages
  (`message`) and of the prompt (`ContextProvider`, `PromptProvider`).
- What only an agent run here uses (`PersonalityKind::Internal`), some 17,000 lines: its actor and
  machine, `doing`, `model_call`, the turn, the tools with their executor, the activities, the
  built-in components and most prompt components.
- What only an external agent uses (`PersonalityKind::External`), some 3,500 lines: its actor and
  machine, the facet `external` and the component `external_context`.

Beside them lie some 9,400 lines of tests in a running channel and the world of the tests
(`testing`), which other crates use too. One library (`AgentsLibrary`) registers both kinds.

The shared part reaches into the internal one: the body finds the turn under way in a thread
(`TurnUnderWay`), the shell carries out `turn::StagedCommit` and breaks calls off with
`tool::Interruption`, and the external agent's machine uses `Interruption` and `actor::waiting`.

## Why it matters

A crate described by its parts, each with "and also", has no one owner of its concern. A program
that runs no external agent links its machinery, and a plugin that serves only an external agent
(`caelumora-a2a`) links the turn and the tools. The kinds of agent are already an extension point
(`AgentKinds`, registered by a library), which becomes the kinds of actors in the design of epic
692 (section 8): each kind may be a crate of its own, as each model is (`caelumora-model-ollama`).

The design renames the crate `caelumora-cognition`, so that `caelumora-agents` names the platform's
agents (issue 370's history, design section 8). The name fits neither the body nor the tools nor
the state, and a rename followed by a cut changes every import twice.

## Considerations

- The names follow the crates that name the genus first, then the specialisation
  (`caelumora-model-ollama`, `caelumora-store-json`): `caelumora-agent-internal` and
  `caelumora-agent-external`, after `PersonalityKind`. The shared part's name is open:
  `caelumora-agent` names the genus as `caelumora-model` and `caelumora-store` do, but differs from
  the platform's agents (`caelumora-agents`) by one letter; a specialisation of its own
  (`caelumora-agent-body`) does not.
- "Internal" also names the internal actors of a channel (the approver, the delegates); as the name
  of a kind of agent it is the domain's (`PersonalityKind::Internal`).
- The cut replaces the rename: once the crate is cut, `caelumora-agents` is free for the agents'
  step of [696](696-the-subjects-into-crates-of-their-own.md).
- Before the cut, a refactoring without behaviour changes takes from the shared part what it knows
  of the internal one, or moves to it what both use (`Interruption`, `Waiting`).
- An agent's part of a channel holds its turns, as the domain stores them (`AgentChannelState`);
  whether they are the shared part's or the internal kind's is the plan's question.
- Each crate registers what it holds: the kinds of agent, the kinds of components and the texts.
  The plugins of tools then link the internal kind, which serves tools; `caelumora-a2a` the
  external one.

## Done when

- `caelumora-agents` no longer exists as the agent side's runtime; what it held lies in the shared
  crate and the two crates of the kinds of agent, each described in one sentence.
- The shared crate knows neither kind; each kind is registered by its crate.
- ARCHITECTURE.md, CRATES.md and the documents that name the crate say where each part lies.

## History

- **2026-12-23** — Opened as a step of epic [692](692-epic-a-service-architecture.md) before the
  agents' step of [696](696-the-subjects-into-crates-of-their-own.md), in place of renaming the
  agent side's runtime `caelumora-cognition`.
- **2026-12-23** — The maintainer accepted the plan:
  - The shared crate is `caelumora-agent-body`, with the facets of the prompt and the message
    stages.
  - What the kinds use of it is public, as the interface by which a crate builds a kind of agent:
    interfaces are public, and reach is limited by who holds an instance, here the actor alone.
  - The shared world of the tests lies in `caelumora-agent-body`, the world with both kinds in
    `caelumora-agent-internal`.
  - A refactoring without behaviour changes comes first.
- **2026-12-23** — The shared part knows neither kind. The refactoring found more than the
  problem names. The shared part also reached the internal kind through the body's beginning of a
  person's call (`begin_call`), through what an agent run here publishes (`Published::of`) and
  through the judgement of errors. `Waiting` is the shared part's, not the internal kind's.
- **2026-12-23** — Decided with the maintainer: a kind of agent is registered with the defaults its
  components are built on (`LibraryBuilder::register_agent_kind`, `AgentKinds::defaults`), so that
  the shared part declares the `ContextProvider` without a default and each kind gives its own:
  `turn_context` for an agent run here, `external_context` for an external one. This replaces what
  issue 214 decided, an external agent's default given by its actor alone. The configuration now
  comes before a container's own defaults, since the operator writes it: a `ContextProvider` in
  `component_defaults` is every agent's, an external one's too, and the exception for external
  personalities is gone. A default per kind in the configuration was weighed and left for later.
- **2026-12-23** — Decided with the maintainer: building is done before what is built is used, and
  while it is used only a factory builds anew. The runtime is what an actor runs with, so building
  its components is no step of it: `ActorRuntime::build_components` is gone. The kinds of agent
  stay a registry, filled as the kernel is built (`AgentKinds`); the `AgentBuilder`, made once the
  kernel is built, holds the `ComponentBuilder` and the services and builds an agent's components
  in its name before its actor, handing both to the kind's factory (`AgentFactory`). The tests
  that build a personality as its actor does build through it; `AgentKinds::defaults` is gone
  again. The kinds' stand-ins in the kernel's tests register no facets, and stay so.
- **2026-12-23** — Step 2a: the agents are three libraries in the one crate, `AgentBodyLibrary`
  (`agent_body`), `InternalAgentLibrary` (`agent_internal`) and `ExternalAgentLibrary`
  (`agent_external`), each registering what it holds. The texts are two namespaces, `agent_body`
  for the prompt parts any agent is given and `agent_internal` for the rest; a variant's
  `agents.yaml` now keeps the kernel from starting. A prototype of the cut into three crates showed
  that the internal kind need not link the external one, not even for tests: a test of both kinds
  registers `ExternalAgentLibrary` itself. The tests of the internal kind and of the libraries of
  tools register both of an agent run here as one (`testing::InternalAgents`); what becomes public
  is left to the move, where the compiler names it.
- **2026-12-23** — Step 2b: `caelumora-agents` is cut into `caelumora-agent-body`,
  `caelumora-agent-internal` and `caelumora-agent-external`; both kinds link the body, neither the
  other, and each links the kernel only for its tests. What the kinds use of the body is public,
  some 130 items the compiler named at the crates' borders. A detached body takes the runtime of
  its kind's tests (`AgentBody::detached`), so that they have their kind's texts. The tests are
  split by crate, the security suite with them; none is lost.
- **2026-12-23** — Done. The documents name the three crates; `caelumora-agents` names nothing
  now and is free for the platform's agents (issue
  [696](696-the-subjects-into-crates-of-their-own.md)).
