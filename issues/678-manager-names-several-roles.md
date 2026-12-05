# 678 — "Manager" names several roles

**Status:** open
**Type:** question
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The name "Manager" is given to the maker and entry of a kind, to a register of live objects, to the writer of a document without a controller and to the authentication, so that the name says nothing about what a type is.

## The problem

Found in the architecture review (T10) and again while working on issue
[639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md):

- The maker and entry of a kind, the one owner of its `Lifecycle`: `AgentManager`,
  `WorkspaceManager`, `GroupManager`, `ProjectManager`, `SkillManager`, `ArtifactManager`.
- A register of live objects: `ControllerManager`, which finds and holds the controllers. Issue
  639 took the register of running sessions out of the `SessionManager` (`SessionRegister`); the
  `ControllerManager` is the one register still named a manager.
- The writer of a document without a controller (issue
  [677](677-a-kind-without-a-controller-has-its-attributes-written-by-its-manager.md)).
- The authentication: `UserManager`.
- Others besides, as `SecretManager` and `AttachmentManager`.

CODING-GUIDELINES.md (*A module's manager*) lists the `ControllerManager` and the `UserManager`
among the owners of a kind's lifecycle, while PATTERNS.md *Manager* says a register of what runs
is no manager.

## Why it matters

*Concepts are named* (AGENTS.md): one concept, one name. A reader who knows what a manager is in
one module learns nothing from the name in the next.

## Considerations

- Keep "Manager" for the owner of a kind's lifecycle alone, and rename the others by what they
  are: `ControllerRegister`, an authentication's name for the `UserManager`, and so on.
- Keep the names and list the roles in PATTERNS.md: cheaper, but the name stays ambiguous.

## Done when

- Each type named a manager is the owner of a kind's lifecycle, or the decision to keep a name
  is recorded with its reason, and CODING-GUIDELINES.md and PATTERNS.md agree.

## History

- **2026-12-05** — Opened from the findings of issue 639 (review T10).
