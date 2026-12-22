# 663 — The component registry is also a planner, and kinds are found by conventions

**Status:** done
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `ComponentRegistry` registers kinds and also plans configurations over a bundle store and the secrets, so that a test that only registers needs both; whether a kind reaches a remote endpoint is read from a parameter that has to be named `endpoint`; agent kinds are keyed by a closed enum of the domain; and the model facets of a plugin live in the kernel's API.

## The problem

- `ComponentRegistry` (`caelumora-kernel/src/component/registry.rs:110-123`): registration
  (`kinds`, `singles`, `origin`, `registered_twice`, `defaults`) and planning (`bundles`,
  `secrets`, `plan`, `resolve`, `require_params`, `require_usable`, `closure`, `kind_of`) over
  disjoint fields; every test that builds a registry makes an `EntityStore<ComponentBundle>` and a
  `SecretManager`.
- `ComponentKind::reaches` with `Reached` and `endpoint_of` (`caelumora-api/src/component.rs:285,
  341, 409`) reads a parameter named `endpoint` by convention; a kind with two endpoints, or one
  nested, cannot say so.
- `AgentKinds` (`kernel/actor/kinds.rs:31`) is keyed by `PersonalityKind { Internal, External }`,
  so a library cannot add a kind; whether a kind answers again (`can_retry`) and its default
  limiting roles are decided in the domain (`personality.rs:20-44, 262-270`); the A2A agent's
  `RemoteState` is a field of the domain's agent state.
- `LanguageModelClient`, `ImageModelClient`, `DecisionModelClient` and `ModelError` live in
  `caelumora-api`, while skills, notes, memory and artifacts put their faces in their own crate's
  `api` feature; the API also carries utilities without a boundary role (`ExpiringCache`,
  `describe_request_error`, which pulls in `reqwest`).

## Why it matters

Each is small; together they are the places where the component system and the API grew a special
case instead of a general form.

## Considerations

- A registry of kinds and singles, read-only once built, and a planner holding it, the bundles and
  the secrets.
- `Params::endpoints(&self) -> Vec<&RemoteEndpoint>` beside `Params::check`, asked by the registry.
- Agent kinds by registered name, their properties asked of the registration; `RemoteState` as the
  external kind's own part of the state.
- The model facets follow the plugin-and-library pattern (`caelumora-model` with an `api`
  feature). Conflicts with issue [520](520-the-kernel-sees-no-model-call.md), step 1.

## Decided

With the maintainer on 2026-11-29: **the registry and the endpoints are done, the kinds of agent
wait, the model's facets stay.**

- **The registry and the planner** are cut apart, as considered: the registry keeps what is
  registered - kinds, singles, defaults, and what is read of them alone (`kind_of`, the defaults
  of a container) -, the planner the bundles' store and the secrets, with which it plans, checks
  and builds a configuration. A step of its own, without a change of behaviour; its interface is
  put before the maintainer first. The planner is called `ComponentBuilder`: it builds components,
  and that it plans them first is a detail of how.
- **Reaching an endpoint is declared by the parameters** (`Params::endpoints`) in place of
  `ComponentKind::reaches`, `Reached` and `endpoint_of`. Every kind that reaches one today names
  one `endpoint` at the top of its parameters, so a second or a nested one has no user yet; what
  the change gains is the convention of the name gone, and the parameters the one place that knows
  their shape. No gain for issue 310's check: a kind can leave out `endpoints` as it can leave out
  `reaches`. A second step, without a change of behaviour.
- **Kinds of agent by a registered name: not now, and no issue of its own.** It is done once a new
  kind of agent is needed, where the question comes up by itself. What it then has to weigh:
  `PersonalityKind` is stored in personalities and shown in `snapshot.personality_kind`; issue
  [370](370-agent-logic-in-a-crate-of-its-own.md) kept it a closed enum on purpose; the default of
  `Personality::limiting_roles` for an external agent is a rule of security keyed by where an
  agent runs; `RemoteState::given_classifications` records what left the system, which is no
  library's; and whether an agent answers again overlaps with issue
  [643](643-the-actor-trait-is-an-agents-trait.md).
- **Moving the model's facets out of `caelumora-api`: rejected.** Where the faces of a plugin's
  service lie is decided by whether the service belongs to the platform, not by which crate brings
  it. The models do; skills, notes, memory and artifacts are optional, and give their faces in
  their own crate. PLUGINS.md and ARCHITECTURE.md say so. The utilities of the API
  (`ExpiringCache`, `describe_request_error`) stay as well: their users include plugins that link
  no agents, so they would need a crate of their own, one concept more for little gain.

## Done when

- The registry and the planner are apart; reaching an endpoint is declared by the parameters; a
  library can register a kind of agent; the API holds what the kernel implements and a library is
  given.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T10 and
  Appendix A).
- **2026-11-29** — Decided with the maintainer (see *Decided*): the registry and the planner apart,
  and reaching an endpoint declared by the parameters, each a step of its own; the kinds of agent
  by name wait until a new kind is needed; the model's facets stay in the API, by the rule now in
  PLUGINS.md and ARCHITECTURE.md that a service of the platform gives its faces there and an
  optional feature in its own crate.
- **2026-11-29** — Step 1, done in the working tree: `ComponentRegistry` keeps the kinds, the
  singles and their defaults and is read once the kernel is built; `ComponentBuilder` holds it with
  the bundles' store and the secrets, and plans, checks and builds a configuration
  (`require_acceptable`, `build`, `build_with_defaults`). The kernel holds the builder alone
  (`Kernel::component_builder`) and lends the registry through it. The empty registry is its
  `Default`, as `AgentKinds`' is, not a `new()` beside it; `provides` and `needs` of the registry
  gave way to `kind`. Tests that build without a kernel use `component::testing::builder_of`.
- **2026-11-29** — Step 2, done in the working tree: the parameters of a kind name the remote
  sides they reach (`Params::endpoints`, none by default), and `ComponentKind::endpoints_of` reads
  them with the parameters - one function of the kind reads, checks and answers them, in place of
  `ComponentKind::reaches`, `Reached` and `endpoint_of`. The four kinds that reached an endpoint
  (`a2a_agent`, `mcp_server`, `web_search`, `openapi_server`) name theirs; the builder asks the
  credential of every one they name.
- **2026-11-29** — Done: steps 1 and 2 accepted by the maintainer. Of *Done when*, the registry
  and the builder are apart and reaching an endpoint is declared by the parameters; that a library
  can register a kind of agent waits until a new kind is needed, and the model's facets stay in the
  API, as *Decided* records.
- **2026-12-22** — Decided with the maintainer, in issue
  [713](713-the-backends-are-gathered-by-the-kernel-not-by-the-services-they-serve.md): reaching
  an endpoint is declared by the kind again (`ComponentKind::reaches`), with a function of its
  parameters that names them, so that the shape stays the type's and no name is a convention.
  `Params` moves to `caelumora-factory`, which links no crate of the workspace: it says what a
  valid value is (`read`, `check`), the kind what the value means.
