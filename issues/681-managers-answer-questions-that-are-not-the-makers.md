# 681 — Managers answer questions that are not the maker's

**Status:** done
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
- **2026-12-07** — Decided with the maintainer, on the branch
  `issue-681-managers-answer-only-as-makers`, in three steps. Step 3 is narrowed away:
  `ArtifactManager::content_of` stays, as `AttachmentManager::content_of` does. The views read a
  *document* in the viewer's name, by its store; the content behind a document has no store that
  asks, and is read by the owner of its key space for whom the view let through - the decision of
  issue 292, which the kernel's attachments follow (`ChannelView::attachment`). Moving it would
  carry the key scheme out of its owner, and give attachments a second way of reading beside the
  one their manager needs itself. Step 2 waits: no store is offered as a service - the kernel's
  views reach the kernel's stores crate-internally (`Views::stores`) -, so that offering a
  plugin's would reach further than the kernel's; the views reaching every kind's store
  generically, by its type, is issue [685](685-the-views-find-each-kinds-store-by-hand.md), which
  weighs `NotesManager::stored`, a read of documents for the views, as well.
- **2026-12-07** — Step 1 done: attaching a workspace is asked by the procedure that attaches it
  (`require_attachable` in `procedure::session`, from the store and by `Enforcement::require`),
  not by the `WorkspaceManager`, whose `reached_to_attach` is gone; the manager holds the
  confidentiality policy alone, the only one it still asks. No answer changes: the security suites
  hold them as they were.
- **2026-12-18** — Closed with the design of epic [692](692-epic-a-service-architecture.md) (step
  0): step 2 - the views reading past the `SkillManager` and the `ArtifactManager` by their
  `store()` - goes with issue 685, whose *Done when* holds it already, into the cut of the subjects
  into services, where the store a node reads by is its service's own (section 7). Step 1 is done,
  step 3 was narrowed away (2026-12-07); the two `store()` accessors stay until 685 is done.
