# 695 — The kernel transposed from layers to subjects

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The kernel is cut by layer - managers, controllers, views, procedures each in a directory of their own -, so that one subject's parts lie in several directories and the cut into services cannot be seen before it is made.

## The problem

The groups lie in `group/`, `controller/team.rs` and `view/group.rs`; the projects in `project/`,
`controller/project.rs`, `view/project.rs` and `procedure/project.rs`; the workspaces likewise. Step
4 of the design of epic 692 (sections 2 and 11) transposes the kernel within its crate: each subject
a module holding its manager, controller, views and procedures.

## Why it matters

The modules become the services of step 5 one by one; transposed first, the cut can be seen and
reviewed without a crate moving.

## Considerations

- The subjects are those of the design's section 8; the sessions service, a cycle of modules, is
  transposed as one subject: one module holding its modules and its parts of the layers.
- What lies in a layer and belongs to no subject - the controllers' registry, the stored
  documents - has left with the entity machinery in step 3
  ([694](694-the-entity-machinery-into-a-library.md)).
- The `ControllerManager` dissolves completely (decided 2026-12-19, the design's section 7): each
  subject's module holds the shared controllers of its kind, by `caelumora-entity`'s
  `SharedControllers`, which step 3 builds - its registry, its follower and the check on handing
  one out -, made with its kind's loader (`ControllerLoader`), its following started by its
  subject (`SharedControllers::follow`; from step 5 by the service's `Opens`), and its manager
  hands its controllers out typed over it; the reads across kinds go to their owners
  (`agent_exists` to the agents, `read_channel_state` and an actor's name to the sessions). Every
  caller, the REST server included, is changed to its subject's manager; no facade is kept until
  step 6, as a layer that only forwards would be a second way to the same controllers.
- Otherwise moves only: `pub(crate)` paths change, and the public interface where the
  `ControllerManager` dissolves; behaviour does not - each kind follows its events by a
  subscription of its own from step 3 on, and the tests hold that the controllers follow as
  before. The step is cut into one commit per subject if its diff would hide a change.

## Done when

- Every subject of the kernel is one module with its layers inside, its registry and its follower
  among them; the `ControllerManager` is gone; no crate moves, and no behaviour changes.

## History

- **2026-12-18** — Opened as step 4 of epic 692.
- **2026-12-19** — The maintainer decided that the `ControllerManager` dissolves in this step,
  completely and without a facade (the design's sections 4, 7 and 11); *Considerations* and *Done
  when* say so.
- **2026-12-19** — The plan of step 3 ([694](694-the-entity-machinery-into-a-library.md)) builds
  the shared controllers of a kind as one type, `SharedControllers` - registry, follower and the
  check on handing out -, and the `ControllerManager` on it already, a subscription per kind; this
  step moves one to each subject's module. *Considerations* says so.
- **2026-12-19** — Decided with the plan of step 3: a kind's shared controllers are made by its
  loader, beside the kind, and follow once whoever starts the kind hands them the subscription
  (`SharedControllers::follow`); the `ControllerManager` starts all four until this step gives
  each subject its own start. *Considerations* says so.
- **2026-12-19** — Found with the plan of step 3 (its question 12), for this step: a controller
  given its `LiveDocument` made, as `ArtifactController::new(document, policy)` is, would lose
  the parameters it only passes on to `LiveDocument::new` - the stores, what tells of the groups,
  the bus -; its makers are rearranged by subject here, so that is weighed here. The kind's loader
  and its `SharedControllers` go with their subject, and the subject's manager keeps the typed
  hand-out the `ControllerManager` keeps until then; what tells of the groups and the users is
  their managers' own (`impl NamedGroups for GroupManager`, `impl NamedUsers for UserManager`).
- **2026-12-19** — Step 3 ([694](694-the-entity-machinery-into-a-library.md)) leaves for this
  one: the kernel's loaders of shared controllers hold a copy of the `EntityStores`, since the
  controllers they make take them for their `LiveDocument` (the finding above); and the tests of
  `caelumora_entity::scoped` list the three holders of the kernel's kinds once more, as the kernel's
  `scope_holders` does, which they cannot reach from beneath the kernel.
- **2026-12-19** — Two requirements for the plan, decided with the acceptance of
  [694](694-the-entity-machinery-into-a-library.md):
  *   Each service's shared controllers follow its kind by a subscription of its own, as the
      `ControllerManager` has them follow today, held by a test where the wiring lands.
  *   A service, a loader and a controller get the stores they use, not `EntityStores` or
      `Persistence`: the `ControllerManager` takes `&Persistence` for two stores, and its loaders
      copy every entity store to hand on.
- **2026-12-20** — The plan decided by the maintainer, with four points beyond the description:
  *   `SharedControllers` begins to follow by itself at its first hand-out, rather than its subject
      starting it, so that no controller is loaded before its changes are followed.
  *   A controller is given its `LiveDocument` made, as `ArtifactController::new` is, and takes no
      stores, groups or event bus of its own; the `UserController`, which has none, its two stores.
  *   What the `ControllerManager` held of the sessions goes to four types: the `SessionManager`
      (the one controller of each session and channel), `ChannelStates`, `UserChannelStates`
      (public, each state reached by its user alone) and the `ActorDirectory`.
  *   Paths follow the modules, with no re-export under the old ones.
- **2026-12-20** — Implemented on the branch `issue-695-kernel-by-subject`, moves and changes of
  content in commits of their own: the subjects `user`, `group`, `agent`, `workspace`, `project`
  and `session`, each with its manager, controllers, views and procedures; `lock` with what keeps
  procedures apart; `procedure` with those over several subjects, which calls the subjects and is
  called by none. The `ControllerManager` is gone. Three changes of behaviour, beside *Done when*:
  each kind begins to follow at its own first hand-out, not all four together; a storage with a
  shell outside a runtime fails in `KernelBuilder::build`, not in `KernelBuilder::new`; and a long
  wait at a lock is logged after ten seconds, not six. Awaiting the maintainer's acceptance.
- **2026-12-20** — Accepted by the maintainer, the three changes of behaviour included. The methods
  of public types that keep a reach of their own are left to issue
  [706](706-a-members-reach-is-its-types.md).
