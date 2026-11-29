# 633 — The security suites assert literal question transcripts, so a refactoring reads as a change of permissions

**Status:** open
**Type:** refactoring
**Priority:** high
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The security suites assert, per test, the exact ordered list of questions every actor asks the policy, so that a refactoring that asks one more reach question every allowed actor passes, or calls an operation another way, rewrites dozens of transcripts with unchanged outcomes and is reviewed as a change of permissions.

## The problem

`caelumora-kernel/tests/security_suite.rs` (6,626 lines, 151 literal `checks(&[...])` lists) and
`caelumora-agents/tests/security_suite.rs` (4,726 lines, 36) record every question asked through
the `Recorder` (`caelumora-kernel/src/testing/mod.rs:122-178`) and assert them in order. Since the
crates were renamed (2026-11-01), 38 of the kernel suite's 86 commits changed transcript lines.
Issue [593](593-every-lifecycle-change-is-guarded-in-a-way-of-its-own.md), a refactoring of how
lifecycle changes are guarded, changed transcripts in 7 of its 14 suite commits, mostly by adding
reach questions every allowed actor passes (`72f9c98b`) with no outcome changed; the other 7 changed
only how the suite calls an operation (`efadcbb0`: a manager call became a procedure). The trust
boundary of 516/517 accounts for 5 of the 86.

SECURITY.md makes every change of a transcript "a change of the permissions an action needs,
reviewed as one", so every refactoring of how an operation is carried out is reviewed as one.

## Why it matters

Every step of the architecture review's migration path is a refactoring; each would rewrite
transcripts again. The suite is meant to record which permissions an action needs, and it records
in which order the code happens to ask them.

## Considerations

- **Assert outcomes and the set of permissions.** Per role (owner, participant, stranger) the
  outcome - allowed, not found, forbidden - and the set of actions asked and answered yes: the
  permission record.
- **Check the order as a property.** What the order protects - reach before one's own request,
  one's own permission before anything is asked of others, nothing probed - becomes one function
  over the transcript, applied to every test.
- **Literal transcripts where the order is the point**, such as probing.
- **Drive operations through one facade of the suite**, so that an operation moving from a manager
  to a procedure changes one place.
- Conflicts with issue [198](198-security-scenarios.md), which asserts "the exact questions in
  order: that is the record, in code, of which permissions the action needs": a set records which
  permissions, and the order property keeps what the order protected.

## Done when

- Both suites assert outcomes and the sets of permissions, the order rule is checked by one
  function over every transcript, and literal transcripts remain only where the order is what a
  test is about.
- Operations are called through a facade of the suite.
- SECURITY.md (*The security suite*) says what the suite records.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T9.1),
  as the first step of its migration path: it makes every later refactoring cheaper to review.
