# 663 — The component registry is also a planner, and kinds are found by conventions

**Status:** open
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

## Done when

- The registry and the planner are apart; reaching an endpoint is declared by the parameters; a
  library can register a kind of agent; the API holds what the kernel implements and a library is
  given.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T10 and
  Appendix A).
