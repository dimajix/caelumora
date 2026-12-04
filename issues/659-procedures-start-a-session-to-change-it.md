# 659 — Procedures start a stopped session in order to change it, and its hold stands beside their locks

**Status:** done
**Type:** feature
**Priority:** medium
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Ten procedures open their session, starting it if it does not run - resuming agents' turns and loading channels -, against the principle that what changes while an object does not run is written to its document and reconciled as it starts, and the hold of a session against other processes is taken by hand at six places beside the procedure's locks.

## The problem

- `thread::Open`, `thread::Close`, `channel::Create`, `Delete`, `Restore`, `Reclassify`,
  `participant::TakeIn`, `LetGo`, `TakeIntoThread` and `LetGoFromThread` call `session::open`,
  which starts a stopped session. Only `let_go_where_not_running`
  (`caelumora-kernel/src/procedure/participant.rs:1041`) writes a stopped channel's document and
  lets it reconcile. ARCHITECTURE.md, *Reconciled as it starts* (issue
  [590](590-a-session-lets-nobody-go.md)), says the latter. Running or stored is branched by hand
  (`Found`, `ChannelEntry`/`ChannelRun`/`Listed`, `lock_to_open`, throw-away controllers).
- `SessionManager::hold` is taken beside `locks.exclusive(Key::Session(id))` at six places, and
  `Compensation::keep` exists only to carry it.

## Why it matters

Starting as a side effect resumes work the user did not ask for and loads what issue
[381](381-inactive-channels-held-in-memory.md) wants unloaded; with several programs on one store
(issue [554](554-the-terminal-program-keeps-its-data-like-a-server.md)), a procedure that changes a
session without starting it must hold it against the others.

## Decided

With the maintainer on 2026-11-29 (answers 8 and 9 of the architecture review):

- **Procedures change stored state and documents and no longer start a session** to change it:
  documents through their controllers, a channel's state through its `ChannelStateController`
  ([658](658-the-channel-loop-holds-state-and-runtime-at-once.md)). A running session reconciles as
  its documents and state change; a stopped one as it starts.
- **The procedure-lifetime hold moves into the lock table**: who locks a session it does not run
  holds it against every process sharing the store. The run-lifetime hold stays with the
  `SessionManager`.
- Issue [122](122-several-instances.md) is not on the roadmap but stays the direction: a session
  runs in exactly one instance; everything else stays in step through stored state and global
  events.

With the maintainer on 2026-11-30, as issue
[636](636-a-procedure-is-defined-as-a-lifecycle-change.md) was looked at:

- **No state controller of the session.** A session has no state beside its document
  (`StateStore` keeps a channel's, and an agent's and a user's in a channel). What is missing is
  that its `SessionController`, as a channel's `ChannelController`, is made by
  `ControllerManager::new_*` and owned by the loop, beside a controller made to be thrown away
  (`let_go_where_not_running`). Both are held live per process by the
  `ControllerManager`, as the controllers of agents, workspaces and projects are, with the
  `ChannelStateController` of 658 - by the one registry of
  [638](638-attributes-are-changed-by-copies-per-kind.md) -, and the running loop holds the same.
- **A procedure waits for the reconciling.** Where the session runs in this process, a procedure
  that changed its documents or a channel's state asks the loop to reconcile and waits for its
  answer, holding its locks, as it waits for `run` today: its caller sees the effect once
  answered, and what fails in reconciling - an actor that cannot be built - is undone by the
  compensation. This narrows the first point of *Considerations*. Where another process runs the
  session, the procedure refuses (`RunsElsewhere`): the writer of its state is there.
- **Entries of the history are written at once, not caught up.** In a channel that does not run, a
  procedure records joins and leaves, threads opened and closed, by the `ChannelStateController`
  at the end of the history: nothing is said meanwhile, and a leave's `until` is that end. In a
  channel that runs, the loop records them as it reconciles, by the same controller, where `run`
  records them today: a join as the actor starts, a leave once its task has ended, after what it
  sent (262, 417). No list of entries waits for the start: it would be a second place for one
  fact, and the readers of a stopped channel would miss them. This also records the leave that
  `let_go_where_not_running` records nowhere today.
- **Taken over from 636:** the step type for procedures within a session (`InSession<P>`), whose
  copied lines are gone once nothing opens - locking the session is a key's path, reaching it a
  controller -; and attaching the session's workspace, which no running loop does any more
  (`SessionLoop::update_workspace`): the session's controller changes the document, the
  workspace's shares it, and the loop holds the new one as it reconciles.
- **Attaching the workspace is a procedure**, by the definition of 636: it shares the workspace
  with the group of the session's participants, which deleting the session deletes, so it has to
  hold the session against that - a guarded structural change. Its name and interface are put
  before the maintainer with the plan. Holding the session, it writes the session's document by
  its controller and shares the workspace by the workspace's, as above; it starts no session.
- **After 658**, whose `ChannelStateController` is the writer of a stopped channel's state this
  needs: without it, a controller made to be thrown away would be a second writer, which the
  `StateStore` forbids.

With the maintainer on 2026-12-03, as step 5d was planned:

- **Changes of state go through its controller, and running objects follow it**, as 658 decided:
  what a change is and its rules are the controller's, its one writer, whether the object runs
  or not; a running loop decides when it calls it - a leave once the actor's task ended - and
  follows what it answers. Permissions stay with whoever asks for the change. No type of its own
  for a channel that does not run, beside the running one: both write through the
  `ChannelStateController`.
- **A channel's state holds its attendance** (`ChannelState::attendance`), loaded with it as the
  fold of its history (`ChainPart::take_folded`) and folded on as entries are entered, by
  `ChannelState::enter` alone; the running channel, its agents and the views read it there.
- **An attendance that cannot be read** keeps the channel from starting; it is held as one whose
  components cannot be read.
- **A participant without a running actor** is recorded as one with an actor is, the running
  loop following as far as it can - as the stopped paths record them.

## Considerations

- The effects of a procedure on running actors become asynchronous - a participant let go is ended
  as the loop reconciles. Safe, since the door admits only who takes part by the state; the
  security suite and CHANNELS.md say so.
- `Found`, `ChannelEntry`/`ChannelRun`, `let_go_where_not_running` and the throw-away controllers
  go; `Locks::exclusive` can fail with "runs elsewhere".
- The same for the session: its loop reconciles its channels as its document changes.
- `ScopeHolders` could become a lock once the lock table is cross-process; it folds into
  `Lifecycle` first ([639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md)).
- Reopens 593's *Done when* on the holds beside the procedures, for the procedure-lifetime part.
- **As a session starts**, its loop reconciles what changed while it stood, its history aside. A
  participant who joined meanwhile has no state yet and is started as a newcomer, hearing from its
  join as recorded (`HistoryShared`, `ParticipantJoined`), not from the start - today "an actor
  that starts again with its channel joins nothing". An agent let go meanwhile whose state still
  has work under way (`StateStore::channels_with_work_under_way`) is not resumed; who gives that
  work up, and whether a `TurnGivenUp` is recorded for it - the loop as it starts, or the agent
  side (516) -, is to be decided.
- **Behaviour that changes:** an agent whose components cannot be built is taken into a stopped
  session without an error, and found as it starts; how it is then held - as a channel whose
  components cannot be built is held today (`SessionLoop::hold_unavailable`), or otherwise - is to
  be decided.

## Done when

- No procedure starts a session to change it; a stopped session is held through the lock table; the
  running objects reconcile on change; ARCHITECTURE.md and STORAGE.md describe it.
- No procedure opens its session by copied lines; no running loop changes the session's workspace
  (taken over from 636).
- The history of a stopped channel records what procedures changed in it, as that of a running
  one does.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T7.8 and
  F5), with the maintainer's answers to its questions 8 and 9.
- **2026-11-30** — With the maintainer, as 636 was looked at: no state controller of the session,
  procedures wait for the reconciling, entries of the history written at once; the step type and
  the workspace taken over from 636, after 658 (*Decided*).
- **2026-11-30** — Attaching the session's workspace decided to be a procedure, as the definition
  of 636 makes it one (*Decided*).
- **2026-12-01** — Brought forward in 658 (step 1c): the controllers of a session's and a channel's
  documents are kept per instance by the `ControllerManager` (`session_controller`,
  `channel_controller`), each taking over the document it is given, if not older than its own;
  `let_go_where_not_running` writes through the channel's controller of the instance, no longer
  one made to be thrown away. Procedures still start the session; that is this issue's.
- **2026-12-01** — From 658 (step 3): the reconcile that decides in `run` takes over what callers
  of a running channel still change of what runs from their own tasks - taking actors in and out
  (`ChannelLoop::adopt`, `drop_actor`), and threads (`open_thread`) -, and with it what they decide
  on those tables: having the agents followed as the session starts (`follow_agents`), finding an
  actor to end (`remove_actor`), a thread to take into or close; and the mention handles, which
  derive from the actors and are built where they are taken in and out. `still_taken_in` and
  `building_mentions` go then.
- **2026-12-01** — From 658 (step 4): an actor's threads derived from the attendance the
  channel's state holds, which its `ChannelStateController` then keeps live, so that who takes part
  in a thread is kept once - with the reconcile that takes actors in and out in `run`, which
  records their joins and leaves as it does.
- **2026-12-02** — Planned with the maintainer in steps: (1) the procedure-lifetime hold in the
  lock table - `Locks` holds a session against the other processes as it locks a key under it,
  sharing the one hold of this process with the session's run (`SessionHolds`), and
  `Procedure::enumerate` fails with a `Conflict`, deferred or refused; (2) `session::Move` without
  starting the session; (3) the running channel takes its actors in and out in `run` alone, by one
  reconcile (a), builds its threads there (b), and derives an actor's threads from the attendance
  its state holds (c), without a change of behaviour; (4) taking in and letting go in a stopped
  channel, recorded at once by its `ChannelStateController`, and in a running one reconciled and
  waited for; (5) threads opened and closed in a stopped channel; (6) channels created, deleted,
  restored and reclassified in a stopped session, which the running session reconciles; (7)
  attaching and detaching the session's workspace as procedures; (8) what a session reconciles as
  it starts; (9) what is left of the branching on running, and the documents. Decided with it:
  whether another process holds a session is told only to whoever may read it - a procedure reads
  the session as its caller in enumerating, and locks nothing of one it does not see; an agent
  whose components cannot be built is taken into a stopped session without an error and left out
  as the session starts, as today as it starts again; nobody records anything of the work under
  way of an agent let go while the session stood - its turn ended with the stop -, and its state
  from before is discarded as it joins again; reclassifying a stopped channel asks the clearance of
  the participants its document lists; `AttachWorkspace` and `DetachWorkspace`, sharing a
  function; a stopped session locked shared, by the path of the keys under it, its participants,
  channels and threads enumerated from its stored documents and state. *Considerations*, "the
  door admits only who takes part by the state", is not so: it asks the actors the channel runs
  (`takes_part_in`), which is safe as the procedure waits for the reconciling.
- **2026-12-02** — Step 1 implemented, not committed yet: the hold of a session against the other
  processes is the lock table's for as long as a procedure holds it. `SessionHolds` keeps the one
  hold of the process per session, shared by the session's run (`SessionManager::start`, which
  takes it itself) and by the `Locks` of every procedure that locks a key under the session, let go
  once nobody keeps it - deferred, done or undone. `Procedure::enumerate` fails with a `Conflict`,
  which the `Locks` that made it know as deferred or refused; a refused one is answered at once
  (`ProcedureError::RunsElsewhere`, `ProcedureError::Unheld` where it cannot be asked), in place of
  `SessionError::RunsElsewhere`. `SessionManager::hold`, `Compensation::keep` and the six places
  that held by hand go. Whether another process holds a session is told only to whoever may read
  it, otherwise than planned: not by reading the session as the caller in enumerating - which asked
  `GetSession` twice in every procedure, once there and once as it opened the session -, but once
  refused (`Procedure::refused`, by default the refusal): a procedure of a session answers as for
  one that is not there to a caller who may not read it, live or deleted (`session::refused`,
  `refused_to_take_in`); a procedure of a project names the session only to whoever may read it,
  tells whoever may read the project only that one of its sessions is held elsewhere
  (`ProjectError::SessionElsewhere`), and anyone else as for a project that is not there. Stopping
  a session another process holds, which answered `false`, is refused so.
  After the review: starting the interrupted sessions again ends only as the executor shuts down,
  not at a session another process holds; a hold is let go before the keys that held it, under the
  lock `SessionHolds` finds holds by (`SessionHolds::let_go`), so that whoever the keys admit next
  does not find it half let go; the lock a refused creation took of its session is removed with
  it, as a purge removes it. What stays: a procedure on an id no session has holds it while it
  runs, and the lock file of the backend `home` stays behind - a step of its own, `InSession<P>`,
  reads the session as the caller once before anything locks it, in place of
  `Procedure::refused`.
- **2026-12-02** — Step 1 committed. Step 1b implemented, not committed yet: a procedure within a
  session - opening it, creating, deleting, restoring and reclassifying a channel, opening and
  closing a thread, taking in and letting go - is written as one (`InSession`, the step type taken
  over from 636), which a blanket implementation makes a procedure: the session read as its caller
  once, before anything is locked (`Reach`, `Reaching::Reading` or `Joining`), one they do not
  reach neither locked nor held and answered as not there; then locked to be opened, and opened
  for it in the kernel's name as it is carried out. `lock_to_open` and opening the session leave
  the procedures, `open_to_take_in` goes, and so do their overrides of `Procedure::refused`, which
  stays for stopping, moving, deleting, restoring and purging a session and for the procedures of a
  project, whose reads of the session are their own. These lock nothing of a session there is
  none of, live or deleted, as read in the kernel's name (`is_there`), so that a procedure on an id
  no session has holds nothing and leaves no lock behind.
  After the review: whether there is the session goes into the plan, so that one there is none of
  is answered without being read again and nothing is done unlocked; it is read live, deleted and
  live again, so that a session whose mark a restoring takes away between the reads is not missed,
  by one function with the project it lies in (`project_of`); the test asks the shared locks
  whether a hold was asked at all (`SharedLocks::tried`). A procedure within a session on a
  deleted session another process holds now answers that it is not there, where it answered
  `RunsElsewhere`: it acts on none that is deleted. A further step type over `InSession` - 636's
  `InChannel` - would be one of it (`impl<P: InChannel> InSession for P`), as two blanket
  implementations of `Procedure` overlap.
  With the maintainer: `InSession` in a module of its own (`procedure::in_session`), with what
  locks and opens a session for it, so that the first sentence of `procedure::session` stays one.
- **2026-12-02** — Step 1b committed. Step 2 implemented, not committed yet: putting a session into
  another project, or taking it out, no longer starts it (`procedure::session::Move`). It finds the
  session as its caller may read it (`SessionManager::find`) and writes its document by the
  controller of the instance - the running loop's, or the one
  `ControllerManager::session_controller` gives of the stored document, which takes it over where
  it is not older -, so that a session that runs holds what changed at once; `move_to` takes that
  controller, from session creation too. No new interface: the controller is given the document
  read, as the session's start gives it, rather than loading it by id as planned. Opening a
  session leaves the procedures of `procedure::session` but for `Open`, which is one within it
  (`in_session::open`, private, reading in the kernel's name what `InSession` reached).
  With the maintainer: ARCHITECTURE.md, *Reconciled as it starts*, says that a change while an
  object does not run is stored in the kernel's name where it was permitted in another's - as
  letting someone go is -, not for every change: moving a session, renaming it, are stored in the
  caller's name, as while it runs.
- **2026-12-02** — Step 2 committed. Step 3 (a and b) implemented, not committed yet: once a
  channel's `run` runs, it alone changes who runs in the channel, in which threads and by which
  handle. Actors and the moderators of threads are built where they are taken in, and taken into
  the channel by `run` as it starts them (`ChannelLoopChange::Start`, `Open` carrying the
  moderator); letting go is a request of its own (`ChannelLoopChange::Remove`), whose actor `run`
  finds, ends and takes out, or whose open attendance it records, as `remove_actor` and following
  the agents did in their callers' tasks; renames and rebuilding the handles are requests
  (`ChannelLoopChange::Mentions`), so that `building_mentions` goes. A founder's start is waited
  for, as anyone's is, and opening a thread waits for `run` before its founders are taken in, so
  that what decides on the threads finds it. Before `run` runs - as the channel is built, or as it
  is to start - the channel takes actors and threads in and out itself, as before: `run` starts an
  actor taken in so only while it is still taken in (`TakenIn::Already`), which is what
  `still_taken_in` was, now for that case alone - a deviation from the plan, which had it go. 3c,
  deriving an actor's threads from the attendance, goes into step 4, with the maintainer.
  After the review: a delegate is started by `run` itself, or as the channel is built, and so
  taken in at once (`start_delegate`), where handing it to `run` behind what was queued let a
  second brief start a second delegate and a closing queued behind leave one running; what is
  carried out at once before `run` runs goes through one place, under the lock `run` takes its
  requests by (`ChannelLoop::change_runs`, `before_run`), so that a change made there crosses
  neither `run` starting nor another - what `building_mentions` kept apart. A rename takes effect
  once `run` gets to it, as the run loop takes it behind what it routes first; and a procedure now
  waits for a founder's start and a thread's opening without a bound, as it waited for whoever
  was added - a session whose `run` ended with a channel that panicked starts no channel any
  more, and such a wait would hang, as the wait for whoever is added does already. Tests: of a
  delegate `run` starts, and of a rename and a removal of nobody through `run`.
- **2026-12-02** — Step 3 committed; issue
  [666](666-a-session-whose-run-ended-stays-registered.md) opened for a session whose run ended
  with a panicking channel, which stays registered while what waits for it waits for ever. With
  the maintainer, step 4 in parts: (4a) the channel's state records who joins and leaves; (4b)
  `InSession` hands the session running or stored (`SessionAt`), and what still needs it running
  starts it itself; (4c) letting go and (4d) taking in without starting the session; (4e, 3c) an
  actor's threads from the attendance. Step 4a implemented, not committed yet:
  `ChannelStateController::join`, `leave`, `join_thread` and `leave_thread` record the joins and
  leaves - with what a newcomer was given (`HistoryShared`) - as `record` records an entry, each
  announcement carrying its position, with the delegations they moved on; `run` delivers them
  (`deliver_announced`) where it announced them itself before. Each entry is stored as it is
  recorded, as they were: not all of a join's entries in one write.
  After the review: `until` is a position, given by whoever lets go - a running actor's leave the
  position from which nothing was delivered to it; who decides where a thread counts as joined in
  is the domain's (`ThreadId::joined_in`), and whether the state holds a thread open
  (`ChannelState::is_open`), so that the controllers reach nothing of the running channel's
  module; the controller's private recording is `enter_announcements`, beside
  `enter_announcement`. A participant's joins, or leaves, in several threads now share one span,
  where each announcement began one of its own: one action, as *Correlation* has it.
  With the maintainer: the speaking context is `announcing`, as in the controller's other methods.
- **2026-12-02** — Step 4a committed. Step 4b implemented, not committed yet: `InSession` finds the
  session for its procedure as it is carried out, running here or as the controller of its stored
  document holds it (`SessionAt`), and starts nothing; whatever still needs the session to run -
  opening it, the procedures of channels, threads and participants until steps 4c, 4d, 5 and 6 -
  starts it itself (`SessionAt::started`), as opening it did before. No change of behaviour.
- **2026-12-02** — Step 4b committed. Step 4c implemented, not committed yet. First, with the
  maintainer: what `record` does under its lock, storing nothing, is a function of its own
  (`ChannelStateController::enter`), so that the joins and leaves of a change are recorded under
  one lock and stored in one put, and answer whether it was stored (`Announcements::stored`) - a
  running channel logs a failure, as `record` does; a procedure fails with it. Then letting go
  starts no session: `LetGo` and `LetGoFromThread` reach a channel running or not
  (`SessionAt::channel_for`, `ChannelAt`), and in one that does not run - its session stopped, or
  its components not to be read - the participant goes out of its document by its controller and
  their leave is recorded at once in its history, in the name of whoever let them go, by its state
  taken over as stored (`record_leave`, `record_thread_leave`); a thread they take part in alone
  is refused as in a running channel (`LastThread`). `let_go_where_not_running` records the leave
  as well, for a channel restored before it is built. A leave recorded so ends the attendance, so
  that building the channel finds none open: `reconcile` stays for one whose actor had not ended
  as its session stopped. `lock_to_open` is `lock_session`: a procedure within a session that does
  not run holds it alone, whether it starts it or not. Behaviour that changes: a stopped session
  stays stopped as someone is let go from it; the leave in a channel that did not run is recorded
  as it happens, in the name of whoever let them go, no longer in the kernel's as the channel is
  built.
  After the review: who reaches a channel of a session is asked once, for a session running or not
  (`session::reaches`); how the kernel names whoever it announces something of, its id if it
  cannot be named (`ControllerManager::named`); whether someone may leave a thread alone, of the
  threads they take part in (`channel::require_leaving`); the channels a session lists, running or
  stored (`SessionAt::channels`), which starting it reads too; a change that entered nothing
  stores nothing. The security suite holds that letting go from a stopped session asks what it
  asks of a running one. A rare case the documents name: a channel that does not run whose
  document was stored but whose history was not, as someone was let go, has their leave recorded
  as it is built (`reconcile`), since asking again finds them gone from the document. With a
  channel named, a channel of a running session whose components cannot be read still refuses
  (`ChannelUnavailable`), as before.
- **2026-12-02** — Step 4c committed. Step 4d begins with a step of its own, 4d-1, without a
  change of behaviour: in how many threads of a channel an agent takes part is a property of its
  kind, given as it is registered (`Threads`, `LibraryBuilder::register_agent_kind`,
  `AgentKinds::threads`), no longer asked of its actor (`Actor::takes_part_in_several_threads` is
  gone), so that it is known of a participant whose actor does not run
  (`ResolvedParticipant::takes_part_in_several_threads`). Decided with the maintainer for the rest
  of 4d: an agent whose channel is built opens its inbox no earlier than where its open attendance
  begins, as it does when it joins a running channel (`HistoryStore::attending` answers that
  start as well), so that one taken in while its channel did not run sees no more of the history
  than it was granted; and an agent whose inbox opens after what it kept was away and drops the
  work it had under way - done by the agent side, not by the kernel writing its state.
- **2026-12-02** — Step 4d-1 committed. A step 4d-2 - an actor that starts again with its
  channel opening its inbox no earlier than its open attendance begins - was implemented and
  discarded with the maintainer: the inbox reads the history as the participant, so that it never
  read more than it was given, and where its view begins tells neither way whether an agent was
  away - not for one taken in again with a share reaching back before what it kept, wrongly for
  one let go from the line alone. Step 4d-3 implemented, not committed yet: where a participant
  last left the channel is named (`Attendance::left`, `HistoryStore::left`, `ActorRuntime::left`),
  and an agent that last left it at or after what it kept was let go while it did not run
  (`AgentBody::was_away`): as it starts it gives up every turn, as it leaves
  (`GivenUpReason::Left`), staying asleep if it slept, and an external agent gives up every open
  task, cancelled at its remote agent - by the one way it gives them up as it leaves, which now
  tells the turn of each working one given up as well; one that asked back ended its turn with the
  question. First the last join was named; the review showed that a
  join recorded without a leave - an agent left out as its channel started and given back (issue
  568), or one restored - would have dropped work of an agent that never left, so the maintainer
  chose the leave. Stored histories must be folded anew (`HistoryStore::rebuild`) or deleted: an
  attendance folded before keeps no leaves and is not read.
- **2026-12-02** — Step 4d-3 committed. Step 4d-4 implemented, not committed yet: taking in starts
  no session. `TakeIn` and `TakeIntoThread` reach a channel running or not
  (`SessionAt::channel_for`, which now takes how the caller reaches it, `Reaching`: who joins a
  channel is not asked whether they may read it). In a channel that does not run nobody is built:
  the participant goes into the documents by their controllers and their join is recorded at once in
  its history, in the name of whoever took them in, with what they were given (`record_join`,
  `history_start` without a running channel); the compensation takes the documents back and records
  a leave. One let go before whose leave the history did not record has it recorded first, in the
  kernel's name, as building the channel would (the case the review of 4d-3 found, once taking in no
  longer builds the channel first). Into a further thread of a channel that does not run, what a
  running channel refuses is refused by one check of both (`channel::require_entering`, beside
  `require_leaving`), and the join recorded at once. A session that does not run follows nobody new:
  its channels follow their agents as it starts. Behaviour that changes: a stopped session stays
  stopped as someone is taken in or into a thread; an agent that cannot run is taken in without an
  error and left out as its channel starts. Taking in and letting go in a channel that does not
  run have one shape: `record_join` and `record_thread_join` beside `record_leave` and
  `record_thread_leave`.
- **2026-12-03** — Step 4d-4 committed. Step 4e implemented and discarded with the maintainer, and
  folded into step 8, which now comes before steps 5 and 6. 4e-1 - deriving an actor's threads
  from the attendance - failed on an internal actor and a delegate joining nothing, a participant
  listed without an open attendance, and a newcomer built before its join is recorded; 4e-2 - an
  agent leaving, as it starts, the threads its state holds and its runtime no longer names - gave
  up its work in every further thread where the attendance could not be read as the channel was
  built, and missed one let go from a thread and taken into it again while the session did not run.
  Every sign tried since 4d-2 - where the open attendance begins, the last join, the last leave
  (`was_away`), the threads named - compares a position of the history with how far the agent has
  read, which says nothing about when a membership began. Step 8 begins with a design of
  membership with an identity and one reconciliation of what should be against what is
  (`work/2026-12-03-membership-and-reconcile.md`), put before the maintainer before code;
  `was_away` stays until it replaces it.
- **2026-12-03** — The design of membership and reconciling put before the maintainer, who decided
  D1 to D6 as recommended: the document says who takes part, the attendance where and since when,
  written together; deleting and restoring an agent end no membership - a deleted agent rests,
  nothing recorded; agent states stored without a membership count as belonging to none; work
  begun before an agent took its own join in belongs to the membership before; what an agent keeps
  of a thread as a membership ends follows today's rules; reconciling on every change by comparing
  what should be with what is goes with T6 step 2, not 659. Step 8 in parts: 8a joins only where a
  membership begins, 8b memberships with the agent reconciling as it starts, 8c the channel
  reconciling as it starts in one function.
- **2026-12-03** — Step 8a implemented, not committed yet: a join is recorded only where a
  membership begins. A member whose actor does not run and whose membership goes on - left out as
  its channel started, given back, deleted while the session did not run and restored, or taken in
  again (568) - has it started again in the threads of its open memberships, recording nothing
  (`ChannelLoop::restart_actor`, `participant::start_again`, which ignores a grant asked now: the
  membership's was given as it joined). The attendance no longer continues an open range on a
  join: one recorded where a range is open begins none. This reverses what issue 564 (step 2) and
  issue 568 decided - recording the join of one added while listed, since its actor starts only
  then -: 568 kept it because telling that case apart needed a special case in `take_in` and
  `follow_agents`; with memberships the case is one rule, a membership open or not, read from the
  attendance. The review of 8a showed that a deleted agent resting in its channels - decision D2
  as first taken, which the first implementation of 8a carried out - would need a special case
  wherever a leave has consequences: pending approvals, a brief given back, a thread to close, a
  purge. With the maintainer, D2 decided again: deleting and restoring are events of an entity's
  lifecycle, visible as such with all their consequences; issue
  [669](669-a-deleted-agent-rests-in-its-channels.md) opened for it, and deleting stays in 8a as
  it was. Behaviour that changes: no join in the history for one whose membership goes on.
- **2026-12-03** — Step 8a committed. Step 8b implemented, not committed yet: memberships have an
  identity, the position of the `ParticipantJoined` that began them, kept beside the attendance
  (`Attendance::memberships`, `HistoryStore::memberships`, `ActorRuntime::memberships`), which
  replace the last leave of 4d-3 (`left`). Each part of an agent's state belongs to the membership
  its own join began (`AgentThreadState::membership`, set by `AgentChannelState::join_thread` from
  the position of the join it takes in). As it starts, an agent compares its parts with its
  participant's memberships now (`AgentChannelState::stale_threads`, `AgentBody::stale_threads`)
  and, where one ended or changed, or the part belongs to none it knows, gives the turn there up as
  one it left (`give_up_left`, `RunControl::let_go_of`, also what leaving gives up now) and renews
  the part as taking in the leave or join it missed would - gone where the membership ended, kept
  for the new one where it changed (`AgentBody::renew`) - (`AgentActor::reconcile`); an external
  agent gives up its open tasks. Each range of the attendance keeps the position of its join, the
  open ones giving the memberships. Nothing is changed where
  the memberships cannot be read, or are none - the history and the document disagreeing, which
  step 8c repairs. `was_away` and the union of followed threads go: an agent follows the threads
  its runtime names. Behaviour that changes: let go from a thread alone while the session did not
  run, an agent leaves it as it starts; let go from it and taken in again, it gives its turn there
  up; agent states stored before have their turns given up once (D3). Stored data: the folded
  attendance of the channel histories changes again, so stored histories are to be deleted, as
  since 4d-3.
- **2026-12-03** — Step 8b committed. Step 8c implemented, not committed yet: a channel reconciles
  in one function as it is built (`ChannelLoop::reconcile`, taken out of `ChannelLoop::new`): its
  threads, the leaves its history missed (`record_missed_leaves`, which `history::reconcile` was),
  its machinery - internal actors and delegates, which hold no membership -, then each
  participant's actor in the threads of its open memberships. A participant listed without one
  joins as its actor starts, in the kernel's name - where it last took part, given the history
  from where its last range began, or the line from its join on if it never took part -, so that
  the invariant holds both ways: listed with a membership, former without. One that no longer
  exists or may not run is left out, nothing recorded. Starting a listed participant's actor is
  one method now (`ChannelLoop::start_member`, which `restart_actor` of 8a became), used as the
  channel starts, as an agent is given back (`follow_agents`) and as one listed is taken in again
  (`start_again`). Where who takes part cannot be read, nothing is recorded either way and every
  participant starts in the line, as the agent side changes nothing then; `rejoining` gives
  nothing before the join to one that never took part, no longer the whole history - what it was
  granted is not known.
- **2026-12-03** — Step 8c committed; step 8 is done. Step 5a, without a change of behaviour:
  what a thread's opening and closing ask of the channel's state is shared between a channel that
  runs and one that does not - `channel::require_origin`, `channel::require_closing` (the running
  channel adding its running actors) and `channel::draws_in`, the rule whom a thread draws in,
  built on `require_entering` -, so is what a thread's opening is (`ThreadSpec::opening`,
  `ChannelState::opening`, `held`), and `ChannelStateController::open` and `close` answer whether
  they were stored (`Announcements`), as `join` and `leave` do. With the maintainer, step 5 goes on
  in two more steps: 5b, the view lists the open threads of a channel that does not run from its
  stored state, which the REST server answers an opening with; 5c, threads opened and closed
  without starting the session.
- **2026-12-03** — Step 5a committed. Step 5b: the views read a channel's open threads from its
  state whether it runs or not (`ControllerManager::read_channel_state`): of the controller that
  lives in this instance, held by the running channel or a procedure, else as its document is
  stored, nothing of its history loaded and nothing folded anew (`StateStore::get_document`), so
  that a reader writes nothing beside the state's one writer. Where a participant takes part they
  read from the memberships its history records; what exists only while a channel runs, from the
  running loop still. `ChannelLoop::openings`, which only the view used, goes. The REST server
  answers an opening with the thread as the view lists it, which a session that does not run now
  does. With the maintainer, two more steps are planned: 5d, a channel that does not run is taken
  over once, as a procedure reaches it, its missed leaves recorded then (`ChannelAt::state`); and
  in step 9, the views read documents and a user's state in a channel through their controllers,
  and the findings left open - a join recorded only where a membership begins, checked in
  `ChannelStateController::join`; `ChannelLoop::moderator` holding a guard across an await; the
  copies of `at_the_line` in the security suite.
- **2026-12-03** — Step 5b committed. Step 5c: threads are opened and closed in a session that
  does not run, without starting it. `thread::open` takes the session running or not
  (`SessionAt`); in a channel that does not run, the opening is recorded at once in the name of
  whoever opens it, the founders taken in by the stopped paths of 4d, the author of the message it
  hangs at drawn in by the same rule (`channel::draws_in`) - what cannot be read or stored logged,
  as a running channel logs it -; the compensation records the closing. `thread::Close` closes a
  thread of a channel that does not run as its state and attendance allow
  (`channel::require_closing`), its owned agents let go (4c) and deleted, a former participant
  whose leave was missed there leaving first, in the kernel's name, its closing recorded at once.
  The sub-agents, which start in a running channel, hand theirs (`SessionAt::Running`). The REST
  server answers an opening in a session that does not run with `201`, as the view lists the
  thread since 5b.
- **2026-12-03** — Step 5c committed. With the maintainer, step 5d follows 658's decision (above)
  instead of a type for a channel that does not run: 5d-1, the channel's state holds its
  attendance; 5d-2, the rules of who takes part move into the `ChannelStateController`, which the
  running loop follows and the stopped paths call; 5d-3, a channel that does not run is taken over
  once as a procedure reaches it, its missed leaves recorded then. Step 5d-1 implemented, not
  committed yet: `ChannelState` holds its attendance, loaded with it - a chain's holder takes in
  its fold's document as the store loads the chain, after a fold a crash left short was folded
  anew (`ChainPart::take_folded`), and one it cannot take in is folded anew from the chain too;
  `get_document` reads it as far as it is folded - and folded on as an entry is entered: the
  history is private, entered by `ChannelState::enter` and `fit_into` alone. The running channel
  reads who takes part, and where it rejoins, of its state; the agents' runtime and the views by
  `ControllerManager::read_channel_state`; `HistoryStore::memberships` goes. So they now see what
  was recorded and not yet stored, as the state holds it. The procedures read the store until
  5d-3, so that until then, after a put that failed, they may see less than the running channel.
  A test holds the attendance held equal to the one the store folds, after a fitting and after a
  put that failed; the store suite compares it with the history's on every backend. A history that
  cannot be read fails loading the channel's state, and so starting its session, as before;
  reconciling no longer has a way for an attendance it could not read. Holding such a channel as
  one whose components cannot be read, as decided, is 5d-2's.
- **2026-12-03** — Step 5d-1 committed. Step 5d-2a implemented, not committed yet: the rules of who
  takes part where are the `ChannelStateController`'s, asked of the memberships its state holds as
  it records a change - the free functions `require_entering`, `require_leaving` and `draws_in`
  go into it. `join_thread` and `leave_thread` refuse as the rules say and answer the refusal;
  `require_entering`, `require_leaving` and `draws_in` of the controller ask the same ahead;
  `leave` leaves every thread the attendance holds - neither it nor a leave handed to `run`
  (`ChannelLoopChange::Leave`, `Leaving`) carries threads any more -; `join` of one whose
  membership is still open records that leave first, in the kernel's name, which `record_join`
  did. The running channel asks ahead of the controller instead of its actors' threads; its `run`
  records by the controller first and the actor follows (`take_part`), also where the join or
  leave was done meanwhile. The stopped paths call the same methods: the `record_*` functions ask
  nothing themselves and read no attendance of the store - what is left of them, the name and the
  announcing, goes with 5d-3, as do the procedures' own readings of the store's attendance. Tests
  that let actors take part, or leave, without a membership recorded, or took someone into a
  thread opened before `run` recorded it - which no procedure does, as opening waits for `run` -
  record first what the channel would (`ChannelLoop::opened_as_run_opens`).
- **2026-12-03** — Step 5d-2a committed. Step 5d-2b implemented, not committed yet: in a running
  channel, a participant whose actor does not run is taken into a thread and let go from one as
  one whose actor runs, as decided - `run` records the join or the leave by the channel's state,
  and the actor follows where one runs; started later, it starts in the threads it was taken
  into. `ChannelLoop::take_into_thread` takes the participant as the procedure resolved it, as the
  stopped path does, and whether they may take part in several threads goes with the join
  (`ThreadChange::Joins`). Drawing in stays with running actors, as a thread draws in whom it
  asks, while a channel that does not run draws in the author of the message a thread hangs at
  whether or not their actor would run: named in CHANNELS.md; with the maintainer, a running
  channel draws in one without an actor as well, in a step of its own (5d-2b′). The security suite
  holds that one without a running actor is asked what one with an actor is.
- **2026-12-03** — Step 5d-2b committed. Step 5d-2b′ implemented, not committed yet: a running
  channel draws in the author of the message a thread is opened at whose actor does not run as
  well - resolved as a procedure takes them in, their join recorded by the channel's state - as a
  channel that does not run draws them in; passed over stay one whose actor is leaving, and one
  that no longer exists, resting in the channel. A message draws in only whom it can: its speaker
  runs, and only those whose actor runs can be mentioned. An actor whose start was handed to `run`
  while a thread drew its participant in takes part where its memberships go on as `run` starts it
  (`ChannelLoop::follow_memberships`), so that no actor starts beside what the state holds; what a
  participant is called as the channel announces it is one method (`participant_name`).
- **2026-12-03** — Step 5d-2b′ committed; issue
  [670](670-a-participant-whose-actor-cannot-be-built-looks-available.md) opened for what it
  showed. Step 5d-2c implemented, not committed yet: a channel whose history cannot be read is
  left out as its session opens and held as one that cannot run, as decided. What a store keeps
  but cannot read is told apart from a store that failed (`StoreError::Unreadable`, reported for a
  state's document and journal, a chain's nodes and head, and the JSON store's files); building a
  channel whose state is so marks it (`ChannelError::HistoryUnreadable`), and the cause of an
  unavailable channel is one of two (`session::Unavailable`: its components, its history), shown
  without what the store reported, and logged with it. A store that failed keeps the session from
  opening, as before. Every place that reads what a store keeps reports what it cannot read so -
  states, histories, transcripts, kept values, folds, entity documents -, and a part named on the
  way keeps it (`of_part`); a state that cannot be written stays `Backend`. Restoring a channel
  whose history cannot be read answers `409 channel_unavailable`. A procedure that reaches such a
  channel while its session does not run is answered as a running session answers
  (`stopped_state`: `SessionError::ChannelUnavailable`); whoever leaves the session leaves it in
  its document, the leave recorded once its history can be read (`record_missed_leaves`).
- **2026-12-03** — Step 5d-2c committed. Step 5d-3 implemented, not committed yet: a channel that
  does not run is taken over once, as a procedure reaches it (`ChannelAt::stopped`): its state as
  stored now, and the leaves its history missed (`ChannelState::missed_leaves`, which the running
  channel's `record_missed_leaves` asks too) recorded at once, in the kernel's name.
  `ChannelAt::Stopped` carries the state so taken over, and `ChannelAt::state` gives the state of
  a channel running or not; `stopped_state`, `announcing_in` and the `record_*` functions go, the
  procedures calling the `ChannelStateController` directly, and they read who takes part of it,
  no longer of the store. How a channel speaks in someone's name is one function
  (`ControllerManager::answering`), for its running loop and the procedures alike. Letting
  someone go from a session takes them out of the document alone of a channel whose history
  cannot be read, the leave recorded as it is built again (`let_go_out_of_stopped`); letting them
  go from such a channel alone is refused as a running session refuses it
  (`ChannelUnavailable`). What reaching a stopped channel records stays recorded whether the
  procedure goes on or is refused: it reconciles what the document says already. Taking a channel
  over comes before its document is changed, so that a store that fails then leaves the
  participant listed until asked again, where it was taken out of the document before.
- **2026-12-04** — Step 5d-3 committed. With the maintainer, step 6 in two parts: (6a) without a
  change of behaviour, what creating and restoring a channel asks reads the session's document,
  and they answer with no running channel - creating it with its id, restoring it with nothing -,
  and reclassifying becomes a function of a channel running or not
  (`procedure::channel::reclassify`); (6b) the four procedures of a channel - creating, deleting,
  restoring and reclassifying it - no longer start its session. Decided with it: reclassifying
  asks the clearance of the participants the channel's document lists, running or not - also of
  one left out as its session started, and no longer of an internal actor, which the document
  lists apart from its participants and which nothing clears. Step 6a implemented, not committed
  yet (`asked_for` and `to_restore` take the session's document; `channel::Create` answers a
  `ChannelId`, `channel::Restore` nothing); reclassifying as a function is left out of it, to be
  proposed to the maintainer as a step of its own, as it changes the rule.
- **2026-12-04** — Step 6a committed. With the maintainer, what a procedure acts on it only finds:
  the session, a channel or a thread of it, running or not (`SessionAt`, `ChannelAt`), which
  decide and record nothing of their own - what a change asks is the procedure's, what it records
  the controllers'. Taking a channel that does not run over is so its state's controller's, which
  records the leaves its history missed itself, in the kernel's name, as `join` records the
  missed leave of who joins - each leave under its lock and stored on its own, not all in one.
  Steps renamed: (6b) reclassifying a function of the procedure, with the rule decided for it,
  its session still started; (6c) the four
  procedures of a channel no longer start its session. Step 6a′ implemented, not committed yet:
  `ChannelStateController::reconcile_stored` takes the state over and records the missed leaves,
  each named as its caller names them - the controller knows no `ControllerManager`, which names
  them -, and `ChannelAt::stopped` finds the channel by it alone. One difference, in a case hardly
  to arise: a store that reports the history unreadable as a missed leave is stored - having just
  read it - now makes the channel unavailable, as reading it does, where it failed as a store
  that failed before; letting someone go from the session so takes them out of its document
  alone.
- **2026-12-04** — Step 6a′ committed, `take_over` named `reconcile_stored` with the maintainer.
  Step 6b implemented, not committed yet: reclassifying a channel is a function of the procedure
  over the channel as it was found, running or not (`procedure::channel::reclassify`), its session
  still started; `ChannelLoop::reclassify` and its module go, and a running channel follows a
  lowering by ending its turns (`ChannelLoop::cancel_actors`). It asks the clearance of every
  participant the channel's document lists, in its order, whether their actor runs or not - one
  left out as its session started is asked now, where only the actors running were; an internal
  actor of the channel was asked nothing before either, nothing clearing it. One listed that
  cannot be resolved - an agent whose personality is gone, which nothing but an edit of the store
  outside the kernel brings about - now fails it, as it fails creating and restoring a channel,
  where it was passed over as left out.
- **2026-12-04** — Step 6b committed. Step 6c implemented, not committed yet: creating, deleting,
  restoring and reclassifying a channel no longer start its session. What they ask reads the
  session's document of its controller; a channel created in a session that does not run is
  found with its new state (`ChannelAt::stopped`), its founders' joins recorded at once; one
  deleted is found as the views find it, its document alone, nothing taken over - one whose
  history cannot be read is deleted so too (`SessionAt::listed_channel_for`); one restored is
  listed again and built as the session starts. Where the session runs, the channel is built or
  stopped as before. Finding a listed channel of a session that does not run, one listed but
  gone from the store is no longer found (`ChannelNotFound`), where reading it failed
  (`StoreError::NotFound`). Opening a session is now the one procedure that starts one
  (`SessionAt::started`). Where the session does not run, nothing of a channel created or restored
  is built until it starts, as of one taken in (decided on 2026-12-02): a channel whose components
  cannot be built in its owner's name is created or restored all the same and left out as the
  session starts (issue 463), and a founder whose actor cannot run is recorded as joined and left
  out as the channel starts - where a running session fails and takes the channel back. Decided
  with the maintainer: a channel deleted while its session does not run ends nothing of its
  actors, which stopped with the session keeping their turns and an external agent's remote
  tasks, as a session deleted while it does not run ends nothing of its actors; that the deletion
  reaches them as they start again, for a channel and a session alike, goes into an issue of its
  own.
- **2026-12-04** — Step 6c committed; the deletion that does not reach the actors of a session or
  channel that does not run is issue
  [671](671-a-deletion-while-stopped-does-not-reach-the-actors.md). Step 7 implemented, not
  committed yet: attaching a workspace to a session and taking it away are procedures
  (`procedure::session::AttachWorkspace`, `DetachWorkspace`, sharing `attach`), built as `Move`:
  the session held exclusively, found as the caller may read it, running or not, and its document
  changed by its controller, without starting it; where it runs, its loop holds the workspace its
  document names (`SessionLoop::follow_workspace`). `SessionLoop::update_workspace` and
  `attach_workspace` go - no running loop changes the session's workspace any more -, and the REST
  routes open no session for it. With the maintainer: the attaching is taken back, in the kernel's
  name, if sharing the workspace fails, where it stayed attached unshared - the running loop
  follows before it is shared, so that sharing, which is not taken back, is the last step. The
  session is found by `in_session::found`, now as the caller may read it, for `Move` too; the
  procedures of a session lock it by one function (`lock_if_there`). With the maintainer, step 9
  also has the REST routes that rename a session or change its language, time zone, privacy,
  rules of approval or description reach its controller without starting it, as `Move` does,
  where they open it today (`ensure_session`).
- **2026-12-04** — Step 7 committed. With the maintainer, step 9 in parts: (9a) changing what a
  session is starts it not; (9b) the views read through the controllers; (9c) the procedures
  tidied; (9d) the moderator's guard across an await; (9e) the tests; (9f) the documents; and the
  findings of steps 5d-3 to 7, in steps of their own: (9g) one refusal of a classification that
  cannot be given; (9h) the leaves a channel's history missed recorded in one write; (9i) a
  channel's state discarded with a channel taken back. Step 9a implemented, not committed yet: the
  name, language, time zone, privacy, rules of approval and description of a session are changed
  by a procedure within it (`procedure::session::Update`, the change applied to its controller as
  a closure), decided with the maintainer over checking first or starting it as before: the
  session is held against the other processes while it is changed - its controller lives in the
  process that holds it, and nothing else follows it -, one another holds refused
  (`RunsElsewhere`), one that does not run not started. The REST routes make it in place of
  `ensure_session`. Starting a session that exists, `Open`'s alone since step 6c, is now
  `procedure::session::started`, no longer `SessionAt::started`. A session's attributes are so the
  one exception to "an attribute is kept apart by its revision", which ARCHITECTURE.md and
  CODING-GUIDELINES.md now name with its reason. `Update` locks a running session shared, as every
  procedure within a session does, where `Move` and `AttachWorkspace` hold it exclusively for what
  they share with its participants. With the maintainer, 9e adds a test of these REST routes, at
  least of the rules of approval, whose refusal now reaches `change_error` by
  `SessionError::untyped`; 9b takes the search for candidates, which opens the session only to read
  through the views afterwards.
- **2026-12-04** — Step 9a committed. Step 9b implemented, not committed yet: the search for whom
  to take in finds whether the session runs or not, of the session's id and the channel's
  document as the view reached them, and its REST route opens no session for it; what a user read
  of a channel is read of the controller of their state where one lives
  (`ControllerManager::read_user_channel_state`), as a channel's state is since 5b. A channel that
  cannot run though its session does is asked nothing of a candidate, as before. `ensure_session`
  is now `open_channel`'s step alone, private to the REST server's routes. Decided with the
  maintainer, over what 5b planned: the documents of a session that does not run, and of its
  channels, are read from the store, not of a controller a procedure may hold - every controller
  stores each change as it makes it, and the store asks whether the viewer may read the session.
  What exists only while something runs - the actors, what waits for a user - is read of the
  running loop still; that a view hands the loop out is issue 664's.
- **2026-12-04** — Step 9b committed. Step 9c implemented, not committed yet, step 9d folded into
  it: a procedure's compensation in a channel that does not run speaks in the kernel's name as the
  channel's state does (`ChannelStateController::in_systems_name`), no longer by
  `ControllerManager::answering` in the system's context - which a running channel still does as
  it records a leave in the kernel's name; no guard of an `ArcSwap` is held across
  an await, which clippy now checks (`await-holding-invalid-types` in `clippy.toml`) - sixteen
  places, the moderator's among them; restoring a channel in a session that does not run lets go
  whom the session let go meanwhile as such a session lets someone go (`let_go_out_of_stopped`),
  and `let_go_where_not_running` goes. Decided with the maintainer: a channel whose history cannot
  be read is restored in a session that does not run, as it is deleted, its leaves recorded once
  its history can be read, where it was refused (`409 channel_unavailable`) - in a running one it
  is refused still, as it is taken over, before anything of it is stored; and closing a thread
  whose agents are let go from the session, or restoring a channel in a session that does not run,
  takes the channel over once more for each one let go, which reads its stored state again and is
  left so, documented at `let_go_from_session` and `Restore`, rather than a parameter for the
  channels a caller reached. With the maintainer, two steps more: (9j) the controllers hand out
  their document as an `Arc`, not as a guard of its `ArcSwap` - holding a guard is an optimization
  nothing measured asked for, and it put the burden of not holding it across an await on every
  caller -; and 9h takes the running channel's leave in the kernel's name too, which still builds
  that voice by `ControllerManager::answering`.
- **2026-12-04** — Step 9c committed. Step 9j implemented, not committed yet: the controllers of
  agents, users, sessions, channels, workspaces and projects, and a personality's
  `LivePersonality`, hand out their document as an `Arc` (`load()`, by `ArcSwap::load_full`), no
  longer as a guard of their `ArcSwap`, as the loops hand out their snapshots; the 38 places that
  cloned the `Arc` out of the guard read it as it comes. Decided with the maintainer: one method,
  not a second handing out a guard, until something measured asks for it; and a controller, which
  wraps its document so that every change is stored and announced, covers reading it too - a
  getter of the same name beside each setter, and one of a field that never changes, added as a
  caller needs it (STORAGE.md, "Controllers"): `SessionController::project`,
  `ChannelController::classification` and `AgentController::personality_id` now, read so where
  their callers read the document's field. With the maintainer, a step more: (9k) a controller's
  permissions, one rule throughout - reading through it is free, whoever holds it may read; every
  setter enforces all its own document's change asks, the verb of its kind asked by the store and
  one of its own, as `Reclassify`, by itself, a procedure asking ahead where it must; what concerns
  other objects a procedure asks.
- **2026-12-04** — Step 9j committed. Step 9k: the review of every setter of the controllers
  found one that did not enforce all its own document's change asks -
  `ChannelController::update_classification`, whose `Reclassify`, and whether the classification
  can be given at all, only `procedure::channel::reclassify` asked. Both are one question of the
  controller now (`ChannelController::require_reclassifying`), which the procedure asks ahead, as
  it must before it asks the participants' clearance, and the controller again under the lock of
  its writing, as it stores - the pair; the controller is given the policies by the
  `ControllerManager`. Every other public setter needs no more than the verb of its kind, which the
  store asks, and the rules it applies itself; the setters a procedure calls for what concerns
  other objects - the workspace, a participant - say that the procedure asks it, the channel's
  `add_participant` and `remove_participant` now too. STORAGE.md states the rule, SECURITY.md
  points to it. Decided with the maintainer: a join or leave by own act is asked of who comes or
  goes by the procedure and stored in the kernel's name, an exception the rule names; the
  `ControllerManager` hands a controller out only to whom may read its document, asked as the
  store asks, and a frontend does not keep one beyond the act it was fetched for (step 9l); the
  `SessionController`'s setters become `pub(crate)`, so that none passes by the hold of
  `procedure::session::Update` (step 9e).
- **2026-12-04** — Step 9k committed. Taken back with the maintainer: the `SessionController`'s
  setters stay public - `Update`'s closure calls them from the routes of `caelumora-rest-server`,
  and the agents' tests call them on a session that runs. Outside the kernel a session's
  controller is had of a session this process runs and holds (`SessionLoop::controller`), of a
  test's runtime, and in `Update`'s closure, under the procedure's hold; the closure could keep it
  beyond, which nothing does. The controller of a session that does not run,
  `ControllerManager::session_controller`, is the kernel's. Step 9e implemented, not committed
  yet: tests only - two routes that change an attribute of a session are tested through REST on
  one that does not run: the language, which is changed without starting it, and the approval
  rules' `400 invalid_rule`; the tests open threads at the line by `ChannelLoop::at_the_line`
  instead of building the origin each; a tuple binding of two values that do not belong together
  is split; and the test of reclassifying a channel and its messages is split into one for the
  messages and one for the channel. Decided with the maintainer for step 9l: `InSession` and
  `SessionAt` become `pub(crate)`, and `Update` says that its closure keeps no controller beyond
  itself.
- **2026-12-04** — Step 9e committed. Step 9g implemented, not committed yet: a classification a
  channel cannot be given - one that names a compartment not configured - is refused by one check,
  `session::require_classification`, as the channel is created, in a session made or later, and as
  it is reclassified, where the channel's controller refused it with
  `ChannelError::ClassificationRefused`, whose text said that a message cannot be written into the
  channel - though it was never made for a message, which the channel's door refuses as a
  `Rejection`; with its last maker gone, the variant is deleted. It answers
  `SessionError::ClassificationRefused`, and REST `400 invalid_classification`, as every other
  classification that cannot be given does, no longer
  `invalid_channel` - a channel created so answers differently now. A workspace has no
  `Reclassify` of its own, nor a skill: reclassifying them is asked as changing them, their owner's
  alone; a channel needs its own verb for the authors who reclassify what they said.
  CONFIDENTIALITY.md says so.
- **2026-12-04** — Step 9g committed; issue 672 opened on `main` for the memory's verb of its own.
  Step 9h implemented, not committed yet: a channel's history is brought in line with its document
  by one method, `ChannelStateController::reconcile_stored`, as a running channel is built
  (`ChannelLoop::new`, in place of taking the state over alone) and as a procedure reaches one that
  does not run (`ChannelAt::stopped`). It records the leaves the history missed - of one whose
  actor had not ended as its session stopped, or one let go while the history could not be stored
  or read - in the kernel's name (`in_systems_name`), until the end of the history as it was taken
  over, all in one write, as `join` writes; a store that fails is logged, the leaves stay recorded
  and are stored with the next change. A running channel no longer hands each missed leave to its
  `run` as a leave in the system's context, named through `ControllerManager::answering`:
  `ChannelLoop::record_missed_leaves` is gone, as nothing runs yet to be told. The review found
  that something is told all the same: a missed leave of a giver lets go a delegation into a
  thread that owns its agent, announced on the bus as the channel is built - at a session's open
  before the session is registered, so that the follower, which closes only in a running session,
  may miss it, as it may miss a delegation let go that `start_delegates` announces again (issue
  598). Decided with the maintainer: a session closes those threads itself as it starts
  (`procedure::session::started`, `follower::close_delegations_let_go`, which the follower's
  following again after lost events now shares), as it has its channels follow their agents.
- **2026-12-04** — Step 9h committed. Step 9i implemented, not committed yet: a channel whose
  creation is taken back - a founder who cannot join, after the channel was built or taken over
  and its creator joined - no longer leaves its state behind in the `StateStore`, orphaned: its
  compensation deletes it (`StateStore::delete_channel`), with what its actors kept in it, after a
  channel that runs is stopped and before it is taken off the session's list, as purging a session
  deletes the states of its channels. Its attachments and what plugins keep behind it are not
  purged: nothing is said in it before its founders have joined - but in the moment a running
  channel is listed before they all have. Decided with the maintainer: what lies behind an entity
  is a generic question, issue 639's, which this finding is recorded in, not one for the
  `SessionManager`. And a running channel removed from its session (`SessionLoop::remove_channel`)
  now has its task waited for once aborted (`ChannelTask::abort`), as `SessionManager::stop_running`
  waits for a session's, so that nothing of its run outlasts its removal before its state goes.
- **2026-12-04** — Step 9i committed. Step 9l implemented, not committed yet: the
  `ControllerManager` hands the shared controller of an agent, a workspace or a project out only to
  whom may read its document, asked as its store asks it - `caelumora_store::require_readable`, new,
  the store's own check of a document that is there -, at every hand-out, also of one that lives
  already; a user's controller to whom may read their profile, the user themselves, as their record
  is the system's; a user's state in a channel to that user alone. Anyone else finds none
  (`NotFound`), as the store answers. The kernel asks in its own name where it acts for itself -
  resolving participants, naming actors, the reaper, a session holding its workspace -, and in the
  caller's where it acts for them - sharing a workspace, lifting a project; the REST routes and the
  terminal in the user's. What the kernel reads of an agent or a user itself it reads of a
  controller kept without the question (`live_agent`, `live_user`). `InSession` is no longer
  reachable outside the kernel: its module is the crate's, so that nothing outside implements it and
  is handed the controller of a session that does not run; `SessionAt`, which a plugin's procedure
  hands to `thread::open`, is re-exported as `procedure::SessionAt`. `Update` says that its change
  keeps nothing of the controller beyond itself. STORAGE.md states what a frontend does with a
  controller - keeps it no longer than its act - and that a session's and a channel's are reached
  through their procedures or their loop; PERMISSION-CHECKS.md adds the hand-out. Decided with
  the maintainer: the check is the store's enforcing one (`caelumora_store::require_readable`, over
  `Access::require_reached`), so that a refusal goes as every other; `SessionAt` keeps its public
  variants - the plugins are trusted not to build a stopped one of a running session; and
  CODING-GUIDELINES.md names the `pub` trait in a `pub(crate)` module as the one way to keep a
  trait the crate's under a public blanket implementation. What else the manager read unasked in the
  system's name for whoever called it is no longer its to offer: an agent's attributes are read by
  a getter of its controller (`AgentController::security_attributes`), the context an owner's
  things are built in where an `Acting` is (`acting::owner_context`), and `actor_name` and
  `live_personality` are the kernel's. That a REST route reaches the running loops at all - the
  workspace handed out by `SessionLoop::workspace()` to `kill_process` among it - is issue 673,
  opened on `main`.
- **2026-12-04** — Step 9l committed. Step 9f: the documents checked against what the issue asks,
  and each criterion of *Done when* against the code. No procedure starts a session to change it -
  `procedure::session::started`, `Open`'s alone, starts one that exists, `establish` a new one;
  every procedure within a session finds it running or stored (`SessionAt`) and holds a stopped one
  against the other processes as it locks it (`SessionHolds`); a running object reconciles as it
  starts and follows what a procedure changed (`reconcile_stored`, `follow_agents`,
  `follow_workspace`, `close_delegations_let_go`). No procedure opens its session by lines of its
  own, and no running loop changes the session's workspace: a procedure stores it
  (`AttachWorkspace`, `Move`), the loop follows. A stopped channel's history records who joins and
  leaves, the threads opened and closed and a reclassification by its state, as a running one's
  does. ARCHITECTURE.md now also says what a controller enforces and to whom it is handed out;
  STORAGE.md and ARCHITECTURE.md describe the rest since the steps that made it. Done. Left to
  other issues: the REST routes holding running loops (673), what lies behind an entity taken back
  (639), a reclassify verb for some kinds only (672).
