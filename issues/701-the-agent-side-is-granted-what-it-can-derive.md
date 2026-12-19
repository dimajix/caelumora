# 701 — The agent side is granted what it can derive

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [698](698-epic-the-code-follows-the-revised-rules.md)
**Summary:** `Work`, `Situation`, `Turn` and the runtimes offer values the agent side can derive from data it is given already, and one concept under two names, so that the list of grants at the boundary is longer than what it grants.

## The problem

`ActorRuntime` and `WorkRuntime` offer 31 capabilities; `Situation` and `Turn` pass a subset on.
Passing on a subset is the boundary and stays. What does not belong there:

*   `label_having_read` is `label_having_seen` after mapping knowledge to its classification, which
    is `label` joined with classifications: three methods for one concept, in `Work` and again in
    `Situation`.
*   `time_zone` beside `session_time_zone`, `classification` beside `channel_classification`: one
    concept each, once as of the start of the work. Where the time is the difference, it belongs in
    the type (a snapshot), not in the name.
*   `attachment_named`, `given_already`, `last_known`, `planned_steps`, `calling_message`: values a
    caller can derive from what it reads.

## Considerations

The derivations move into the domain (a method of the type the data is), so that every caller
derives alike and the boundary grants the data alone. Nothing the agent side reaches changes.

## Done when

Each method of the list is derived in the domain or justified as a grant.

## History

*   2026-12-19: opened.
