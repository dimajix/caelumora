# 712 — Tests wait by loops of their own

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Maintenance
**Epic:** [698](698-epic-the-code-follows-the-revised-rules.md)
**Summary:** About fifty tests across ten crates wait for what a task of its own brings about by a loop of their own (`while !…{ sleep }`, mostly in a `timeout`), beside `caelumora_entity::testing::eventually`, which takes only a condition that is not async and waits two seconds, so that one way of waiting is written again in each test.

## The problem

A test that waits for what another task brings about, a controller following a change, a
message delivered, a process ended, polls until it holds. `caelumora_entity::testing::eventually`
does that once: it polls a condition every 5 ms and fails, saying what was waited for, after two
seconds. Seven files use it. About fifty loops do the same by hand: in `caelumora-kernel` 20,
`caelumora-agents` 18, `caelumora-open-terminal` 4, `caelumora-notes` 2, and one each in six
other crates. Many wait for an async condition (`channel.message_of(…).await`), which
`eventually` cannot take, and some longer than two seconds, as for a shell.

## Why it matters

Each loop chooses its interval, its deadline and what it says when it fails, or says nothing and
hangs until the test's own timeout. One helper waits alike everywhere and names what it waited
for; a second way of doing the same thing is what the rules ask to align (AGENTS.md, "No repeated
logic").

## Considerations

- `eventually` takes an async condition (`AsyncFn() -> bool`) and the deadline, and every loop
  moves to it; a condition that is not async is written `async || …`. Decided with the maintainer
  as an issue of its own: it touches more code than any work it would fit into.
- Where a test waits a fixed time for nothing to happen, it is no such loop and stays.
- A refactoring of tests alone, without a change of behaviour.

## Done when

No test waits by a loop of its own; each waits through the one helper.

## History

- **2026-12-21** — Opened with the maintainer, from the findings of issue
  [695](695-the-kernel-transposed-from-layers-to-subjects.md).
