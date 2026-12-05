# 679 — The groups of participants are a copy of the participants

**Status:** open
**Type:** bug
**Priority:** medium
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The group of a session's or a channel's participants and of a project's members is a document of its own, kept in step with the participants by the controllers and the lifecycles, so that one fact is held twice and a write that fails leaves the two apart until the next - one who was removed keeping what the group grants meanwhile.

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
- Who is removed keeps what the group grants until it follows. `remove_participant` and
  `roll_back_participant_addition` of the `SessionController` and the `ChannelController`, and
  `ProjectController::update_members`, store the change of the participants first and the group
  after it, and a write of the group that fails is only logged. The session's or channel's own
  list, a workspace attached to the session, an artifact published in the channel, whatever names
  a project's members, still admit them until the participants change again. It takes the store
  failing between the two writes - rare, but the one way the copy grants more than the
  participants do.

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
- Why the copy is stored, which no document says yet: one `Subject::Group` for teams and
  participants alike, resolved by `Memberships` from one store, and the store's filter by access
  in Postgres a join of one table of groups (`caelumora-store-postgres/src/access.rs`). Resolving
  it from its holder instead means a subject per kind of holder or a lookup in four stores, three
  more tables in that filter - each with participants of its own shape: a channel's without its
  approver, a project's users alone -, and the policy reading sessions, channels and projects,
  deleted ones too. Since issue 639 the copy costs one companion of a mechanism that is there
  anyway (`OwnProject` is the other), a function and three controllers' calls; removing it removes
  no concept.
- Removing someone, two ways to close the gap:
  - **The group first.** Where someone is removed, write the group without them before the change
    of the participants. Issue 286 writes it after the change because a group written first would
    grant a participant who is then refused; that holds for adding, not for removing: a group
    without them grants nobody anything. If the change is then refused or fails, the group is
    written back. Adding and removing are ordered differently so.
  - **The failure to the caller.** Answer a failed write of the group with an error instead of
    logging it, so that whoever removed someone learns that they are not cut off yet. The change
    of the participants is stored by then, so the error would say that it happened but did not
    take effect fully.

## Done when

- Who takes part in a session, a channel or a project is held in one place, or the copy is kept
  by decision, with its reason, and held by a test.
- One removed from a session, a channel or a project does not keep what its group grants when the
  write of the group fails, held by a test.
- SECURITY.md (*Groups*) says why the groups of participants are stored.

## History

- **2026-12-05** — Opened from the findings of issue 639.
- **2026-12-05** — Decided with the maintainer: the copy stays, for the reasons under
  *Considerations*. That it is derived anew from the participants on every change stands in
  SECURITY.md (*Groups*), in `group/mod.rs` and in the controllers already; what is left is its
  reason in SECURITY.md, the test that a failed write of the group is corrected by the next - the
  tests of `group/mod.rs` cover a group left deleted and one written or made meanwhile, not a write
  that fails -, and the gap where someone is removed, added to this issue.
