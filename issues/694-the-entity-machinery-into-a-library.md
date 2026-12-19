# 694 — The entity machinery into a library

**Status:** open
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
epic 692 (sections 4 and 11) moves it into a library, `caelumora-entity`, linked by the platform.

## Why it matters

Every service with a kind of its own builds on it, the kernel's as the plugins'; the cut of the
subjects into crates (step 5) needs it outside the kernel first.

## Considerations

- A library links only what every circle that links it may link: the entity machinery links the
  domain, the stores and the policies, and is linked by the platform alone.

## Done when

- `caelumora-entity` holds the machinery, the kernel and the plugins use it from there, and no
  behaviour changes.
- `LiveRegistry`, `Follows` - how a registry follows its kind's events - and the check on handing
  a controller out are public there, generic and knowing no kind.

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
