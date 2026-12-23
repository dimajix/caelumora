# Sessions, Channels and Actors

Caelumora uses an actor-based model: people and agents take part in **channels** as **actors**,
which exchange **envelopes**, and the channels of one interaction form a **session**. This document
describes how sessions and channels are made, run and changed, how actors act in them, and how
moderators decide who responds. What an agent does in its turn is in [AGENT-TURN.md](AGENT-TURN.md),
how the channel's state is stored in [STORAGE.md](STORAGE.md), and how clients follow a channel in
[REST-SERVER.md](REST-SERVER.md#streams).

## Sessions

A **session** is the container of one interaction. Its `SessionLoop` runs its channels.

A session is made from a **session template**, which names every participant (users, and agents
with their personality and scope) and the channels, which name the participants and their internal
actors. The domain builds the session and its channels from the users it is given, without a store
(`SessionTemplate::build`). The kernel then finds the owner and the personalities, stores and starts
the session, finds or makes each agent in exactly the scope the template asks for, and takes it in
as anyone is taken into a running session. If that fails, the session is taken back
(`procedure::template::Create`). REST and the terminal make sessions this way.

Every channel is a document of its own; the session lists its channels by id, in order. Creating a
session stores its channels with it, deleting it keeps them - hidden with it, since a channel is
reached only through its session -, purging it removes them. A session is loaded in the system's
name, since starting a session the caller may read must not fail on a channel the caller is not in.

What lies in a session's scope - its personalities, session templates and agents, those of its
channels' scopes, its workspace if made for it - goes with it (`ScopedEntities`,
`caelumora-entity/src/scoped.rs`): deleting the session deletes them, restoring it restores those
deleted with it - not one deleted by hand before, nor one whose name was taken meanwhile -, purging
it purges them. They are found in the system's name, but deleted and restored in the name of whoever
deletes or restores the session (issue 320): if something is left they may not delete, the session
is kept and the deletion fails with `ScopeNotEmpty` (the domain's `scope`, raised by the session as
`SessionError::ScopeNotEmpty`), saying how much of which kind is left; what they may not restore
stays deleted, and the session comes back all the same. The session is marked before its scope is
deleted, so that nothing of it goes unless the session's deletion was granted; all of it carries the
session's mark - one for all of it - and comes back with it (issue 469). If something is left, the
mark is taken away again in the system's name, and what was deleted stays deleted - restored by
hand, not with the session. Purging is done in the system's name.

A session or a channel runs on while it is deleted, and runs on if its deletion fails; nothing is
put into its scope meanwhile (issue 458). The `Lifecycle` of every kind a manager makes in a scope
asks the holders of scopes (`ScopeHolders`) that the holder of the scope is there and not deleted,
once something is
written there - made, restored, published -, and before as well where it is made or published: the
holder is
marked before its scope is deleted - a session's own project with the session -, so what was put
there before goes with it, who asks afterwards is refused, and what was written in between - after
the deletion went through the scope - is taken back, purged or marked deleted again with the mark it
carried. A channel's session is asked as well, since a channel is not marked with its session.

Each kind that may lie in a scope goes with its holder by its `Lifecycle` (issues 323, 639), and
`ScopedEntities` goes through them in order, the kernel's kinds first, then the plugins' as they
were registered (`KernelBuilder::scoped_lifecycle`); what is done with them is the same for every
kind. What has a manager of its own - agents, workspaces, skills, artifacts - goes by the lifecycle
its manager holds, which announces each deletion and restoring as the manager announces its own
(issues 319, 316, 593), and the dependents of an entity, such as an agent's states in its channels
and its memory, a workspace's place or an artifact's content, are purged before the entity is.
Personalities, session templates and component bundles, which have none, go by a lifecycle that
announces nothing.

What a holder holds is the domain's to say (`Holding`): what lies in the scope it holds, for every
kind with a scope, and what lies in it by a value of its own, such as a session in its project or a
channel in its session. A session, a channel and a project go with what lies in them, their
dependent parts and their dependents by one cascade (`session::procedure::holder`), the same for
each:

*   marked with its parts, then what lies within it (a project's sessions) and what lies in the
    scopes it holds (its own and its parts', such as a session's own project's) is deleted;
*   restored with its parts first, what lay in it last;
*   purged after its dependents, what lies within and in its scopes, then its parts.

The groups of the participants of a session and of its channels lie in its scope as well, but are
not among what lies there: they belong to the session or channel itself, and its participants reach
it by them (issue 348). They are its dependent parts (`ParticipantGroups`, issue 639), as a
session's own project is the session's: made, deleted, restored and purged with it by its lifecycle,
in the system's name, whoever deletes or restores it - all of them or none -, each announced as a
team is; every document of the session, the channel or the project its lifecycle makes keeps them
following the participants (`Lifecycle::live`), and who joins and leaves is announced as they do,
not as a change of the group. They are made and restored before what they go with, so that its
participants hear it made or restored, and deleted at once after its mark, before what lies in its
scope is gone through: if something of the scope is left, the mark is taken away again with them. If
they cannot come back, the session or channel stays deleted as it was - with them, so that a
restoring tried again finds all of it -, and the restoring fails. So a session or channel that is
there always has the group of its participants there, too. Purging purges them after its dependents.

That holds because what lies in a session's or a channel's scope is used only within it
(`Scope::admits`): an agent of it takes part only in that session's channels, or in that channel,
and a personality of it makes agents only within it. What lies in a user's scope or everywhere is
used wherever the permissions allow: that scope only says where its name is found. A session
template lies only in a user's scope or everywhere; one of a session's or a channel's would make
sessions it can never lie in, and is not stored.

Every session has a **project** its results go to (`Session::project`, issue 467): one of its own,
made with it in its scope, or a shared one it lies in, which it goes with. The session keeps its own
project as it keeps the group of its participants, as a dependent part of its lifecycle
(`OwnProject`, issue 639): made with it, deleted and restored with its mark and purged with it, in
the system's name, all of them or none. What lies in the project's scope goes with the session as
what lies in the session's does, and what is left of it keeps the session as well (`ScopeNotEmpty`).
Its own project is the session's owner's, a user's (issue 641). How a session is put into a project,
and how its own is kept, is in [PROJECTS.md](PROJECTS.md).

Every session has a privacy policy: whom it lets read what was said in it from other sessions. It is
taken over from its template (private unless the template says otherwise), changed only by the
session's owner, and shown to everyone who takes part. What it decides is described in
[CONFIDENTIALITY.md](CONFIDENTIALITY.md#reading-another-channel).

A session may be held in a time zone, an IANA name (`TimeZone`): the times of messages its agents'
models are given are written in it (see [AGENT-TURN.md](AGENT-TURN.md#who-said-what)). A session
holds it as the request names it, else as its template does, else in UTC - never in the server's,
which is the deployment's and would make what a model is given depend on the machine
(`Session::effective_time_zone`). The web UI presets a new session's from the browser. Whoever may
change the session changes it. It belongs to the session, not to its channels: its people are in one
place, and one zone in a session keeps the times read from another of its channels comparable.

### Creating and deleting channels

Channels can be created in, deleted from and restored to a session, running or not, which is not
started for it (`session::procedure::channel::Create`, `Delete`, `Restore`, issue 659). Each asks
first, in the order of issue 304 - creating what the request asks for, then `CreateChannel`, then
the founders' admission; deleting whether the caller reaches the channel, then `DeleteChannel`;
restoring `ReadDeleted`, then `Restore`, then whether its participants may take part again -, then
carries the change out one step after the other - by the stores, the session's controller
(`SessionAt::controller`) and, where the session runs, its loop, which runs the channels
(`add_channel`, `remove_channel`) -, each that can be set back undone by its compensation if a later
one fails - not what deleting a channel deleted of its scope, nor whom restoring it let go. Each is
stored first, and only then is the running session changed and the change announced:

*   **Creating** stores the channel (`CreateChannel`) and adds it to the session, which asks
    `UpdateSession`, so that only the owner may. A channel's name is unique in its session: the
    store refuses one the session has, when a channel is created, renamed or restored.
*   **Deleting** takes the channel out of the session and marks it deleted (`DeleteChannel`); the
    channel and its state are kept. What lies in its scope is deleted with it, as with a session:
    if something is left the caller may not delete, the channel is put back, and runs on where it
    ran.
*   **Restoring** reads the channel as deleted (`ReadDeleted`), as the session lists its deleted
    channels, asks to restore it (`Restore`) before its participants' clearance, as creating does
    (issue 312), lists the channel again - the store asks `UpdateSession` - and, where the session
    runs, starts it from its stored state; else it starts with the session. What was deleted with
    it comes back, but for one whose name was taken meanwhile or that the caller may not restore.
*   **Purging** is not a channel's: a deleted channel is removed for good with its session.

A deleted channel has its actors leave before its task is aborted: every actor is told to `end`
and given up to `STOP_GRACE` to do so, in which an external agent cancels its open remote tasks and
every actor stores its state.

### Ending an actor

An actor's task ends in one of two ways (issue 377), each a method of `Actor` without a default, so
that an actor cannot forget one:

*   **`stop`** - the channel stops, because its session is stopped or the process shuts down. The
    actor keeps what it is in the middle of, to be resumed when the channel runs again: an agent
    stores its turn at the step it stands at and what it is yet to answer (`Batch`, issue 645), an
    external agent keeps its remote tasks.
*   **`end`** - the actor ends for good, because it left the channel: removed from it, or the
    channel or its session deleted. An agent gives its turn up and says so, an external agent
    cancels its remote tasks.

Both are synchronous and go past the events, like `Turns::cancel`: they take effect at once, not
after what is queued - also for an actor whose task never ran, so that whoever follows it learns it
ended (issue 104). Every actor ends its own task. The channel's run loop alone owns the actors'
tasks (`RunningActors`), so that they end with the channel's, and waits for them: for a single
participant let go (`ChannelLoopChange::Leave`) as for every actor of a channel that stops or is
deleted (`ChannelLoop::end_actors`, `ChannelLoopChange::End`, issue 593). It answers whoever told
them once their tasks have ended, so that what they sent on their way out - the step they were in,
the end of their turn - is in the channel before it is stopped. All of them use the same grace: an
actor that has not ended after `STOP_GRACE` is aborted, by the run loop. A tool that hangs does not
keep an agent: both interrupt it, the call recorded as having run, and the agent ends within the
grace.

### Shutting down

As Caelumora ends - SIGINT or SIGTERM to the server, a signal, `/exit` or an error to the TUI -
the sessions are shut down in order (`session::procedure::shut_down`, issue 297). From then on the
kernel's `KernelExecutor` admits no procedure: a request that reaches a session - opening one
that runs too - is refused (`SessionError::ShuttingDown`, issue 593), as one that would start a
session another process runs is (`SessionError::RunsElsewhere`, issue 554). Once the procedures
under way are done, every running session is stopped as `session::procedure::Stop` stops it, all at
once, so that each actor keeps what it is in the middle of. Of the processes, only what does not
outlive Caelumora ends: each storage decides (`WorkspaceStorage::shutdown`) - the `local` shell
ends its processes, an Open Terminal instance keeps them, which the model can follow after a restart
and their bound ends. The whole takes at most `SHUTDOWN_BOUND`, eight seconds, within the ten Docker
leaves between SIGTERM and SIGKILL; what is still under way then ends with Caelumora.

### Starting again after a restart

What a shutdown or a crash interrupted goes on by itself when the server starts again (issue
[388](../issues/388-resume-interrupted-work-after-a-restart.md)). Once it is seeded, the server has
`session::procedure::resume_interrupted` start every session in which an agent's stored state has
work under way: a turn stored at a step it goes on from, what it took in and is yet to answer where
no turn waits (`Batch`, issue 645), or a remote task the remote agent works on. The state store
keeps an index of them (see [STORAGE.md](STORAGE.md#work-under-way)), so nothing else is loaded.
Nobody asked for these sessions, so the kernel opens them in its own name; what the agents then do
is done in their own names, as at every start. They are started one after another, beside the first
requests, and not bounded otherwise: what they resume is the work that ran when the server stopped,
no more (issue [436](../issues/436-work-resumed-after-a-restart-is-not-bounded.md)).

Not started is a session whose agents only wait for a person - an approval, a question, a remote
task that asked back -, since the person's answer starts it; nor one deleted. A message delivered to
an agent but not yet taken in leaves the agent idle, so it waits for the next act in its session.

### One writer per document

Each document has one writer, which holds a lock while it changes and stores it: the
`SessionController` for the session, the `ChannelController` for its channel. A change - a new name,
say - is stored first, where it may still be refused, and only then taken over and announced. The
running session and channel hand their controllers out (`SessionLoop::controller`,
`ChannelLoop::controller`), through which their attributes are changed - name, language, time zone,
privacy, rules of approval, purpose, whether a channel uses the workspace; what changes the
channels of a session, its participants, its project or its workspace is the kernel's alone, written
by the procedures and the session (issue 593). The controllers are described in
[STORAGE.md](STORAGE.md#controllers).

## Channels

A **channel** is one conversation within a session, such as a chat room. Its `ChannelLoop`:

*   manages the lifecycle of the **actors** taking part in it;
*   routes **envelopes** between them;
*   has the **thread** an envelope happens in apply its **moderator**, which decides who is asked
    to respond.

### Its threads

A channel's conversation is held in **threads** (issue 557): every event names the thread it
happens in (`EventContext::thread_id`), and the history keeps it with the context every entry came
in. Every channel has its **line**, whose id is derived from the channel's (`ThreadId::line`): an
event made for a channel (`EventContext::new`) happens there, and what follows an event
(`EventContext::next`) stays in its thread. The running channel holds a `Thread` for each of its
threads, with a moderator of its own, built as the thread is opened (see [Moderators](#moderators)).
What names a thread the channel does not have is not let in, nor what is sent into a thread
closed (see *The channel decides what enters it* below); the rejection is said, as every rejection,
in the thread of what it rejects, and reaches its sender by name. A person's message or command is
asked so ahead, as their actor sends it (`ChannelLoop::require_may_say`, issue 690): one into a
thread not open, or into a closed circle by one outside it, fails at once
(`ChannelError::ThreadNotOpen`, `ClosedCircle`), before it wakes anyone or is looked for. The door
asks again as it comes; what it rejects then - the thread closed meanwhile, the classification the
user chose, a claim of an attachment, the right to answer questions withdrawn from one whose message
names questions it declines (`AnswerChannel`, `Forbidden`) - reaches no agent, and so declines no
question put to them, which only what an agent hears and names does (see
[APPROVALS.md](APPROVALS.md#questions), issue 690).
The door admits or rejects what is sent whole, and changes nothing of what it admits: a message
naming what its writer may no longer decline is rejected, not let in without the names.

Every participant takes part in a set of threads of the channel (issue 602): its line or a thread it
founded, and those it was taken into since (see below). The channel and the participant's actor
share the set (`ChannelActor::threads`, `ParticipantRuntime::threads`, an agent's
`ActorRuntime::threads`), which the channel alone changes: only their moderators may ask it, and its
join and its leave are announced in each of them. What an agent says of itself without a thread to
name - where it stands outside a turn, the tools it would be offered - happens in the channel's
line, as what names no thread does. A user names the thread of what they say, nudge or issue, the
line where they name none (see [Acting in a channel](#acting-in-a-channel)); a request to answer
again happens where what it asks again was said or runs. Whether something happens in one thread or
in the whole channel is the kind of what happens (`ActorEvent::is_of_thread`): a message said, a
turn's end, a request, an approval, and who joined or left, happen in a thread - the
one the context names (`Recorded::thread`, `Envelope::thread`), for a join the one joined -; a
change of a message and a classification of the channel happen in the whole channel. By one rule
(`Recipients::goes_to`, `reaches`), what goes to every participant is delivered and read as the
participant takes in its channel (`Takes`), as its actor tells (`Actor::takes`) and its reader
carries it (`Reader::Participant`): one that hears its threads - an agent - is given what happens in
them and in the whole channel - what it hears enters its context, and is paid for by every call
after it -, one that watches the whole channel - a user's frontend - everything of the channel,
which it sorts by thread (`Recipients { watchers, hearers }`); what goes to someone by name reaches
them wherever it happens. The web UI and the TUI show the line (`Envelope::is_shown_in_line`,
`ChannelView::shown_in_line`): what happens in it and in the whole channel, and of another thread
its approvals and its questions, which its calls wait for, and what addresses the viewer. A view of
another thread shows what happens in it and in the whole channel (`Envelope::is_shown_in_thread`,
`Filter::in_thread`, issue 595): the web UI's pane beside the line, the thread the TUI follows. What
**concerns** a user wherever they look is one rule beside them (`Envelope::concerns`, issue 594): an
approval, from its request to its end - the request names nobody who may approve it -, but a
person's answer to it, which goes to the approver; questions put to them, and the closing of
questions where shown to them, which does not name whom they were put to; and a message heard that
addresses them - by its mention, not by the request to respond that asks them about it (issue 649):
what a user has read is marked at a message (`ReadMark`, shown as `Unread::read_up_to`), and a
request comes after its message, after others' perhaps, at the end of a turn whose message that
mentions them may be an early one - in another thread the only one the line shows them -, so a mark
by requests would stay after all they can see was read. The TUI tells it of a channel not talked in
(`Followed::concerns_user`), with what tells the user of what they did themselves: an answer of
theirs to an approval, a call they made.

A thread is **opened** at a message of another thread of its channel (`ThreadOrigin`), its
**circle** open or closed (see below), with its **founders**, as its `ThreadSpec` asks
(`session::procedure::thread::Open`, issue 593, which holds the new thread, the one it is opened at
and its founders until they are taken in): a founder new to the channel takes part in the thread
alone, one who takes part in the channel already takes part in it as well (issue 602). Opening goes
through the session, as every way into a channel does (see [Taking someone into the
session](#taking-someone-into-the-session)): a founder is mostly new to the session. Whoever reads
the channel may open a thread (`OpenThreadChannel`), founded with whom they act for or agents of
their own - taken into the session and the channel in the system's name, without the right to change
either, so that a participant who does not own a shared session can start a sub-agent (issue 558). A
person and an agent alike open a thread at any open thread, the line or another (issue 649); where a
person may branch is the frontends' choice - the REST API opens a thread at a message of the line
alone (see [REST-SERVER.md](REST-SERVER.md)), and the web UI follows it. A person opens it at a
message said there (`MessageNotFound` otherwise, as far as the history they may read reaches, issue
595), asked by the procedure a frontend opens a thread by (`session::procedure::thread::Open`), not
by the building block a plugin opens one of: a sub-agent's thread hangs at the call that starts it.
Of an agent, whether the origin's message is in its thread is not asked there: a tool opens a thread
while the message with its call may still be on its way into the channel, which takes what was sent
first and so records it before the opening. So does a person's command, which sends the message with
their call as it begins and goes on once their actor forwarded it into the channel's inbox - failing
where the actor ends before - (issue 690), their actor having asked ahead whether they may say
anything (`require_may_say`), as the channel asks again as the message comes; a refusal the asking
ahead cannot foresee - the channel lowered or the thread closed between the two - leaves the thread
hung at a message never recorded, which every reader of where a thread hangs takes as it takes one
gone: the agent's branch forks whole (`Transcript::fork`), nobody is drawn in, a frontend marks the
thread at no message. The opening and the closing of a thread are announced in the line
(`ThreadOpened`, `ThreadClosed`), of the whole channel and told to its users; every thread is kept
in the channel's state (`ChannelState::threads`), the closed ones as closed, from which the channel
builds the open ones again as it starts; every actor starts again in the threads its ranges of
attendance hold open, in the line if each of them was closed - and one without such a range joins
where it last took part (`ChannelLoop::start_listed`, issue 659). Every founder new to the channel
is asked before the thread is there; one that cannot be taken in after all - whose actor cannot
start - rolls the opening back: whoever was taken in is taken out again as if never taken in, the
thread closed in the opener's name as a thread is closed, refused while anyone still takes part in
it.

A thread is **closed** by whoever opened it, or whoever may change the channel
(`session::procedure::thread::Close`, which holds it until the channel closed it), once nobody takes
part in it - no actor runs in it, no participant listed without an actor attends it -, so that
nobody is left in a thread closed: whoever takes part is let go first. Letting someone go holds the
threads they take part in until they have left (`session::procedure::participant::LetGo`, issue
593), as having an agent follow its deletion or restoring does the thread it rejoins, so that the
channel closes a thread only once whoever left it has left: what they still sent until their task
ended enters the thread, and their leave is recorded there; from then on what is sent into it is not
let in. The line is never closed.

A thread is opened and closed in a session that does not run as well, without starting it (issue
659): the channel's state records its opening, its founders' joins and its closing at once, in the
name of whoever opened or closed it (`ChannelStateController::open`, `close`); the author of the
message it hangs at is drawn in by the rule a running channel draws in by
(`ChannelStateController::draws_in`), and whether it may be closed is asked of the channel's state
and attendance (`channel::require_closing`) as a running channel asks it, which in addition counts
its running actors. A founder that cannot be taken into the thread there - one that takes part in
one thread alone - rolls the opening back as in a running channel, its closing recorded at once.

A thread may **own the agents it is founded with**, made for it alone, as its `ThreadSpec` asks
(`owns_founders`, issue 598; a sub-agent's thread) - what its opener promises; the kernel refuses an
agent that takes part in the session already (`AlreadyParticipant`): the opening keeps them
(`Opening::owned`), and closing the thread closes it with them - each let go from the session first,
by its own act, as an agent of whom the closer acts for leaves or as the kernel has anyone leave,
then each deleted, the thread closed last: a closing that stops half-way leaves the thread open, its
delegation still to be ended - let go, it is announced again as the channel starts -, and finishes
as it is asked again. Following each owned agent to its thread's opener, the channel's state
answers how deep an agent lies below owning threads (`ChannelState::ownership_depth`) and how many
agents are owned in the tree of a first opener, delegations let go not counted
(`ChannelState::owned_in_tree`, issue 597) - what bounds sub-agents (see
[COMMANDS.md](COMMANDS.md#sub-agents)).

A participant of the channel is **taken into a further thread** of it, and **let go from one
thread** alone, staying in its others (issue 602):
`session::procedure::participant::TakeIntoThread` - added by whoever may change the channel, or
joining by their own act where they may read it - and `LetGoFromThread` - removed, or leaving as
leaving the channel is asked, as who removes themselves does -, each holding the participant, the
channel and the thread; the channel's document is not changed, which lists who takes part in the
channel, not where. Whether someone may come into a thread or leave one, the channel's state asks of
their memberships as it records the join or the leave (`ChannelStateController::join_thread`,
`leave_thread`, by `require_entering`, `require_leaving`, issue 659), whether the channel runs or
not: where it does not, the join or the leave is recorded at once; a running channel asks the same
ahead, and its `run` records it and takes the actor, if one runs, into the thread's moderator and
its threads, or out of them - one whose actor does not run joins and leaves all the same -, right
where the join or the leave is announced in that thread, which its range of attendance there follows
(`Attendance`: a range per participant and thread); a leave reaches whoever left as well. It hears
the thread from its join on; what was said there before, it is not given. An agent's branch of the
thread forks as its branch of the thread's origin stood at the message the thread hangs at
(`ThreadOrigin`, `Transcript::fork`) - stable, however far that branch went on since -, or begins at
the root without a branch there; let go, its turn running there ends (`Turns::cancel` of the
thread), and what it kept of the thread goes - both as the agent takes its own join or leave in
(`Threads::follow`, see [AGENT-TURN.md](AGENT-TURN.md)). Refused are a thread it takes part in
already (`AlreadyInThread`), the last thread it takes part in, which it leaves by leaving the
channel (`LastThread`), a thread whose circle is closed (`ClosedCircle`), and a further thread for
an external agent, which keeps one remote state in its channel (`InOneThreadAlone`) - as its kind of
agent is registered (`Threads::One`), so that it is known also where its actor does not run. Letting
someone go from the channel lets them go from every thread, and their leave is announced in each
they have a membership in as the leave is recorded (`ChannelStateController::leave`).

Whether who takes part in a thread may grow is its **circle** (`Circle`, issues 557, 602), fixed as
it is opened. A thread whose circle is **open** - one a person opens, and the line - **draws in** of
a message heard there whoever says it, if it is of no turn, and whom it mentions by name
(`Message::mentions`, not everyone a group handle such as `@all` addresses; `ChannelLoop::draw_in`),
and, as it is opened, the author of the message it hangs at (`draw_in_author`, once its founders are
in), so that a side question asks whom it is about; whoever opened it is drawn in by what they say
there. A message of a turn draws in no speaker: the turn runs where its agent takes part, or remains
of a turn cancelled as its agent was let go from the thread. A thread whose circle is **closed** - a
sub-agent's, opened so by the plugin that delegates into it, as only such a thread is delegated
into - is held by two rules of its own. Nobody is taken into a closed circle
(`ChannelStateController::entering`, `ChannelError::ClosedCircle`), so what is said there draws
nobody in; and one outside it says nothing there (the door's, `Rejection::ClosedCircle`, asked
ahead of a person's message and command, issue 690); one leaving says what it says until its
task has ended. Drawing
in asks nothing of its own: what draws someone in was admitted already - a message, whose sender may
write in the channel, or the opening -, and whom it draws in takes part in the channel, which is all
a thread asks (see [PERMISSION-CHECKS.md](PERMISSION-CHECKS.md)). The channel's `run` draws them in
as it takes in what draws them in, before it records and routes it, each join announced there in the
name of who said it or opened the thread: an agent mentioned hears the message that mentioned it,
and the thread's moderator asks it as anyone taking part there. The author of the message a thread
is opened at whose actor does not run - left out as the channel started - is drawn in all the same,
its join recorded, as a channel that does not run draws them in (issue 659); a message draws in only
whom it can - its speaker runs, and only those whose actor runs can be mentioned. One whose actor is
leaving, one that no longer exists and rests in the channel, who takes part there already, an
external agent with its one thread, or one who takes part in threads whose circle is closed alone -
a sub-agent - is passed over; whom a message mentions by name but its thread did not draw in, the
thread's moderator tells whoever said it, in the system's name, alone (`NotDrawnIn`). A join asked
for someone drawn in meanwhile is carried out without a second announcement, and closing a thread
asked before someone was drawn in is refused (`ThreadNotEmpty`), which `run` asks again as it would
close it. Whom a thread drew in hears it from their join on, as anyone taken in: an agent drawn in
by a later mention knows its branch of the origin up to the thread's message and what is said from
its join on, not what was said in the thread before.

### Building a channel

Every channel is built by `Channel::build`, from a template or on request. It lets the channel's
members read it: an entry in its access list naming the group of its participants, which follows
whoever takes part at the time and follows every change of the channel's document, one who leaves
taken out of it first (see [SECURITY.md](SECURITY.md#groups)).

A channel's approver is one of its **internal actors** (`Channel::internal_actors`, issue 420):
actors that belong to the channel itself, as its moderator does. They are no participants - not in
`participants`, not in their group, not shown or offered as participants - and are never added,
removed or announced; they have no range of the history, and what is recorded to one goes to it by
name. Otherwise an internal actor is an actor like any other: the channel builds it from its own
configuration, starts its task with the others as `run` begins, delivers to it by the one rule and
takes in what it sends. They are configured, like everything else of a channel: a template names
them for each channel (`ChannelTemplate::internal_actors`, an approver with its strategy, `Any`
unless named), and so does a request to create one (`ChannelSpec::internal_actors`; the web UI's
dialog and `/channel create` name an approver deciding by `Any`). A channel has the internal
actors it is given and no others - but the delegates of its threads, which come with delegating
(see [Delegating into a thread](#delegating-into-a-thread)) -, and there is no fallback: without an
approver, nobody decides what needs approval, and tools that ask for it do not work there.

The participants of a requested channel come from the session's participants, the creator always
among them: the participant acting (`caller_id`), not whoever caused the request, which is for the
record (issue 645). Its moderator and classification default as in a template (see
[CONFIDENTIALITY.md](CONFIDENTIALITY.md) and [Moderators](#moderators)).

A channel is built and stored empty, and its founders join it by the one way in, as anyone added
later does (`participant::take_in`, issue 420): each taken in, its actor started, and its joining
recorded in the channel's history - its `ParticipantJoined`, in the creator's name; nothing of the
history is shared with a founder, which is given what is said from its join on. So every participant
of a channel has its join in the history, and the history alone says who took part when. Founding
asks nothing beyond what anyone taken in is asked: naming the founders was creating the channel
(`CreateChannel`), so changing it is not asked, and it is reachable from creating a channel alone -
a requested one (`session::procedure::channel::Create`) and those of a template, whose users and
agents join the channels that name them once the session is made. Each founder's clearance is asked
before anything is stored, and again as they join; if one cannot join, the channel is taken back. A
channel's `run` applies the joins that wait as it begins, before it routes anything, so that what a
founder says comes after the joins of all who hear it. A channel started again or restored records
no joins: its participants' are in its history.

A request that cannot be met is refused before anything is stored: no name, a name the session
already has, someone who is not a participant of the session, or a classification the policy
refuses - the last asked for channels from a template too. Components that make no moderator are
found only when the channel is built, after it was stored; it is then taken out of the session and
deleted again.

A channel that starts brings what runs in line with its state (see
[ARCHITECTURE.md](ARCHITECTURE.md#principles), "Reconciled as it starts"). The leaves its history
missed are recorded as its state is taken over (`ChannelStateController::reconcile_stored`) - as
the channel is built and, where its session does not run, as a procedure reaches it -, and then the
channel reconciles in one function (`ChannelLoop::reconcile`): each participant's actor starts in
the threads of its memberships, which go on - one listed without a membership joining as it
starts, one that cannot run left out, nothing recorded -, as its state holds who takes part. A
session has its channels follow the agents deleted or restored meanwhile as it starts
(`SessionLoop::follow_agents`).

### Its language

A session and a channel may each be held in a language, a BCP 47 tag (`Language`). A channel is held
in its own, else in its session's - whatever that is at the moment, so that changing the session's
reaches every channel without one of its own (`Channel::effective_language`, issue 425). The rule is
the domain's and answered there alone; the views, the prompt part and the REST API ask it. A channel
without a language of its own therefore cannot be held in none while its session has one: who wants
none leaves the session's empty too.

A session is held in the language the request names, else in the one its template names; a channel
in the one the request or its template names - one whose purpose comes with its language, such as a
German quiz -, else in none of its own. The server does not fall back to the language the creator
prefers: offering that is the frontend's, where the user sees what is chosen (issue 331). The web UI
and the TUI preset a new session's language from it where the template names none. Whoever may
change the session or the channel changes its language or takes it back. Its agents are told by a
prompt part (see [AGENT-TURN.md](AGENT-TURN.md#the-channels-language)); nothing said before is
translated.

### What it is for

A session and a channel may say what they are for - their purpose: a `summary`, one line seen at a
glance, and a `briefing`, what an agent should know before it works there - conventions, context,
what to do and what not, like an `AGENTS.md`. Both come from the template and are changed by whoever
may change the place. Their types bound them (`caelumora_domain::value::text`): a briefing is in the
context of every agent there on every turn. They are kept exactly as written; trimming is the
input's.

A session's purpose is public, as its name is: everybody in the session reads it, and every
agent in each of its channels, external ones too. A channel's is part of the channel and classified
as it is now. Agents are told both by a prompt part (see
[AGENT-TURN.md](AGENT-TURN.md#the-session-and-channel)), with their names.

### Its workspace

A session may have one workspace attached, a tree of files of a user's shared by the session's
channels. A channel uses it where its switch says so (`Channel::uses_workspace`) and the workspace
and the channel flow both ways; attaching it shares nothing by itself, its access list decides who
may use it. How a session comes to its workspace and who reaches the files is in
[WORKSPACE.md](WORKSPACE.md#in-a-session).

### Running channels

`SessionLoop::run` runs every channel, those the session had and those created later - but for one
whose components or history cannot be read (see below).

Every actor of a channel is started the one way (`ChannelLoop::add_actor`): built and handed to
`run` (`adopt`, `ChannelLoopChange::Start`), which takes it in and starts its task - as the channel
is built, its participants and its internal actors, as someone is added, joins or founds it, and as
an agent is restored. They differ only in what they hand over: from which position the actor is
given the history, and on whose behalf it joined, if it did - a channel started again records no
joins. What waits when `run` begins is started before anything is routed. `run` carries out the
changes handed to it one after the other, and answers each once it carried it out - a leave once the
actor's task has ended and its leave is announced, the end of every actor once their tasks have
ended, a thread's closing once it is closed (`ChannelLoop::request`, issue 593). `run` runs until
its session stops or the channel is deleted - empty too, for whoever comes in: whether a channel
runs changes with its session or its deletion, never by itself. It runs once; a change still under
way as it ends, or handed in after, is answered with nothing: the channel stopped, its actors with
it.

*   Stopping the session stops the actors of every channel (`SessionLoop::end_actors`), all at once,
    waits until they have ended - those not ended after `STOP_GRACE` aborted - and then aborts every
    channel, announcing each it started stopped (`channel::STOPPED`) before the session; the
    processes started in its workspace shell are ended. A stop therefore takes as long as its
    slowest actor needs to store its state. Deleting the session has the actors leave instead
    (`Ending::Leave`), as deleting a channel does.
*   Deleting a channel aborts that channel's task; its state is kept until it is purged. A channel
    deleted while it waits to be started is never started. A channel just created and taken back,
    as a founder cannot join, is announced stopped as well, if it started.
*   A channel that panics ends its session's loop, and with it every channel of the session, with
    an error in the log. Nothing else follows: the session stays registered as running, its
    channels listed but none of them running, until it is stopped - which announces them stopped
    only then (`SessionLoop::run`). It is rare, and documented rather than handled.
*   A participant that cannot be run is left out when the channel starts, with a warning, and the
    channel runs with everyone else: an agent deleted since it joined, or an agent whose
    personality or components were withdrawn or deleted. A third party - the owner of a personality
    or a component - must not keep someone's channel from starting. Such an agent is still a
    participant; adding it to another channel is refused.
*   A channel whose own components cannot be read - a bundle it names gone, or no longer its
    owner's to read - is left out as its session opens, with a warning, and the session opens with
    its other channels: by the same rule, one level up, a bundle's owner must not keep someone's
    session closed. The channel stays listed and is shown as unavailable, with why; it is read and
    deleted as any other, and whatever is to be done in it is refused with why
    (`SessionError::ChannelUnavailable`) - to whoever may read it; to anyone else it is not there.
    Its components are not changed after it was made: it runs again once they can be read, as
    the session is opened again - also while it runs, as the REST server opens it for every
    request (`session::procedure::channel::Start`, after the opening, issue 593). Requests at the
    same time build it again one after the other, and one that has just started the session tries it
    again at once: a channel that stays unavailable costs a try each, which is rare and cheap, and
    who asks after its bundle was shared again finds it built. A channel whose history cannot be
    read - what is kept of its state broken (`StoreError::Unreadable`), a fold of its history
    mended as it is loaded but its history itself not - is left out by the same rule (issue 659,
    `Unavailable::History`), shown as one whose history cannot be read, without what the store
    reported; it runs again once what is kept of it is mended, as the session is opened again. A
    store that fails (`StoreError::Backend`) keeps the session from opening, as it does for a
    participant. Creating or restoring a channel, or a session from a template, is its owner's own
    request, and is refused instead: creating one whose components cannot be read as invalid
    (`SessionError::InvalidComponents`), asked before anything is made, whether the session runs or
    not; restoring one where the session runs - whose components cannot be read as invalid, whose
    history cannot be read as unavailable (`409 channel_unavailable`), before anything of it is
    stored; a session from a template is rolled back. In a session that does not run nothing of a
    channel restored is built: one whose history cannot be read is restored, as it is deleted, and
    left out as the session starts (issue 659).

### Who may see a channel

A channel its viewer may not read (`GetChannel`: owner and participants) is answered as absent and
left out of lists and snapshots - the same as one that does not exist. The kernel decides that, not
the REST server: `SessionLoop::channel_for` returns a channel only to whoever may read it, and the
views answer the same way. What a client lists and offers comes from views the kernel builds for one
viewer; see [SECURITY.md](SECURITY.md).

### What is new to a user

A user marks up to where they read each thread of a channel, its line and each other one apart
(issue 595): the newest message of someone else they were shown in its view, never one of their
own - their own is shown as they send it, before the channel takes it in, so it may stand after a
message of another that comes earlier in the history and was not shown yet. The messages of others
reach a user in the order of the history, since the channel appends and routes in one step; so
their positions in the history order them as the user sees them.

*   **Kept by the controller of the user's state.** The marks are the user's state in the channel
    (`UserChannelState`, see [STORAGE.md](STORAGE.md#the-state-store)): for each thread the position
    of the message in the history and the message - of a thread other than the line, one said in
    it. The `UserChannelStateController` is its one writer
    (`UserChannelStateController::mark_read`), so that it is kept whether the channel runs or not,
    and for a reader who takes no part. It reaches the channel as the user reads it - the store
    asks - and takes only a message from where the history the user may read begins. The mark
    only moves forward, so that two frontends of the user cannot move it back, and nobody else
    reads it.
*   **Counted by the views.** What is new in a thread (`ChannelView::unread_in`) is what others
    said that a participant hears in its view (`Message::is_heard`: words, attachments or calls
    that are heard, no steps of a plan, no tool message of an agent's work, nothing taken back;
    `Filter::shown_in`: of the line `Filter::shown_in_line`, of another `Filter::in_thread`), of
    what the user may read, after its mark and from where the history they
    may read begins - counted up to a cap, and whether one of these messages addresses them, `@all`
    included (`Message::addressees`). The channel's (`ChannelView::unread`, `Detail::UNREAD`) is
    its line's, what addresses the user elsewhere included; each thread open beside it gives its
    own (`ThreadSnapshot::unread`), so that a sub-agent's work does not count for the channel.
*   **Announced as it is said.** Every message others hear in the line, and one addressing a user
    in another thread, is announced on the event bus once it is stored (`channel::SAID`), with the
    message and its thread (`Said`), classified as the channel: it reaches who may read the channel
    and is cleared for it, which is who reads the message in the history. A frontend counts on from
    what it listed; of another thread only what addresses the user (issue 557).

### What waits for a user

What waits for a user in a channel (issue 594) - the inquiries put to them that they have not
answered: the approvals its agents' calls wait for, and the questions put to them that are open - is
kept by their actor in one register (`UserActor::inquiries_to_answer`), which is given what is
delivered to them: the questions shown to them, and the approvals the approver asks, each from its
putting to its end - decided, closed - or to the user's answer, by their hand or their rule, whether
the one who decides counts it or not - as the terminal keeps it: one answered is theirs to give no
more. A user who joins the channel is asked every approval
still pending that they have not answered, they alone (`InquiryPut::to`,
`ApproverActor::ask_newcomer`, issue 603): their join goes to the approver as well, recorded
before their actor runs, so that what it answers, which enters after it, reaches them. A join
says whether it is one into the channel (`ParticipantJoined::into_channel`): being drawn into a
thread asks nothing again. One put anew - by an agent that resumed its turn - is kept once: an
approval the user answered waits for them no more and is not answered by their rule again, since
the approver keeps the answer; questions are open again, since the agent that asks them anew has
none (issue 580). With each inquiry the actor keeps the thread it was put in, where the user
answers it (`OpenInquiries`), by one method whatever it asks (`UserActor::answer`, with an
`InquiryReply`).

*   **Given by the views.** A channel's snapshot gives a user taking part how many inquiries wait
    for them (`ChannelSnapshot::waiting`, `Detail::WAITING`), read from their running actor. Nothing
    where the channel does not run, though its chat shows what the agents' stored turns wait for
    (issue 603): nobody can answer there, and as it runs, the agents ask again and what waits is
    told.
*   **Announced as it changes.** As what waits for the user changes, once their actor took in or
    sent what changed it, the actor announces it on the event bus (`channel::WAITING_CHANGED`,
    `ChannelController::announce_waiting_changed`), naming the user and nothing of what waits; their
    frontend reads what waits now. An approval asked anew, or questions put to another, announce
    nothing. What is announced is a count, compared once per envelope the actor handles: where one
    inquiry ends - the user answered it from elsewhere, as through the REST API - and another is
    put before the actor's next pass, the count stays and nothing is announced. That takes
    milliseconds and is left as it is: the inquiry put is shown where the channel is open.

## Acting in a channel

Whoever writes or approves does so in their own name. `ChannelLoop::user_actor(UserId)` returns
*that user's* actor, and every envelope is built by the actor itself, so sender and name follow
from it, and the channel builds the context it is checked in from the sender. There is
deliberately no way to reach "some" user actor. Someone
who is not a participant of a channel has no actor in it and is refused.

A frontend talks to the user's actor, never to the channel. The actor queues what its user writes,
approves or announces, and its task sends it on through the transport, like every actor's output; no
actor takes a way around it. The queue closes when the actor's task ends, so that sending to a
stopped channel fails instead of waiting. What a user says, nudges or issues happens in the thread
they name, the line where they name none (issue 602): a message, a `/nudge` and the other commands,
an operation of an agent; a request to answer a message or a turn again happens in the thread it was
said or runs in, which the channel knows (`ChannelLoop::said_in`, `retryable_turn`); an answer to an
agent's questions, and to an approval, happens in the thread they were asked in, whose context they
are of - the line shows the user both of another thread, which its calls wait for (see [Its
threads](#its-threads)) -; a change of a message, which is of the whole channel, in the line.

An agent acts on the session through the operations its personality names, which its model calls
as tools (issue 645): the kernel carries each out as the agent acting for its owner, in the thread
of the turn - one the agent takes part in -, as a command of a person's is carried out, and it is
recorded as the agent's call, not as a command
([COMMANDS.md](COMMANDS.md#the-sessions-operations-for-agents)). A channel it makes is founded by
it, the participant acting.

What the actor shows its user - what it is routed, and what its user says, as it forwards it - goes
to the user's outbox in the channel, which the `OutboxManager` keeps across the actor's runs (issue
386). A frontend follows the channel through it (`ChannelView::user_follow`, a `ChannelWatch`),
also while the channel does not run, without starting it. Each run of the actor begins and ends in
it (`Shown::Started`, `Shown::Ended`): what a run showed comes after its start and before its end,
and an actor ended before it ran shows its end alone.

The outbox outlives a run of the actor; the actor does not. So a frontend reaches the user's actor
where they act - the REST server per request, the terminal per line typed - rather than holding it:
one held from before talks into a run that ended, as after the user left and joined again.

The channel does not take an actor's word for whose name it speaks in, nor for its rights. Each
actor is given an `OriginEventSender`, which passes on only an envelope that speaks as the actor:
as its sender, and as the sender of every message it carries. Anything else is refused and logged
as an error - a bug of the actor. Whose rights the actor has, the channel knows itself and builds
as it admits the envelope (issue 516); who asked it may be someone else: an agent acts with its
owner's rights and answers whoever asked it (see
[SECURITY.md](SECURITY.md#in-whose-name-an-agent-acts)). What the channel says itself - a
moderator's notice, a removal - does not come through an actor's sender.

**Nothing said is unsaid.** The channel keeps every message it admits in its history as it arrives,
the steps of a plan included, records where each step of a plan begins, what an agent did of its own
accord and what came of it (`ActivityFinished`, issue 284), and after a turn's messages how it
ended. A turn given up keeps what it said; only a message still streaming when it ended is lost,
never having been complete. How a turn ended is told by whoever had it, also by an agent removed
while it answers: the channel takes what a removed actor sends until its task has ended, and records
no end in anyone's name. A turn whose agent was aborted after the grace, saying nothing, stays
without an end: nobody ended it.

**Everything shown is recorded** (issue 417). Every entry says who sent it and whom it went to:
every participant at the time it goes to by the rule every channel delivers by - resolved as it
is recorded, so that who took part then decides who reads it -, or those the moderator named. What
a participant was shown live is what the history holds for them, in the same order - also what went
to them alone: the answer to a request to answer again, a command's answer and a command not carried
out, a chain cut off, that it could not be decided who responds, a rejection, a request to respond,
each notice and request recorded in the system's name as the channel sends it. What it delivers
carries the position of its entry (`EventContext::position`), the `seq` of the item a client reads
it as later. Not recorded: what streams, a beginning whose end is recorded, where an actor stands,
approvals and questions.

**The channel decides what enters it.** Every event an actor sends is admitted or rejected by the
channel's loop, one after another, as it takes it in (`ChannelLoop::admit`, in the module
`door`), against the channel as it is at that moment, so that nothing changes between a check
and the entry. An actor asks nothing of the policy for what it sends - a person's asks ahead only
whether they may say anything, by message or command (`ChannelLoop::require_may_say`, issue
690), which the channel asks again -; it reads of the channel only what it needs to build what it
sends, or to address it. It rejects first whatever names a thread it
does not have (issue 557, `Rejection::Invalid`), or one closed (`Rejection::ThreadClosed`), then
what comes from a sender the event is not for: who may send an event is the event's
(`ActorEvent::sent_by`, issue 658) - anyone, a person, an actor with turns of its own - an
agent's, as the actor tells (`Actor::turns`), not its id -, the approver, a thread's delegate, no
actor, for the channel's own word, or nobody at all, for a record of old. The channel asks, in the
sender's name, then whether the sender may act so - the action an event asks of the access policy is
one table (`action`), but for a command asked of an agent, which asks the actions of the command it
names (`admit_command`) -, then whether what it carries may flow in:

| What enters | What the channel asks |
|---|---|
| a message | it speaks as the actor that acts; each part, the message and its tool results, may flow in as classified (`may_publish`) |
| `MessageModified`, `MessageRevoked` | the message is in the history; `UpdateMessage`, `DeleteMessage` of its author; it can be changed so; a modification may flow in |
| `MessageReclassified` | the message is in the history; `ReclassifyMessage` of its author; never above the channel; it can be reclassified |
| `RetryRequested` | `RetryChannel` of the channel; a message, not taken back, or a turn that can be answered again, of an agent taking part in the thread it is made in - the message's, the turn's (issue 602) |
| `CommandRequested` | sent by a user, naming an agent taking part in the thread it is sent in (issue 602) |
| `NudgeRequested` | sent by anyone, a user or an agent (issue 649), naming someone else taking part in the thread it is sent in (issue 602) |
| `GivenToRead` | sent by the delegate of a thread opened, as its delegation says - the open brief into the thread, telling of none, what came of it back where the thread was opened, naming that brief (issue 690) -, in the delegating chain's name, to whom runs there; a text, which may flow in (issue 557) |
| `InquiryAnswered` | sent by a user (issue 649): to questions, `AnswerChannel` of the channel - whether the sender was asked is the agent's to check -; to an approval, saying their own part alone - which agent asked, and whether they may approve its calls (`ApproveAgent`), is the approver's to tell, which holds the approval (issues 312, 567) |
| `InquiryDecided` | sent by an approver: its decision |
| `EventRefused` | sent by an actor in its own name, to someone else in the channel (issue 567) |
| `PlanStepStarted`, `PlanStepFinished`, `ActivityStarted`, `ActivityFinished`, `TurnFinished`, `TurnGivenUp` | sent in its own name by an actor that answers in turns of its own - an agent's -, as the actor told as its task started (`Actor::turns`), not as its id says; the history records what it keeps of them (issue 284) |
| `CommandExecuted` to everyone, of no turn | sent by a user: what a command of the session they carried out said to everyone |
| `CommandExecuted` of a turn or to one alone, `CommandFailed` | sent by nobody (`SentBy::Nobody`): what an agent once told of a command it carried out, a record read back from the history (issue 645) |

A message is admitted as it arrives, so one said after the channel was lowered below its turn is
rejected. What is rejected is written nowhere and delivered to nobody. The channel tells its sender
alone why, in the system's name (`EventRejected`, with a `Rejection`), recorded to the sender
alone (issue 417). What an actor does not take of what was let in and went to it - the approver an
answer it does not count - it tells its sender alike, in its own name (`EventRefused`, with a
`Rejection`, issue 567), recorded to that sender alone. So the channel rejects, an actor refuses,
and the reason of either is a rejection. A user's actor shows what its user sends before it forwards
it, so that the rejection always follows what it rejects (see [WEB-UI.md](WEB-UI.md)). What an
agent said that the channel rejected stays in its own transcript only.

Waking the channel for a message is the actor's job, too: it sends a `WakeupRequested` ahead of
every message. Neither a frontend nor the channel decides that by itself.

User commands (`/help`, `/agent wakeup`, `/participant nudge`) are run by the user's actor in the
same way; an operation of an agent a person invokes is asked of that agent, which makes a call of
it in a turn of its own. See [COMMANDS.md](COMMANDS.md#operations-of-an-agent).

A person can make a call themselves, as an agent calls a tool: `/workspace run` runs a command in
the workspace, `/subagent` starts a sub-agent ([COMMANDS.md](COMMANDS.md#sub-agents)), each
recorded as theirs (`CommandContext::record_call`, issues 587, 690) as a model's turn records its
calls - a message of the person without words carrying the call, sent as the command begins, before
what it does, and its result in a message of its own once it is known, or answered as interrupted
where the command is dropped before. Each is admitted as every message, the result as a tool's
(`may_publish`), wakes nobody and asks nobody to respond (see [Moderators](#moderators)). The others
hear the call with its result where it is what the person did in the channel, a public act, as the
command declares its call (`OperationDescription::heard`, issue 652) - `/workspace run`'s; a
sub-agent's start is the giver's work, which every person sees and no agent hears - where an
agent's calls are the work its answer tells of, unless their operation declares them heard (see
[TOOLS.md](TOOLS.md#one-description-of-an-operation)).

## What a message carries

A message says what it says in text, and may carry attachments besides - or alone (issue 282):
content a person or an agent attached, each classified on its own. An attachment is a reference to
content (`ContentRef`) in the message's `attachments`: its bytes lie in a storage of content (see
[STORAGE.md](STORAGE.md#content)), and the reference names them by the storage, their key there and
the digest of the bytes, which is what they are checked against, never how they are found. An
attachment is part of what was said: heard, published, modified and taken back with its message, and
covered by its digest. What a tool gave its model besides its text is a reference of the same kind,
but no attachment: it stays with the tool's result (`ToolCallResult::files`), seen rather than said,
and is withheld with it.

A person attaches a file in two steps. First they upload it for the channel
(`AttachmentManager::create`, given the channel as it stands by whoever reached it in their name -
the REST server through the running session): as a participant of the channel, classified as they
say - the channel's classification unless they say otherwise - so that it may flow into the channel
and into the storage it is kept in. What it is is told by its first bytes, never by its name or by
what the client claims; any file may be uploaded. It is kept at once, under
`attachments/<channel>/<id>`, and waits for the message that names it, in memory, as long as
`attachments.unclaimed_expire_secs` says; one that waited longer is removed as the next upload is
kept. Then their message names it by its id: their actor puts the reference into the message
(`AttachmentManager::named`), and the channel admits it only as it was uploaded - by the sender,
for this channel, not yet claimed, at most `attachments.max_per_message`, none twice, each flowing
into the channel - and claims it as it lets the message in: no other message can carry it then. A
modified message keeps what it carried and may add what its author uploaded. What a removed
attachment was stays in the storage, as what was said stays in the history; every attachment of a
session goes when the session is purged.

An agent attaches what it heard by its number (`attach`, see [TOOLS.md](TOOLS.md#attachments)): a
copy of it under an id and a key of its own waits for the agent's answer as an upload does, and the
channel claims it as it claims one. What a tool's result showed its model again (`shown`) the
channel admits where it lies in the channel's key space - one of its attachments - and its label
flows in. What a tool gave its model (`files`) its agent's executor had kept for the channel (see
[TOOLS.md](TOOLS.md#content-a-tool-gives-its-model)), waiting for no message: the result refers to
it from the moment it is kept, and the turn that holds the result keeps it across a restart, however
long the other calls of its step wait. The channel admits it as it admits what a result showed: it
lies in the channel's key space, and its label flows in.

## Changing what was said

What was said can be changed by its author, but never rewritten: a message is *modified* - it reads
differently from now on, at the place it has - or *taken back*. Nothing forks: the others saw the
message, and what they said in reply stays.

*   **A user** changes their message through their actor, as they write. A modified message speaks
    as its author, so only the author's actor can send it: the actor looks the message up in the
    channel's history to make the modification of, and refuses one not there, or another's, and an
    attachment named that is neither the message's as it stands nor an upload of the user's for the
    channel - of a message taken back, which carries none any more, every one it carried. These it
    refuses at once; whether the message can be changed - not taken back - the channel decides, and
    tells on the stream, as for a revocation or a reclassification, which the actor sends as they
    are (issue 567).
*   **The channel admits it** as it admits a message (above): the message is in its history, its
    author may change it, it can be changed so as it stands - not taken back, modified by its own
    sender in its own role - and a modification may flow in. It records the change in its history.
*   **Everyone who heard it follows.** The moderator routes the change to every participant but
    its sender and asks nobody to respond. An agent takes it in between turns, in order with what it
    hears; a modification passes its perceive processors as anything it hears. A turn under way ends
    as it began; the next is given what stands. An agent that never held the message records
    nothing. An external agent tells its remote agent instead, since A2A has no way to change what
    was sent (see [AGENT-TURN.md](AGENT-TURN.md#changes-to-a-message)). That only asks: the remote
    agent decides whether the old version stops acting.
*   **Reclassifying** a message goes the same way. The policy decides who may - its author, or the
    channel's owner for someone else's - never above the channel, and the next turns of everyone who
    heard it are labelled by it as it stands (see
    [CONFIDENTIALITY.md](CONFIDENTIALITY.md#reclassification)).
*   **Taking back is not erasing.** The message stays in every participant's record, in the
    context of what was answered to it, and with a remote agent that was given it (see
    [CONFIDENTIALITY.md](CONFIDENTIALITY.md#messages)).

### Answering again

Whoever takes part may ask an agent to answer again instead of one of its messages - its last
answer and nothing else, since a new answer cannot be placed above what answered the old one without
forking - or instead of its answer still under way, or anew after its last turn, given up because
it failed, the channel was lowered or it reached the limit of its model calls, while nothing
followed it. It is a request to the agent, not an act of the channel: `RetryRequested`,
naming a message or a turn.

*   **A user** asks through their actor, which refuses at once, without an event, only a message
    not there - what it reads of the channel to know whom it asks; one taken back the channel
    rejects (`EventRejected`, issue 567).
*   **The channel** admits it (`RetryChannel` - as cancelling and waking, whoever may read the
    channel) of a message an agent said, in the thread it was said in, or of a turn of an agent, in
    the thread it runs or ran in (issue 602), the agent taking part in that thread, the turn that is
    either its turn under way or its last turn given up that may be answered again
    (`ChannelLoop::retryable_turn`), and rejects any other (`EventRejected`, issue 567) - the actor
    of the user reaches into no other actor to know. The moderator routes it to the agent alone,
    which the channel wakes first - ending the quiet of that thread, as for a person's nudge; no
    `WakeupRequested` goes ahead of it, which would wake every agent. A turn under way is ended as
    the request is delivered (`Turns::retry_turn`): the agent answers from where it stood after
    its last move, and decides the turn's end as it takes the signal (see
    [AGENT-TURN.md](AGENT-TURN.md#the-cognitive-cycle)).
    Whether a retry is possible is decided before anything is interrupted: a request about an older
    message never ends the answer under way.
*   **The agent**, its turn under way asked for again, ends the step at once, as on a cancel, and
    gives the turn up as `Retried`: what it said stays said, followed by its end, so its model sees
    the calls that ran and nothing has to be taken back. A cancel asked before wins: the turn is
    taken over instead.
*   **The agent judges the requests** between turns, with what it hears:
    *   the request of the turn it gave up for it is accepted;
    *   a request of its last turn, given up because it failed, the channel was lowered or it
        reached the limit of its model calls, with nothing after it, is accepted and answered anew
        after it - nothing taken back; otherwise it is refused;
    *   of the requests of a message, the last is judged against the conversation as it stands, the
        others refused. It is accepted only if the message is the agent's last answer, as its own
        transcript says: then the agent takes back the message and the rest of its turn, in its
        own state and in the channel. Otherwise it says why, as one of a known few reasons
        (`RetryRefused`), which a user interface words itself.

    A retry accepted and a request to respond in the same batch are one turn, in the request's
    context; its model is given the conversation as it stands, without what was replaced. A batch
    is of one thread's branch: a request or a retry of another thread ends it, for a turn there.
*   **An external agent** refuses every request to answer again: its remote agent keeps what it was
    given, and nothing here takes the answer back from it.

Whether a retry was accepted is told to the watchers and recorded for them (`RetryAccepted`,
`RetryRefused`, issue 417). Whether a viewer may ask is part of each participant's snapshot - the
viewer's `RetryChannel`, of an agent whose kind answers again - so a client offers it only where it
is permitted and can succeed.

## Participants

Participants of the session can be added to and removed from a channel, and leave it. Taking someone
in and letting them go are procedures (issue 593, see [ARCHITECTURE.md](ARCHITECTURE.md)):
`session::procedure::participant::TakeIn` (added, or joining by their own act), into the session and
with a channel named into that channel at once, and `session::procedure::participant::LetGo`
(removed, or leaving), from the session with every channel of it, or from one channel. Each holds
the participant (`Key::Participant`) and the channels it changes until the channel's `run` has
carried the change out - the newcomer's actor started and its join announced, the leaver's actor
ended and its leave announced -, a session that does not run not started (issue 659). Taking in is
one function of the procedures, `session::procedure::participant::take_in`, for anyone who comes
in - added, joining, founding a channel or a thread -: acting across the session and its channels,
it enforces what taking someone in asks, asking it once, whose participant they are first - what the
session asks of them, then the channel, then whether they can run and may take part
(`Participation::require_admitted`) -, lists them in the session unless they are in it, then in the
channel, by the controllers of the two, and has a running channel start their actor
(`ChannelLoop::add_actor`); one that does not run has their join recorded at once in its history, as
its `run` records it, and starts their actor as it is built - one that cannot run left out then,
without an error now (issue 659). Whether it runs or not, one let go from it before whose leave its
history did not record has that leave recorded first, in the system's name, as the channel's state
records the join (`ChannelStateController::join`). The procedure's compensation takes each step back
if a later one fails. Whoever takes someone into a channel goes through the session's part, also for
one in the session already. Letting go is one function as well,
`session::procedure::participant::let_go_from_session` - or `let_go_from_channel` from one channel
alone -: it asks whether they take part and may leave, then takes them off the session's list and
out of every channel of it - a running one until their actor ended (`ChannelLoop::remove_actor`),
one that does not run in its stored document, the copy a running session holds, and its history,
their leave recorded at once (issue 659); creating a channel holds the channel and its founders
(`session::procedure::channel::Create`). Like renaming, the change is made by the channel's one
writer, the `ChannelController`, by the rules of the channel's document: who comes in is no longer a
former participant and has their invitation used up (`Channel::take_in`), who is removed is kept as
a former participant (`Channel::let_go`, issue 164). It stores the channel - asked as
`UpdateChannel` of whoever changes it, by default its owner, and in the system's name for one who
joined, founded or left it -, lets the group of its participants follow - taking one who leaves out
of it first (issue 679) - and announces who joined or left. One whose actor then cannot start has
the addition rolled back as the channel had them before (`Channel::undo_take_in`), announced as a
leave. The changes of one participant - taken in, let go, its actor following its agent's deletion
and restoring - are made one at a time, by procedures that hold the participant
(`Key::Participant`), or the session as it starts, or - for an agent just made, whom nobody knows
yet - the thread it founds; so that two who add the same participant at once take them in once, and
a rollback never takes out one whose actor another started. Events only announce; nothing changes a
channel because an event arrived.

Adding is asked first as `UpdateChannel`, before anything of the newcomer is looked at, and then
whether the newcomer is `cleared` for the channel's classification, where a policy can hold the
channel's level against the newcomer (see [CONFIDENTIALITY.md](CONFIDENTIALITY.md)).

Whether someone may take part in a channel is decided in one place, `Participation` (issue 356),
which the `Kernel` holds once for the instance with the policies it decides by: the `AccessPolicy`
and the `ConfidentialityPolicy`. It is given a participant resolved - a `ResolvedParticipant`, what
a document names resolved by the controllers into what its actor is built from, and the place it
takes part in (`ActorDirectory::resolve`), which asks nothing -, and answers whether it may
run, join or leave, lie where it may and is cleared for the channel, each a question of its own that
whoever needs it asks in its order. The procedures ask it, under their locks, when someone is taken
in or leaves, when a channel is created or restored (issue 593), and whether every participant the
channel's document lists is cleared as it is reclassified (issue 659); the channel's loop asks
whether a participant may run as it builds a channel or an agent comes back.

### Taking someone into the session

Who is not in the session yet is taken into it first, and with a channel named into that channel at
once - by whoever may change the session (`TakeIn::added`), who reaches it as reading any session,
or by their own act where an entry of the session's access list grants them `Join`
(`TakeIn::joining`), who reaches it as one who may join or read it
(`session::procedure::in_session::Reaching::Joining`): who joins reads nothing of it before they
did. Neither starts a session that does not run (issue 659). Who joins takes in themselves or their
own agent, never someone else. A third way in is founding a thread
(`session::procedure::thread::Open`, see [Its threads](#its-threads)): its founders, the opener's
own, are taken into the session and the channel in the system's name, opening the thread being
permitted.

*   **Everything is asked before anything is stored**: changing the session and the channel - or,
    for one who joins, the `Join` entries of the session and the channel, in their own context -,
    reading the one taken in - a user to know they exist, an agent so that nobody brings in an agent
    whose tools they may not use -, and whether they may take part in the channel: where an agent
    lies, and their clearance, an agent's by its owner and its personality. For one who joins,
    whether the one taken in is theirs comes first, then the `Join` entries in their own context,
    and only then anything else in their name. Only the channel is cleared for; joining the session
    as such asks no clearance, since each of its channels is read by those cleared for it.
*   **The session first, then the channel.** One the channel cannot take in after all - refused,
    or failed as their actor starts - is rolled back out of the session as it had them before, in
    the system's name, their invitation to it given back, and announced as a leave where who is
    listed changed; what the channel can refuse is asked before the session is stored, so only a
    failure or a race is left. Who is in
    the session already is added to a channel by whoever may change the channel alone, and joins it
    by the channel's entry alone.
*   **Stored in the system's name** for one who joined: joining was the act that was permitted. A
    personal `Join` entry - an invitation - is used up as the person comes into the session or the
    channel, whoever takes them in (`Session::take_in`, `Channel::take_in`), so that one removed
    later cannot take themselves back in; an entry for a role, a group or everyone stays. Who joins
    a channel by themselves sees all of its history: whoever let them join let them read it.
*   **What follows**: the session's document gains the participant, the group of its participants
    follows before it is announced (`SessionUpdateEvent::ParticipantJoined`), so that the new one
    hears of it, too - announced only for one who did not take part before, so that two who take
    the same person in at once announce them once -, and a running session follows an agent taken
    in as it follows those it started with, from where it takes them in - not by hearing its own
    announcement, of which it hears none (issue [590](../issues/590-a-session-lets-nobody-go.md)).

Whom one could take in is the session view's to answer (`SessionView::candidates`): the users and
agents whose names are sought (`NameMatch`), each with whether they take part already and why they
could not be taken in - coarsely, never which clearance is missing. By the beginning of a name, for
the dialog, only whoever may change the session searches: a search tells who exists. A whole name
(issue [555](../issues/555-no-command-brings-an-agent-into-a-channel.md)) tells nothing the stores
do not let one read anyway, and is answered for everyone: of those of that name, the nearest from
the channel - the channel's scope, the session with its participants wherever they lie, one's own,
the global scope -, several if they are equally near; one of another user's scope that does not
take part is not found. Why someone could not be taken in is told only to whoever may change the
session, since it says whether they are cleared for the channel.

A removed participant is kept as a former one, with who removed it and when, not among those who
take part now - so nothing that reads them changes. The views reach former participants, so what an
agent said and saw stays readable for whoever may read its context.

Deleting an agent (`AgentManager::delete`) marks it and changes no channel: it rests in every
channel it takes part in until it is restored. The channels follow its mark instead:

*   the session follower, told of the deletion (`session::procedure::follower::SessionFollower`,
    issue 593) - which every program that runs sessions starts with its kernel, the server program
    and the terminal -, has the agent's actor leave each channel of a running session that lists it,
    in the system's name, by a procedure that holds the agent there
    (`participant::Follow`), and announces it as a leave (`channel::LEFT`);
*   a channel that starts leaves it out, as any participant that no longer exists -
    `ActorDirectory::resolve` asks the store whether an agent exists, since of a deletion another
    process made the controllers here never hear;
*   the views show it as a former participant, removed as its mark says, and keep its name, so that
    what it said keeps its sender.

The follower follows every agent's deletion and restoring, and after it lost events looks at the
agents of every running session again; a session looks at all its agents as it starts, as opening it
does (`session::procedure::started`), so that a deletion or a restore while its channels were built
is not missed. A user's deletion is not followed: a user is not deleted. No act deletes one, and a
record deleted in the store is not supported; deleting users would be an act of its own, made
through a lifecycle and announced as every kind's deletion is. A session subscribes to the events of
its participants as it is made, and follows each one it takes in as it takes them in, for their
renames (see [`@`-Mentions](#-mentions)).

Restoring the agent is refused if another agent took its name in its scope meanwhile. Otherwise it
takes part again in every channel it rested in: the follower has its actor built anew, given the
part of the history it may see, as when it joined, and announced as a join. Removing a resting agent
from a channel changes the document, and the agent does not come back there; its leave was recorded
as it began to rest, or, deleted while the channel did not run, is recorded as it is removed (see
[How others learn of it](#how-others-learn-of-it)). Purging it removes its document and its state,
its own and in every channel; in the channels it rested in it stays a former participant, without
when it left. An agent of a session's or a channel's scope goes with that session or channel (see
[Sessions](#sessions)).

### Leaving a channel

Who takes part leaves a channel by their own act, and takes their own agent out of it the same way
(`LetGo::leaving` with the channel), without the right to change it: removing anyone is whoever may
change the channel's, leaving is everyone's for themselves - and who removes themselves leaves
(`Exit::removing`, issue 679). Removing and leaving go out by one way, as adding, joining and
founding come in by one.

*   **Asked as joining is**: the one who leaves is whom the caller acts for, or their own agent
    (`Participation::require_own_leave`), before anything is asked in their name, and `LeaveChannel`
    is asked in their own context, an agent's by its owner. The ownership policy allows it always -
    leaving takes nothing from anyone, and who may not leave would be held in a conversation -;
    another policy may refuse it.
*   **Stored in the system's name**, as a join is, kept as removed by whoever left or took their
    agent out, and announced in their name. They stay in the session.
*   **No rule for the owner or the last one**: the owner leaves as anyone does and keeps the
    channel, to add themselves back; the last one leaves, and the channel stays, empty and running.
*   **Coming back** takes an entry granting `Join` that is not used up - for a role, a group or
    everyone - or whoever may change the channel: a personal invitation was used up as they came in.
*   **Whether it could run is not asked**: its owner takes out an agent whose personality was
    withdrawn. One that no longer exists - a deleted agent resting in the channel - cannot leave;
    whoever may change the channel removes it.

### Letting someone go from the session

Who takes part in a session is let go from it by whoever may change it
(`LetGo::removed`), or leaves it by their own act, themselves or their own agent
(`LetGo::leaving`) - asked as leaving a channel is, as `LeaveSession` (issue
[590](../issues/590-a-session-lets-nobody-go.md)). Who removes themselves leaves (`Exit::removing`,
issue 679): the group of the participants lets them go before the session is stored, and with it
what they may have reached the session by. Whoever a channel lists takes part in its session, so
they go out of every channel of it as well:

*   **The session first**, stored as the session's participants change - in the name of whoever
    let them go, or the kernel's for one who left -; the group of its participants lets them go
    before (issue 679), so that they read the session no longer once they are out of it, and a
    group that cannot be written refuses it; it is announced (`ParticipantLeft`) to them as well.
    From then on no channel takes them in (`NotInSession`); one taking them in meanwhile finishes
    first, since taking in and letting go of one participant are made one at a time.
*   **Then every channel of it, in the system's name**: letting them go from the session was what
    was asked. Each keeps them as a former participant, removed by whoever let them go, and ends
    their actor as a removal does. A channel that does not run - its components or its history
    cannot be read (issues 463, 659), or its session does not run (issue 659), which letting
    someone go starts no longer - is changed in its stored document, and in the copy a running
    session holds of it, never while it is built again; one whose history cannot be read records
    the leave as it is built again, once it can be read; a deleted one, whose document cannot be
    changed, lets go whoever is not in the session as it is restored, removed by the kernel and
    without asking their clearance - one taken into the session again meanwhile comes back with it.
*   **Recorded at once where it does not run.** A channel that does not run has the leave recorded
    in its history as it is let go, in the name of whoever let them go - by its state
    (`ChannelStateController::leave`), at the end of its history, nothing being said there
    meanwhile -, so that their attendance ends there, and whom one takes in again sees only what
    they are granted. Only one whose leave the history did not record has it recorded later, in
    the system's name, as the channel's state is taken over
    (`ChannelStateController::reconcile_stored`, issue 659, see
    [ARCHITECTURE.md](ARCHITECTURE.md#principles)) - as the channel is built, and where it does not
    run as any procedure reaches it, which then works on what it took over: one whose actor had not
    ended as its session stopped, and - rarely - one let go from a channel that does not run whose
    history could not be stored or read then, though its document was: asking again finds them
    gone from the document. The leave stays recorded whether the procedure goes on or is
    refused. The
    other way round, one listed whose join the history did not record - a store having failed in
    between - joins the line as the channel starts its actor, in the system's name
    (`ChannelLoop::start_listed`). Who takes part is held by the channel's state, loaded with it as
    its history's fold - folded anew from the history where it is short or cannot be read -, so
    that a channel whose history cannot be read does not start.
    What an agent let go so had under way stays in its state, nothing being told then; taken in
    again, it gives it up as it starts, its membership since changed - and let go from a thread
    alone, it leaves that thread as it starts, its membership there ended (see
    [AGENT-TURN.md](AGENT-TURN.md#storing-and-resuming)).
*   **Not rolled back.** Taking them out of a channel ended their turn, or recorded their leave
    where it does not run, so a channel that fails leaves its error to the caller, and asking
    again - for one out of the session and still in a channel of it - finishes it: by whoever may
    change the session, as who left by their own act no longer reaches it once they are out of it
    (issue 593).
*   **Nothing is deleted.** What they said stays in the histories, and an agent's state stays; the
    session keeps no former participants of its own, its channels keep theirs. A personal
    invitation was used up as they came in. No rule for the owner or the last one, as for a
    channel.

### How much history a newcomer sees

Whoever adds a participant decides how much of the history so far they may see: all (the default),
none, the last n messages or the last n days (`HistoryAccess`). It is fixed at once as the position
in the history the participant's view starts at, so "the last three days" does not move day by day;
to fix it, the history is read back from its end only as far as the grant reaches. A grant counts
and dates messages alone - joins and other events are none: the view starts at the oldest message
granted, with the joins and other events that follow it, also where more is granted than there is;
at the join where no message is granted. Only "all" reaches back to the beginning.

Before the newcomer's actor starts, the channel records what it was given - `HistoryShared`, with
the position and who granted it - right before its `ParticipantJoined`, in the system's name and to
the newcomer alone: what it reads of the history is a delivery too, and the history says what every
participant received (issue 417). It is recorded only if it shares something, if the position lies
before the join; a newcomer granted no message is given what is said from its join on, and nothing
recorded before it, such as who joined or how a turn ended.
When a participant leaves, its `ParticipantLeft` says from which position on the channel delivered
nothing to it any more (`until`) - where it stopped, which may lie before the entry, since what the
leaving actor still sends comes first (issue 262).

So the history alone says who took part when, and every read of it applies that, without the
channel's document (issues 379, 417): what went to every participant is given to whom it was one
then - from the position shared with them, or else from their join, up to where delivery stopped
(see [STORAGE.md](STORAGE.md#histories)) - over REST, in the snapshot, for `read_history` (see
[MEMORY.md](MEMORY.md)) and for what a joining actor is given. A former participant reads what went
to it while it took part, and nothing after. Each range is a membership (issue 659), identified by
the position of the join that began it: a join begins it, a leave ends it, and neither is recorded
otherwise - an agent left out as its channel started, without a leave, whose actor starts again as
it is added, followed or restored, joins nothing, and its range goes on until its next leave; one
listed without a range joins as its actor starts. In
several threads a participant has a range in each (issue 602).

*   A **joining actor** reads what it was given through its inbox (issue 223, see
    [Actors and envelopes](#actors-and-envelopes)): the inbox opens behind, at where the history it
    may read begins, and reads the history on from there as the actor - a participant whose
    attendance the join just recorded -, then what is delivered from there on. An agent takes it in
    as what it hears, and keeps what passes its perceive processors in its transcript; an actor that
    keeps nothing - a user, the approver - opens at the end, and reads its own join alone. Nothing
    the history says it was given escapes it, and nothing comes twice (issue 423): there is no
    catching up beside the inbox.
*   A **rejoining actor** opens where it stood, as its state stores it (`AgentChannelState::heard`),
    or where the history it may read begins if that lies after. The transcript is only ever
    appended to, so older messages that a wider grant makes visible would land after the agent's
    own later answers; the agent reaches them through `read_history`, and what it keeps stays in
    the order things were said.

Notes stay visible to everyone in the channel: they are written on paper, not part of the
conversation.

### What changes in the running channel

The channel starts the new actor's task, tells the moderator and rebuilds the mentions; a handle
that becomes ambiguous is logged. Once the run loop runs, it alone changes who runs in the channel,
in which threads and by which handle (issue 659) - its table of the participants' actors, held
together with their handles (`ChannelActors`): an actor is built where it is taken in, and taken
into the channel, a thread's moderator likewise, by the run loop as it starts it - as it lets one
go, and as a participant is renamed; whoever needs the change waits for its answer, but a rename,
which takes effect once the run loop gets to it. Before the run loop runs - as the channel is built,
or is about to start -, the channel takes them in and out itself, under the lock the run loop takes
its requests by.

A removed actor leaves at once - an agent without finishing its turn, which it gives up and says
so - and its state is kept, for the record and for a later return, as are its notes; what it noted
there is no longer read as the channel's (see [MEMORY.md](MEMORY.md#notes)). The approver answers a
leaving agent's pending approvals as unapprovable, so that nothing keeps waiting, and decides the
others again, since who may approve them changed. The approver itself is no participant and is
never removed.

Whoever lets a participant go waits until `run` answers that its actor has ended, at most a little
past the grace (`LEAVE_GRACE`), holding the participant: who takes them in again waits for that
(issue 593). The new actor thus loads the state as the old one left it, and never runs next to it -
but beside one that does not end even when aborted, which is logged and no longer refuses who comes
after it. What the old actor sent before it ended is routed before the new one starts under the same
id. An actor removed before the run loop started it is never started.

### How others learn of it

A join or a leave is announced on the event bus like every change of who takes part
(`channel::JOINED`, `channel::LEFT`): where it changed who is listed - one added while listed
already, an agent whose actor did not run, is not announced again -, and as an agent rests or is
restored, which changes no listing (see above). In the channel itself, it is the channel's own word
(issue 408): `ParticipantJoined` and `ParticipantLeft`, which no actor may send (`SentBy::Channel`,
the door rejects them), told where a membership begins or ends - not for one added while listed
already, or one restored, whose membership goes on and whose actor only starts again (issue 659) -,
in the name of whoever made the change - who added or removed the participant, the participant
itself if it joined by itself, `System` if the kernel did, as for an agent deleted while its channel
ran, or restored after, and for one listed without a membership as its channel starts. The event is
named for what happened to the participant; who made it happen is its sender. Each carries the
participant's name as it was, so that it reads the same after a renaming.

*   **Recorded where it happened.** The channel keeps it in its history
    (`ParticipantJoined`, `ParticipantLeft`, with who made it and when), among what
    was said, as it keeps the end of a turn.
*   **A join** is announced before the newcomer's actor starts, after where its view of the
    history begins was fixed - right after `HistoryShared`, which records what it was granted, to
    it alone, if anything -, so that it is recorded before the newcomer reads, which reads it after
    what it was granted. A channel founded with its participants' joins recorded (issue 420) starts
    its agents as after a restart: one that kept nothing yet reads the founding joins from the
    history, as a founder joining live hears them.
*   **A leave** is announced once the actor's task has ended, and at the latest before an actor
    starts under the same id. Until then the channel takes what the actor still sends; after it,
    nothing of the actor enters the channel. That is how a frontend ends what an actor aborted
    without a word left under way.
*   **Told to everybody**: the channel delivers it to the watchers and the hearers by the rule,
    without a moderator (see [Moderators](#moderators)), also to whoever it is told in the name of -
    nothing of theirs is echoed back to them; it is no word of theirs.
    An agent takes note of it without responding (see [AGENT-TURN.md](AGENT-TURN.md)).

A participant removed without an actor - a resting agent, one left out as the channel started -
has nothing running that could leave: its leave is announced in the channel at once where its
attendance in the history is still open, and not at all where it is closed already.

A user's live stream of the channel - the REST server's, the terminal's - ends because it is
theirs: it is followed through their actor, which ends when it is stopped, and where a run of it
begins or ends, the stream reads whether the channel still lists them (`Views::listed_in`, issue
386). One who left, was removed, or whose channel was deleted is listed no more, so the stream
need not listen for the announcement. That the channel lists them is read as it stands once the
watch began (`ChannelView::user_follow`), not as the view read it before: one who left in between
is not followed past the end their actor showed before the watch began.

Every channel response carries `can_change`, and every participant `can_leave` - of a channel and,
alike, of a session -, so that a client offers adding and removing participants, and leaving, only
where the user may (see [WEB-UI.md](WEB-UI.md)).

## Acting on the channel as a whole

Cancelling and waking act on the channel as a whole. They ask the `AccessPolicy` first, one
decision for the whole channel rather than one per actor.

### Cancelling

`ChannelLoop::cancel` (`CancelChannel`) ends the turns that run in a thread, or wait there for a
person - not the turn an actor taking part in it runs in another (issue 602) -, or in
every thread of the channel: the web UI's stop button of the line cancels them all (issue 557), that
of a thread's pane its thread alone (`POST …/threads/{tid}/cancel`, issue 595), and `/agent cancel`
the thread it is issued in, or from the line the whole channel. Whoever reads the channel may - an
agent taking part in it as itself (issue 642) -, and nobody has to be a participant for it; a thread
is part of its channel, and asks the same. Whether an actor had a turn to end there is the actor's
to tell (`Turns::cancel`), not the channel's to judge. An external agent's open task that works
between requests is the counterpart of a turn, and ended so too (issue 591; see
[External agents](#external-agents)).

It is not a kill. The agent takes its turn over, so that observers stop waiting even when the turn
said nothing, and returns to a normal state with its history intact. But nothing under way is waited
for: a model call in flight is dropped at once, a turn waiting for an approval ends without one and
withdraws its requests, and a running tool call is answered as interrupted, no further call of the
step started (see [TOOLS.md](TOOLS.md#running-tool-calls)). A stop works
the same way, and wins over a cancel.

Lowering a channel's classification cancels its turns in the same way; each agent then gives its
turn up instead of taking it over (see [CONFIDENTIALITY.md](CONFIDENTIALITY.md)).

Afterwards the thread - or each thread - is *quiet* until it is woken (`Thread::is_quiet`, held in
memory alone: after a restart no thread is quiet). What is said in it is still delivered, so that
every agent's transcript keeps up with the history, but no agent is asked to respond to it. A user
is asked still, for every reason (issue 649): a request sets an agent running after the cancel,
while a user's starts nothing - of a nudge, it shows them that someone asks them to respond. A brief
is not delegated into a quiet thread (`ThreadQuiet`), so that a giver cannot undo a user's cancel,
and a brief that waited there is given back as one its recipient could not be asked; what a
delegate gives back into a quiet thread is delivered, and no agent there is asked.

`ChannelLoop::cancel_actor` ends the turns of one actor alone - the one it runs and those set
aside (issue 602) -, under the same permission, asked
before the actor is looked up, so that who may not learns nothing of who is in the channel. The
thread does not become quiet: being quiet is the thread's state, not one actor's. The others go
on, and the answer the cancelled turn is taken over with reaches everyone as any answer does.

`ChannelLoop::interrupt_tool_call` ends less: one tool call of an actor's turn, while it runs or
waits to run in the step under way - also behind a call waiting for a person. The call is
answered as interrupted, and the turn goes on with its next step, so that
the model can deal with it. It is cancelling a part of a turn, under the same permission, asked
first. See [TOOLS.md](TOOLS.md#running-tool-calls).

### Waking

A quiet thread is woken in one of two ways:

*   **Deliberately**: `ChannelLoop::wakeup` (`WakeChannel`), of a thread or of every one, as
    `/wakeup` does for the thread it is issued in, or from the line for the whole channel (issue
    595); `wakeup_actor` wakes a single actor under the same
    permission, and ends the quiet of its threads. The channel leaves a sleeping agent a wakeup,
    which it tells awake at once (`Turns::state`); the agent moves itself to `Idle` with its next
    move and announces it (see [AGENT-TURN.md](AGENT-TURN.md#the-cognitive-cycle)).
*   **Because something is on its way**: a `WakeupRequested` that a user's actor sends ahead of its
    next message, which wakes the thread the message is said in alone - what is said in the line
    does not wake a thread cancelled. It asks nothing: it follows from an action that was already
    permitted, and a user allowed to write but not to wake would otherwise be unable to write.

A single agent is also woken when the moderator asks it to respond: a sleeping agent ignores a
request to respond, so the channel wakes everyone a decision asks before it delivers anything of
that decision. The policies never choose a sleeping agent, so this wakes only agents a message
mentions; an agent that is not addressed keeps sleeping. It does not end a thread's being quiet,
and in a quiet thread, which asks no agent, it wakes nobody - unless a person nudges the agent or
asks it to answer again, which ends the quiet of the thread it is made in as deliberately as a
nudge, and wakes that agent alone.

### Nudging someone

A user asks someone else in the channel - an agent, another user, any participant - to respond to
the conversation as it stands, without saying anything, with `/nudge <participant>`: what an empty
`@sassy?` would do, without a message in the history. The nudge happens in the thread the user
names - the one a `/nudge` is issued in, the line where none is named (issue 602) -; the channel
admits it from anyone, for someone else taking part in that thread, and that thread's moderator
turns it into the request to respond to them alone, as if a message of the nudger had mentioned
them - no policy consulted. The channel admits an agent's nudge alike (issue 649), though no agent
sends one yet: its way comes with the kernel's operations offered to agents (issue
[645](../issues/645-tools-and-commands-are-described-twice.md)). An agent's nudge is a hop of its
chain, as its message would be: agents nudging each other end at the limit (`max_agent_hops`),
where no agent is asked and, since there is no message to tell of, nobody told. A user nudged is
asked beyond the limit too, as a user mentioned is: a user's answer starts a new chain.

*   **What it asks of whom.** An agent answers it in a turn, with the authority of whoever
    nudged, as after a message of theirs. Asked while a turn of its own in that authority is under
    way, it finds the request the very next thing as the turn ends, nothing unheard ahead of it:
    the turn answered it, and it is dropped (issue 567) - whether an agent is answering already is
    its own to tell, not the nudger's. A user is shown who asks them to respond - as one is asked
    when mentioned (issue 649). An approver takes no such request in.
*   **No permission of its own.** Whoever may write in the channel can ask anyone to respond by
    mentioning them; the nudge asks the same, so it asks nothing of the policy. Nudging oneself is
    refused: nobody would be asked.
*   **Deliberate, like a `/wakeup` of an agent.** The channel ends the quiet of the thread it names
    as it routes a person's nudge, and wakes the one it asks. No `WakeupRequested` goes ahead of it:
    that would wake every agent of the thread. An agent's nudge ends no quiet, nor does its request
    to answer again: what a person cancelled only a person takes up again. In a quiet thread no
    agent runs - but in the call turn of a person's operation, which is delivered there too (see
    [COMMANDS.md](COMMANDS.md)) -, so that an agent's nudge there is mostly what remains of a turn
    the cancel raced, and asks no agent, as anything else of that turn; one from a call turn asks
    no agent either, where the person can nudge themselves. Of a user it asks, a quiet thread asks
    them all the same, as for every reason.
*   **What remains of it** is the request to respond, recorded to the one asked (issue 417), and
    the answer: nobody but the one asked is shown the request, and the command answers the issuer
    alone.

### Delegating into a thread

A participant - the **giver** - has an agent - the **recipient** - work on a **brief** in a thread
opened at the giver's, and is given back what came of it there (`ChannelLoop::delegate`, issue 557):
the giver is the caller - nobody delegates in another's name -, who reads the channel; the thread's
circle is closed (`OpenCircle` otherwise, issue 602); the recipient has turns of its own
(`Actor::turns`) and runs in the thread, the giver where it was opened. What a thread was delegated
is the thread's part of the channel's state (`Delegation`): the giver, the recipient, the root of
the chain that delegated, and the briefs, the first the one open - a further brief waits behind it;
a thread delegated into takes no other giver nor recipient (`DelegatedOtherwise`). A brief is given
from the thread the thread delegated into was opened at alone (`Opening::require_given_from`,
`NotWhereOpened`, issue 690), where what comes of it is given back. A brief is not given by the
giver's turn that gave the last (`Delegation::require_one_brief_per_turn`, `BriefedInTurn`, issue
616), since what comes of a brief is given to read only between the giver's turns: the delegation
keeps that turn, if a turn gave it (`Delegation::briefed_in`) - a person's brief none -, and asks
ahead and again as `run` records the brief. Together the two rules keep a turn to one brief: the
giver runs one turn at a time in the thread it gives from, so that the last brief's turn is the only
one that could give another. Whom it was delegated to is announced in the line once, in the giver's
name, as its first brief is recorded and before its delegate gives it (`ThreadDelegated`, issue
621): of the whole channel and told to its users, as the opening of a thread is, so that a frontend
that keeps the threads from the stream need not guess it. The channel alone writes the delegation,
by the controller of its state, one change after the other in `run`: a brief recorded as it is
delegated - dropped, logged, and refused to the giver, if the thread is no longer open by then, its
delegation was let go meanwhile, or the turn gave it a brief meanwhile -, given as the channel
records it, answered as the channel records what came of it (`Delegation::follow`), dropped with
what came of it if that cannot reach the giver, gone from where the thread was opened
(`Delegation::refused`), and dropped as the thread is closed. A brief given whose answer the
recipient's turn deferred (`deferred` of `TurnFinished`, issue 591) is deferred as the channel
records that end (`Delegation::follow_deferred`, `BriefStage`): what is given back of it first only
tells the giver that the answer follows - the brief stays open, and no word of the giver's is due -,
and what is given back after that answers it.

Once what came of its last brief is given back, the delegation waits for its **giver's word** on it
(issue 598, `Delegation::word`): the channel follows the giver reading it, as the giver records what
it was given (`MessageGiven`, `Delegation::follow_read`) - between its turns, never during one -,
and takes the giver's first turn that ends after, in the thread the delegation was opened at, as the
turn that read it: a brief delegated before that turn ends is the word *go on*; none is the word
*let go* (`Delegation::follow_turn_end`). A turn given up decides nothing, nor does a thread quiet
after a cancel, in which the giver is not asked to respond: the word stays due. The giver leaving
the thread the delegation was opened at - alone or with the channel - lets it go too, since nothing
comes back to it any more (`Delegation::follow_leave`). Only a delegation into a thread that owns
its recipient is let go, since closing the thread ends the agent with it; no other is ever let go. A
delegation let go takes no brief (`DelegationLetGo`); the channel announces it
(`channel::DELEGATION_LET_GO`, with the thread) once stored, and again as it starts while the thread
is not closed, and the session follower closes the thread with the agent it owns, in the system's
name (`session::procedure::follower::SessionFollower`, `thread::Close`) - as a consequence of what
the giver did with its own sub-agent, which it might have ended itself; having lost events, it
closes every thread of the running sessions whose delegation is let go, and so does a session as it
starts, whose channels announced it before the session ran, where the follower finds no session to
close it in (`session::procedure::started`, `follower::close_delegations_let_go`, issue 659). So
that a brief delegated in the turn that read the answer is recorded before that turn ends - `run`
takes events before changes -, delegating returns only once `run` recorded the brief.

The channel knows nothing of what delegates: it offers the building blocks - opening a thread with
its founders, delegating into it, closing it - and sub-agents are made of them, in a crate of their
own (`caelumora-subagents`, issue 558; see [COMMANDS.md](COMMANDS.md#sub-agents)): an agent made for
a brief, the thread founded with it at the call that starts it and owning it, the brief delegated to
it by whoever started it - a person or an agent, as operations of the session (issue 690) -, who is
given back what came of it, and the thread closed with it as it ends.

The **delegate** of the thread carries it out (`ActorId::Delegate`, named by the thread it
delegates into; `DelegateActor`). It is no participant but an internal actor of the channel, which
no configuration names (`Channel::is_internal`): started with the first brief, built from the
channel's state and kept in step with it by `run` (`sync`) - each change an event makes of a
delegation before that event is delivered, and the delegate carries what its brief waits for before
it takes in the next, so that what it gives back always fits the stage the channel holds (a notice
that the answer follows before the answer, `Brief::may_tell`) -, acting in a context of its own
answered for by the channel's owner, as the approver's is (`SecurityContext::of_delegate`). It is
given what goes to the watchers and happens in its thread or the whole channel
(`Recipients::reaches`), and:

*   **gives the open brief** to the recipient, in the thread, once (`GivenToRead`);
*   **takes the recipient's first turn that ends after the brief was given** as the one answering
    it - the thread is a closed circle in which the delegate alone gives the recipient anything,
    and in which nobody else says anything (`Rejection::ClosedCircle`): a turn answering a user who
    wrote in it would be taken so, and the turn that answers the brief taken as the next brief's
    answer, and so on -; a turn whose answer is deferred answers nothing yet: once the channel took
    the brief as deferred, the delegate gives back that the answer follows, once, and the
    recipient's next turn end - in the closed circle, the deferred turn's own - answers the brief -
*   **and gives back** to the giver, where the thread was opened, what came of it, once: the
    turn's answer alone (issue 619) - its last message, if that is one (`Message::is_answer`) and
    says something in words, bounded in length with a notice (`MAX_ANSWER`), never the remarks
    before its tool calls, which are steps of its work -, that it ended without an answer,
    that it was given up and why, that the recipient could not be asked - the brief refused, the
    recipient gone before it was given -, or that it left, for the open brief and for each that
    waited behind it (`kernel.delegation_*`), as the recipient's message. What is given back tells
    of its brief (`GivenBack`, issue 690): the message carrying the call that gave it
    (`calling_message`, as the brief keeps it, where every brief is recorded - see
    [COMMANDS.md](COMMANDS.md#sub-agents)), and what came of it (`Outcome`: answered, unanswered,
    given up, not asked, left, or deferred - its answer follows), so that whoever reads it knows
    which brief it is of and how it ended without reading its words; a brief given tells of none.
    A brief is told apart by that message and the thread delegated into - whose delegate gives
    back -, since one message of a model may carry the calls of two sub-agents. What it tells is
    what may be told of the brief then (`Brief::may_tell`): that its answer follows only while the
    brief is deferred and its giver not told so, nothing else then, and the channel follows the
    delegation by it.
    Both directions carry the delegating chain's initiator, so that the turns that answer them act
    in the authority the chain began in. Then the next brief is open.

    The delegate takes the answer from what the recipient says, not from the end of its turn,
    whose messages the history does not keep for a delegate reading on after a restart. It is
    given each message as the channel publishes it (`Message::published`): a remark whose calls
    only its sender sees - private notes, the agent's memory - comes without them, and is taken
    for the answer where the turn ends after them without words, or is cancelled before it says
    any. An internal agent's answer cut short by a cancel is not said, only shown, so its turn
    ends without an answer.

After a restart the channel builds its threads, reconciles what changed while it did not run, starts
the delegates of what is still to answer, then its participants: a delegate reads on from where its
open brief was given (`Actor::heard`), so that an answer recorded while it did not run is not lost,
and gives a brief already given not again. A thread is closed with its delegate
(`ChannelLoop::close_thread` does not count it): it is let go as the thread is closed, and what was
open is dropped - a recipient let go right before is given back as gone only if its task ended
before the close was applied. A brief given whose recipient does not start again after a restart -
left out, as one that cannot be run - waits until the thread is closed: nothing records that it
left, and the brief is not given again to be refused.

What a delegate gives:

*   **What the channel admits.** What the thread's delegation says, from the delegate of a thread
    opened alone - the open brief into the thread to its recipient, telling of no brief
    (`Delegation::gives_brief`); what came of the open brief back where the thread was opened, of
    the recipient to the giver, naming that brief (`Delegation::gives_back`, issue 690) -, in the
    delegating chain's name, to whom runs there; a text alone, of a classification the channel may
    hold (see [PERMISSION-CHECKS.md](PERMISSION-CHECKS.md)).
*   **Whom it reaches.** It is recorded to the recipient by name and to the watchers; no other agent
    hears it. The moderator asks the recipient alone to respond, as for a person's nudge - no policy
    consulted, no hop counted, never cut off, since a delegate has no turns of its own
    (`RequestReason::Given`, the strongest reason) -, so that it is woken, and the request
    recorded and read again from the history, as every request is. Unlike a person's nudge it does
    not end its thread's being quiet: a brief into a quiet thread is refused, and what is given back
    into one is delivered and asks no agent there.
*   **What an agent makes of it.** It takes it in as what it was given (`Given`), as a skill given
    with `/skill` is: "@alice gave you this to read:" (see
    [AGENT-TURN.md](AGENT-TURN.md#what-is-given-to-read)), recorded once as its own record
    (`MessageGiven`). Not between the steps of a turn: it waits for the turn's end, as a command
    does.

### Refusals

A refusal is a `ChannelError::Forbidden`, which REST answers with `403`. Like a refused tool call,
it says what was refused, not which rule refused it.

## Actors and envelopes

An **actor** is anything that sends and receives events in a channel.

*   **`Actor`** (`caelumora_api::actor`) is the trait of all actors: `AgentActor`,
    `ExternalAgentActor`, `UserActor`, `ApproverActor` and `DelegateActor`. Its task, `run`,
    receives envelopes and sends its output through the transport it is given. An actor that
    answers in turns of its own - an agent's, run here or outside - serves **`Turns`**, reached by
    `Actor::turns`: where it stands in and between its turns (`state`), and what the channel may do
    to them - `wakeup`, `cancel`, `interrupt_tool_call`, `retry_turn`; a user's, an approver's and a
    delegate's actor have none. `stop`, `end` and the control methods of `Turns` are synchronous,
    because they come from other tasks and must take effect at once. The trait is
    public, so that a kind of agent can be built in a crate of its own (issue 370); only the channel
    controls its actors, after the act that does it checked its permission - a rule for linked
    code, not a boundary (see [SECURITY.md](SECURITY.md#acts-that-check-themselves)). What an
    agent's model saw is read through the views, not asked of its actor (see
    [AGENT-TURN.md](AGENT-TURN.md#asking-what-an-agent-saw)).
*   **Actors reach each other through the channel alone** (issue 567): what one has for another
    it sends as an envelope, and whom it went to answers by one - also a refusal of what it does
    not take (`EventRefused`). No actor calls into another, nor reads its state, its context or
    what it holds: what another's state decides - whether a turn can be answered again, whether an
    agent's actor runs, which operations of an agent a person may invoke - the channel tells, which
    holds its actors (`ChannelLoop::runs`, `context_of`, `commands_of`), and what enters is decided
    at its
    door. Whether an agent asked is answering
    already is the agent's own to tell; nobody guards it.
*   **What actors send** the channel takes from one queue they share, of 100 places
    (`ChannelLoop::run`): an actor that finds it full waits. Taking an envelope, the channel takes
    what is queued behind it as well and handles them one after the other - the pieces of a partial
    message one sender sent meanwhile as one (`Envelope::absorb`, issue 626), so that what a model
    streams faster than the channel handles it is admitted, routed and delivered once, not chunk by
    chunk. Each sender's envelopes keep their order; a piece moves ahead of what another sent before
    it, which it does not depend on.
*   **An actor's inbox** (`channel::inbox`, issue 223) is a bounded queue of the envelopes the
    channel delivers live, and behind it the channel's history, which it reads from wherever the
    queue fell short. The channel opens it as the actor starts, at where the actor stands in the
    history (`Heard`): its stored mark after a restart, where the history it may read begins as it
    joins, the end for an actor that keeps nothing. Opened before the end, or once its queue is
    full, the inbox is *behind*: a recorded envelope is dropped - the history has it - and read from
    the history once the queue is empty, as the actor, from where it stands, until nothing more is
    to read; then the queue takes over again. An overflow, a restart and a join are one case. What
    is not recorded is transient and may be lost while the inbox is behind
    (`ActorEvent::is_transient`) - streamed chunks, where an actor stands, the start of what ends
    recorded -, except the answers to questions, which the history never holds (issue 165) and the
    inbox queues regardless. An envelope carries no security context, live or read from the
    history: the channel builds the sender's as it knows it when it admits the envelope (issue 516,
    see [PERMISSION-CHECKS.md](PERMISSION-CHECKS.md)), and an actor reads back from the history the
    event as it was recorded, with its initiator. A command asked of an agent is admitted again as
    it is read back, with the issuer's rights as they are then: one not admitted is left out, and
    nobody is told - the issuer was answered when it entered, and what is read back enters nothing.
    The
    actor's half (`EventReceiver`) takes from one sequence, queue then history, nothing twice: it
    can wait for the next envelope of a kind, taking it ahead of the others, which stay where they
    are - as an agent waiting for approvals does -, or give a copy of one without taking it, which
    stays where it is with everything behind it (`Pick::Peek`, issue 690) - as an agent waiting
    for answers does with a message that declines them -, and says where the actor stands (`heard`),
    which an agent stores with what it took in. Both kinds of agent take an envelope together with
    everything there behind it: every message heard is taken in, in order, and only the last
    request is answered, once (see [AGENT-TURN.md](AGENT-TURN.md#the-cognitive-cycle)). During a
    turn, an agent whose personality hears then takes what it may hear only up to the first
    envelope that has to wait, which stays where it is with everything behind it (see
    [AGENT-TURN.md](AGENT-TURN.md#hearing-during-a-turn)).
*   **Which actor runs an agent** is its personality's `kind`: `internal` - the default - an
    `AgentActor`; `external` an `ExternalAgentActor`, for an agent that runs elsewhere and is
    reached through the personality's one `ExternalAgent` component. What builds the actor of each
    kind, which facets its components are asked for and on which defaults, is registered with the
    kernel (`AgentKinds`, `LibraryBuilder::register_agent_kind`, issue 370) - each by the library of
    its kind (`InternalAgentLibrary`, `ExternalAgentLibrary`), beside what every agent is given
    (`AgentBodyLibrary`); essential ones. The channel builds an agent's actor through the
    `AgentBuilder`, which the kernel makes of them as it is built, once its `ComponentBuilder` and
    services exist, and names no actor of an agent itself, reading the personality as the agent may
    read it; a kind the program registered nothing for is refused
    (`ChannelError::UnknownAgentKind`). The agent is `ActorId::Agent` either way, and nothing else -
    the participants, the REST API, the moderator - tells the two apart.
*   **What both kinds of agent are in a channel** is their `AgentBody` (issue 355): the agent, its
    runtime - which builds in whose name it acts there at every call (issue 516) -, its
    `AgentChannel` - its state there and the rules it is kept by -, its context provider, and its
    intake (`Intake`): how it takes in what it hears, by the threads it follows (`Threads`). Each
    moves as a machine of its own on one shell (`shell::run`, issue 667) - an agent run here as an
    `AgentMachine`, an external agent as an `ExternalMachine` -, which keeps what it works on,
    where it stands derived from that, and takes what it is asked as signals of its control
    (`AgentControl`). The two actors differ in their mind: a model run here with its tools, or the
    remote agent, whose every answer is a turn of its own, ended by `cancel`, `stop` and `end` as
    an agent's turn is - one whose answer is deferred goes on in its task, which a cancel reaches as
    well (issue 591). Both tell where they stand the same way, after what a move did.
*   **`ActorId`** identifies an actor: a `User`, an `Agent` or an `Approver`, or `System` - the
    kernel itself, set only deliberately.
*   **`Envelope`** is the unit of communication: a timestamp, an `EventContext` and the `ActorEvent`
    itself. The `EventContext` says where it happens and in which chain - its span, its depth, its
    hops between agents and the chain's initiator (issue 432), which what reads the chain goes by.
    It carries no `SecurityContext`: in whose name it is checked the channel builds itself as it
    admits it, from the sender it names - the sender's context as the channel knows it then, with
    the initiator the event names (issue 516, see
    [SECURITY.md](SECURITY.md#acts-that-check-themselves)) -, so a client is shown an envelope
    as it is. Every envelope the kernel sends is built through `Answering` (issue 352): the context
    of a request continued in the actor's name (`to`) - an agent's, an external agent's, the
    approver's -, an actor's own (`own`) - a user's -, or, for what the channel says itself, its
    place in someone's name (`in_channel`): a removal in the name of who removed, a rejection in its
    own. Whose name an envelope carries is what the `OriginEventSender` checks, so it is decided in
    one place. Every envelope is an event of its own, with an `event_id` of its own, even where many
    are sent in the same context - the events of a turn share its span and what it answers
    (`correlation_id`), not their id. Two kinds of id tie them together: an `EventId` names one
    event, and the event it answers by its `correlation_id`; a `SpanId` names what one initial
    event caused - a user's action above all.

### External agents

An external agent has no turn and no tools here, so it carries out no operation a person invokes
(issue 645): a line naming it is refused, saying so. It hears what others say and takes it in as an
agent does: what it hears through its perceive processors into its transcript. When it is asked to
respond - once for all it took in together, in the context of the last request - it gives its
remote agent:

*   **the prompt parts** its `ContextProvider` assembles, as an agent's does for a turn - by default
    each part on its own, in the order of the configuration. The remote agent keeps its
    conversation, so a part is given only when it is not what was given last of it; after a restart
    only what changed is given, and to a new remote conversation all of it again. A component whose
    part it was given and that has none now gives its withdrawal in its place, if it words one
    (`PromptProvider::withdrawn`): what the remote agent keeps would hold otherwise. A2A has no
    system message: the parts are text of the user's message;
*   **then its transcript**, each message marked with its sender as its profile says, which then
    starts anew: what the remote agent has not heard yet is what is given next, what a failed send
    did not give is given with the next one, and a restart gives nothing twice.

It publishes what comes back: pieces as partial messages, the answer as the end of the answer, a
task the remote agent failed as given up. A question back from the remote agent is its answer; the
next request continues that task, which is then done as that request's work. A cancel cancels the
remote task and publishes what came so far - unless it came from lowering the channel, which gives
the answer up; leaving the channel cancels every open task and publishes nothing of what came, the
turn of each working one given up (issue 659), while a stop keeps them, to be followed again. Each
request is a piece of work, as a turn is: bound by the channel's classification as it begins, and
classified as what it has seen - all that was given and what the remote agent declares to bring in.

**An external agent speaks on its own** when a task outlives the request it was given for: the
answer broke off before the task ended, or the channel was restarted meanwhile - a task is stored as
soon as the remote agent took it on. An answer that broke off is not cut off but **deferred**: the
request's turn ends without it, marked so (`deferred` of `TurnFinished`, issue 591), and what came
so far is said once, with the rest, when the task ends. That end of the task ends the request's turn
once more - or for the first time, where the channel stopped while it answered -, with nothing said
if nothing came, so that whoever waits for its answer is not left waiting. The actor follows every
task left working beside the channel's events. An open task is the external agent's counterpart of a
turn: it keeps the work of the request that began it, and is followed, cancelled and told of in it -
as asked by whoever asked, with its owner's rights, and in the context of the answer to that
request. One whose channel was lowered since it began is given up, and every one as the agent starts
again in another membership than they began in - let go and taken in again while it did not run
(issue 659). A cancel
reaches it between requests too, as it reaches a request under way (issue 591): the remote task is
cancelled, and what came of it so far is said as the end of the request's turn - or, from lowering
the channel, given up. What a task says wakes nobody and does not end a thread's being quiet; only
an agent it mentions is woken, to answer it. Only the end of a task is said: a failed task keeps
nothing of what came before, and a stream that breaks before the task ends says nothing - the task
stays open and is followed again, as is one that could not be followed, after a pause that doubles
with each try in a row, from a second up to five minutes (issue 591). A task its remote agent does
not know (`ExternalAgentError::UnknownTask`) is given up as failed. While it answers a request, what
its other tasks send waits.

**How it moves.** An external agent moves by a machine of its own on the shell every agent's
machine has (`ExternalMachine`, issue 667, see [AGENT-TURN.md](AGENT-TURN.md#the-cognitive-cycle)):
what reaches its remote agent - gathering the prompt parts, sending, following a task, cancelling
one - is an effect, and what an effect brings a move of its own. A cancel, a stop or leaving while
the prompt parts are gathered sends nothing; a send under way is broken off only once the remote
agent has the message, so that what it was given is kept as given. Of a cancel and a stop of an
answer, the first decides, as for an agent run here. The remote agent is asked to
cancel a task after what the move that gave the task up told, except where the order is held: the
task of an answer under way, cancelled - by a cancel or as the channel is lowered - before it is
decided how the answer ends, and a task that asked back before its channel was lowered, cancelled
before the next request is sent.

What an external agent heard and said is kept in its `AgentChannelState` as every agent's, with
what ties it to the remote side (see [STORAGE.md](STORAGE.md)).

## The channel and actor runtime

A `ChannelLoop` is built with a `ChannelRuntime` alone, not with the `Kernel` itself nor
with its `Channel`. Its session makes it (`SessionLoop::channel_runtime`), and it carries what
everything in the channel shares:

*   the process-wide services the channel is built with and works by, each by an accessor of its
    own, and never the `Kernel` itself, so that what a channel can reach is what its runtime offers
    (issue 360);
*   the user commands of the session, built once per session;
*   the session: its controller, which guards the agents' tool calls with the session's rules, and
    its loop, by which the channel reaches its session and the other channels in it (issue 361) -
    a `Weak`, since the session owns its channels, and for the channel alone: the actors are not
    handed it (issue 123);
*   the channel's controller, made by the session with the runtime (issue 374): what
    `build_channel` builds the channel from and holds, and what its actors read the channel
    by, so that the loop and its actors cannot hold two different channels;
*   a handle to the channel's loop - a `Weak`: the channel owns its actors, and a strong reference
    back would keep a stopped channel alive.

A session exists before its channels: `SessionLoop::new` makes it, and then builds each channel as
one created later is built (`add_channel`), so that a channel has its session from the start.

The `ChannelRuntime` is the only source of `ParticipantRuntime`s, so every actor belongs to exactly
one channel. A `ParticipantRuntime` is made for one participant and hands out only what concerns it:
the context it acts in, built at every call from what the channel resolved of the participant (issue
516); the controllers of its session and its channel, which the actor reads them by and which guard
its agent's tool calls, held so that they do not lapse while a turn ends (issue 374); its own event
subscription, for its channel and nothing else; the attributes of an agent that asks something of
it, as stored; and the access policy and the managers the kernel's actors use - the outbox of a
user's actor, the attachments a user names, the session's commands. It hands the `Kernel` it is made
from to nobody but the runtime of its agent, in the kernel: what an actor may reach is read from its
runtime alone (issue 359). It is the actor's interface to its channel, not a way to its
`ChannelLoop`: the loop's public API is the frontends', and acts in a user's name too. The loop is
reached through it only by the user's and the approver's actors, by the views and by the runtime of
an agent, all in the kernel (`pub(crate)`, see
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#running-objects-and-their-entities)).

The actor of an agent is on the agent side, and is given less (issue 516): its kind's factory
(`AgentKinds::register`) is handed an `Arc<dyn ActorRuntime>`, which the kernel's `AgentRuntime`
serves, and the agent's components, which the kernel built before the actor, in the agent's name,
for its kind's facets and on its kind's defaults (`AgentBuilder::build`). Building is done and over
before the actor runs: neither the actor nor its runtime holds what builds an agent's components;
the `AgentBuilder` does, which the channel asks for each new actor. The runtime is what the actor
runs with; it builds no component. It holds the agent's participant runtime and the controllers of
the agent and of its personality, and answers what only an agent asks itself: who the agent and its
personality are as they are now (`agent`, `personality`), the ids of its session and its channel,
the threads it takes part in and where each hangs (`threads`, `origin_of`, issues 557, 602) and the
channel's classification; its state in the channel and its transcript; the attachments of its
messages; and each piece of its work, bound once (`work`, issue 644), or work in its own name where
it has none in hand (`own_work`). A piece of work is a `WorkRuntime`, which the kernel's `AgentWork`
serves: its session and its channel to read, as readers at the classification of the work
(`session`, `channel`), from which the session's other channels are read as the confidentiality
rules allow (see [MEMORY.md](MEMORY.md#reading-other-channels)); what the kernel decides of the
work; the extensions bound to it; and what a turn staged for a system service, handed to the writer
that commits it (`commit_staged`, issue 518). No controller, no registry and no store leaves either.
An operation of an agent that a line could not tell from a command of its session is left out
wherever the agent's operations are offered to persons, and the kernel warns of it as it builds the
actor (`told_apart`, issues 37, 645).

Components from other crates are handed neither the `ChannelLoop` nor the `SessionLoop`, nor their
actor's runtime, only what their `ComponentContext` holds; see [COMPONENTS.md](COMPONENTS.md).

## Moderators

A moderator decides whom an event goes to, who is asked to respond and what it tells of its own -
and never what anyone is told of an event (issue 418). It is a component of the channel: a channel
has components, from its template or the request, which the channel builds as an agent builds its
own - in the name of the channel's owner. `Moderator` and `ResponderPolicy` are facets of which a
channel has exactly one, each with a default (see
[COMPONENTS.md](COMPONENTS.md#facets-of-which-there-is-exactly-one)):

```yaml
channels:
- name: main
  components:
  - id: responders
    kind: mentions_only_policy
```

They are built for each thread of the channel (issue 557): each thread has a moderator of its own,
so that what a moderator keeps - the messages heard, a policy's turns, the hops it counts - is its
thread's, and an event is routed by the moderator of the thread it happens in.

Every channel delivers by one rule, the channel's and not a moderator's (`Envelope::recipients`),
which for what the history records is the rule its entry is read by: the history records the
envelope, with whom it went to as this rule resolved it (`Recorded`, issue 650).
It names the participants by how they take in the channel (`Takes`): the *watchers*, given the
whole channel - a user's frontend -, and the *hearers*, given their threads - an agent:

*   every message said goes, as it was said, to every other participant: to the watchers always, to
    the hearers if there is something to hear in it - its words, or the calls a person made in it
    (issue 587) -, each hearer takes it in itself;
*   a change of a message, and who joined or left, go to every watcher and hearer, who left to them
    as well (issue 602), and who joined or left to the approvers too (issue 603);
*   how an answer comes about - its start, partial messages, the steps of a plan (internal messages)
    and where they begin and end -, where an agent stands, how a turn ended and what an agent does
    of its own accord go to the watchers, not to the hearers;
*   approvals, questions and requests go to whom they concern: a request of an agent's operation to
    the agent it names, which answers it as a call; an approval through the approvers - their
    request to every watcher, or to the one person it names (issue 603); questions to the persons
    asked;
*   nothing goes back to its sender, but what the channel announces in their name;
*   what goes to every hearer goes to those of the thread it happens in, and to every hearer if it
    happens in the whole channel (see [Its threads](#its-threads)); a watcher is given it wherever
    it happens.

The moderator is given an event as published (`Envelope::published`, see
[CONFIDENTIALITY.md](CONFIDENTIALITY.md#redaction)), and decides on that alone. Each recipient is
given it as a reader of the history is (`Reader::given`, issue 651) - everybody as published, but a
message carrying a person's call that person with their call whole, a message of an agent's with
parts only its owner sees the users who may read the agent's context with those parts, one who is
both with both - each in place of the message as published, and also where nothing of it is
published, without a moderator, where the rule sends it, and recorded so
(`ChannelLoop::route_event`, issues 628, 630, 645, 651; see
[CONFIDENTIALITY.md](CONFIDENTIALITY.md#redaction)).

A moderator answers each event with a `Routing`: whether it goes where the rule sends it or to some
participants alone, whom to ask to respond, and which of its own notices to tell whom - of a fixed
few (`Notice`): a chain cut off, that it could not be decided who responds, and whom a message
mentioned by name but its thread did not draw in (issue 602). The channel builds
every envelope from it: the event as it entered, a request to respond in the event's context, a
notice in the system's name. So a moderator cannot change what anyone is told, nor speak in
anybody's name.

A moderator routes what an actor sends into the channel and the channel admitted, and nothing else
(issue 658). What the channel says itself, which no actor may send (`SentBy::Channel`), is delivered
without a moderator: its announcements of a change of who takes part or of a thread, which the
channel's state records with the change they announce (`ChannelStateController`), and its
rejections, to the sender alone, go where the rule sends them; what a routing gave rise to, the
requests to respond and the notices, goes to whom it named, recorded so, and no moderator is asked
of it again. So what is delivered without a moderator is delivered as a reader of the history is
given it, and what a moderator decided is recorded as what it gave rise to. The channel's door
alone makes what a moderator is asked of (`Admitted`, in a module of its own), so that nothing else
reaches one.

The built-in moderator, `policy_moderator` (the default), lets every event go where the rule sends
it, and decides:

*   whom to ask to respond, when an answer is complete: for a message said outside of any turn as it
    is said, for the messages of a turn at its end. The decision follows from the messages - whether
    a turn is theirs - never from the kind of their sender. A message that says nothing in words or
    attachments asks nobody (`Message::says_something`): a person's call alone - a command they ran
    in the workspace (issue 587) - is taken in with what is said next, as a command in a shell is;
*   everyone taking part whom a message `@`-mentions is asked to respond, an agent and a user alike
    (issue 649) - an approver never -, and no other agent: a message that mentions anyone is
    addressed to them, so one to people alone asks them and no agent (`mentions_replace_policy:
    anyone`, the default, issue 437). With `agents`, only a mention of an agent replaces the policy,
    and a message to people alone asks them beside whom the policy chooses. A mention of a sender of
    the message counts for nothing, and so does one in a message nobody hears, by the rule every
    agent hears by (`Message::is_heard`). A user mentioned is asked whatever else is decided -
    beside the agents the policy chooses or could have chosen, beyond the limits below and in a
    quiet thread (see [Cancelling](#cancelling)) -: a request to a user starts nothing, but shows
    them that they are asked;
*   a chain between agents ends at a limit (see below);
*   whoever said a message heard is told whom it mentions by name but who takes no part in its
    thread - whom the channel could not draw in (`NotDrawnIn`, issue 602, see [Its
    threads](#its-threads)).

Whom it asks when a message mentions nobody whose mention replaces it is the channel's
`ResponderPolicy`, which is told the
event to answer, the conversation and which agents - those taking part that answer in turns of
their own (`Actor::turns`) - could answer, as an `ActorDescription` each:
what of an actor is public to everyone in its channel, its id, name and introduction
(`Actor::describe`), and nothing a policy from another crate could act on. The conversation ends
with what the event said - the message, or the messages of a turn -; before it come the last
messages heard, as many as the moderator's `context_messages` (default 10), as they stand after
every change, each naming its sender (issue 414). The moderator keeps them itself, from what it
routes: a message of a turn once the turn ended, so that a long turn does not push out what was said
before it, and nothing of a turn given up. After a restart it starts empty. A new way of choosing
who answers is a new policy:

| Policy | Who responds to a message without a mention |
|---|---|
| `broadcast_policy` | every agent |
| `round_robin_policy` (default) | the agents take turns, in the order of their ids; a mention does not take a turn |
| `random_policy` | one agent, chosen at random |
| `mentions_only_policy` | nobody: agents respond only when someone mentions them |
| `user_driven_policy` | every agent if a user wrote, nobody if an agent did |
| `decision_policy` | whom a decision model chooses by what was said (see below) |

Under the first three, an agent's answer makes other agents answer too: the agents can discuss with
each other. Under `user_driven_policy` the agents answer when a person writes and are quiet in
between: an agent's message is still delivered to the other agents, but starts no turn. Loops come
from asking to respond, not from delivering.

A policy that could not choose says so (`Undecided`, issue 441) - of those above, only
`decision_policy` can -, and the moderator asks whom its `on_undecided` says: no agent (`none`, the
default), so that a policy that is slow or failing leaves the agents quiet rather than makes every
one of them answer, or every agent the policy could have chosen (`all`), so that nothing said is
left unanswered. When no agent is asked, it tells the watchers so (`ResponderUndecided`, in the
system's name), recorded to them, after a user's message and an agent's alike: the agents are silent
because nobody could be chosen, and a mention asks someone. Why the policy could not choose is
logged, and told to nobody.

A `Routing` also says why it asks each it asks, once and for one reason (`RequestReason`, issue
439): `mentioned` - by their handle or `@all` -, `nudged` by someone (see
[Nudging someone](#nudging-someone)), `given` something to read (see
[Delegating into a thread](#delegating-into-a-thread)), `chosen` by the policy, or `undecided`,
asked under `on_undecided: all` because the policy could not choose (issue 441). The channel asks by
one request to respond for each reason, to all asked for it; the request carries its reason, and
the history records it with the request. An agent whose personality has the component
`request_reason` is told, when only chosen, that it may stay silent (see
[AGENT-TURN.md](AGENT-TURN.md#why-the-agent-was-asked)): what a policy chooses is a guess whether
the agent has anything to add. Asked as undecided, it is told nothing, so that what was said is
answered as `all` intends.

### Choosing by what was said

`decision_policy`, of the plugin `caelumora-decision` (issue 403), asks a decision model which of
the agents should respond: a model that answers typed questions about a text with probabilities
(see [LLM-MODELS.md](LLM-MODELS.md#decision-models)), one of those the platform offers (see
[CONFIGURATION.md](CONFIGURATION.md#decision-models)), asked in the name of the channel's owner. It
is given the conversation and the candidates as they are introduced. Each message goes to the
model as a model is given one of another participant (see
[AGENT-TURN.md](AGENT-TURN.md#who-said-what)), its sender marked as `sender_format` and
`sender_style` say - by default `@handle: ...`, the name its options have, without when it was
written, which whom to ask does not depend on; what was said before is
left out beyond about 4,096 tokens, the oldest first. Up to 25 candidates it asks one
`choice` over their handles and "nobody": the most probable is asked to respond - nobody, if that is
most probable - and every other at or above `threshold` besides, at most `max_responders`. Beyond 25
it asks whether each should respond, up to 64, and asks those at or above `threshold`.

The channel waits for the decision before it routes anything else, so it is bounded by the timeout
of the model's endpoint, 5 s unless written. What keeps the model from choosing - a timeout, an
error, an answer naming no option, more than 64 candidates - leaves the policy undecided, without
anything that was said, and the moderator asks whom its `on_undecided` says (see above).

What was said leaves the system where the model's server lies outside it. The policy sends a message
only if it may reach the model - it may flow to the `destination` the model is configured with. What
was said before is left out if it may not; if what is to be answered may not, it is undecided as on
failure.

| Parameter | Meaning | Default |
|---|---|---|
| `name` | The decision model of `plugins.model.decision` | the one there is - needed where there are several |
| `threshold` | How probable it must be that a candidate fits | `0.3` |
| `max_responders` | How many are asked at most | `1` |
| `sender_format` | How the model is told who said what: `none`, `prefix` or `xml` | `prefix` |
| `sender_style` | By which name a sender is marked: `handle` or `name` | `handle` |
| `prompt_texts` | Which variant of its questions the model is asked (see [CONFIGURATION.md](CONFIGURATION.md#the-texts-given-to-models)) | the default |

What the channel delivers is what its rule and the moderator's `Routing` say, and nothing else; it
has no broadcast of its own. Nothing goes back to the actor that sent an event but why it was
rejected or refused: an agent takes its own messages into its transcript itself, and a user's actor
shows what its user says itself.

### Chains between agents

An agent's message that makes other agents respond - because it mentions them, or because the policy
chooses them - is a *hop* of a chain between agents. Whose message counts so is the actor's to tell:
one that answers in turns of its own (`Actor::turns`), as the channel knows it from the actor's
task, also while it leaves. The hops since the last message of one without turns - a user's - are
counted with the envelope (`EventContext::agent_hops`); an agent's answer carries the count of the
request it answers. Once a request would exceed the moderator's `max_agent_hops` (default 3), it
asks no agent - nor its policy, so a rotation is left as it is. The message is still delivered, and
the moderator says that the chain was cut off (`ChainCutOff`, in the system's name), to the watchers
and to the agents involved - the sender and those it mentioned -, recorded to them (issue 417). A
user it mentions is asked all the same, by a request that counts no hop: a user's answer starts a
new chain.
Since it is sent in another name, the channel delivers it to the sender too. With `max_agent_hops:
0`, agents answer only users. An agent's nudge is a hop as its message is, and cut off alike, but
without a `ChainCutOff`: it carries no message to tell of (see [Nudging someone](#nudging-someone)).

A user's message starts a new chain. What an external agent says unasked when a long task ends
continues the context of its answer to the request that began the task, so it is as many hops away
as that answer was.

Routing is bounded by the moderator alone; the channel asks it about every event an actor sends and
the channel admits (issue 422), and what the channel says itself asks nobody. Only an ask makes
anyone respond to what was delivered - a turn speaks on in the context of the request it answers, an
approval or a question is answered once -, so a moderator that bounds its asks bounds every chain.
Beneath the hops, the `policy_moderator` asks no agent to respond to an event as deep in its span as
`max_span_depth` (`EventContext::span_depth`, default 100): a net against routing that goes on
without end, not a rule for users - a user it mentions is asked, as beyond the hops. What was said
is delivered all the same, and nothing is told but whom it mentioned by name and its thread did not
draw in. A moderator of a plugin bounds its asks
itself.

The REST API returns each channel's `moderator` and `responder_policy`, and the web UI explains the
policy to the user (see [WEB-UI.md](WEB-UI.md)).

### `@`-Mentions

A user can address participants directly with `@handle` (e.g. `@sassy` for "Sassy"). A handle is the
participant's name transliterated to ASCII and lowercased, other characters collapsed into `-`
(`caelumora_domain::mention`): "Zoë" is `@zoe`, and `@Zoë` addresses her too. Unknown handles stay
plain text, and text in backticks is ignored.

`@all` and its synonym `@channel` address everyone at once: every user and agent taking part in the
thread the message is said in, those whose name yields no handle included - in a sub-agent's
thread, not the users of the line -, but whoever says it, whom it asks nothing of (issue 594); by
name, a sender addresses themselves as anyone. They are group handles (`GROUP_HANDLES`), not names:
a participant whose handle is `all` or `channel` is among those they address, but cannot be
mentioned alone by it, and the channel warns of the handle as of one shared by several.

The channel resolves mentions once, as a message enters it, and stores the resolved ids with the
message (`Message::resolve_mentions`) in two lists (issue 602): whom it mentions by name
(`mentions`), and everyone it addresses (`addressees`) - those, and everyone a group handle
addressed, who takes part in the message's thread at that moment for `@all`
(`ChannelLoop::taking_part_in`): of a modification, which happens in the whole channel, who takes
part in the thread the message was said in as it is modified - nobody in a thread closed since,
whoever came in since included -, as its names are resolved anew then. A mention by name reaches its
participant wherever they take part, and draws them into the thread (see [Its
threads](#its-threads)); whom a message addresses is whom the moderator asks and whom it mentions as
the frontends show it. Nothing downstream parses the text again, so a later rename, or a participant
who joins later, cannot change whom a past message addressed. It resolves them by the handles of its
participants whose actors run, as they are named now (`ChannelLoop::mentions`), built anew as one
joins or leaves, and as one is renamed: the session follows the announcements of its participants'
renames and tells its channels the new name - and after it lost events, has them build the handles
anew from their actors. A channel takes the new name from the announcement, not from the actor: a
rename made elsewhere reaches the controller the actor reads in a task of its own, perhaps later
(issue 585). Only to show a message do the frontends parse its text again: they highlight the
handles in it that address someone it mentions, by the participants taking part as it is shown - the
terminal by the channel's own directory (`ChannelLoop::mentions`,
`MentionDirectory::mentioned_spans`), the web UI by its participant list ([WEB-UI.md](WEB-UI.md)).
The handle of a participant who left, or the old one of a participant renamed, is no longer
highlighted, though the message still addresses them.

A mention changes who is asked to respond, not who receives the message: every participant still
gets it, but every moderator asks exactly the mentioned agents instead of applying its own policy -
no agent, for a message that mentions only people, unless the `policy_moderator` is configured with
`mentions_replace_policy: agents` (see [Moderators](#moderators)). A mentioned user is asked as a
mentioned agent is (issue 649), and the history records the request to them; the frontends tell
what concerns them by the mention itself (`Envelope::concerns`, see [Its threads](#its-threads)).
Mentioned agents that are asleep are woken first (see [Waking](#waking)).

Mentions written by agents are routed as well: an agent can hand a question to another
(`@researcher, can you look this up?`). The limit on chains between agents keeps two agents from
addressing each other indefinitely; an agent that mentions itself or an author of the message is not
asked. Since every mention of an agent asks it, agents are told when to write a handle and when a
name - a handle only for an answer or an action needed from that participant now, never in a
greeting, thanks or praise -, in the roster and again before every turn's input (issue 442, see
[AGENT-TURN.md](AGENT-TURN.md#when-to-mention)): models take a handle for a form of address, and
agents that greet each other with `@` keep asking the next one to answer.
An `@all` asks everyone taking part but the author, the users as the agents, whoever wrote it, and
needs no permission of its own: it
asks nothing that mentioning each participant would not. What it fans out to is bounded by the same
limit, as under `broadcast_policy`. An agent's question to `@all` (`ask_user`) is put to every user
of the channel, in whichever thread it is asked, as it is answered from any
(`MentionDirectory::lookup`).
