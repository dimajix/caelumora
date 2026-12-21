# 708 — The channel loop is still one type of some 150 methods

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [698](698-epic-the-code-follows-the-revised-rules.md)
**Summary:** `ChannelLoop` has 147 methods in production code over nine files after [689](689-the-channel-loop-holds-its-actors-tasks-and-table-itself.md) cut out the tasks of its actors and the table of its participants, six times what the rule on large types looks at, and the steps a procedure takes on it with the proof of its lock each have a private twin without one.

## The problem

AGENTS.md has a type of more than about 25 methods looked at: a large type orchestrates its
parts, and groups of methods on data of their own are cut out as parts.
`ChannelLoop` has 147 methods in production code. By file, they lie in `mod.rs` (36), `run.rs`
(35), `participants.rs` (21), `door.rs` (13), `threads.rs` (13), `delegation.rs` (13),
`control.rs` (11), `history.rs` (4) and `invocations.rs` (1).

`scripts/type-size.sh --all` lists it at 100: the script stops counting a file at its first
`#[cfg(test)]`, so that a block of methods for tests, or a `mod tests;` declared above the
production code, hides what follows it. The counts of other types may be low for the same reason;
the script is fixed with this issue or before it.

[658](658-the-channel-loop-holds-state-and-runtime-at-once.md) took the stored state out of the
loop, and [689](689-the-channel-loop-holds-its-actors-tasks-and-table-itself.md) cut out the
tasks of its actors (`RunningActors`) and the table of its participants (`ChannelActors`). What
is left is cut into files by subject, not into parts by data: the files share the loop's fields,
and no group can be read or tested alone.

Issue [707](707-the-locks-into-a-service-of-their-own.md) made the steps a procedure takes on a
running channel public, each requiring the proof of its lock (`cancel_actors`, `open_thread`,
`close_thread`, `start_member`). The loop's own acts that do the same without a procedure keep
private twins (`end_turns`, `end_thread`, `start_listed`), three methods more.

## Why it matters

A type of some 150 methods cannot be described in one sentence, and every change to a channel
touches it. A part that owns its data would be testable without a running channel, as
`RunningActors` is since 689.

## Considerations

- **Cut by data, not by file.** Candidates are the groups whose methods read data of their own:
  the threads (`threads.rs`), delegation (`delegation.rs`), the door that admits what is sent
  (`door.rs`, its methods partly in `run.rs`). Which of them own data of their own, and which only
  call the loop's other parts, decides the cut; a part that would need the loop's other parts
  handed to every method stays in the loop (AGENTS.md).
- **The twins.** A part that owns, say, the threads offers the act once; the step with the proof
  and the loop's own act both call it, and the twin goes.
- **Order with the epic.** The cut is an architecture decision for the maintainer, and it touches
  what the sessions service of epic [692](692-epic-a-service-architecture.md) takes over: whether
  it comes before or after the sessions service is cut out is decided with the plan.

## Done when

- `ChannelLoop` orchestrates parts that each own their data and are tested without a running
  channel, and its own methods are what holds them together.
- No step taking the proof of a lock has a twin that does the same without it.

## History

- **2026-12-21** — Opened with the maintainer, from the acceptance of issue
  [707](707-the-locks-into-a-service-of-their-own.md), as part of epic
  [698](698-epic-the-code-follows-the-revised-rules.md).
- **2026-12-21** — `scripts/type-size.sh` fixed in the work of issue
  [707](707-the-locks-into-a-service-of-their-own.md): it stopped counting a file at its first
  `#[cfg(test)]` and counted blocks under `cfg(any(test, …))`; it now leaves out the guarded item
  alone. It counts `ChannelLoop` at 150, three more than the 147 above, which were miscounted by
  hand, and lists `AgentChannel` (52), `TurnUnderWay` (50) and `Views` (48), which it missed.
