# 669 — A deleted agent rests in its channels instead of being taken out of them

**Status:** open
**Type:** feature
**Priority:** medium
**Area:** Persistence
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Deleting an agent leaves it listed in every channel it took part in, resting, so that every place that meets it has to check whether it is still there - a running channel records its leave, a stopped one does not -, against the rule that deleting and restoring are events of an entity's lifecycle that stay visible as such, with all their consequences.

## The problem

- Deleting an agent (`AgentManager::delete`) marks it and changes no channel: it **rests** in every
  channel it takes part in until it is restored (issue
  [314](314-session-manager-handles-agents.md), CHANNELS.md "Deleting an agent"). The channels
  follow its mark instead (`participant::Follow`, `ChannelLoop::follow_agents`).
- What follows from that depends on whether the session runs. In a running session its actor is
  removed and its leave recorded in the history; in a stopped one nothing is recorded, and the
  channel leaves it out as it starts, its attendance open.
- So whoever meets a resting agent has to check whether it is still there: the views show it as a
  former participant "removed as its mark says", the channel resolves every participant against
  the store as it starts, and what hangs on its leave - the approver answering its pending
  requests (`actor/approval.rs`), a delegation giving a brief back (`actor/delegate.rs`), a thread
  that may be closed only once nobody takes part (`channel/threads.rs`) - happens in a running
  session and not in a stopped one. Purging it touches no channel at all.
- Restoring it brings it back as though nothing had happened: its actor started again, and in
  issue [659](659-procedures-start-a-session-to-change-it.md) step 8a's first draft without a join,
  its turn resumed - which hides that it was deleted.

## Why it matters

A dangling reference is a fact held in two places - the entity's mark and every connection to it -
that every reader has to put together. The design of membership in issue 659
([work/2026-12-03-membership-and-reconcile.md](../work/2026-12-03-membership-and-reconcile.md),
decision D2) found that each consequence of a deleted agent's leave would need a special case for
a resting agent.

## Decided

With the maintainer on 2026-12-03, as issue 659's decision D2 was looked at again: **deleting and
restoring are events of an entity's lifecycle, and stay visible as such, with all their
consequences.** Deleting takes the entity out of everything it took part in, as a consequence of
the deletion; restoring brings the entity back and puts it back where that is still possible, as a
new event - not as though it had never been deleted. Being able to restore at all is a by-product
of keeping everything for the record; a restored entity need not be indistinguishable from one
never deleted.

## Considerations

- **For agents in sessions and channels**, first:
  - deleting lets the agent go from every session and channel it takes part in, running or not -
    without starting a stopped session, as letting go does since issue 659 step 4c -, its leave
    recorded and its entry as a former participant carrying the deletion's mark
    (`RemovalId`, issue [469](469-a-failed-restore-renews-the-mark.md)); so its pending approvals
    are answered, a brief delegated to it is given back, a thread it took part in may be closed,
    and the work it had under way is given up;
  - restoring takes it in again where its leave carries that mark, as far as that is still
    possible - the channel there, the session listing it or taking it in -, each a new membership
    with its join recorded; where it is not, it stays out;
  - resting goes: `ChannelLoop::announce_resting`, the deleted agent's branch of `follow_agents`,
    the views' former participant "removed as its mark says", the check against the store as a
    channel starts for an agent that rests.
- **Who does it**: deleting is the `AgentManager`'s; letting go across sessions is procedures'
  (`LetGo`), so the deletion either runs them itself or the session follower does as it learns of
  it. Which sessions list the agent has to be found - the follower looks at running sessions only.
- **The other kinds**: users, personalities, workspaces, component bundles, skills - where are they
  referenced, and where is a dangling reference checked today? Each such place is either taken out
  of the reference as the entity is deleted, or named and kept with its reason.
- The rule goes into STORAGE.md, "Deleted entities".

## Done when

- The rule stands in STORAGE.md.
- Deleting an agent takes it out of every session and channel, running or not; restoring takes it
  in again where it can; no agent rests in a channel.
- The other kinds are checked against the rule, and each dangling reference is removed or named.

## History

- **2026-12-03** — Opened from issue 659 (step 8a and its decision D2), with the rule the
  maintainer formulated (*Decided*).
