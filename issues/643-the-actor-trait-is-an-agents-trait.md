# 643 — The `Actor` trait is an agent's trait, and the channel tells actors apart by their kind

**Status:** done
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
- **2026-12-10** — Checked against the code after 667 and 658: `Actor` has 18 methods -
  `takes_part_in_several_threads` is `ResolvedParticipant`'s, `leave` is `end` (634) -;
  `DelegateActor` serves `heard`, `ExternalAgentActor` `state`, `answering_in`, `cancel`,
  `components` and `commands`; the user's, the approver's and the delegate's actor answer `state`
  with an `Idle` of no meaning, which the view never shows (`ParticipantView::state`: an agent's
  alone). Turn events are admitted at the channel's door by `SentBy::Agent` (658). Decided with
  the maintainer: turn control is an interface of its own (`Turns`: `state`, `wakeup`, `cancel`,
  `interrupt_tool_call`, `turn_under_way`, `answering_in`, `retry_turn`), reached by
  `Actor::turns`, without defaults - the external agent says what it cannot. `commands`,
  `tool_sets` and `components` stay on `Actor` with their empty defaults: each is one method
  already, and its empty answer is true of any actor - a trait of its own each would add an
  accessor and gain nothing. `ActorState` keeps its name. The channel keys by capability in this
  issue too, not later with a third kind of party: cleaner.
- **2026-12-10** — Laid out with the maintainer: a capability is not the `ActorId`'s - an id cannot
  know whether a turn-taking actor stands behind it -, but the actor's, or, for a history read
  where none runs, the reader's. Whether an actor answers in turns is asked of the running actor
  (`Actor::turns`): at the channel's door for the steps and the end of a turn, in place of
  `SentBy::Agent`; by the moderator for the candidates of a responder policy and the hops it
  counts; for the recipient of a delegation. `UserDrivenPolicy` asks whether a message is part of
  a turn, not who sent it. How a participant takes in its channel - the whole channel, sorted by
  thread, or the threads it is in - is a value of its own (`Takes`), told by the actor
  (`Actor::takes`) and carried by the reader of a history (`Reader::Participant`), set by whoever
  builds it: the channel from its actor, a view from whom it reads for. `Recipients { watchers,
  hearers }` matches what an entry goes to against it, no longer the reader's kind; an approver
  and a delegate stay keyed by their id, which is who they are. Stored histories break. Steps,
  each put before the maintainer: 1. `Turns`; 2. `Any` out of `Actor`, the channel keeping typed
  handles to its user actors and delegates; 3. the capability to answer asked of the actor; 4.
  `Takes` and `Recipients { watchers, hearers }`.
- **2026-12-10** — Step 1 done, without behaviour changes: the control of an actor's turns is an
  interface of its own (`caelumora_api::actor::Turns`: `state`, `wakeup`, `cancel`,
  `interrupt_tool_call`, `turn_under_way`, `answering_in`, `retry_turn`, without defaults),
  reached by `Actor::turns`; `Actor` keeps what every member is, with `tool_sets`, `components` and
  `commands`. The agent's actor and the external agent's serve it; the external agent says what it
  cannot - no wakeup its machine takes, no tool call of its own to interrupt, no turn here to end
  by its id or to answer anew, as its answers are its remote side's. The user's, the approver's
  and the delegate's actor lose the `Idle` they told of no turn. The channel, the moderator and
  the view reach the turns through `Actor::turns`, an actor without them having none to cancel,
  wake or ask about, and not asleep - as the defaults answered before; the test actors that stand
  in for an agent (`ScriptedAgent`, `StandIn`) serve `Turns` too. SECURITY.md and CHANNELS.md name
  `Turns`.
- **2026-12-10** — Step 2 taken back, decided with the maintainer: `Actor` stays `Any`. The typed
  handle that replaced the downcast (`OwnActor`) answered the same question - the user's or the
  delegate's actor behind an id - with a type of its own and wiring beside the `dyn Actor`, a
  second pointer to the same actor; the downcast is two lines, at the two places where the channel
  takes back the type of an actor it built itself, and nothing of the issue's goal hangs on it.
  Kept of the step, as a fix of its own: the check that a nudge reaches the helper in its thread
  took the request what was said there before had caused for the nudge's, and so held even where
  the nudge never reached it; it waits for that request first, then for the nudge's.
- **2026-12-10** — From [689](689-the-channel-loop-holds-its-actors-tasks-and-table-itself.md): the
  table of the participants' actors becomes `ChannelActors` (`channel/actors.rs`). The typed handles
  to the user actors that *Considerations* keeps beside the `dyn Actor` table belong there, and the
  downcast of `delegate_of` reads the table through `ChannelActors::get`.
- **2026-12-10** — Paused after step 1, decided with the maintainer, for
  [689](689-the-channel-loop-holds-its-actors-tasks-and-table-itself.md): an actor leaving still
  sends until its task has ended, after it is out of the table of participants, so whether a
  sender answers in turns cannot be asked of that table at the door or for the hops it counts. It
  is held where the actor's task is - `RunningActors`, which 689 makes the part the event path
  holds -, told as the task starts and asked of it there, rather than carried as a flag through
  the event path that 689 rebuilds. Step 1 is merged into `main` ahead of the issue's end, so that
  689 builds on `Turns`; steps 3 and 4 follow 689. The typed handles to the user actors that the
  entry before puts into `ChannelActors` are not built: `Actor` stays `Any` (step 2 taken back),
  and `user_actor` and `delegate_of` downcast what `ChannelActors::get` gives.
- **2026-12-10** — Step 3 done, as laid out with the maintainer, without behaviour changes for the
  actors there are: whether an actor has turns of its own is asked of the actor, not of its id -
  `has_` for what a thing has, as the maintainer named it, since `answers` means a step of a turn
  running now (`ActorState::answers`). `RunningActors` keeps what the actor said as its task
  started (`has_turns`), so that it holds for one leaving, whose events still enter after it is out
  of the table; the channel's door admits the steps and the end of a turn of such a sender alone
  (`SentBy::Turns` in place of `SentBy::Agent`, told by the event path), the event admitted
  carries it (`Admitted::has_turns`), and the moderator, given it as it routes, counts a hop for
  such a sender; it files those whose actor has turns as those a policy chooses from and a mention
  asks (`with_turns`). A request to answer again names, and a brief is delegated to, one whose
  actor has turns (`ChannelLoop::has_turns`). The flag stays a bool in this step: step 4 holds what
  the channel learns of an actor as its task starts - its turns, how it takes in the channel - as
  one value in its place. `UserDrivenPolicy` stays keyed by the sender's kind, decided with the
  maintainer: asking whether a message is part of a turn would have every agent answer an external
  agent's task nobody asked for, which ends with a message of no turn, and keying it by whether the
  sender has turns needs that in `ResponderPolicy::choose`, which is public - recorded in
  [660](660-the-moderator-is-a-facet-nobody-can-implement.md), which rebuilds it. Tests hold a
  leaving actor's end of its turn entering and, at the limit of a chain, cutting it off; the turn
  events of an actor without turns refused at the door, in the security suite too; a hop counted by
  the flag, not the id; a retry and a delegation refused to one without turns; and what
  `RunningActors` keeps while the actor leaves. The tests' persons stand in without turns
  (`StandIn::without_turns`), and a forged agent's turn is sent by one that has them
  (`Forger::with_turns`).
- **2026-12-10** — Decided with the maintainer, in place of one value for what the channel learns
  of an actor as its task starts: its turns and how it takes in its channel are never needed
  together - the first at the door and for the hops, for an actor leaving too, the second for
  delivery, an actor's inbox and the moderator's notices, of actors in the table -, so a value of
  both would be a type of no concept of its own. The moderator is handed the event the door
  admitted (`Moderator::route(&Admitted)`), which carries the envelope, the context and whether its
  sender has turns, in place of the flag beside them; `Thread::route` hands it what is published
  of it (`Admitted::published`). `SentBy::admits` keeps its flag, an input there.
- **2026-12-10** — Step 4 done, as laid out with the maintainer: how a participant takes in its
  channel is a value of its own (`Takes`: the whole channel, sorted by thread itself - a person's
  frontend -, or the threads it takes part in - an agent), told by its actor (`Actor::takes`, the
  threads by default, the whole channel for the user's actor) and carried by the reader of a
  history (`Reader::Participant`, `Reader::participant(actor, takes)`). Whom something goes to
  names those that take in the channel either way (`Recipients { watchers, hearers }`, the stored
  fields and the store's filters `ToWatchers`, `ToHearers` renamed with them), and what reaches a
  participant is decided by how it takes in the channel, no longer by its kind
  (`Recipients::goes_to`, `reaches`, `Filter::seen_by`); an approver and a delegate stay keyed by
  their id, which is who they are. The channel delivers as each actor tells; an actor's inbox is
  told as its task starts how its actor takes in the channel, as it is told the actor's filter, and
  reads on from the history so (`Inbox::open`, `Behind::recorded_for`) - no look-up in the table,
  which an actor leaving is out of while its inbox may still be open. The moderator holds its
  actors in one map, asking each whether it has turns - whom a policy chooses from, whom a mention
  asks - and how it takes in the channel - who is told what it could not decide and a chain cut
  off; the views read for a person through a frontend as the whole channel and for an agent, or its
  context, as its threads. Kept by kind, with the reason at the place: what is asked of or told a
  person alone - a question, the start of a command they asked for, an approval they are to give -
  goes to the persons among those it names (`Recipients::persons_among`), the one way it is written
  in all four places, the whole watchers being `Recipients::participants(false)`. Tests hold
  delivery, an inbox reading on, a reader, the moderator's notice and the store's filter against
  what is decided in memory by how a participant takes in the channel, not its id. Stored
  histories break with the renamed fields (`recipients.users`, `recipients.agents` become
  `recipients.watchers`, `recipients.hearers`): the stored channel states with their histories
  are to be deleted, in whichever store keeps them (JSON, home, Postgres).
- **2026-12-10** — Left as the issue's last step, decided with the maintainer: the shape of
  `Actor::turns` - an optional capability of a trait, reached by an accessor with a `None` default,
  as `fold` in the store - is discussed with the maintainer, alternatives included, before it goes
  into PATTERNS.md; the issue stays in progress until then.
- **2026-12-10** — Done: the shape of `Actor::turns` discussed with the maintainer and taken into
  PATTERNS.md as *Optional capability* - a group of methods only some implementations of a trait
  have is a trait of its own, without defaults, reached by an accessor that is `None` by default,
  as `ChainPart::fold` was already; a single method whose empty answer is true of all stays on the
  trait with its default. Weighed and not chosen: defaults that answer falsely (as before this
  issue), a second handle kept beside the object (step 2, taken back), a table of facets looked up
  at run time - worth it only once plugins bring capabilities of their own -, and a downcast,
  which reaches only types the owner knows itself (kept for `user_actor`, `delegate_of`).
