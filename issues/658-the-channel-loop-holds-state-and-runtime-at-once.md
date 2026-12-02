# 658 — The running channel holds its stored state and its runtime at once, written from two sides

**Status:** done
**Type:** refactoring
**Priority:** high
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `ChannelLoop` - 19 fields, about 130 functions, an error of 25 variants - supervises actors, admits, routes and delivers, and also records the history, holds the threads, follows delegation, reclassifies and reconciles, its state changed both by `run` and from callers' tasks, and who takes part in a thread is kept in four places.

## The problem

- **One type, many concerns** (`caelumora-kernel/src/channel/`, `run.rs` 1,582 production lines):
  supervision, the roster, the door, the record, routing and delivery, replay, threads, delegation,
  control, reclassification, reconciling. 19 functions take `running: &HashMap<ActorId,
  RunningActor>` only to pass it on. Its tests need a whole kernel.
- **Two concurrency models.** `run` is meant to carry changes out one after the other, but
  `adopt`, `open_thread`, `drop_actor`, `reclassify` and `rebuild_mentions` change state from the
  caller's task first; `still_taken_in`, the re-check on closing and the `building_mentions` mutex
  exist to compensate. The state's lock is held across store writes.
- **Thread membership four times**: `ChannelActor::threads` (shared with the runtimes), each thread
  moderator's `ModeratorActors`, the history's attendance and the document; 602 restructured all.
- **Admission** is a 185-line match (`run.rs:912-1097`) of sender kind, action, precondition, parts
  and attachments, grown by 557, 567, 594 and 602.
- The users' read marks are written by `UserController::mark_read`, beside the profile.

## Why it matters

`run.rs`, `participants.rs` and `channel/mod.rs` were the most changed files of the core in the
four weeks before the review (67, 61 and 49 commits); every feature of threads or delegation
touched all of them.

## Decided

With the maintainer on 2026-11-29 (answers 8 and 9 of the architecture review): **the logic of
state changes leaves the running objects.**

- A **`ChannelStateController`** is the one writer of a channel's state - history, threads,
  attendance, delegation -, held live per process like the other controllers and reachable whether
  the channel runs or not. It records, opens and closes threads, takes into and lets go from
  threads, reclassifies and follows delegation, under its lock.
- The **`ChannelLoop` orchestrates its actors alone**: supervision, door, routing, delivery. It
  delivers what the controller appended - the inboxes read on from their position, as after an
  overflow or a restart - and reconciles by one function as it starts and as its state changes.
- Underneath, a generic **`LiveState<S>`** - loading, lock, journal, storing, announcing - as
  `LiveDocument` is for documents; the users' read marks move onto it.
- No state controller of an agent in the kernel
  ([653](653-the-agent-sides-recording-rules-lie-in-the-domain.md)).

## Considerations

- Steps without a change of behaviour: take the controller out, the loop delegating to it; every
  change of the state through it; delivery of what it appended and one reconcile; the runtime
  `Thread` derived from the state's membership, the moderator given the members per call.
- Admission as data: the sender rule and the action are the event's (`ActorEvent::sent_by`,
  `ActorEvent::action`), the precondition a small match.
- `Session` and `Channel` share a membership value (take in, let go, undo, lists).
- ARCHITECTURE.md and STORAGE.md ("for state, the writer is the channel loop") change. 593's
  decision of 2026-11-18 ("building blocks become requests to `run`") is replaced; recorded in
  593's History when this is done. 557's reasons for a thread being state, not an entity, all hold.
- Builds on [657](657-the-state-store-is-written-per-state-kind.md); procedures use the controller
  in [659](659-procedures-start-a-session-to-change-it.md).

## Done when

- A channel's state has one writer, reachable without its loop; the loop orchestrates actors and
  reconciles; thread membership is kept once; admission is data; the read marks have their own
  writer; the documents describe the cut.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T6 as
  revised), with the maintainer's answers to its questions 8 and 9.
- **2026-12-01** — Planned with the maintainer in steps without a change of behaviour: (1) the
  generic `LiveState<S>` and the `ChannelStateController` taken out of `ChannelLoop`, which records
  by it, and the users' read marks onto a `UserChannelStateController`; (2) the channel's own word
  recorded by the controller with the change it records, in one write; (3) no caller's task changes
  the runtime: the loop follows the end of the history, delivers what it did not record by the
  inboxes reading on - an entry of its own that begins past what it delivered marks them behind -
  and reconciles by one function; (4) membership kept once; (5) admission as data; (6) one
  `Membership` value for `Session` and `Channel`; the documents with each step. The loop's facade
  and its answers stay, so that the procedures change in 659. The state controller holds the
  channel's `ChannelController` and announces through it; the writer of the read marks is one per
  user and channel, not an `ActorChannelStateController`: an agent's `Heard` is stored with what
  it made of what it heard, by its actor, in one write. `LiveState` announces nothing: the read
  marks have nothing to announce.
- **2026-12-01** — Step 1 implemented, not committed yet: `LiveState` - loaded by its controller,
  read and changed under its lock (`StateWriting`), stored with its journal - in
  `controller::state`; the `ChannelStateController` - `read`, `record`, `follow_refused`, `open`,
  `close`, `delegate`, `reclassify` - and the `UserChannelStateController` - `mark_read`, out of
  the `UserController` -, each kept by the `ControllerManager` in a `LiveRegistry`. `record`
  answers the delegations it moved on, which the loop has its delegates follow. Opening and
  closing a thread are stored at once, until step 2 stores them with their entry. What the history
  holds before its window is let go by the controller as it stores, as an agent's actor does:
  `ChannelState::mark_stored` would change what `put` leaves of a state, which the store's suite
  holds. After the review: `mark_read` sets the mark back where its put fails, as it changed
  nothing before; how a `LiveState` differs from a `LiveDocument` - changed first, stored after,
  readers waiting, no permission asked of the store - is named in its doc and in STORAGE.md; a
  test holds one writer per channel and a thread stored as it is opened and closed. A running
  channel takes its state over as stored as it starts (`LiveState::take_stored`): its controller,
  kept per instance, may live on from an earlier run - a frontend that follows a channel holds
  its loop - while another program ran the session (554). Decided with the maintainer: that
  controller holds the `ChannelController` it was first loaded with, which would announce for an
  earlier run; the controllers of a session's and a channel's documents are kept per instance
  too, as 659 decided, in a step of their own (1c), before step 2.
- **2026-12-01** — Step 1 committed. Step 1c implemented, not committed yet: the controllers of a
  session's and a channel's documents are kept per instance, in a `LiveRegistry` each
  (`ControllerManager::session_controller`, `channel_controller`), as 659 decided, and the
  controller of a channel's state holds the one of its channel. Whoever asks for one gives the
  document as they read it, which a controller that lives on - held by a loop of an earlier run -
  takes over (`LiveDocument::take_over`); they follow no change made elsewhere, as before (590).
  `let_go_where_not_running` writes through the channel's controller of the instance, not one made
  to be thrown away. A runtime of a test outside a session (`ChannelRuntime::outside_a_session`)
  makes controllers of its own: kept per instance, they would make every helper of the agents'
  tests that builds one asynchronous - some 65 places -, for a channel nobody writes besides;
  built again (`ChannelRuntime::restarted`), it keeps its controller. After the review: a
  controller takes over no copy older than its own (`StoreRecord::revision`), which two
  procedures letting go from one channel that does not run, at once, would otherwise set back;
  `session_controller` is the crate's; 659 records what was brought forward.
- **2026-12-01** — Step 1c committed. Step 2 implemented, not committed yet: a thread opened,
  closed or delegated into is recorded by the `ChannelStateController` with its announcement, in
  one write (`open`, `close`, `delegate`, each taking the `Answering` the channel speaks by and
  answering the announcement with its position); a join or a leave in a thread needed nothing,
  its attendance folded of its entry. Decided with the maintainer: a moderator routes what an
  actor sends into the channel and the channel admitted, nothing else; what the channel says
  itself - its announcements, its rejections, what a routing gave rise to - goes where the rule
  sends it, as a reader of the history is given it (`ChannelLoop::deliver_announcement`, in
  CHANNELS.md). The production moderator answered every announcement by the rule already. A type
  only admission makes was weighed and left: admission shares its module with every other path,
  so it would prove nothing; a test holds the rule, and step 5, which gives admission a place of
  its own, looks at it again. After the review: the state is stored with the change also where its
  announcement records nothing (`enter_announcement`, named so beside announcing on the event
  bus); the `Moderator` says what it is given; CHANNELS.md no longer says a moderator forwards a
  join or is asked of every event, and tells the requests to respond and the notices - to whom the
  routing named - from what goes by the rule; the test holds a thread closed and a leave too. The
  names a brief is announced with are looked up for every brief, not only the first: no lookup
  waits under the state's lock.
- **2026-12-01** — Step 2 committed. Step 3 cut anew with the maintainer, then taken back. Two
  parts of *Decided* are replaced by 659's decision of 2026-11-30, by which a running loop records
  joins, leaves and threads itself as it reconciles: delivering what the controller appended from
  elsewhere - nothing appends to a running channel's history from elsewhere -, and one reconcile
  as the state changes, which goes to 659 with its callers. Taking actors and threads in and out
  of what runs goes there too: callers decide on those tables from their own tasks -
  `procedure::session::open` has the agents followed (`ChannelLoop::follow_agents`) before `run`
  took the starts queued as the channel was built, `remove_actor` looks for an actor to end,
  `take_into_thread` and `require_closing` for the thread -, which only a reconcile that decides
  in `run` itself makes safe. Building the mention handles in `run` alone was implemented and
  taken back after the review: the handles derive from the actors, and built apart from where the
  actors are taken in and out, they were empty until `run` took its queue, kept one let go while
  the actors no longer did, and lagged a rename further; `building_mentions` is the right guard
  while the actors change in the callers' tasks. The handles go to 659 with the actors. Step 3
  thus has nothing left in 658.
- **2026-12-01** — Step 3 committed as withdrawn. Step 4 goes too, with the maintainer: the
  moderator given the members with each call, `ModeratorActors` gone, is 660's, whose
  *Considerations* name it and which rebuilds `Moderator::route` for the `ResponderPolicy` anyway;
  an actor's threads derived from the attendance the state holds, which the controller would keep
  live, are 659's: an actor is taken in by its caller before `run` records its join, so a set
  derived from the state would miss it until then, as the handles of step 3 did. *Done when*, as it
  stands now: one writer reachable without the loop, and the read marks with a writer of their own,
  are done; the loop orchestrating and reconciling is 659's; thread membership kept once is 659's
  and 660's; admission as data is step 5, one membership value for sessions and channels step 6; the
  documents follow each step.
- **2026-12-01** — Step 4 committed as going to 659 and 660. Step 5 implemented, not committed yet:
  who may send an event into a channel is the event's (`ActorEvent::sent_by`, `SentBy` - anyone, a
  person, an agent, the approver, a thread's delegate, or no actor for the channel's own word, which
  `is_announcement` now is); the admission lives in a module of its own (`channel::admission`),
  `ChannelLoop::admit` asking in order the thread, the sender's rule, the message the event is
  about, the one action it asks of the access policy (`action`, a table), what it needs of the
  channel as it stands (`precondition`, the small match left), its parts and its attachments, and
  resolving its mentions. What it admits is an `Admitted`, which only that module makes and which
  `record_and_route` takes: the rule of step 2 is held by the type now, as decided when step 2 left
  it to this one. A command asked of an agent asks the actions of its command in its precondition,
  which need the command it names.
  After the review: a thread routes only what was admitted (`Thread::route` takes the `Admitted` and
  publishes it itself), so that the type holds the rule at the moderator, not only at
  `record_and_route`; `action` refuses a change of a message without its message rather than asking
  nothing; the channel is read once as the event is taken in, as before; `sent_by` names every kind,
  so that a new one is decided for; the tests of admission alone moved with it, and the helpers of a
  delegate's tests into the channel's shared test module. Left to the maintainer, as they stood
  before: an actor may send the notices only the moderator and the channel say (`ChainCutOff`,
  `ResponderUndecided`, `NotDrawnIn`, all `SentBy::Anyone`); `PlanStepFinished`, `CommandStarted`
  and `CommandFailed` come from anyone where `PlanStepStarted` comes from an agent alone; and
  "admission" names both the channel's door and a policy's rule for listing (`Admission`).
- **2026-12-01** — Step 5 committed. With the maintainer: step 6, one membership value for sessions
  and channels, stays with 662, whose *Considerations* name it with the decision it needs - whether
  a session keeps former participants - and whose procedures over every place build on it; the value
  is held in some 300 places, and only some 25 lines are shared today. Planned instead, from the
  review of step 5, in this order: step 7, with a change of behaviour, the notices only the
  moderator and the channel say (`ChainCutOff`, `ResponderUndecided`, `NotDrawnIn`) from no actor
  (`SentBy::Channel`), with what that makes of `is_announcement`; step 8, with a change of
  behaviour, one rule for the events of a turn - `PlanStepFinished`, `CommandStarted` and
  `CommandFailed` as `PlanStepStarted`, told apart by their turn where a person sends them outside
  one, as `CommandExecuted` is; step 9, without one, the channel's door named apart from a policy's
  `Admission`: the module `channel::door`.
- **2026-12-01** — Step 7 implemented, not committed yet: `ChainCutOff`, `ResponderUndecided` and
  `NotDrawnIn`, which only the moderator and the channel say, in the system's name, come from no
  actor (`SentBy::Channel`); one an actor sends is not let in. `is_announcement` holds for them now
  too, as the channel's own word, which changes nothing else: where it decides - whether what is
  routed goes back to its sender, what an inbox reading on leaves out of its own, what an agent
  notes of a join or a leave - a notice is never the event, its sender is the system, or it is not
  asked.
  After the review, with the maintainer: the requests to respond and the rejections, which only the
  channel says in the system's name, come from no actor too (`ResponseRequested`, `EventRejected`) -
  one an actor sent would have the moderator ask everyone it reaches, past the policy and the hops;
  and the concept has one name, `SentBy::Channel`, the channel's own word:
  `ActorEvent::is_announcement` and `Envelope::announced` go, the two places that asked compare
  `sent_by`, and the agent's intake takes the entry of a join or a leave as it is. "Announcement"
  stays the word for a change of who takes part or of a thread.
- **2026-12-01** — Step 7 committed. Step 8 implemented, not committed yet: `PlanStepFinished`,
  `CommandStarted` and `CommandFailed` come from an agent alone, as `PlanStepStarted` does
  (`SentBy::Agent`). No turn tells them apart: the agent sends all three - `CommandFailed` before a
  turn too, for a command it does not carry out -, and a person sends `CommandExecuted` alone
  outside a turn, for a command of the session, which stays open to anyone.
  After the review: the documents say "an agent", not "the agent the command was asked of", which
  nothing checks - the channel keeps no record of whom a command was asked of -, and no longer that
  the history records every kind an agent alone sends of its turn.
- **2026-12-01** — Step 8 committed. Step 9 implemented, not committed yet: the channel's door is
  named so, apart from a policy's `Admission`, which narrows a list - the module `channel::door`,
  its check `require_entry`, the tests' `try_admit`, and "the door" where the documents and the
  comments spoke of the channel's admission. To admit, and what is admitted (`ChannelLoop::admit`,
  `Admitted`), keep their names: the verb of the door. The founders' admission of a channel created,
  which is their being taken in, keeps its word.
  After the review: the check is `require_entry` and the tests' helper `try_admit`, as the
  channel's other checks that answer why not are named; a stale "the admission" in `Answering`'s doc
  went.
- **2026-12-02** — Step 9 committed; done. A channel's state has one writer, reachable without its
  loop (`ChannelStateController`), and the read marks one of their own
  (`UserChannelStateController`); the channel's own word is recorded with the change it announces
  and reaches no moderator; who may send what into a channel is data (`SentBy`), checked at the door
  (`channel::door`, `Admitted`); the documents describe the cut. The rest of *Done when* went on
  with its reasons: the loop orchestrating and reconciling, the actors, the threads and the mentions
  to 659, the moderator given the members with each call to 660, one membership value for sessions
  and channels to 662.
