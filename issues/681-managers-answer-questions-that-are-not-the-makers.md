# 681 — Managers answer questions that are not the maker's

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `WorkspaceManager::reached_to_attach` answers an access question, the `store()` accessors of the `SkillManager` and the `ArtifactManager` let their views read past them, and `ArtifactManager::content_of` is a read, so that managers carry what belongs to the views or the policy.

## The problem

Found while working on issue [639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md):

- `WorkspaceManager::reached_to_attach` decides whether a workspace is reached to be attached -
  an access question, not the maker's.
- `SkillManager::store()` and `ArtifactManager::store()` hand out the store, so that their views
  read past the manager.
- `ArtifactManager::content_of` reads an artifact's content - a read, which the views do for
  every other kind.

## Why it matters

A manager is the maker of its kind (CODING-GUIDELINES.md, *A module's manager*); reading is the
views' (SECURITY.md, *Views*), access questions the policy's. A store handed out lets callers
rebuild what the owner should offer (AGENTS.md, *A clear and consistent public API*).

## Considerations

- `reached_to_attach` moves to where attaching is decided - the procedure that attaches a
  workspace, or `Participation` -, the reads to the views, which get what they read from the
  kind's store directly, as the kernel's views do.
- Each is a step of its own, taken when its module is changed anyway.

## Done when

- None of the three managers answers a read or an access question, and none hands out its store.

## History

- **2026-12-05** — Opened from the findings of issue 639.
