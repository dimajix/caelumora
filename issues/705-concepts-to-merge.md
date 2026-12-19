# 705 — Concepts to merge

**Status:** open
**Type:** question
**Priority:** medium
**Area:** Code structure
**Epic:** [698](698-epic-the-code-follows-the-revised-rules.md)
**Summary:** A reader of the kernel meets about 40 concepts, several of which do one thing by two names or two mechanisms, and the service architecture adds about ten more terms above the services.

## The problem

The inventory of concepts, §2 of
[work/2026-12-19-rules/caelumora-konzepte.md](../work/2026-12-19-rules/caelumora-konzepte.md), found
these candidates beside those decided (issue
[703](703-what-goes-with-an-entity-is-one-concept.md)) or open elsewhere (issues
[661](661-delegation-is-followed-twice.md), [662](662-participation-is-written-per-place.md)):

*   **Follower and reconciling at start:** two mechanisms to bring what is derived in line, by
    event and by start, which could be one function with two triggers.
*   **Manager, controller and state controller:** three names for the one writer of a kind, by what
    it writes.
*   **Views and readers:** two models for reading in someone's name, one for frontends, one for the
    agent side.
*   **The terms of the service architecture** (Microkernel, Service, Interface, API, Step,
    Orchestrator, Circle, Role, Reach, Client): which of them are one concept, before they settle
    in the code.

## Considerations

Each is decided with the maintainer, within epic [692](692-epic-a-service-architecture.md) where it
touches its design. A concept stays where it protects something (a trust boundary, concurrency,
persistence) or opens an extension point (AGENTS.md, "Concepts need a reason").

## Done when

Each candidate is merged, or kept with its reason recorded here.

## History

*   2026-12-19: opened.
