# 694 — The entity machinery into a library

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The machinery every kind of entity is built on - `Lifecycle`, `StoredDocument` and `Writing`, the `LiveRegistry` of the controllers, `Compensation`, `scoped`, `KeptBehind` - lies in the kernel, so that a plugin's kind cannot use it as the kernel's do.

## The problem

The generic machinery the subjects share is part of `caelumora-kernel`, `pub(crate)` in places: the
registry of live controllers is the kernel's alone, so the memory's and the notes' managers keep
theirs in maps of their own (issue
[684](684-plugins-keep-their-controllers-past-the-kernels-registry.md)). Step 3 of the design of
epic 692 (sections 4 and 11) moves it into a crate of its own beneath the kernel,
`caelumora-entity`, which the design calls a library.

## Why it matters

Every service with a kind of its own builds on it, the kernel's as the plugins'; the cut of the
subjects into crates (step 5) needs it outside the kernel first.

## Considerations

- The crate lies beneath the kernel, as `caelumora-store` and `caelumora-security` do: it links
  the domain, the stores and the policies, and is linked by the kernel and by the kernel's side of
  the plugins alone - a library of the agent side that linked it is refused
  (`scripts/library-deps.sh`). *Library* stays the word of the agent side.

## Done when

- `caelumora-entity` holds the machinery, the kernel and the plugins use it from there, and no
  behaviour changes but that each kind of shared controller follows by a subscription of its own.
- `LiveRegistry` and the shared controllers of a kind (`SharedControllers`) are public there,
  generic and knowing no kind: a kind's one recipe (`ControllerLoader`), given as they are made,
  how its controllers follow its events, started by whoever starts the kind, and the check on
  handing one out, the one way a controller leaves it.
- What the machinery asks of kinds - the groups and the users an access list or a membership
  names (`NamedGroups`, `NamedUsers`), the holders of scopes (`HolderKind`, one generic
  implementation over the domain's `Holder`) - it asks through traits of its own.

## History

- **2026-12-18** — Opened as step 3 of epic 692.
- **2026-12-19** — The maintainer decided that the `ControllerManager` dissolves (the design's
  section 7, issue [695](695-the-kernel-transposed-from-layers-to-subjects.md)): every service
  holds the registry of its own kind and follows its events. So this step makes public in the
  library, besides the registry of live controllers, how a registry follows its kind's events
  (`Follows`) and the check on handing a controller out, only to a context that may read its
  document - which answers issue
  [684](684-plugins-keep-their-controllers-past-the-kernels-registry.md). *Done when* is extended
  by it.
- **2026-12-19** — Planned
  ([work/2026-12-19-issue-694-plan.md](../work/2026-12-19-issue-694-plan.md)), and its questions
  decided by the maintainer: the crate is "a crate beneath the kernel", *library* kept for the
  agent side; what the machinery asks of kinds goes through traits now (`NamedGroups`,
  `NamedUsers`, `ScopeHolder`), so that the move of the groups, the users and the projects in step
  5 finds no cycle to undo; the shared controllers of a kind are one type (`SharedControllers`),
  made of the kind's one recipe, following its events and handing a controller out only by the
  check - the kernel's own reads by `SecurityContext::system()` -, which `Follows` and `follow`
  serve alone; `LiveState` stays in the kernel; the memory's and the notes' controllers move to a
  registry of their own in a step after this one, their reservations stored (issue 684); four
  commits, the move last. *Done when* is aligned with it.
- **2026-12-19** — The plan reviewed a second time: its texts aligned with the decisions, and five
  questions put to the maintainer - how a plugin is given what tells of the groups, whether the
  follower keeps a trait of its own, the shape and the name of the holders of scopes (beside the
  domain's `Holder`), what a kind's recipe is made of, and how the type is given its subscription.
  *The problem* and *Considerations* call the crate as decided, a crate beneath the kernel; *Done
  when* names no shape those questions leave open.
- **2026-12-19** — The five questions decided by the maintainer: a plugin is given what tells of
  the groups by the kernel's builder (`KernelBuilder::named_groups`); `Follows` and `follow` go,
  the following a method of `SharedControllers`; the holders of scopes are one generic
  implementation over the domain's `Holder` (`StoredHolders`, trait `HolderKind`); a kind's
  recipe is its loader (`ControllerLoader`), given to `SharedControllers` as they are made; and
  `SharedControllers::follow` is handed the subscription by whoever starts the kind - the
  `ControllerManager` until step 5, a service's `Opens` from then on. *Done when* names the shapes
  decided. Then the kernel's and the store's side, point by point (the plan's questions 12 to 14):
  the groups' and the users' owners tell of them (`impl NamedGroups for GroupManager`, `impl
  NamedUsers for UserManager`), the kernel's holders listed in one function, the loaders types of
  their own, the four hand-outs of the `ControllerManager` kept, the controllers given the traits
  as a parameter, the lookup "there or deleted" a method of every store (`EntityStore::get_kept`),
  and the library's module named `controller`; the third commit names how the following changes,
  a change the target picture makes; and PATTERNS.md gains an entry for what the machinery asks
  of kinds.
- **2026-12-19** — Implemented on the branch `issue-694-entity-machinery-library`, as the plan's
  four parts cut it: the preparation inside the kernel (`SessionChannels`, the rules of access
  lists beside the `Writing`, `EntityStore::get_kept`, the tests of the writing hearing by
  `Announced`, a test of `all_or_nothing`); what the machinery asks of kinds through traits
  (`NamedGroups`, `NamedUsers`, `HolderKind` over `StoredHolders`, the domain's
  `Holder::holder_id` and `Scope::around`); the shared controllers of a kind (`SharedControllers`,
  `ControllerLoader` and the kernel's four loaders), each kind following by a subscription of its
  own - the one change of behaviour, named in its commit and held by a test -; and the move into
  `caelumora-entity`, by `git mv`, with nothing changed but visibility, imports and the doc
  comments that name where the code lies. The kernel keeps no path of it: the kernel, the plugins,
  the sub-agents and the REST server import from `caelumora_entity`. Awaiting the maintainer's
  acceptance.
- **2026-12-19** — Reviewed with fresh eyes, its findings worked into the commits they belong to;
  accepted by the maintainer. The questions put to them with it stay open for a talk of their own:
  among them whether a test of the `ControllerManager` holds its subscription per kind.
- **2026-12-19** — The comments of `caelumora-entity` and those the step adds elsewhere brought in
  line with the revised rules (issue [699](699-comments-say-what-holds.md)): no issue numbers, no
  history, no callers, plain sentences.
- **2026-12-19** — The questions put to the maintainer with the acceptance decided, one by one:
  *   Done on the branch `issue-694-acceptance`:
      *   the dropping of gone groups is tested through `Writing::change`, with a group whose being
          gone cannot be told and an entry naming none, and through an artifact's versions in
          `caelumora-artifacts`; the test of the private function goes;
      *   the module docs of `document.rs` say the rules in the file's order and when each holds;
      *   a scope with a holder that no kind holds is a fault of the composition
          (`StoreError::Backend`), refused as something is made or restored there, the scope
          around it too, and a test of the kernel holds that `scope_holders` lists every holder's
          kind;
      *   the test helpers lie with their subjects (`component::testing::make_bundle`,
          `caelumora_entity::testing::changes_of`); `holders_in` says it is the test's example;
          the item *Its permissions* of STORAGE.md is filled anew. Left as a finding: the tests of
          other crates still make bundles by hand (`ComponentBundle::new`), some of them helpers
          that differ from `make_bundle` only in owner or components.
  *   Requirements of step 4 ([695](695-the-kernel-transposed-from-layers-to-subjects.md)): each
      service follows its kind by a subscription of its own, held by a test where the wiring lands;
      a service, a loader and a controller get the stores they use, not `EntityStores` or
      `Persistence`.
  *   Kept as they are: the `Debug` bounds of `NamedGroups` and `NamedUsers`, as `Memberships`
      has; the order of the errors of the configuration, which changed with this step (a broken
      user backend is told before a broken storage of content) and which the microkernel sets by
      the services' uses; the kernel's reads in its own name through the checked hand-out
      (`SecurityContext::system()`), the design's rule that services ask at every call; the
      `Debug` of `SharedControllers`; `pub` in `caelumora-entity` and `dyn EventPublisher` in the
      loaders; the kernel's module `scoped` private.
  *   Settled by themselves: the cut of two commits, merged already; the imports of a test, which
      the review replaced; the doc comments reworded, all rewritten by the comment commit since.
- **2026-12-20** — The finding of the bundles made by hand taken up on the maintainer's decision:
  every test makes its bundle from `make_bundle` and writes what differs, the lists of components
  from `make_components`, which the kernel's `component::testing::config` became; and the tests
  that built a lifecycle permitting all by hand take `Lifecycle::permitting`, or
  `GroupManager::permitting` where a manager of groups is built on it.
