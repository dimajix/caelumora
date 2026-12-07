# 679 — The groups of participants are a copy of the participants

**Status:** done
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
- **2026-12-07** — Since issue
  [677](677-a-kind-without-a-controller-has-its-attributes-written-by-its-manager.md) no controller
  keeps a group of participants by hand: the documents of sessions, channels and projects are built
  following their one companion (`ParticipantGroups`, made once by the `GroupManager`), which
  follows every change of them once it is stored and before it is announced (`Companion::follow`,
  in `Writing::change`), and only where the participants changed - so that a failed write of the
  group is corrected by the next change of the participants. The copy costs less than the
  *Considerations* say, which strengthens keeping it. The gap where someone is removed is
  unchanged: the change stored first, a failure of the group only warned of. But it is now to be
  closed in one place, `Writing::change` and the companion, rather than in three controllers.
- **2026-12-07** — Decided with the maintainer: who is let go from a session or a channel is let go
  from its group first, by the controller that holds the document's writing meanwhile, so that
  nothing else changes who takes part in between; a group that cannot be written refuses the
  removal, and one put back where the removal fails (`ParticipantGroups::removing`). Rejected
  first: the same as a generic step of every change before it is stored (`Companion::precede`, in
  `Writing::change`), built and taken back - it wrote the group before the store asked the
  caller's act, so that a participant refused the removal of themselves met `NotFound`, and its
  undo, from a document the store had not confirmed, could restore a deleted group or put back one
  removed elsewhere; making it sound would have taken two more steps of `Companion` for a rare
  case. Members taken from a project keep the gap, named in SECURITY.md (*Groups*) - the second
  point of *Done when* changed for them by this decision.
- **2026-12-07** — Decided with the maintainer, on the review of the change: who removes
  themselves - whom the context acts for (`principal_id`), as `LetGo::leaving` takes out - leaves
  (`Exit::removing`, in `LetGo::removed` and `LetGoFromThread::removed`), asked as leaving.
  Removed by themselves, one whose reach came from the group alone - an access list that grants
  the participants' group `Write` - lost it as the group let them go first, and the store then
  found no session or channel to change. Rejected: storing every removal in the kernel's
  name (the store's second ask given up for all), and naming the case as it stood.
- **2026-12-07** — Done:
  - `ParticipantGroups::removing` lets one go from the stored group alone, nothing else of it
    changed, and touches no group that is not there; `let_go_from_session` takes only the
    controller's own `NotFound` of the participant for one out already, no longer the store's.
  - The session's and the channel's `remove_participant` and `roll_back_participant_addition`
    call it, a rollback only where it takes them out.
  - The removal from a channel asks `UpdateChannel` before (`require_exit_from_channel`), as the
    session's asks `UpdateSession`; letting go from a thread no longer asks it a second time.
  - `GroupManager::participant_groups` hands out the companion as `ParticipantGroups`, which the
    `ControllerManager` keeps once.
  - SECURITY.md (*Groups*) says why the groups are stored.
  - Held by the tests `a_removal_is_stored_only_once_the_group_lets_go` (also that a failed write
    after an addition is corrected by the next change),
    `a_rollback_lets_go_from_the_group_only_whom_it_takes_out`,
    `a_channel_lets_go_from_its_group_first`, `the_group_lets_go_first_and_takes_back_what_fails`,
    `only_who_may_change_a_channel_adds_or_removes_its_participants` and, in the security suite,
    `removing_someone_from_a_channel_asks_update_channel_before_the_group_lets_go`,
    `who_removes_themselves_leaves` and
    `a_participant_is_taken_into_a_thread_and_let_go_from_it_as_the_channel_lets_them`.
