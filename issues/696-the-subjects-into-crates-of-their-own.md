# 696 — The subjects into crates of their own

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The kernel's subjects are modules of one crate, which see each other's implementations through `pub(crate)`, so that nothing but review keeps one from using another past its interface.

## The problem

Step 5 of the design of epic 692 (sections 5, 7, 8 and 11) moves each subject - and the secrets
out of `caelumora-security` and the texts out of the domain - into a crate of its own, one step
each, as section 8 cuts them: a subject in several circles into one crate per boundary (service,
domain, agent side, routes), its features removed and its routes a frontend of their own; each
service's section of `AppConfig` into its crate, claimed by its plugin.

## Why it matters

The crate is what makes the wiring the one way between services; only then does the reach the
microkernel checks hold for the kernel's own subjects.

## Considerations

- The order is section 11's: the locks, the events, the secrets, the texts, the seed, the users,
  the groups, the platform's agents (the agent side's runtime renamed `caelumora-cognition`
  first), the projects, the content, the templates, the components, the orchestrator, then the
  workspace.
- With the sessions service's stores, the addresses of the session graph of issue
  [556](556-what-an-id-lies-in-is-found-by-searching.md) replace the bare ids.
- Each step names the behaviour it changes, if any - the scope's deletion made whole by the
  holder's procedure is one (design, section 7).

## Done when

- Every subject of section 8 is in its crates, the kernel holds the sessions service alone, and
  the configuration files are changed with the last step.

## History

- **2026-12-18** — Opened as step 5 of epic 692.
