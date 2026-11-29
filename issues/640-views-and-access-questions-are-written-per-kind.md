# 640 — The views of stored entities and the access questions are written per kind

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The views of agents, workspaces, projects, groups, skills and artifacts are one navigation written six times with a not-found variant each, `AccessQuestions` and three plugin traits are 25 wrappers that differ in the kind they ask about, and `view/mod.rs` mixes the root of the navigation with the kernel's directory of names and the rule of reaching.

## The problem

- `Views::{agent, agents_of}`, `{workspace, workspaces}`, `{project, projects}`,
  `{group, groups}`, the plugins' `skill/skills`, `artifact/artifacts`, and
  `deleted_{agents,groups,workspaces,projects,sessions}` over the generic `deleted_of`; node types
  `AgentView`, `WorkspaceView`, `GroupView`, `ProjectView` with `of`, `id`, `may_change`,
  `snapshot` and the same `access_snapshots` for whoever may change.
  `ViewError::{SessionNotFound, WorkspaceNotFound, ProjectNotFound, GroupNotFound, AgentNotFound}`
  (`caelumora-api/src/reader.rs:155-166`) beside `StoreError::NotFound { entity, id }`.
- `AccessQuestions` (`caelumora-security/src/access.rs:77-225`) has 19 methods, most
  `check(get|update|delete|custom(KIND, attrs))` differing in the kind; `SkillAccess`,
  `ArtifactAccess` and `MemoryAccess` add six.
- `view/mod.rs` has 1,035 lines of code and 2,033 of tests driving whole sessions; 29 of its 48
  commits since 2026-11-01 touched only the tests. Its code mixes root navigation, the kernel's
  directory of names (`name_of`, `name_and_owner_of`, `group_name`, `access_snapshots`, and a copy
  in `GroupView::snapshot`), deleted listings and the reach rule (`channel_reading`, `Reached`).

## Why it matters

A new kind, or a plugin's kind, writes the navigation, its node, its not-found and its questions
again; AGENTS.md names "many similar methods differing only in the kind they handle" as the sign of
a missing generic.

## Considerations

- An `EntityView` trait (`type Entity: Stored; fn of(Views, Self::Entity) -> Self`) and
  `Views::get/list/deleted::<V>`; one not-found with kind and id. Session, channel and participant
  views stay hand-written: they hold run state and are read by `Reading`.
- One generic question over a kind, `may::<T: Stored>(context, verb, attrs)`; named methods remain
  for what is no verb on one entity. Conflicts with issue [71](71-access-helpers-on-entities.md)
  and 323 cut 3 (`SkillAccess`): the name moves into the verb, so 71's aim - one place, one name -
  holds.
- `view/mod.rs` split into root navigation, the names directory and the reach rule; each test moves
  to the node it tests.

## Done when

- The views of stored entities are one generic node and navigation; access questions about a verb
  on one entity are one generic question; `view/mod.rs` is split by concern.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T1.4).
