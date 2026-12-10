# 660 — The moderator is a facet nobody can implement, and keeps its own copy of the conversation

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `Moderator` is a component facet with one implementation, `pub(crate)` so that no plugin can implement it, whose `Routing::audience` only test moderators set, and the `PolicyModerator` keeps its own roster of actors and its own copy of the last messages, which a restart loses; what is extended in practice is the `ResponderPolicy`, and every thread builds its moderator from the channel's components though a thread was to have a policy of its own.

## The problem

- Issue [174](174-moderator-as-component.md) made the whole moderator the facet (2026-10-01), with
  the `ResponderPolicy` its slot; issue [147](147-actor-control-unchecked.md) then made `Moderator`
  `pub(crate)` (`caelumora-kernel/src/moderator/mod.rs:34`), and 418 took delivery away from it.
  Its one production implementation is `PolicyModerator`; three more stand in tests.
  `Routing::audience` (`moderator/mod.rs:52`) is set to anything but `Everybody` by test
  moderators alone.
- `PolicyModerator::heard` and `apply_change` (`policy_moderator.rs:140, 200-242`) keep the last
  messages as they stand; `ModeratorActors` keeps a roster by kind.
- The `ResponderPolicy` is extended by `caelumora-decision`; CHANNELS.md and the module docs still
  speak of "a moderator of a plugin".
- Issue [557](557-a-conversation-cannot-go-on-two-ways-at-once.md) decided on 2026-11-17 that "a
  thread has a responder policy of its own"; every thread's moderator is built from the channel's
  components (`channel/mod.rs:547-564`).

## Why it matters

A facet without a second user, and two copies of what the channel's state already holds.

## Decided

With the maintainer on 2026-11-29 (answer 7 of the architecture review): the moderator becomes the
kernel's routing of a thread - mentions, nudges, briefs, hops, span depth -; **`ResponderPolicy` is
the one facet**, given the conversation from the record and the thread's members with each call. A
thread may have a responder policy of its own, else the channel's applies (557, kept). Reopens 174.

## Considerations

- `Moderator` as a facet, its registration as a single, `Routing::audience`, `heard`,
  `apply_change` and `ModeratorActors` go; the members come from the channel's state
  ([658](658-the-channel-loop-holds-state-and-runtime-at-once.md)).
- Stored channels name `policy_moderator` among their components; ignored or migrated, stored data
  may break.
- `user_driven_policy` decides by "a message of a turn", not by the sender's kind
  ([643](643-the-actor-trait-is-an-agents-trait.md)).
- Whether the request to respond may be computed after an entry is recorded, so that a slow
  `decision_policy` does not hold the channel's input (issue
  [403](403-decision-model-policy.md) bounded the wait), is to be weighed with it.

## Done when

- The routing of a thread is the kernel's, the responder policy the one facet, reading the
  conversation from the record; a thread can have a policy of its own; CHANNELS.md describes it.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T6.6),
  with the maintainer's answer to its question 7.
- **2026-12-01** — From 658 (step 4): the moderator given the members of its thread with each
  call, in place of `ModeratorActors` and `Moderator::add_actor`/`remove_actor`, as
  *Considerations* says; until 659 derives them from the state, from the actors that take part in
  the thread (`ChannelActor::threads`).
- **2026-12-10** — From [689](689-the-channel-loop-holds-its-actors-tasks-and-table-itself.md):
  registering an actor with the moderators of its threads (`Thread::add_actor`, `remove_actor`,
  called by `take_in_actor`, `drop_actor` and `take_part`) stays in the loop there, the one thing
  that still binds taking an actor in and out to the threads. Given the members of its thread with
  each call, the moderator reads them from 689's `ChannelActors`, which then holds alone who runs in
  which thread, and those three become plain uses of it. The threads themselves (`threads`, their
  quiet) are not cut by 689, since this issue rebuilds what a thread holds; if they become a part of
  their own, it is here. 689 comes first.
- **2026-12-10** — From [643](643-the-actor-trait-is-an-agents-trait.md): `UserDrivenPolicy` still
  answers by the sender's kind (`ActorId::User`). It should decide by whether the sender has turns
  of its own (`Actor::turns`), which the moderator is told as it routes, but
  `ResponderPolicy::choose` is not; asking whether what was said is of a turn instead is no answer,
  as an external agent's task nobody asked for ends with a message of no turn, which every agent
  would then answer. Taken up when this issue rebuilds `ResponderPolicy`.
