# 633 — The security suites assert literal question transcripts, so a refactoring reads as a change of permissions

**Status:** done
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

## Decision

Decided with the maintainer on 2026-11-29, from the questions of all 284 records of both suites and
the plugins' tests and from the lists each test asserted since 2026-11-01:

- **The record is `Checks`**, not a transcript - that is the agent's record of what its model saw.
  `World::asked` answers it; `Checks::lines` gives the questions in order, `Checks::permissions`
  the permission record.
- **The permission record is each question once, without the reaches answered yes** - what one
  who acts for themselves reads on their own word, and their own clearance; an agent acts with
  another's rights, so what it reads, whether it may run too, stays. Of 109 lists changed in tests
  that existed before and after, 24 changed only in order or repetition, 31 more only by reaches
  answered yes: half of them would not have changed. A dropped reach shows at the stranger,
  refused at the permission instead of "not found". Lost to every set: how often a question is
  asked - the pair of the operation asking ahead and the store again among them -, which
  PERMISSION-CHECKS.md keeps (*Again*) and the suite holds only where a test is about it.
- **The order rule, checked over every record by `World::recorded`**: who is refused a permission
  of their own, in their own name, was asked nothing of others on their word before - nothing in
  another's name on it, no other participant's clearance. A read in one's own name answered yes is
  one's own to know. It holds for all 284 records. It does not see a refusal that is no policy's
  answer (a structural "not his own") nor the order of what succeeds; tests whose point is that
  order keep the literal lines. Neither "reach before the own verb" (9 of 140 not kept, where the
  suite acts on a loop it holds) nor "nothing after a refusal" (filters, falling back from one's
  own right to an entry) is a rule of the function.
- **No type for the outcome**: `not_found`, `denied` and `expect` assert it already.
- **The facade is the tests' impl blocks of issues 593 and 601** (`Kernel`, `SessionLoop`,
  `ChannelLoop`); the lifecycle of projects, which the suite still runs by its procedures, joins
  them. A call of a manager or a store stays direct: a method wrapping one call is no facade, and
  is added once the call becomes a procedure.

Steps, each reviewed and committed: (1) `Checks` and the order rule, the callers changed to
`Checks::lines` without changing what they assert; (2) the kernel's suite asserts the permissions;
(3) the agents' suite and the plugins' tests; (4) the procedures of projects behind the facade.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T9.1),
  as the first step of its migration path: it makes every later refactoring cheaper to review.
- **2026-11-29** — Decided as above. Step 1: `caelumora_kernel::testing::Checks` records each
  question with the context it was asked in; `World::recorded` checks the order rule over every
  record; `checks(&[…])` became `lines(&[…])`, and every caller compares `Checks::lines` as before.
  `Checks::permissions` and `permissions(&[…])` have no caller but their unit tests until step 2.
  Being told of a deletion (`HearDeleted`) counts as reading, as the policy grants it; an agent's
  clearance, asked for its owner, as its own reach.
- **2026-11-29** — Step 2: the kernel's suite asserts `Checks::permissions`, its lists made from
  the literal ones by a script (each line once, without the reaches answered yes of a user acting
  for themselves) and by hand where a test built them otherwise; 22 tests whose doc makes the
  order or the number of their questions its point keep the questions in order; the others' docs
  and messages no longer claim either. What an agent reads - also on its own word, as whether it
  may run is asked - stays among the permissions: only one who acts for themselves has reaches of
  their own (the Decision above corrected so, as agreed: "the own reaches"). So does what the
  system reads acting with a user's rights.
- **2026-11-29** — Step 3: the agents' suite asserts `Checks::permissions` as the kernel's does;
  4 of its tests keep the questions in order. Of the plugins' tests, those that compared a whole
  record without its order being their point compare the permissions - the artifacts' deletion
  with a session, which compared both orders of two artifacts by hand, among them; those whose
  comments make the order or the number their point stay, and filters and single questions keep
  `Checks::lines`. `caelumora_agents::testing`'s helpers take and give `Checks`. A reach answered
  yes that an action adds shows in no permission record: four tests whose point is that nothing of
  something is asked - an agent, its personality, the notes - look for it in `Checks::lines`.
- **2026-11-29** — Step 4: deleting, restoring and purging a shared project and lifting a
  session's own are called by the suites and the plugins' tests through the kernel's methods for
  tests (`Kernel::delete_project`, `restore_project`, `purge_project`, `lift_project`), beside the
  sessions'; none of them runs a procedure itself - the procedures' own tests still do. SECURITY.md
  (*The security suite*) names the methods for tests. Done.
