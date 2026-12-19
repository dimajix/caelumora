# 702 — Public methods only tests call

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [698](698-epic-the-code-follows-the-revised-rules.md)
**Summary:** 37 public methods and 10 crate-visible ones are called by tests alone, so that the API of their types holds what only tests use.

## The problem

A test is no user (AGENTS.md, "Nothing without a user"). The count is by name, over methods whose
name is defined once in the workspace
([work/2026-12-19-rules/analyse-skripte/callsites.py](../work/2026-12-19-rules/analyse-skripte/callsites.py)).

## Considerations

Each method is one of two cases, decided one by one:

*   **Part of its concept's API**, generic and what a reader of the type expects there, without a
    caller yet: it stays.
*   **For tests alone:** it moves to the type's testing block.

## Done when

Every method of the list is decided, and those for tests stand in testing blocks.

## History

*   2026-12-19: opened.
