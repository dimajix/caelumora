# 685 — The views find each kind's store by hand, a plugin's through its manager

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Every node of a stored entity names the store it is read from by hand (`EntityView::store`) - the kernel's kinds from `Views::stores`, a plugin's from its manager, which lends its store for that (`SkillManager::store`, `ArtifactManager::store`) -, so that a manager carries a read and each kind writes again how its store is found.

## The problem

Found while working on step 2 of issue
[681](681-managers-answer-questions-that-are-not-the-makers.md):

- `EntityView::store` has no default. `AgentView`, `GroupView`, `ProjectView` and `WorkspaceView`
  each answer their field of `Views::stores` (`EntityStores`); `SkillView` and `ArtifactView` the
  store of their manager, found as a service (`SkillManager::store`, `ArtifactManager::store`, both
  `pub(crate)`), which `SkillReader::usable_skills` reads by as well.
- So the manager, the maker of its kind, lends its store for reads, and six implementations say
  again what is the same for every kind: the store of the kind.

## Why it matters

What every kind has is written once (PATTERNS.md, *Generic over kinds*). A manager is the maker of
its kind (CODING-GUIDELINES.md, *A module's manager*); reading is the views' (SECURITY.md,
*Views*). Issue 681 is done only once no manager hands out its store.

## Considerations

- **A plugin offering its store as a service** (`KernelBuilder::provide`) - not taken. No store is
  offered as a service: the kernel's views reach the kernel's stores crate-internally
  (`Views::stores`, `pub(crate)`), so a plugin's store offered so would reach further than the
  kernel's - every route and every component kind.
- **A directory of the stores by kind** - recommended. The kernel keeps every kind's store under the
  type of its kind: the kernel's as they are opened (`EntityStores::open`), a plugin's as it opens
  it (`KernelBuilder::entity_store`, which hands out the one of the directory once there is one -
  a getter that registers wants another name, such as `open_entity_store`). It is built like
  `Services` (`ErasedArc`, `Registrations`), or by generalising that. `EntityView::store` gets a
  default body that looks the store up by a `pub(crate)` method of `Views`: a default body is
  checked in the kernel's crate, so a plugin's kind uses it without the directory being public.
  The six implementations and the managers' `store()` go; `EntityStores` and its some 400 uses
  stay.
- **What it touches:** in the kernel `KernelBuilder`, `Kernel`, `Views`, `EntityView` and the four
  views of its kinds; in `caelumora-skills` `SkillView`, the `SkillReader` of `Views` and the
  `SkillManager`; in `caelumora-artifacts` `ArtifactView` and the `ArtifactManager`; PLUGINS.md,
  which says the views read through the manager's service, SECURITY.md (*Views*), the doc comment
  of `Views`, PATTERNS.md (*A plugin extends*). Some 100 to 150 lines; no stored data.
- **Not covered: the notes.** `NotesManager::stored` reads an agent's notes for the views, in the
  kernel's name. The notes have no node of a stored entity, and their views, in a crate of their
  own, cannot reach a `pub(crate)` lookup; reaching them would need a public generic accessor on
  `Views` - the reach rejected above. Proposed: they stay with their manager, the difference named
  at `stored` - read in the kernel's name once a view decided, not in the viewer's as a node is.
- **Open: `EntityView::store` is public.** It is a function of a public trait, so
  `AgentView::store(&views)` hands any caller - a frontend too - the store of agents, past the rule
  of the layers (PATTERNS.md, *Layers*: frontends never use a store). The directory does not change
  that. Closing it would take `store` out of the public trait; its callers outside the kernel -
  `ArtifactChannelViews::artifacts`, `SkillReader::usable_skills` - would then read through
  `Views::entities_where`, or a method beside it that answers the entities rather than the store.
  To be decided with this issue, or as one of its own.

## Done when

- Every node of a stored entity finds its store by the default of `EntityView`, no kind writes it
  again, and no manager hands out its store - step 2 of issue 681 done with it.

## History

- **2026-12-07** — Opened at the maintainer's request, from step 2 of issue 681.
- **2026-12-18** — Answered by the design of epic [692](692-epic-a-service-architecture.md)
  (sections 7 and 9), otherwise than recommended here: the store a node reads by is its service's
  own, neither handed out through its manager nor found in a directory of the stores. With the reach
  the microkernel checks, a plugin's store reaches as far as any service's, which takes away the
  reason a store as a service was not taken. Done as the subjects are cut into services
  ([696](696-the-subjects-into-crates-of-their-own.md)), step 2 of 681 with it.
- **2026-12-19** — Issue [681](681-managers-answer-questions-that-are-not-the-makers.md) stays
  done, at the maintainer's word: what was left of it - no manager hands out its store
  (`SkillManager::store`, `ArtifactManager::store`) - is this issue's, whose *Done when* holds it,
  and the sentence above that 681 is done only once no manager hands out its store is answered so.
