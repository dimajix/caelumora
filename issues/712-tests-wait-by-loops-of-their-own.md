# 712 — Tests wait by loops of their own

**Status:** done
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
- **2026-12-22** — Done, in four steps: the helper, then the tests of the kernel, of
  `caelumora-agents` and of the other crates. Counted again, they were about 105 loops, not fifty:
  48 in `caelumora-agents`, 38 in the kernel, 19 in ten other crates. About 40 of them answered
  what they found. So, decided with the maintainer, `eventually` takes a condition that answers it
  (`AsyncFnMut() -> Option<T>`, `….then_some(())` where nothing but whether it holds is found), not
  one that answers `bool`. It is `AsyncFnMut`, since one condition of the terminal's tests changes
  what it asks. It moved to `caelumora_domain::testing`, behind the domain's `test-support`: the
  libraries and `caelumora-api` do not link `caelumora-entity`, and every crate's tests reach the
  domain. CODING-GUIDELINES states it under Testing. Each loop kept its deadline, but for
  `history_of` and `classified_as` (about a second, now five) and two loops that had none (five
  seconds now). The messages of `settled` and of the locks' `until_logged` no longer name what was
  found instead, and the Docker tests ask the daemon every 5 ms instead of every 500 ms. Fixed waits
  for nothing to happen, the stand-ins and loops over received events stay. Awaiting the
  maintainer's acceptance.
