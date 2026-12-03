# Membership and reconciling - design for issue 659, step 8 - 2026-12-03

A design for step 8 of [issue 659](../issues/659-procedures-start-a-session-to-change-it.md),
"what a session reconciles as it starts", brought before steps 5 and 6. It follows a proposal of
another session, checked against the code at `811fea60`. The maintainer decided D1 to D6 of
[section 8](#8-decisions-for-the-maintainer) as recommended (2026-12-03), and D2 again as the
review of step 8a showed what resting would cost; step 8a implements section 3.

## 0. Summary

**The question.** As a channel starts, does what an agent stored still belong to where it takes
part now? An agent let go while the session did not run keeps its state: a turn under way, its
part of a thread. Steps 4d-2 to 4e tried five signs - where the open attendance begins, the last
join, the last leave (`was_away`, committed), the threads named, the last leave per thread. Each
compares a position of the history with how far the agent has read (`heard`), and for each a
counterexample was found: how far an agent has read says nothing about when it came in.

**The proposal.** Membership gets an identity: each time someone comes into a thread a
membership begins, identified by the position of its `ParticipantJoined`, and ends with its
`ParticipantLeft`. A join is recorded where a membership begins and nowhere else. The agent's
state says, per thread, to which membership it belongs; as it starts, it compares that with the
memberships its participant has now - equality, no order of positions - and does what taking in
the leave and join it missed would have done. What should be (the members and their memberships)
and what is (the running actors, an agent's stored state) are brought in line by one function each,
on the channel's side and on the agent's.

**What it removes.** `was_away`, `Attendance::left` and `ActorRuntime::left` (4d-3); the
union `followed = threads() ∪ threads_held()`; the joins recorded for one who never left (issue
568: `follow_agents`, taking in a listed participant whose actor does not run) and with them the
attendance's rule that a join while a range is open continues it; the scattered repairs at a
channel's start (`history::reconcile`, the line fallback of `taking_part`, `follow_agents` at
start).

## 1. Why the signs failed

| Sign | Fails for |
|---|---|
| inbox opens no earlier than the open attendance (4d-2) | a share reaching back before what it kept; one let go from the line alone |
| last join at or after `heard` | a join recorded without a leave: issue 568, `follow_agents` |
| last leave at or after `heard` (`was_away`) | requests delivered again after a live rejoin, a turn begun before its own join is taken in (review D2 of 4d-3) |
| threads held but not named (4e-2) | attendance unreadable as the channel is built (all threads dropped); let go from T and taken into T again while stopped (missed) |
| last leave per thread | as `was_away` |

The common cause: `heard` is a reading position; a membership is a period. The two meet only by
accident.

## 2. Who holds membership today, and where it is reconciled

**Holders.**

- The channel's document: who takes part (`Channel::participants`), who did (`former`), changed by
  `Channel::take_in`, `let_go`, `undo_take_in`; the session's document likewise. The groups of
  participants and so the rights follow the documents.
- The history's attendance (`Attendance`, `caelumora-domain/src/history/standing.rs`): per
  participant and thread the ranges they were given what went to every participant, from the
  share before a join or the join, up to a leave. Folded beside the chain; read by `attending`,
  `attendance`, `left`.
- A running actor's threads (`ChannelActor::threads`), shared with its runtime, kept in step with
  the attendance by `run` at the one point it records a join or leave.
- An agent's stored state (`AgentChannelState`): its parts of threads, their turns, its branches,
  `heard`.

The review of 2026-11-29 (T6) counts four holders of who takes part in a thread; this design keeps
two of them as owners - the document for *who*, the attendance for *where and since when* - and
makes the others projections or checks against them.

**Reconciling, scattered.**

- `ChannelLoop::new`: threads from the state; `history::reconcile` records the leave of a former
  participant whose attendance is still open; actors started in the threads of their open ranges,
  in the line if they have none (`taking_part`).
- `SessionLoop::follow_agents` / `ChannelLoop::follow_agents`: a deleted agent's actor removed (its
  leave recorded), a restored or given-back one started again, a join recorded.
- `run`'s `opening`: where an actor's inbox opens.
- The agent: `was_away` and the threads it follows (`AgentBody::followed`, built from runtime and
  state).

## 3. The concept: membership with an identity

- **A membership** is one period in which a participant takes part in one thread of a channel.
  It begins with a `ParticipantJoined` in that thread and ends with a `ParticipantLeft` there. Its
  **identity** is the position of that `ParticipantJoined` - unique, and recorded already. The line
  is a thread like any other; taking part in the channel is having a membership in at least one of
  its threads.
- **A join is recorded where a membership begins, a leave where one ends - and nowhere else.**
  Starting an actor again is no join: a channel built again, an agent given back after it could not
  run, a listed participant whose actor did not run taken in again (568). What the channel could
  not run is a difference between what should be and what is, not a change of membership. Deleting
  and restoring are events of the lifecycle, and so a leave and a join (decision D2).
- **What belongs to a membership**: the work under way in that thread (a turn, a remote task)
  belongs to the membership it began in. What the agent keeps of the conversation follows today's
  rules (D5).

## 4. What should be: the members and their memberships

Decision D1 is where this lives. Recommended: **the document says who, the attendance says where
and since when**, both written by the one function that takes someone in or lets them go
(`participant::take_in`, `let_go_out_of`), running or not - as they are since 4d. The invariant:

- listed in the document ⇔ a membership open in at least one thread of the channel;
- a former participant ⇔ no membership open.

A crash between the two writes breaks it; the channel restores it as it starts (section 6.1), in
the kernel's name, in both directions - today only the second (`history::reconcile`).

**Not members**: the channel's own machinery - the approver (an internal actor) and a thread's
delegate. They join nothing and are started by their own rule; they are no exception to the
membership rule because they hold none. (Whether delegates go, review T6 step 5, is not 659's.)

## 5. What is: the running actors and the agent's state

- **Running actors.** Started for each listed participant in the threads of their open
  memberships; their threads stay the running copy (`ChannelActor::threads`), changed by `run` at
  the point it records a join or leave. Deriving them live from the attendance (T6 step 3, the
  former 4e-1) is not needed for this design and stays out of 659.
- **The agent's state.** Each part of a thread records the membership it belongs to:
  `AgentThreadState::membership`, set as the agent takes its own `ParticipantJoined` in (the
  envelope carries its position). The threads it follows are those of the memberships its runtime
  names - no union with what its state holds.

## 6. Reconciling

### 6.1 The channel, as it starts

One function, `ChannelLoop::reconcile`, in this order (step 8c; as implemented, the join of a
listed participant without a membership is recorded as its actor starts, by `start_member`, and
only for one that exists and may run; where who takes part cannot be read, nothing is recorded
either way, and every participant starts in the line, which is why `taking_part` keeps its
fallback to the line):

1. its threads, from its state;
2. what should be, made consistent: the leave of a former participant with an open membership
   (as today), and a join, in the line, of a listed participant without one - both in the kernel's
   name;
3. its machinery: the approver, the delegates of what is still delegated;
4. each listed participant's actor, in the threads of its open memberships - one that cannot be
   built or run left out without anything recorded; given back later, started without a join
   (`follow_agents`). A deleted agent is no longer listed once issue 669 takes it out.

### 6.2 The channel, as it runs

Unchanged in principle: a procedure records the change through the `ChannelStateController` and
`run` carries it out, recording before it starts an actor (`ChannelLoopChange::Start`). Two
corrections: taking in a listed participant whose actor does not run, or giving back one left out,
records nothing where its membership goes on (568). Reconciling on every change by
comparing what should be with what is - `run` diffing instead of being told - goes with the
supervisor of T6 step 2 and is not 659's (D6).

### 6.3 The agent, as it starts

One function on the agent side, replacing `was_away` and `leave_threads_let_go`:

- it reads the memberships its participant has now (`ActorRuntime::memberships`); if they cannot
  be read, or are none, it changes nothing and logs it;
- for each part of a thread its state holds:
  - **same membership** - it resumes as today;
  - **no membership now** - it was let go from that thread: its turn there is given up
    (`GivenUpReason::Left`), and the part goes as taking its leave in makes it go (602) - the line
    too, as a live leave of the line alone makes its part go;
  - **another membership, or none it knows** - it was let go and taken in again, or the part was
    stored before memberships were kept (D3): its turn there is given up, and the part keeps its
    branch and belongs to the new membership;
- the threads it follows are those its runtime names;
- an external agent, which keeps to one thread, gives up its open tasks if a membership ended or
  changed.

As implemented in step 8b (`AgentActor::reconcile`, `AgentBody::stale_threads`,
`AgentBody::renew`). The line is not kept apart where its membership ended: an agent let go from
the channel is not started, and one taken in again has a new membership, which keeps the part. A
part of another membership keeps its branch rather than beginning again, which D3 needs for the
states stored before and which keeps what an agent knew of a thread.

Its inbox opens as today; what was delivered of an ended membership and not yet taken in is
dropped as of a thread it does not follow, or, in the line, taken in as a live rejoin takes it in.

## 7. Interfaces (sketch)

```rust
// caelumora-domain, history/standing.rs
/// Where `participant` takes part now: each thread with the identity of its open membership,
/// the position of the `ParticipantJoined` that began it.
pub fn memberships(&self, participant: ActorId) -> BTreeMap<ThreadId, Position>;
// Each range is kept with the position of its join; the open ones give the memberships.
// Gone: `Attendance::left`; a join while a membership is open is not folded (it is no longer
// recorded).

// caelumora-store, history.rs
/// Where `actor` takes part in the channel now, as `Attendance::memberships`.
async fn memberships(&self, channel: ChannelId, actor: ActorId)
    -> StoreResult<BTreeMap<ThreadId, Position>>;          // replaces `left`

// caelumora-api, runtime.rs
/// Where its participant takes part in its channel now: each thread with its membership.
async fn memberships(&self) -> StoreResult<BTreeMap<ThreadId, Position>>;  // replaces `left`

// caelumora-domain, agent/channel_state.rs
pub struct AgentThreadState { /* ... */ pub membership: Option<Position> }
/// Takes in that it was taken into `thread` in the membership `membership`; optional, as the
/// position of a join it takes in is - every recorded join carries one.
pub fn join_thread(&mut self, thread: ThreadId, origin: Option<ThreadOrigin>,
    membership: Option<Position>);
/// The threads whose part belongs to another membership than `now`, each with the one now.
pub fn stale_threads(&self, now: &BTreeMap<ThreadId, Position>) -> Vec<(ThreadId, Option<Position>)>;

// caelumora-kernel, channel
/// Brings what runs in line with what should be as the channel is built (section 6.1).
async fn reconcile(&self, ...);                            // absorbs `history::reconcile`
```

## 8. Decisions for the maintainer

| # | Question | Options | Recommendation |
|---|---|---|---|
| D1 | Who owns membership? | (a) the document who, the attendance where and since when, written together; (b) one store, the document's list a projection | (a): (b) moves the groups and rights off the document, an issue of its own |
| D2 | Do deleting and restoring an agent end its membership? | (a) no: a deleted agent rests, its actor stopped as at a stop, nothing recorded, its turn kept; (b) yes: a leave recorded on deletion, also for a stopped session, a join on restoring | first (a); decided again as (b), in a general form: deleting and restoring are events of an entity's lifecycle, visible as such with all their consequences - deleting takes the entity out of what it took part in, restoring puts it back where it still can. Resting would have needed a special case wherever a leave has consequences: pending approvals, a brief given back, a thread to close, a purge. Carried out by issue [669](../issues/669-a-deleted-agent-rests-in-its-channels.md) |
| D3 | Agent states stored without `membership` | (a) read as belonging to no membership: their turns given up once, transcripts kept; (b) deleted | (a): the general rule applied, no code of its own; (b) loses every agent's memory |
| D4 | Work an agent began before it took its own join in | belongs to the old membership, given up at a restart | as stated: it was begun on what reached it before it came in again |
| D5 | What an agent keeps of a thread when a membership ends | today's rules: a thread's part and branch go (602), the line's are kept (a channel's leave keeps the state for a return) | keep them; one rule for both would change either 602 or the channel's leave |
| D6 | Reconcile on every change by comparing what should be with what is | in 659, or with T6 step 2 (supervisor) | with T6: 659 keeps `run` being told |

## 9. Steps

- **8a** A join recorded only where a membership begins: a member's actor started again records
  nothing where its membership goes on (568, `follow_agents`), and the attendance no longer
  continues an open range on a join. Deleting stays as it is until issue 669.
- **8b** Memberships in the domain, the store and the API, with their one user: the agent
  reconciling as it starts (6.3), replacing `was_away`, `left` and the union of followed threads;
  `AgentThreadState::membership`.
- **8c** The channel reconciles as it starts in one function (6.1), with the invariant both ways.
- Then steps 5, 6 and 7 on this model, and step 9.

**Stored data.** The channel histories are to be deleted already since 4d-3; 8a changes the
folded attendance again. Agent states as D3 decides.
