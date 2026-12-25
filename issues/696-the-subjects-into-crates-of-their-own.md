# 696 — The subjects into crates of their own

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The kernel's subjects are modules of one crate, which see each other's implementations through `pub(crate)`, so that nothing but review keeps one from using another past its interface.

## The problem

Step 5 of the design of epic 692 (sections 5, 7, 8 and 11) moves each subject - and the secrets
out of `caelumora-security` and the texts out of the domain - into a crate of its own, one step
each, as section 8 cuts them: a subject in several circles into one crate per boundary (service,
domain, agent side, routes), its features removed and its routes a frontend of their own; each
service's section of `AppConfig` into its crate, claimed by its plugin.

## Why it matters

The crate is what makes the wiring the one way between services; only then does the reach the
microkernel checks hold for the kernel's own subjects.

## Considerations

- The order is section 11's: first the events, with the microkernel (issue
  [693](693-the-microkernel-beside-the-kernel.md)), then the locks, the secrets, the texts, the
  seed, the users, the groups, the platform's agents (the agent side's runtime renamed
  `caelumora-cognition` first), the projects, the content, the templates, the components, the
  orchestrator, then the workspace.
- The stores are a service since issue [693](693-the-microkernel-beside-the-kernel.md), registered
  by `KernelPlugin`. A step of their own takes their registration into `caelumora-store`, once the
  backends the plugins bring are no longer gathered by the kernel. Before a second service uses
  them, the service holds the policies itself: today whoever has a `Persistence` opens a store with
  policies of its choice.
- With the sessions service's stores, the addresses of the session graph of issue
  [556](556-what-an-id-lies-in-is-found-by-searching.md) replace the bare ids.
- The locks' step brings `Locked`, the proof of a held lock (design, section 7), and the steps of
  the procedures take it: `lift` and the lifecycle of projects, and those of the 18 methods of
  issue [706](706-a-members-reach-is-its-types.md) that are such steps. With it they may be public,
  since nobody outside a procedure has a proof to call them with.
- The sessions service takes three things out of the kernel's interface with it:
  `ParticipantGroups`, public while the kernel's builder makes it and hands it to the managers,
  becomes the service's own and private; `Kernel::actor_directory` and `channel_states`, and their
  likes on `ChannelRuntime`, go. The components' step takes with it that
  `ComponentRegistry::built_in` uses `session::command` and `session::moderator`.
- The sessions service cuts a `ChannelManager` out of the `SessionManager`, which manages
  sessions and channels in one, each with a lifecycle and a registry of its own: each manager holds
  one, and offers `lifecycle()` and `controller_of` (the controller of a document as read, as the
  `ArtifactManager`'s), in place of `session_controller` and `channel_controller`.
- The holders of scopes are answered by one exhaustive `match` over `Scope` (`ScopeHolders`,
  issue [703](703-what-goes-with-an-entity-is-one-concept.md)), one kind each. Once sessions and
  projects lie in services of their own, the composition that answers it is handed the holders of
  each by the wiring; no service registers its kind into a list, which would let one be left out.
- Between services the policies become two interfaces, `dyn AccessPolicy` and
  `dyn ConfidentialityPolicy`, which each service uses as it needs them: the microkernel keeps one
  provider of each, so that the process chooses its policies once without a pair to hold them.
  `Policies` bundles them only within a service, as the parameter of the parts the kernel makes
  (and `Persistence`, which offers `policies()` alone), and goes once those parts are cut.
- The texts ([715](715-the-texts-into-a-service-of-their-own.md)) have no crate of their domain:
  the catalogue stays in the domain, which it is built on and which renders it. Their service,
  `caelumora-prompts`, is made before the kernel, which uses it, so the texts of the kernel's
  plugins and libraries reach it only once those are plugins of the microkernel: it comes after
  the step that makes them so, each offering its texts as an extension point.
- The seed waits likewise: a plugin's section (`SeedSection`, the skills') is registered as the
  plugin registers with the kernel, after a service of the seed would be made. The subjects that
  are cut clearly go first, the users next; the seed and the texts are taken up once the cuts
  around them show how they fit.
- Each step names the behaviour it changes, if any - the scope's deletion made whole by the
  holder's procedure is one (design, section 7).

## Done when

- Every subject of section 8 is in its crates, the kernel holds the sessions service alone, and
  the configuration files are changed with the last step.
- The addresses of the session graph (issue
  [556](556-what-an-id-lies-in-is-found-by-searching.md)) replace the bare ids in the sessions
  service's stores and their callers, and STORAGE.md says so.

## History

- **2026-12-18** — Opened as step 5 of epic 692.
- **2026-12-19** — The maintainer decided that step 2 is folded into this step: its first move
  brings the microkernel, with the policies, the event bus (`caelumora-events`) and the kernel (its
  service, registered by `KernelPlugin`), made, then opened (issue
  [693](693-the-microkernel-beside-the-kernel.md),
  [its plan](../work/2026-12-18-service-architecture-first-move.md)); each move takes its
  subject's registry, follower and manager with it, and the order of *Considerations* is aligned
  with it, the events first. Issue 556 was closed with its decision, its implementation handed to
  this step: *Done when* holds it.
- **2026-12-20** — The maintainer decided that the proof `Locked` comes with the locks' step, not
  before it: it changes the interface of every procedure, which moves with the locks anyway.
  *Considerations* says which steps take it.
- **2026-12-20** — The maintainer decided that the first move makes the secrets and the stores
  services too (issue [693](693-the-microkernel-beside-the-kernel.md)). *Considerations* names the
  step the stores need, which the order of the design does not have yet.
- **2026-12-21** — The maintainer decided, with the plan of
  [707](707-the-locks-into-a-service-of-their-own.md), that the stores' step, which takes the
  backends out of the kernel, comes right after the locks and before the secrets: the vaults of the
  secrets are backends too.
- **2026-12-21** — The locks moved into `caelumora-locks` (707, its first step): the second move.
- **2026-12-21** — [707](707-the-locks-into-a-service-of-their-own.md) done and merged: the locks
  are the service `locks`, a procedure's steps take the proof of its lock, and a subject's error
  names what its caller may learn. The stores' step comes next.
- **2026-12-22** — The maintainer decided that three things the kernel's interface still shows
  stay until the step that takes them: *Considerations* names them with the sessions service and
  the components.
- **2026-12-22** — The maintainer decided that the sessions service cuts a `ChannelManager` out of
  the `SessionManager`, with the callers it moves anyway, not before: *Considerations* says how.
- **2026-12-22** — The maintainer decided that the holders of scopes are one exhaustive `match`
  over `Scope` (issue [703](703-what-goes-with-an-entity-is-one-concept.md)): *Considerations*
  says how the services' cut keeps it.
- **2026-12-22** — The stores' step is done
  ([713](713-the-backends-are-gathered-by-the-kernel-not-by-the-services-they-serve.md)): the
  stores are the service `stores` of `caelumora-store`, holding the policies, and the backends
  reach the services they serve as plugins of the microkernel.
- **2026-12-22** — The maintainer decided that the policies become two interfaces between the
  services and `Policies` goes with the cut of the kernel's parts: *Considerations* says how.
- **2026-12-22** — The secrets' step is done
  ([714](714-the-secrets-into-a-service-of-their-own.md)): the secrets are the service `secrets`
  of `caelumora-secrets`, and `caelumora-security` holds the policies alone.
- **2026-12-22** — The maintainer decided, with the plan of
  [715](715-the-texts-into-a-service-of-their-own.md), that the texts' service waits for the
  plugins and libraries to be plugins of the microkernel: *Considerations* says how.
- **2026-12-22** — The maintainer decided that the catalogue of the texts stays in the domain, and
  no `caelumora-prompts-domain` comes: *Considerations* says so.
- **2026-12-22** — The maintainer decided that the subjects that are cut clearly go first, the
  seed waiting as the texts do: *Considerations* says why.
- **2026-12-23** — The users' step is done
  ([716](716-the-users-into-a-service-of-their-own.md)): the users are the service `users` of
  `caelumora-users`, and the kernel is handed their manager by the wiring.
- **2026-12-23** — The groups' step is done
  ([717](717-the-groups-into-a-service-of-their-own.md)): the groups are the service `groups` of
  `caelumora-groups`, the policies the service `policies` of `caelumora-security`, which binds the
  memberships the groups provide.
- **2026-12-23** — The content's step is done ([719](719-the-content-into-a-service-of-its-own.md)):
  the storages of content are the service `content` of `caelumora-content`, and the kernel is handed
  them by the wiring.
- **2026-12-23** — The agent side's runtime is cut by its kinds of agent
  ([720](720-the-agents-logic-cut-by-its-kinds-of-agent.md)), in place of its renaming to
  `caelumora-cognition`: `caelumora-agent-body` and the kinds `caelumora-agent-internal` and
  `caelumora-agent-external`. `caelumora-agents` is free for the platform's agents.
- **2026-12-23** — The platform's agents are a service of their own, `caelumora-agents` (issue
  [721](721-the-agents-into-a-service-of-their-own.md)), which binds from the kernel the dependents
  of agents and the holders of scopes.
- **2026-12-23** — The projects are a service of their own, `caelumora-projects` (issue
  [722](722-the-projects-into-a-service-of-their-own.md)); the procedures of projects stay in the
  kernel until the sessions' step, which lets them move into the crate (722).
- **2026-12-24** — The session templates are a service of their own, `caelumora-templates` (issue
  [723](723-the-templates-into-a-service-of-their-own.md)), which provides their lifecycle; the
  frontends read them by the kernel's views, and making a session of one stays the kernel's
  procedure until the orchestrator's step.
- **2026-12-24** — The components are a service of their own, `caelumora-components` (issue
  [724](724-the-components-into-a-service-of-their-own.md)), which builds the containers of
  configurations and provides the lifecycle of the bundles; their engine lies in
  `caelumora-factory`, and the kernel registers the kinds and provides the registry.
- **2026-12-24** — The workspaces are a service of their own, `caelumora-workspaces` (issue
  [726](726-the-workspaces-into-a-service-of-their-own.md)), which provides their manager,
  lifecycle and storages; how the sessions use them, the extension and the reaper of processes,
  stays in the kernel until the sessions' step.
- **2026-12-25** — The four subjects on both sides lie in a crate per boundary (issue
  [728](728-the-subjects-on-both-sides-into-a-crate-per-boundary.md)): the service, the domain
  every trust links, the agent side and the routes, with no feature cutting a crate into sides;
  what the builds of each side held, `scripts/check-crate-links.sh` holds.
- 2026-12-25 — What lies past this issue's cut, the wire of the routes in crates of their own, the
  routes of the other services in their `rest` crates and the domain cut by its subjects, is epic
  [730](730-epic-the-services-cut-by-subject.md), which begins once epic 692 is done.
- **2026-12-25** — The procedures across services lie in `caelumora-procedures` (issue
  [731](731-the-procedures-across-services-into-a-crate-of-their-own.md)), carried out by
  `Procedures`, which the service `procedures` provides to the frontends; the kernel offers them the
  steps of the sessions.
