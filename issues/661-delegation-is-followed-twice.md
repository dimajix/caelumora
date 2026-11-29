# 661 — A delegation is followed by two state machines with an actor between them

**Status:** open
**Type:** question
**Priority:** low
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The channel follows a delegation's recorded entries in `Delegation` and five `follow_*` methods and keeps the delegate actor in step, which follows the same entries again from its inbox in a state machine of its own and gives what it found back through the door, where the channel checks that both agree.

## The problem

The pieces: the domain's `Delegation` (`caelumora-domain/src/channel/thread.rs:121-291`); five
`ChannelState::follow_*` (`domain/channel/state.rs:45-116`), wired by `record` and
`follow_refused` (`kernel/channel/run.rs:1470-1500`); `admit_given` (`run.rs:1107-1144`);
`channel/delegation.rs` (`hand_to_delegate`, `sync_delegate`, `start_delegates`, `build_delegate`,
`delegate_of` with a downcast, `let_delegate_go`); `DelegateActor` with its `Carrying`
(`kernel/actor/delegate.rs:65-79, 223-275`); `ResolvedKind::Delegate`, `ActorId::Delegate`,
`SecurityContext::of_delegate`, the delegate's rule in `Recipients::reaches` and the special case
in `Channel::is_internal`. Issues 557 (step 3), 598, 591 and 621 each touched most of them.

## Why it matters

One protocol in two places is changed twice and can disagree; the delegate's inbox and replay after
a restart exist only because it is an actor.

## Considerations

- **The channel carries delegation as its own word**, as it announces `ThreadDelegated` already:
  following a recorded entry yields effects - give the open brief, give back the answer, "the answer
  follows", "not asked", "left" - which the channel announces as `GivenToRead` in the delegating
  chain's name. With [658](658-the-channel-loop-holds-state-and-runtime-at-once.md) this is the
  `ChannelStateController`'s. Removes `DelegateActor`, `Carrying`, `ActorId::Delegate`,
  `SecurityContext::of_delegate`, `admit_given` and the delegate's special cases.
- **To be checked first**: the channel must read the answer of the recipient's turn as published -
  `HistoryStore::answer` (`caelumora-store/src/history.rs:86`) gives a turn's messages as a reader
  may see them; whether a fitting reader is at hand is not verified -, and must derive an effect
  lost by a stop between recording a turn's end and what is given back. The deferred answer of 591
  needs care.
- **Smaller, if the check fails**: list the delegate as an `InternalActor`, so that "internal" has
  one definition.
- **The names of the internal actors**, whichever way is chosen: the kernel's names say participant
  where they mean any actor of a channel, a participant or an internal one, as CHANNELS.md and,
  since issue [634](634-names-that-mean-several-things-in-the-core.md) step 1, the docs of `Actor`
  tell them apart. `ResolvedParticipant` and its `ResolvedKind` hold `Approver` and `Delegate`
  (`kernel/channel/resolved.rs:25-43`); the approver's actor holds a `ParticipantRuntime`, "made
  for one participant" (`kernel/kernel/actor.rs:26-28`, `kernel/actor/approval.rs:81`);
  `Participation` is "asked of every participant", the approver among them
  (`kernel/channel/participation.rs:31-34`). They are renamed once the delegate's place is decided
  here, with a name for an actor of a channel - not `ActorRuntime`, which the agent side has.
- Conflicts with issue [557](557-a-conversation-cannot-go-on-two-ways-at-once.md), T3 (the
  delegate as a kind of actor, recommended and taken); supported by issue
  [598](598-a-sub-agent-nobody-ends-stays.md), D2 ("the channel decides, not the agent").

## Done when

- The check is made and the choice decided with the maintainer; then a delegation is followed in
  one place.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T6.5), as
  a question, since its precondition was not verified.
- **2026-11-29** — Added from issue 634, step 1: the names that call the internal actors
  participants, to be renamed with the decision here.
