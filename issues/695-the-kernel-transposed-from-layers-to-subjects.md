# 695 — The kernel transposed from layers to subjects

**Status:** open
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
- Moves only: `pub(crate)` paths change, visibility and behaviour do not; the step is cut into one
  commit per subject if its diff would hide a change.

## Done when

- Every subject of the kernel is one module with its layers inside; no crate moves, and no
  behaviour changes.

## History

- **2026-12-18** — Opened as step 4 of epic 692.
