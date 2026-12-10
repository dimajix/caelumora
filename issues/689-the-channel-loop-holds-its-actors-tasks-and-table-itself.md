# 689 — The channel loop holds the tasks of its actors and the table of its participants itself

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `ChannelLoop` is one type of some 140 methods over eight files, and two groups of its data have no owner of their own: the tasks of the actors `run` runs are a bare map handed with the `JoinSet` and the sender through 21 methods, and the table of the participants' actors with their handles is changed and read through `ArcSwap` from a dozen places, so that neither can be read, or tested alone, as the part it is.

## The problem

[311](311-split-channel-and-session-loops.md) cut `channel.rs` into files by subject, but every
file is one more `impl ChannelLoop` over the same 18 fields: a file is no part (as found again in
[686](686-the-agents-body-carries-its-intake-and-its-threads.md)). Which fields each method reads
shows two groups of data with methods of their own:

- **The tasks of the actors that run** (`caelumora-kernel/src/channel/run.rs`): `run` holds them
  in locals - `running: HashMap<ActorId, RunningActor>`, the `JoinSet` that owns the tasks, the
  sender the actors send into - and hands them to 21 methods (`apply_change`, `remove`,
  `leave_with`, `take_leave`, `change_thread`, `draw_in`, `wait_for_end`, `task_ended`, `close`,
  `deliver_announced`, `deliver_announcement`, `handle_actor_event`, `process_envelope`, `enter`,
  `record_and_route`, `reject`, `route_event`, `route_event_impl`, `let_delegate_go`,
  `hand_to_delegate`, `announce_removal`). The loop reaches into `RunningActor`'s fields -
  `inbox`, `leaving`, `ended`, `abort_handle` - where it starts, delivers, lets leave and waits;
  `run` itself maps an ended task to its actor by its abort handle. Most of the 21 only pass the
  map on: the event path needs it to check that a sender runs (`handle_actor_event`), that it can
  still be told why it was rejected (`reject`), that one drawn in is not leaving (`draw_in`), and
  to deliver.
- **The table of the participants' actors** (`ChannelLoop::actors`, `mentions`): an
  `ArcSwap<Actors>` and the `MentionDirectory` built from it, always replaced together; changed by
  `take_in_actor`, `drop_actor`, `take_part`, `store_mentions`, `build_mentions`, read by
  `actor`, `runs`, `runs_in`, `taking_part_in`, `participants`, `participant_ids`, `agents_named`,
  `runs_anyone_in`, `threads_taken_part_in`, `participant_name`, `security_context_of`,
  `cancel_actors`, `wake`, `end_actors`, the door (`precondition`, `resolve_mentions`), the
  routing (`deliveries`, `route_event_impl`), the questions (`address_questions`) and the tests
  (`testing.rs`, `new_participant_runtime`) - each through `self.actors.load()` and the map.

`ChannelActor::task` says that whoever stops an actor can wait for its task without going
through `run` (issue 187); nobody does any more: only `spawn_actor` reads it.

## Why it matters

What starting, leaving and ending an actor's task means is written across `run`'s methods, and
can be tested only through a running channel; the tests in `run.rs` build `RunningActor` maps by
hand. Every new reader of the table repeats its filters - by thread, without the internal actors -
and every change of how a participant is held (open issues
[643](643-the-actor-trait-is-an-agents-trait.md),
[660](660-the-moderator-is-a-facet-nobody-can-implement.md),
[662](662-participation-is-written-per-place.md)) changes the loop in many places.

## Considerations

**What is cut, and what stays.** A part is cut by its data (AGENTS.md, "A large type orchestrates
its parts"). Only the two groups above have data of their own and can be built and tested without
the loop. The rest stays the loop's, as its orchestration:

- the door (`admit`, `precondition`, `admit_command`, `admit_given`, `require_parts`) has no data
  of its own - it reads the participants, the threads, the state, the policies and attachments -
  and as a type of its own would bundle parameters;
- the delegation keeps its data in the `ChannelStateController`, its delegates in the table;
- `apply_change`, `reconcile`, `follow_agents`, `start_member`, `add_actor`, `remove_actor`, the
  changes of threads and `draw_in` are what joins the parts;
- the threads (`threads`: `thread`, `take_in_thread`, `is_open`, `origin_of`, `threads_in`, the
  quiet of `wake`, `end_quiet`, `is_quiet`) would be a small part of their own, but 660 rebuilds
  what a thread holds: cut with it, not before;
- the cache of the readers of a context (`context_readers`) is replaced by
  [651](651-who-sees-what-is-decided-by-method-pairs.md), and is not cut ahead of it;
- `message`, `said_in`, `rejoining`, `attending` read the store or the state alone: they extend
  their owners, not this issue ([665](665-smaller-findings-of-the-architecture-review.md) has
  the duplicated store call).

**How the event path reaches the tasks.** Three ways were weighed:

- **(a) One `&RunningActors` instead of the three locals.** The event path keeps one parameter,
  of a named type whose fields it no longer touches; `apply_change` takes `&mut RunningActors`.
- (b) The routing returns what to deliver, and `run` delivers: a return value then passes through
  the same six levels, and the order of deliveries - a join announced by `draw_in` before the
  event that drew in is recorded, whom the moderator asks woken before anything is delivered -
  would have to be held anew.
- (c) The inbox kept in the table of participants: reopens what
  [91](91-double-actor-table.md) kept apart on purpose - the table is read from anywhere, the
  tasks are owned by `run`'s `JoinSet`, so that they end with the channel's task.

Decided: (a). What is gained is an owner of the tasks' logic, tested alone - not shorter
signatures on the event path.

**How a waiter of every actor's end is answered.** Whoever waits with `end_all` is answered after
`run` announced the leave of the last task that ended, as today. `Ended` answers as it is dropped,
and each `TaskEnded` holds it until `run` drops it: nothing to forget to call. The other way, an
explicit `RunningActors::let_go(ended)` after announcing, was not chosen.

**Where `&Channel` comes from.** Which actors are internal (`Channel::is_internal`, issue 420) is
a fact of the channel's document (PATTERNS.md, "One holder per fact"): the table reads it, handed
in, rather than keeping a copy.

**Registering with the threads' moderators** (`Thread::add_actor`, `remove_actor`) stays in the
loop, in `take_in_actor`, `drop_actor` and `take_part`: it touches the threads. With 660, where
the moderator keeps no roster of its own, these become plain uses of the table.

## The interfaces

Agreed with the maintainer on 2026-12-10, before the issue was opened.

### Step 1: `RunningActors`, in `channel/running.rs`

```rust
/// The tasks of the actors `run` runs, with their inboxes: started, delivered to, let leave and
/// waited for by `run` alone, whose `JoinSet` they end with (issue 91).
pub(super) struct RunningActors { /* HashMap<ActorId, RunningActor>, JoinSet<ActorId>, ... */ }

impl RunningActors {
    /// None running yet; what the actors started send goes to `output`, their inboxes behind
    /// `behind`.
    pub(super) fn new(
        channel_id: ChannelId,
        output: Sender<Envelope>,
        behind: Weak<dyn Behind>,
    ) -> Self;
    /// Starts the task of `actor`, its inbox opened with `heard`, the history read up to `end`.
    pub(super) fn start(&mut self, actor: Arc<dyn Actor>, heard: Heard, end: Position);
    /// Whether the task of `id` runs, leaving or not: whether what it sends still enters.
    pub(super) fn runs(&self, id: ActorId) -> bool;
    /// Whether the actor of `id` was told to leave and its task has not ended.
    pub(super) fn is_leaving(&self, id: ActorId) -> bool;
    /// Delivers each of `deliveries` to its actor; not to one leaving, whose inbox is closed.
    pub(super) fn deliver(&self, deliveries: impl IntoIterator<Item = (ActorId, Envelope)>);
    /// Has the actor of `id` leave as `leaving` says, aborted after `STOP_GRACE`; `leaving`
    /// back if none runs.
    pub(super) fn leave(&mut self, id: ActorId, leaving: Leaving) -> Option<Leaving>;
    /// Takes the task of `id` out, its inbox closed, without waiting for it: a delegate let go.
    pub(super) fn forget(&mut self, id: ActorId);
    /// Has `carried_out` answered once every task running now has ended, aborting the rest after
    /// `STOP_GRACE`.
    pub(super) fn end_all(&mut self, carried_out: oneshot::Sender<()>);
    /// Takes out the actor of `id` if it is leaving and its task's end not yet seen: one
    /// starting again under its id.
    pub(super) fn take_left(&mut self, id: ActorId) -> Option<TaskEnded>;
    /// The next task that ended, taken out; pending while none runs.
    pub(super) async fn next_ended(&mut self) -> TaskEnded;
}

/// A task that ended: how its actor left, if it was leaving. Whoever waits with `end_all` is
/// answered as the last `TaskEnded` they wait for is dropped, after `run` announced its leave.
pub(super) struct TaskEnded {
    pub(super) id: ActorId,
    pub(super) leaving: Option<Leaving>,
}
```

Into the part go `RunningActor`, `Ended`, `Leaving`, `deliver`, `abort_unless_stopped`, the bodies
of `spawn_actor`, `wait_for_end` and of `take_leave`'s handling of the task, and the mapping of an
ended task to its actor in `run`; tasks that end after `forget` are passed over by `next_ended`.
`ChannelActor::task` moves to `RunningActor`, made as the task starts. The tests in `run.rs` that
build `RunningActor` maps move to `running.rs`, against its interface.

### Step 2: `ChannelActors`, in `channel/actors.rs`

```rust
/// The actors of the channel's participants and the handles by which a mention names them, kept
/// together: read from anywhere, changed by the channel alone.
pub(super) struct ChannelActors { /* ArcSwap<Actors>, ArcSwap<MentionDirectory> */ }

impl ChannelActors {
    /// Nobody taken in.
    pub(super) fn new() -> Self;
    /// Takes `actor` in under its id, the handles built anew of those `channel` keeps not
    /// internal.
    pub(super) fn take_in(&self, actor: ChannelActor, channel: &Channel);
    /// Takes the actor of `id` out, the handles built anew: what was taken in, if anything.
    pub(super) fn take_out(&self, id: ActorId, channel: &Channel) -> Option<ChannelActor>;
    /// Builds the handles anew, `renamed` called by the name given if it is taken in.
    pub(super) fn rename(&self, renamed: Option<(ActorId, &Name)>, channel: &Channel);
    /// The actor taken in under `id`.
    pub(super) fn get(&self, id: ActorId) -> Option<ChannelActor>;
    /// Whether `actor` is the one taken in under its id.
    pub(super) fn holds(&self, actor: &Arc<dyn Actor>) -> bool;
    /// The actors taken in now, as one snapshot.
    pub(super) fn snapshot(&self) -> Arc<Actors>;
    /// The participants among them, not the actors `channel` keeps internal (issue 420).
    pub(super) fn participants(&self, channel: &Channel) -> Vec<ChannelParticipant>;
    /// The participants taking part in `thread`, not the internal actors.
    pub(super) fn taking_part_in(&self, thread: ThreadId, channel: &Channel) -> Vec<ActorId>;
    /// The handles of the participants, by which a mention is resolved.
    pub(super) fn mentions(&self) -> Arc<MentionDirectory>;
}
```

`ChannelActor` and `Actors` move with it; `ChannelActor` gains `follow(thread, change) -> bool`,
which changes the threads it takes part in and tells whether it changed - today the body of
`take_part`. In the loop stay `take_in_actor`, `drop_actor` and `take_part` (the moderators of the
threads, ending and cancelling the actor) and `cancel_actors`, `wake`, `end_actors` (the quiet of
the threads), using the table; `actor`, `runs` and `runs_in` stay the loop's `pub(crate)` access,
passing to it. `testing.rs` reads it through `get`.

## Order

A refactoring without a change of behaviour, of phase 1 of
[632](632-epic-architecture-of-the-core.md): before
[660](660-the-moderator-is-a-facet-nobody-can-implement.md) and
[662](662-participation-is-written-per-place.md), which change code that it moves. Two steps, each
reviewed and committed on its own: `RunningActors` first, since it takes the most out of the
loop's signatures; then `ChannelActors`.

## Done when

- `run` holds one `RunningActors`; no method of `ChannelLoop` touches a field of `RunningActor`,
  and the part has tests of its own that build no channel.
- `ChannelLoop` holds one `ChannelActors`; nothing outside `channel/actors.rs` touches the
  `ArcSwap` of the table or of the handles, and the part has tests of its own.
- `ChannelActor::task` is gone; the interfaces are as above, or the issue records why not.
- No behaviour changes: the tests and `cargo clippy --workspace --all-targets` pass.

## History

- **2026-12-10** — Opened with the maintainer, from the question whether `ChannelLoop` can be cut
  into parts it only orchestrates, as the agent was in
  [686](686-the-agents-body-carries-its-intake-and-its-threads.md). Interfaces, the way the event
  path reaches the tasks (a) and the answering of `end_all` by drop agreed before opening; one
  issue of two steps, as the maintainer decided.
- **2026-12-10** — Step 1 done, without behaviour changes: the tasks of the actors `run` runs are a
  part of their own (`RunningActors`, `channel/running.rs`), with the interface agreed; `run` holds
  one, the event path takes `&RunningActors`, `apply_change` `&mut RunningActors`, and no method of
  `ChannelLoop` touches a field of `RunningActor`. Into the part went `RunningActor`, `Ended`,
  `Leaving` - whose fields the loop reads as it announces a leave -, `deliver`,
  `abort_unless_stopped` with `stopped`, its only user, the starting of a task, the waiting for
  every task's end and the leave of a task; `ChannelActor::task` is gone, made as the task starts.
  An ended task is answered by dropping it (`TaskEnded`), as agreed; whoever waits with `end_all`
  is still never answered where `run` ends first. `run` and the tests of `run.rs` build the part
  through `ChannelLoop::running_actors(output)`, private to the loop, which hands it the channel to
  read on from behind the history's end. Where the loop's tests built `RunningActor` maps by hand
  to read what is delivered, they start through `RunningActors::start` an actor that hands them its
  inbox (`Handing`), or one told to leave; they test the loop, and stay in `run.rs`. Fixed along
  the way: a running actor's state is one value (`Phase`: running with its inbox, or leaving),
  where two options held it of which exactly one was set; and the test actor that tells what is
  delivered to it is one (`channel::testing::Listener`, which may hang or keep where it stands),
  for the tests of the loop and of the part alike. The part has tests of its own that build no
  channel: an actor delivered to until its task ends, one leaving that runs on without an inbox - a
  leave asked again answered with it -, one aborted after the grace, a task taken out passed over,
  `end_all` answered as the last end is dropped, and only one leaving taken out as left. Beside
  the agreed interface, for the test that a brief delegated behind a starting delegate starts no
  second one: `RunningActors::tasks`, how many tasks it holds, in a block of its own for tests;
  and, decided with the maintainer from the review, `RunningActors::delivers_to`, whether what is
  delivered reaches an actor - for `reject`, which asked whether it runs and is not leaving.
- **2026-12-10** — Step 2 done, without behaviour changes: the table of the participants' actors
  and the handles by which a mention names them are a part of their own (`ChannelActors`,
  `channel/actors.rs`), with the interface agreed; `ChannelLoop` holds one, and nothing outside
  the part touches the `ArcSwap` of the table or of the handles. `ChannelActor` and `Actors` went
  with it, `ChannelActor::follow` with the body of `take_part` that changed the threads it takes
  part in; which actors are internal the part reads of the channel's document, handed in. In the
  loop stay `take_in_actor`, `drop_actor` and `take_part`, the moderators of the threads, and
  `cancel_actors`, `wake` and `end_actors`, the quiet of the threads, using the table; `actor`,
  `runs`, `runs_in`, `participants` and `taking_part_in` pass to it. `user_actor` and
  `delegate_of` downcast what the table gives, as decided in
  [643](643-the-actor-trait-is-an-agents-trait.md). Beside the agreed parts: `drop_actor` takes
  the actor out by its id and gives back what it took out, where both its callers looked it up
  first to hand it in - nothing changed, the handles not built anew, where nothing is taken in, as
  that lookup kept it: the review found that a removal of nobody, or a thread closed without a
  delegate, would otherwise build the handles anew and lose a rename announced but not taken over
  by the actor yet, which the test of `run` taking renames in caught. `take_part` ends the turn of
  one leaving before it follows the thread, as before, and asks `follow` whether anything changed.
  The loop's passing on to the part under names of its own (`is_taken_in`, `build_mentions`) is
  gone, its callers using the part; where the loop looked the table up for whether an actor runs,
  it asks `runs`; both parts are reached through their modules. The part has tests of its own that
  build no channel: what is taken in or out changes the handles with it, and taking out what is
  not taken in leaves them as they were; a rename builds them anew only where the actor is taken
  in; the participants and those taking part in a thread are not the internal actors - a delegate,
  and an approver as the channel handed in lists it -; the table holds the actor taken in and not
  another of its id; and an actor follows a thread and tells whether that changed anything.
  CHANNELS.md names the part. Left for [662](662-participation-is-written-per-place.md), which
  rebuilds participation: as an actor starts, the loop sets the threads it takes part in from what
  the channel stores (`follow_memberships`), a writer of `ChannelActor::threads` beside `follow`.
  With it the issue is done.
