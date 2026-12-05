# 679 — The groups of participants are a copy of the participants

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The group of a session's or a channel's participants and of a project's members is a document of its own, kept in step with the participants by the controllers and the lifecycles, so that one fact is held twice and a write that fails leaves the two apart until the next.

## The problem

Found while working on issue [639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md):

- An access list grants by a group: the participants of a session or a channel, the members of a
  project (issues 286, 348, 467). The group is a `Group` document, stored apart.
- It is derived anew from the participants on every change, in the kernel's name: by the
  controllers of sessions, channels and projects as someone joins or leaves
  (`group::keep_participants`), and by the lifecycles of their holders as one is made, deleted,
  restored or purged (`ParticipantGroups`, their companion).
- Between a change of the participants and the write of the group, and after a write of the group
  that failed, the two disagree; the next change corrects it.

## Why it matters

PATTERNS.md, *One holder per fact*: a fact kept in two places needs code to keep them in step -
here a companion in three lifecycles and a call in three controllers -, and is wrong whenever
that code fails.

## Considerations

- The policy resolves a group of participants from its holder when it is asked: the participants
  are the one holder, and the group document goes. The store's filters by access (Postgres) would
  have to resolve it as well.
- Keep the copy, and make its being derived the documented rule, held by a test that a failed
  write is corrected by the next.

## Done when

- Who takes part in a session, a channel or a project is held in one place, or the copy is kept
  by decision, with its reason, and held by a test.

## History

- **2026-12-05** — Opened from the findings of issue 639.
