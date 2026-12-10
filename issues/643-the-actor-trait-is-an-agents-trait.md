# 643 — The `Actor` trait is an agent's trait, and the channel tells actors apart by their kind

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Ten of the 19 methods of `Actor` are an agent's - turns, cancelling, retrying, interrupting a call, its tools and components - and the user's, approver's and delegate's actors leave them at defaults, so that every new turn feature changes every actor; the channel decides by `ActorId` kind where it means a capability - having turns, watching the whole channel.

## The problem

- `Actor` (`caelumora-api/src/actor.rs:46-173`): `tool_sets`, `components`, `commands`, `wakeup`,
  `cancel`, `takes_part_in_several_threads`, `interrupt_tool_call`, `turn_under_way`,
  `answering_in`, `retry_turn` default to "none for a user, an approver"; `state()` returns an
  agent's turn step (`ActorState`). `UserActor`, `ApproverActor` and `DelegateActor` override none;
  `Actor: Any` exists for two downcasts (`channel/mod.rs:790`, `channel/delegation.rs:249`). Of the
  ten commits to `actor.rs` since the API exists, six changed these methods - 602 twice in a row,
  611, 595, 583.
- In the channel, turn events are admitted "from an agent" (`run.rs:1064-1082`), only agents'
  messages count hops (`policy_moderator.rs:281`), only agents are candidates of the responder
  policy, and `Recipients { users, agents }` is stored in every history entry
  (`domain/history/recorded.rs:64-78`): what is meant is whoever has turns (answers) and whoever
  shows a person the whole channel (watches). `user_driven_policy` answers a user where it means a
  message not of a turn.

## Why it matters

A trait every actor implements is changed for behaviour only agents have; and a rule keyed by kind
has to be found and changed when a third kind of party comes - a messenger contact of
[614](614-no-messenger-reaches-a-channel.md) and
[618](618-nothing-outside-a-channel-starts-an-agent-s-work.md).

## Considerations

- `Actor` keeps what every member is: `id`, `name`, `describe`, `event_filter`, `run`, `heard`,
  `stop`, and `leave` (renamed with [634](634-names-that-mean-several-things-in-the-core.md)). A
  facet `fn turns(&self) -> Option<&dyn Turns>` takes `state`, `wakeup`, `cancel`, `retry_turn`,
  `interrupt_tool_call`, `turn_under_way`, `answering_in`, `takes_part_in_several_threads`,
  `tool_sets`, `components`, `commands`; `ActorState` becomes its `TurnStep`.
- The channel keeps typed handles to its user actors beside the `dyn Actor` table, so that `Any`
  leaves the trait.
- The channel keys by capability: *answers* (has `Turns`) and *watches* (a person's frontend).
  `Recipients { watchers, hearers }`; the behaviour of 557 D5 is kept, only its key changes.
  Stored histories break (allowed).
- Kept apart, justified: users and agents as two entity kinds; only persons approve.
- `UserActor` and `ExternalAgentActor` are the same concept - a bridge to a party outside - to be
  named when a third bridge is built, not restructured now.

## Done when

- `Actor` holds what every member of a channel is; turn control is a facet only agents serve; the
  channel decides by capability, not by `ActorId` kind, where a capability is meant.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T2.1,
  T2.3).
- **2026-12-10** — From [689](689-the-channel-loop-holds-its-actors-tasks-and-table-itself.md): the
  table of the participants' actors becomes `ChannelActors` (`channel/actors.rs`). The typed handles
  to the user actors that *Considerations* keeps beside the `dyn Actor` table belong there, and the
  downcast of `delegate_of` reads the table through `ChannelActors::get`.
