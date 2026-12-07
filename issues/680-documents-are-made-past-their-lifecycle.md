# 680 — Some documents are made past their lifecycle or its companion

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** An artifact is made past `Lifecycle::create`, which offers `require_holder` and `keep_made` for it alone, and a session's new own project is made and discarded by hand past `OwnProject`, so that two kinds still order by hand what their lifecycle does for every other.

## The problem

Found while working on issue [639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md),
whose *Done when* - no manager or procedure orders companions, holders or what lies behind by
hand - these two keep from being met in full:

- `ArtifactManager::publish` makes an artifact past `Lifecycle::create`: its making is announced
  to the readers of its first version, which `Announcing` does not offer - what an event is
  announced with is to be the entity's to say. So `Lifecycle` offers `require_holder` and
  `keep_made` for it alone, and a new version asks the holder of the scope before
  `CreateArtifact`, where every other kind asks `Create` first.
- `procedure::session::move_to` makes a new own project for a session whose own was lifted, and
  discards it if the move fails, by the lifecycle of projects, past `OwnProject` - the companion
  that makes, finds and purges a session's own project otherwise. `project_to_move_to` decides by
  hand whether a project is the session's own.

## Why it matters

What a kind does as it is made is said in one place, its `Lifecycle` and its companions (issue
639). Each exception keeps a method on `Lifecycle` for one caller, or a second way of making a
document.

## Considerations

- Artifacts: let the entity say what its events are announced with (`Announcing` extended, or an
  announcement of the kind's own), so that `publish` goes through `Lifecycle::create`, and
  `require_holder` and `keep_made` go.
- The own project: `OwnProject` makes a new own project for a session and tells whether a project
  is its own; `move_to` asks it.

## Done when

- Artifacts are made by `Lifecycle::create`, and `require_holder` and `keep_made` have no caller
  left; a session's own project is made, found and told apart by `OwnProject` alone.

## History

- **2026-12-05** — Opened from the findings of issue 639.
- **2026-12-06** — Taken after issue
  [677](677-a-kind-without-a-controller-has-its-attributes-written-by-its-manager.md), with the
  maintainer: a new version of an artifact is added by its controller there, so that `publish`
  here only makes a new artifact by `Lifecycle::create`. What its events are announced with
  (`Stored::part_announced`) moved to 677 as its first step. The holder of the project stays read
  first, before an artifact is looked up by its name in the kernel's name - a name in a project the
  caller does not read is not to be told by which verb is asked -; how, without `require_holder`,
  is to be decided here.
- **2026-12-07** — Planned with the maintainer, on the branch
  `issue-680-documents-made-by-their-lifecycle`, in two steps. 1: an artifact is made by
  `Lifecycle::create`; the project is read first by the store of projects, in the caller's name -
  reaching the object, as an operation reaches it first, the same question `ScopeHolders::require`
  asks of a project's scope -, not by `require_creatable`, which asks `CreateArtifact` and would
  refuse who may add a version but make none. 2: a session's new own project is made and discarded
  by `OwnProject` (`make_anew`, `discard`); whether a project is a session's own is asked of the
  project (`Project::is_own_of`) - a predicate on one document, the domain's, beside the condition
  `LiesIn<Session>` -, not of `OwnProject`, which finds and keeps it in the store.
- **2026-12-07** — Step 1 done: `ArtifactManager::publish` makes a new artifact by
  `Lifecycle::create`, and reads the project ahead by the store of projects; `require_holder` is
  gone, `keep_made` private to `Lifecycle`. One difference: a new artifact taken back as its project
  went meanwhile has `forget` run after, which finds nothing left to remove - but where the store
  cannot mark it deleted as it is taken back: then it stays live and loses its content, as it did
  not before. It goes with the project's purge; only a project restored after keeps an artifact
  whose version has no content - a deletion racing a publication and a failing store at once.
- **2026-12-07** — Step 2 done: a session's new own project is made and discarded by `OwnProject`
  (`make_anew`, `discard`), which `procedure::session::move_to` asks; `project_to_move_to` tells a
  session's own from another session's and a shared one by `Project::is_own_of`, held together
  with the condition of what lies in a session by a test. No answer changes.
