# The Agent Turn

How an agent answers: the cycle its `AgentActor` runs, the `TurnUnderWay` it works on, how a turn
survives a crash, and how it can be told afterwards what the model saw. What an agent remembers
beyond a turn - notes, private notes, memory - is described in [MEMORY.md](MEMORY.md); the
components that take part in a turn in [COMPONENTS.md](COMPONENTS.md); tools in
[TOOLS.md](TOOLS.md), approvals in [APPROVALS.md](APPROVALS.md). Every state of the cycle and every
transition between them is drawn in [AGENT-STATES.md](AGENT-STATES.md).

## The cognitive cycle

An agent run here moves as a state machine (`AgentMachine`, issue 667). Of its own it keeps what it
works on (`Doing`): nothing, a turn - from its beginning to its end, or until it waits for a
person -, with how far its step is (`TurnAt`: being prepared, a step running, the calls of its
tool step that run, between its steps). Where the agent stands (`ActorState`) is derived from that
and the agent's state, never kept (`Doing::standing`): `Sleeping` while it sleeps - kept in its
state (`AgentChannelState::asleep`) -, whatever it works on; else the step of the turn it works on
(`TurnState::standing`), `WaitingForUser` while a turn of it waits, or `Idle`. Two states wait
between turns, four belong to a turn.

The machine decides, a move at a time, and none of its moves awaits anything: a move changes the
agent's state, gathers what it tells and does (`Moving`) and hands its shell what it leaves to do
(`Moved`): what a turn staged, whether to store, what to tell - which the shell, and it alone,
carries out in this order: commit, store, tell -, the steps it starts and breaks off, and what comes
next (`Next`, exactly one): the next move, waiting for a step's end, taking in what was said while
the turn worked or what the inbox holds already, or waiting for what reaches the agent. The shell
(`shell::run`) is generic over its machine (`Machine`) and the actor that runs its effects
(`Effects`): it runs the effects a machine starts, several at once, each bringing back what it
brings, broken off one by one; an agent's effects are its steps (`Step`: preparing a new turn, a
model call, an activity, a tool's call, making a person's call), each bringing its end (`StepEnd`).
What takes long or reaches out the shell does, and gives back to the machine what it brought or what
it took in (`Input`). Whoever reacts to what the agent tells so reads the state as the move left it.
A step changes nothing of the turn: it reads the turn and brings what it produced. Nothing of the
agent's state is lent to it: what it reads the move that starts it copies - a model call its request
(`ModelRequest`) and the turn (`TurnSnapshot`), a tool's call the turn as it stood when the call
started, without the transcript; preparing a turn, an activity and a call that writes the
transcript, which work on the whole branch, a copy of the agent's state. What could not be told
costs the turn under way, which is given up; between turns it is logged only. An agent runs one step
of its turn at a time, but the calls of a tool step at once where they do not conflict (below). A
turn that fails while calls of it run - what a move told could not be told, a step failed - breaks
the others off and is given up once the last has ended, so that no end of a call comes after the
turn is gone; a call it started whose start could not be told never ran, and is answered as not
executed. An external agent's machine (`ExternalMachine`) runs on the same shell (see
[CHANNELS.md](CHANNELS.md#external-agents)).

**Signals.** What `Actor::stop` and `end` and the control methods of its turns (`Turns`) - `cancel`,
`retry_turn`, `interrupt_tool_call`, `wakeup` - ask past the channel's events they leave in the
agent's control (`AgentControl`, issue 667) as a `Signal`, and return at once. They answer from what
the machine published after its last move (`Published`, derived whole from its state), with the
signals not taken yet: a cancel whether a turn under way is still to end, a retry whether the turn
is under way and its answer not done, an interrupt whether the call runs or is still to run and was
not interrupted already; `Turns::state` tells an agent awake as soon as a wakeup is left, for the
moderator deciding right after whom to ask. The answer is true of the agent as it stood after that
move: a signal that comes while a move ends the turn finds it over - a retry is then refused as
`Ended`. The shell takes the signals first, before what comes next and before what it takes in, also
while a step runs, and the machine decides each on its state (`AgentMachine::on_signal`): a cancel
or a retry decides how the turn ends - the first decision stands (`Ending::Cancelled`,
`Ending::Retried`) -, and the next move that comes to the turn once no step of it runs carries that
out; a stop or leaving ends the run; a call interrupted alone is broken off if it runs, or answered
at once if it is still to run. A step a signal ends the shell breaks off, telling it how
(`Interruption`: the turn's end, the channel stopping, a user).

### Between turns

`Idle` and `Sleeping` wait for the next event, and take it in together with everything there
behind it in the inbox - queued, or in the history behind the queue -, in order, and write where
the agent stands into its state with it (`Intake::take_in`, issue 223), each on the branch of
its thread (see [The transcript as a tree](#the-transcript-as-a-tree)):

*   **Perceive.** A complete message of another participant - all that was offered to it, live or
    read from the history, which records it as gone to it (issue 417) - is heard as the sender's
    words (`Message::as_heard`): a message with text or attachments, or with calls or results that
    are heard - a public act, as their operation declares it (`ToolCall::heard`, issue 652), a
    person's own call among them (issue 587) -, with those calls and results alone, in the role
    it was said in; the others are the sender's work, which its answer tells of. Which role the
    model is given it in is the `ContextResolver`'s (see
    [Who said what](#who-said-what)). Nothing of a message that
    says nothing and carries nothing heard - a tool message of the sender's work, an empty one -,
    nor of a step of a plan. That is offered to the agent's `PerceiveInProcessor`s,
    which may drop, change or add messages; what passes is appended to the transcript. A failing
    stage is logged; what was heard stays in the channel's history and is not offered again.
    Perceiving begins no turn and asks nothing of the policy. An external agent perceives by the
    same rule.
*   **Take note.** That someone joined or left the channel (`ParticipantJoined`, `ParticipantLeft`,
    issue 408) is recorded into the transcript (`AgentChannel::note_announced`), where it
    happened among what was heard - also what
    happened while the agent was not there, as its inbox reads it from the history. It begins no
    turn: the next one is told of it. One who left while a turn waits for a person is the exception
    (issue 482, `WaitingForUser` below).
*   **Begin.** The last request to respond among what was taken in begins one turn; the earlier
    ones are dropped. The one turn answers the conversation as it stands, having heard every
    message, and acts in the context of the last request - with the authority of the last who
    asked, never of someone who did not -, for the strongest reason among them (issue 439): a
    mention among them is a reason to answer, though the last request was only a choice of the
    policy. An agent that falls behind thus answers once when it is
    free again, not once per request that waited. A sleeping agent ignores the request; only
    `wakeup` ends the sleep. Whether it sleeps is read once everything is taken in, since the
    channel wakes an agent before it delivers the message that asks it.
*   **Answered by the turn that ended.** A request to respond that is the very next event as a
    turn ends as it should - nothing unheard ahead of it, in the turn's own authority - is
    answered by that turn and dropped (`Intake::drop_answered`, issue 567): the conversation
    stands as the turn answered it, as a request heard during the turn is answered by it. Whether
    an agent is answering already is so its own to tell; nobody who asks it checks. A request
    behind something unheard, or in another's authority, begins a turn of its own. An external
    agent drops one so as its answer is published.
*   **Answer again.** Of the requests to answer again in the batch, the one for the turn the agent
    gave up for it is accepted. Otherwise only the last is judged: if its message is the agent's
    last answer, that answer is taken back with the rest of its turn and a turn begins on the
    transcript as it stands; every other request is refused (see
    [CHANNELS.md](CHANNELS.md#answering-again)).

### In a turn

*   **`Planning`** calls the model with the context and the agent's tools and streams the answer -
    through its `LanguageModelClient` - for a model the platform offers, a client the plugin
    `caelumora-model` builds for the agent alone, which makes every call in the agent's name, for
    the work's initiator (issue 520). With tool calls it registers them for approval where their
    tool requires it and goes to `ExecutingTools`; otherwise its end is decided (below). A turn
    makes at most `MAX_MODEL_CALLS` model calls, counted across a restart, and each step of its
    plan and the plan's final answer as many again (issue 412); one that would make another is
    given up as `CallLimit` (issue 411), its users are told, and the agent may be asked to answer
    anew. The limit is a safety net against a model that does not come to an end; reaching it is
    no answer.
    Before the call it takes in what was said since the last one, as far as its personality hears
    during a turn (see [Hearing during a turn](#hearing-during-a-turn)). Before a call for which one
    of its activities is due, it carries that out instead, and is `Busy` while it runs - not at the
    limit, where the call would not be made. The call is counted, and stored so, before it is made;
    what the model answers is said, and stored, before it is told.
*   **`Busy`** does something of the agent's own accord, besides answering - the counterpart of a
    person's call, which it does when asked: an *activity*, which a component provides
    (`ActivityProvider`), such as compacting its context (see [Compaction](#compaction)). Before
    every call the actor asks its activities, in the order of its components, whether one is due,
    and carries out the first one due that it did not try since its last call - each at most once
    before a call (`Loop::tried`). `Busy` is no step a turn keeps, but where the agent
    stands while the activity runs (issue 688). It tells the users what it does
    (`ActivityStarted`) and what came of it (`ActivityFinished`), and returns to `Planning`, which
    asks for the next one due - stored before `ActivityFinished` is sent, so that whoever reacts to
    it reads the context as the activity left it. A cancel ends it as it ends a call; a failure
    ends the turn. The actor knows no activity by name: what one does and when it is due is its
    component's, and an activity is itself an operation of its component (issue 645, a `Tool`),
    which the agent invokes itself (`Invoker::Agent`), without arguments and past the tool
    executor - nobody is asked, no call is recorded -, and whose failure is told by its reason
    (`ActivityFailed`). It changes nothing itself (issue 667):
    it reads the view of its turn and the branch it works on (`Turn::branch`), and brings what came
    of it - the text of its value - and what replaces the start of its branch with its output
    (`ToolOutput::replace`), which the actor takes over once it is done
    (`TurnUnderWay::take_activity_output`).
*   **`ExecutingTools`** runs the calls that may run, several at once: what the model asks for in
    one answer may count on the order of their effects, so no call runs before an earlier one it
    conflicts with has ended - one that runs, is still to run, or waits for a person (issue 667).
    Two calls conflict where one writes what both name, as their tools say of them as they are
    admitted (`Tool::accesses`, see [TOOLS.md](TOOLS.md#running-tool-calls)); one of which nothing
    is known conflicts with every call, so that its tool's calls run in the order the model made
    them. What a call brings - its result, and what it changes of the turn: what it stages, gives
    to read and puts aside - is taken over once every earlier call that runs has ended: among the
    calls that ran at once in the order the model made them, not in the order they ended. It
    reflects the order as the calls really ran, so that across a call that started later it may
    depend on timing. Until then the call stands as running, and a restart meanwhile answers it as
    interrupted, as one cut off. Once every call of the step has finished, the tool message goes
    into the turn, its results in the order of the calls, and the agent returns to `Planning` -
    its end decided if a turn-end tool's call succeeded. Calls that wait for a person, with none
    that runs or may run, take it to `WaitingForUser`; while calls run, the agent takes in nothing
    but the signals, so that an approval or an answer for another call of the step is taken in
    once they have ended. A cancel or stop interrupts every call that runs, each answered as
    interrupted, and starts no further one.
*   **`WaitingForUser`** waits for an approval decided or timed out, or questions answered or
    declined - also by a message one asked says in the turn's thread naming them, peeked at, not
    taken, and heard as anything said where a turn waits (issue 690) -, and returns to
    `ExecutingTools`. It also takes whoever leaves (issue 482): no longer asked, and a call whose
    questions nobody asked is left to answer goes unanswered (see
    [APPROVALS.md](APPROVALS.md#questions)). Their leave is noted at once, ahead of what is
    queued before it and whatever the turn hears, after the step's results like what is given
    (below). The turn **waits** (issue 602): stored at this step in its thread, the agent works
    on it no more (`Doing::Nothing`) and goes on between turns - it answers in its other threads
    meanwhile, one turn at a time. What happens in the waiting turn's thread stays
    queued - what is said, a request, a command, its own leave of the thread - but what settles the
    turn, which is taken in as it comes, in a batch of its own (`Intake::settles`); a change of
    a message of the whole channel reaches the waiting branch after the step
    (`AgentChannel::record_change`). Settled so far that a call may run, or that every call
    has its result, the turn stands at `ExecutingTools` and runs again before the agent waits for
    anything else - once it is awake, if it sleeps; a cancel of its thread or a request to answer
    it again ends it from where it waits, and leaving the channel gives up every turn. What the
    agent tells of itself is where it stands as a whole (`Doing::standing`): `Sleeping` while it
    sleeps, else a turn's step while it works on one, else `WaitingForUser` while a turn waits,
    else `Idle`.

A turn's **end** is no step of its own (issue 667). Once it is decided (`Ending`) - by an answer
without calls, by a turn-end tool's call that succeeded, by a cancel or by a request to answer
again -, the next move ends the turn, at whatever step it stands; where the agent stands is not
told meanwhile. A turn whose answer is done is taken over: the kernel commits what it staged, the
state is stored, and then what the turn said last and its end are told; the agent lands as its
ending says, `Sleeping` after `stop` or `bye`, else `Idle`. A cancelled turn is taken over the same
way and the agent returns to `Idle`; a turn whose answer was asked for again is given up as
`Retried` instead (issue 235). Calls of the step still without a result are answered as not
executed, so that the transcript never holds a call without an answer.

An error in a turn ends the turn, not the agent: it is logged, the turn is given up as `Failed`
and the agent returns to `Idle` (see [CODING-GUIDELINES.md](CODING-GUIDELINES.md)).

### Hearing during a turn

How an agent hears between the steps of a turn, rather than once it has ended, is its
personality's `hears_during_turn` (`HearsDuringTurn`), with two settings:

*   **`from`** - whose messages: `none`, the default - nobody's -, `users` - the people's, not
    those of other agents -, or `all`.
*   **`others`** - what is said in another's authority than the turn's: `wait`, the default,
    `when_asked` or `hear`.

A turn of many steps can so be steered by what is said while it works, without cancelling it;
with `from: none` an agent hears what was said when the turn has ended, as between turns.

*   **When.** At the start of `Planning`, once the model may be called again and before the size of
    the context is judged (`Intake::take_in_during_turn`): every call of the step before has its
    result there, so nothing comes between a call and its result, and the call that follows is
    given what was heard.
*   **What.** What was said is perceived and who joined or left noted, as between turns. A request
    to respond is dropped: the turn answers it, having heard its message. After what was heard the
    model is told, by a prompt part, that it was said while it worked, to take it into account and
    to answer what it asks in its answer.
*   **Up to the first event that has to wait.** It takes the queue in order and stops at the first
    event it may not take (`HearsDuringTurn::pick`), which stays where it is with everything
    behind it (`EventReceiver::try_recv_if`), for the turn's end: a message the personality does
    not hear; one above the classification the turn began with, which it would write below its
    level; a request to respond in another's authority; a change to a message, a request to answer
    again, a command. So the order every rule of taking in relies on holds. The exceptions are
    `others: when_asked`, below: what is left behind what it took is only ever another's request,
    and requests are not in the transcript; and one who leaves while the turn waits for a person
    (`WaitingForUser`, above), whose leave settles what nobody else asked is left to answer. What
    happens on another branch than the turn's it passes over (see
    [The transcript as a tree](#the-transcript-as-a-tree)).
*   **In whose authority.** A turn acts in the authority of whoever began the chain it answers
    (`EventContext::initiator_id`). With `others: wait`, it hears only what is said in that
    authority - by them, or an agent working for them -, so that nobody steers what it does in an
    authority they do not have; but once another has spoken, it hears nothing more until it ends.
    With `others: when_asked` another's words wait as with `wait`, until a request in the turn's
    own authority follows them - its initiator mentions the agent, or the moderator asks it
    otherwise -: then the turn takes that request ahead (`HearsDuringTurn::pick_request`) and hears
    what was said before it, another's words included, as between turns a turn hears what was said
    before the request it answers; another's requests are passed over and stay where they are, and
    what is said after the request waits again. Only a request lifts what waits, and only one in the
    turn's authority: another who mentions the agent lifts nothing. A command, a change or a message
    above the turn's classification before it is not passed over. With `others: hear` it hears
    another's words too, as between turns, and stays able to hear; they may then steer what it
    does. In every setting another's request to respond waits, and is answered after the turn in a
    turn in their authority: a personality widens whose words are heard, never whose authority a
    turn acts with. An external agent is not affected: it takes in between its
    exchanges with its remote agent, as before.

### What leaves the agent

Every message passes the agent's `EmitOutProcessor`s and is published through the turn, which leaves
out what only the agent's owner may see (see [CONFIDENTIALITY.md](CONFIDENTIALITY.md)). A message
they drop is not said, and the calls it carries are not run: a call runs only with the message that
carries it, which its step keeps (`ToolStep::message`) and a call reads while it runs
(`Turn::calling_message`, issue 557), labelled as it left the processors; a step whose message was
dropped ends as one answered without calls does, as does one whose stream ended without a complete
message. A processor fails as every component does (see [COMPONENTS.md](COMPONENTS.md)): failing
closed, it gives the turn up. A complete message is *said* (`TurnUnderWay::say`): kept in the turn,
then told - once it is stored, with what else the move told (`Telling`) -, so that the channel
learns of every message the turn keeps as it is made; its answer - a message of the model calling no
tools, not a step of a plan, with words or without - carries what the turn put aside to attach
(`ToolOutput::put_aside`, issue 282), which the channel claims as it claims an upload. A partial one
is only *shown* (`TurnUnderWay::show`), sent at once through the actor's output, and never stored.
Only the actor speaks in the agent's name, no component working in the turn.

While a plan runs, the messages of its steps are *internal* (`Message::internal`): kept and said
like every message, but heard by no other participant and not the answer. The answer after the last
step is. The instructions for the steps are prompt parts, not messages (see [Instructions within a
turn](#instructions-within-a-turn)).

How a turn works towards its answer is its **course** (`Course`, issue 668): the plain loop of model
calls and tools, or a plan worked through, each of whose steps, and its final answer, runs a loop of
its own (`Loop`) - which may call the model `MAX_MODEL_CALLS` times, as a turn without a plan may
(issue 412). A step that would call it once more gives the turn up, as a turn does. A loop stands at
the step that comes next (`LoopStep`): the model is to be asked - after any activity due, which is
no step of its own -, or the calls of the model's last answer are to run or be collected
(`ToolStep`). The loop owns how it goes on: counting its model calls within its limit, trying each
activity once before a call, entering the tool step of the model's last answer and leaving it once
every call has its result. The course owns how it goes on as a step ends - a plan adopted, the next
step of a plan, the turn's end asked for (`Course::answered`, `Course::collected`): it
returns what happened (`CourseEvent`) for the turn to place and tell, the instructions of its plan
worded by the agent and handed in, and changes nothing if one cannot be worded. The step owns how
each of its calls goes on to its result: decided, answered, declined, left unanswered, started,
recorded, skipped, abandoned, or answered as its turn is resumed; a call that does not run it
answers by a fixed text the agent words and labels as the turn (`UnrunResults`). The course knows no
tool, not even by its name, but by what its successful calls ask of it, as their step is collected,
after its tool message (`Steering`, kept with a call's result, `ToolCallResult::steering`): a plan
proposed - by `create_plan` - becomes the turn's, or adds its steps to the plan in play - worked on
at once if the plan was finalizing -, and the turn's end asked for - by `stop`, `bye`, `silence` -
decides that the turn ends with its step. The tools themselves change nothing of the turn: they ask
with their output (`ToolOutput::steer`). What a plan may cost is bounded by its steps: `create_plan`
refuses a plan of more than `Plan::MAX_STEPS`, those planned already included - by the plan in play
and by the calls of its step that succeeded (`Turn::planned_steps`) -, and the plan stays as it was.

The agent announces its state to the users as it changes (`StateChanged`), each state once, in its
own context rather than a turn's: its state is the agent's, not part of an answer. The machine
tells it with what a move tells, after what the move did - `ResponseStarted`, then `Planning`;
`TurnFinished`, then `Idle` -, and so after what the
move stored; held back, as the rest, while a turn is prepared, and not told while the end of the
turn it works on is decided, which is no state of its own (issue 667): what it tells next is where
it stands once the turn has ended. It announces it in the thread of the
turn it works on, and else in its channel's line, as the channel names what is of no thread (issue
602). A turn being prepared is the turn the agent works on: `Planning`, which a cancel reaches. The
channel wakes a sleeping agent itself, synchronously, because the moderator, deciding right after
whom to ask, leaves the sleeping out: the wakeup is a signal, and the agent's control answers awake
as soon as it is left (`AgentControl::standing`); the machine ends the sleep as it takes it, and
tells where the agent stands then.

## The `TurnUnderWay`

The agent's state in its channel is its `AgentChannelState` - its record (`AgentChannelRecord`:
transcript, the texts of its prompt parts, the tools offered, the frames of its contexts, the
numbers of its attachments) and its part of each thread -, as the domain stores it and the kernel
reads it; its notes and its memory across channels plugins keep, system services the turn reaches
through their readers and writers (see [MEMORY.md](MEMORY.md)). Its one owner is its `AgentChannel`
(`caelumora-agent-body`, issue 653), which holds it and the rules by which it is kept, for both
kinds of agent: the threads it takes part in, its turns, and how what it hears, says and is given is
recorded - with what it recorded to tell the channel. A `TurnUnderWay` is what the actor works on
its `AgentChannel` through while a turn is under way, and only then: between turns the actor works
on it itself, and taking a turn over or giving it up uses it up. No component is handed it: a step
of the turn reads the turn's view (`Turn`, issue 667).

What a turn does to the state - beginning, saying something, being given something, finishing,
giving up - is a rule of the `AgentChannel` (`AgentChannel::begin_turn`, `offer_tools`, `said`,
`given`, `finish_turn`, `give_up_turn`), each given the thread it happens in: the transcript holds
the branch of every thread. A turn finished or given up is taken out of its thread by the rule that
records its end. `TurnUnderWay` calls these under the same names (`said`, `given`, `offer_tools`),
with its own thread, and does what runs around them.

Whether the agent sleeps is kept by rules of the `AgentChannel` too: a turn begun wakes it
(`begin_turn`), a person's call turn excepted, which it carries out asleep (issue 645); it falls
asleep once a turn that lands asleep is taken over (`sleep`), is woken (`wake`), and leaving its
channel it sleeps no more and answers nothing it was asked (`left`). What no rule changes - where
the agent stands in its channel's history, what it was asked, the remote side of an external
agent - the actor changes through narrow methods of the `AgentChannel` (`catch_up_to`,
`hold_asked`, `take_asked`, `remote_mut`), and stores it through it (`AgentChannel::store`).

The working state of a turn is one value per thread, the `turn` of the agent's part of the thread
(`AgentThreadState`, issue 602), `None` between turns - beside what its calls there used (`used`).
It keeps its course (`TurnState::course`) - the model's loop, a plan, or a person's call - and,
once decided, how it ends (`TurnState::ending`: done, landing awake or asleep,
cancelled, or asked for again - the first decision stands). The step of the machine it
stands at is derived from that (`TurnState::standing`), not kept beside it: `Planning` and
`ExecutingTools` by its loop's step, `WaitingForUser` by a tool step whose first call without a
result waits for an approval or for answers - not one that runs -; its end is no step: once it is
decided (`TurnState::ending`), it stands where it stood until it has ended. Where the agent stands
outside a turn is its own as a whole, not a thread's: whether it sleeps
(`AgentChannelState::asleep`). What reads them without a thread reads every thread's: the approvals
and questions waiting, the work under way, what a state lets go of (`keep_window`). Its `Work` is
what every piece of work of an agent has, a turn as much as an external agent's exchange with its
remote agent (`caelumora_domain::work`):

*   which turn it is (`TurnId`),
*   the envelope it answers, why it was asked to (see [Why the agent was
    asked](#why-the-agent-was-asked)) and the authority it acts with,
*   the classification of its channel as the turn began, which bounds what it may read,
*   its label - the join of everything it has seen, at most the channel's - which everything it
    writes is classified as (see [CONFIDENTIALITY.md](CONFIDENTIALITY.md#what-a-turn-writes-as)),
*   the context its next message is produced from (see [The turn's context and the
    resolver](#the-turns-context-and-the-resolver)), with the session's time zone as the work
    began and how its model is given what was said.

Whoever answers begins the work (`AgentBody::work_for`): the context of the request continued in
the agent's name, its reason, the channel's classification and the session's time zone, as they
are now - the same for a turn, a call turn and an external agent's exchange. It adds how its
model is given its context (`Work::given_as`) and hands the work to the state, which adds only what
the state knows: the transcript the turn begins with (`AgentChannel::begin_turn`).

The rest is the turn's own: the changes staged for system services, its course - the tool calls,
the plan - and how it ends, once decided.

**The turn's situation** (`TurnUnderWay::situation`, issue 399) is what is read of it: where the
piece of work stands and what it sees from there - who works, in which channel and session, in whose
name, bound by which classification, what it has seen so far (its label), the tools it was offered,
and its session to navigate. A `Situation` is what every piece of work of an agent has, so an
external agent's work has one too. It holds none of the agent's state in its channel (issue 667):
what reads that state is given it by the actor beside the situation - the `ContextProvider` the
state, an activity the branch of the transcript it works on (`TurnUnderWay::branch`, a `Branch`) -,
and a tool's call reads the agent's transcript only where it declares it rewrites it (`TRANSCRIPT`),
given its turn's branch as an activity is. The `TurnUnderWay` reads through it and passes none of it
on: its own methods change something - stage, say, give, compact -, act in the channel, or read what
only the turn holds (its id, how it ends). A tool's call is given the turn's view instead (a `Turn`,
issue 667), of the turn as it stood when the call started, copied by the move that starts it
(`TurnUnderWay::snapshot`): the situation, what the turn staged, its plan, the results of its calls
so far, what the agent knew and was given - read, never changed; what a call changes of the turn
comes with its output, which the machine takes over as the call's end comes back
(`TurnUnderWay::take_call`, see [TOOLS.md](TOOLS.md#tools)). An activity's operation is given the
view with its branch (`Turn::branch`), and brings what replaces the start of the branch with its
output, which the actor takes over (`TurnUnderWay::take_activity_output`); so is a call that
declares it writes the transcript (`turn://transcript`, `TRANSCRIPT`) - a person's `compact` -,
whose replacement is taken over with what else it changes (`take_call`): where it cannot be, the
call is recorded as failed, saying why, nothing of it taken over, and the turn goes on. Whatever
brings a replacement, it is written by one path before the rest is taken over
(`TurnUnderWay::take_changes`). No component is handed the `TurnUnderWay` itself (issue 667).

**The turn's id** is given when it begins and stored with it, so that a turn resumed after a restart
is the same turn. Every message the turn produces carries it (`Message::turn_id`), so which messages
belong to one turn can be told from the messages alone. It is not covered by the transcript's
digest, and a modification does not take it over: a changed message stays in the turn it was
produced in.

Beside its state, a turn reaches its session through its readers (`Situation::session`), from which
components read other channels as the confidentiality rules allow - at the classification the turn
began with (see [MEMORY.md](MEMORY.md#reading-other-channels)). The readers only read: its session
and its own channel (`Situation::session`, `channel`) are the readers of views (`SessionReader`,
`ChannelReader`, issue 516), named after what they read, and answer alike - nothing where the work
reaches no session, an error where it may not read what it reaches. What is done with the
workspace's files goes through a handle instead, named after the handle: its files, to read them,
through the reader of the workspace the situation hands out (`WorkspaceReader::files`), and to
change them or run commands, through its writer the turn's view hands out (`WorkspaceWriter::files`,
`shell`). A system service's extensions are cut the same way (issue 516, see
[PLUGINS.md](PLUGINS.md#what-a-system-service-offers-an-agents-work)): what the work reads by is the
situation's to hand out (`Situation::reader`, the skills' `SkillReader`), what it acts by the turn's
view (`Turn::writer`, the `SkillWriter`, the `ArtifactPublisher`) - each bound to the views of
the work, asking `GetSession` as `session` does, `None` where the work reaches no session or may not
read it, and asked for where it is used. All are reached through the work as the kernel serves it,
bound once from the actor's `ActorRuntime` (`ActorRuntime::work`, a `WorkRuntime`, issue 644),
which the situation and the turn hold and which their components never see: they are given their
methods (issue 370). What a turn changes of a system service - the agent's notes, its memory - it
stages by the kind of the change (a `StagedChange`, with the output of a tool's call or an activity,
`TurnChanges::stage`), kept with its working state, and the kernel hands it to the
writer bound to commit that kind when the turn completes (`WorkRuntime::commit_staged`, issues 518,
607): one way to stage for all of them.

### Beginning and ending a turn

*   **Beginning** fixes the turn's id, envelope, authority and classification. The classification
    and the publication hold for the whole turn, so that what it reads, publishes and remembers is
    judged alike even if the channel's level changes meanwhile.
*   **Taking a turn over** (`TurnUnderWay::commit`) records its end, `TurnFinished`, after its
    messages - which are in the transcript since they were said - and clears the working state;
    what it staged for system services it hands over (`StagedCommit`), which the kernel commits
    kind by kind before the state is stored - what cannot be committed is logged and lost, not the
    turn.
*   **Giving a turn up** (`TurnUnderWay::give_up`) - failed, left, asked for again, at the limit of
    model calls - unsays nothing: its messages stay where they were said, and its end follows,
    `TurnGivenUp` with the reason. Nothing it staged is applied. What its tools did stays done;
    calls still without a result are answered as not executed. The model is told why the turn ended
    by a fixed text that says nothing of the conversation.

A turn that no longer flows into its channel - the channel was lowered below it - is given up as
`Lowered`, whatever ended it, and of it the model is given only which tools it called and how they
ended, classified as the channel is now: what it read and said after the lowering was never
released. Before every step the agent asks whether the turn still flows into its channel
(`may_publish` of the turn's classification, in the agent's name); once it does not, the turn is
given up as `Lowered` and the users are told (see [CONFIDENTIALITY.md](CONFIDENTIALITY.md)).

`cancel` takes a turn over rather than giving it up, unless it was lowered. A turn whose answer is
asked for again while under way is given up as `Retried` after the step it cut short, and the
request on its way begins the next turn.

Either way the turn hands back the context it had as an `Answering`, which sends its last event
with the publication the turn had and withdraws the approval requests of the calls it abandoned. An
external agent publishes its answers through the same `Answering`.

**A message given** to the agent to read - a skill a participant or the model loaded, the summary of
a compaction - is recorded by `TurnUnderWay::given`, the summary by the compaction that writes it
(`TurnUnderWay::compact`): into the transcript as a `Given` entry, which keeps what knowledge it is,
if it is knowledge - of an entity, `KnowledgeSource::Entity { kind, id, place, digest }` (issue
323) - and none for a summary (issue 389); into the history without a context, since the agent did
not produce it. It is not published, the turn has seen it, and its digest is that of the message -
framed as given to read ([what is given to read](#what-is-given-to-read)), but no other entry holds
a message of its id. A tool's call gives what it gives with its output, taken over as it ends
(`ToolOutput::give`), but nothing may stand between the calls of
a step and their results, which the models refuse: while the calls run, what is given is put aside
with the step (`ToolStep::after_step`) and written right after the step's tool message, as the turn
collects the step (`TurnUnderWay::collect_step`) - and so is a leave noted while the turn waits for
a person, and a change of a message of the whole channel (`AgentChannel::record_change`, issue
602). Knowledge that stands given already - the same, with the same text and classification, as the
model is given it or put aside - is not given a second time: `TurnUnderWay::given` records it with
the turn and answers that it gave nothing, as a prompt part that stands is not given again; a tool
that tells so asks before (`Turn::given_already`).

### A call turn

A call turn carries out a person's call of one of the agent's operations - a tool a person may
invoke (`Invokers`) - rather than answering (issue 645, `AgentChannel::begin_call_turn`): its
course is the call (`Course::Call`, `CallStep`): being made, its one tool step, and made, which
ends it, without a model call, which no step of it can be taken for. Begun as
every turn is (`ResponseStarted`), its first step makes the call of what the person's line asks for,
marked as theirs (`Invoker::Person`), and admits it as every call is (`Step::Invoke`,
`ToolExecutor::invoked`) - as the call turn is offered what the person may invoke there, which it
keeps as a model's turn keeps its tools, so that the call finds the tool of the set it was offered
in also as it runs (`StepEnd::Invoked`); the agent says it, its message carrying the call, and the
step runs as a model's tool step does - waiting for an approval or for answers, classifying and
withholding its result -, and the turn ends with it, taken over and stored as every turn; being
made, and made, it stands at `ExecutingTools`, never at `Planning`. It answers nobody's request to
respond, and a cancel ends it as any turn. A sleeping agent carries it out asleep and stays
`Sleeping`, also after a restart, taking it up past a model's turn that waits for the agent to wake
(`AgentChannel::goes_on_in`). One still being made as it goes on - its first step cut off by a
stop or a restart before it brought the call - is given up as it is found so
(`Course::is_call_cut_off`): the call is not made again. It begins where the request came in what
is taken in: the machine holds back what came before it, makes the call, and then takes in what
follows it (`Next::TakeIn`) - what was held answered with what its branch was asked after it, the
oldest first, and what came before it in its thread waiting with it while it waits for a person
(`Batch`). A model is given what a call turn did in words, never as its own calls
(`calls_in_words`). See [COMMANDS.md](COMMANDS.md#operations-of-an-agent).

### Storing and resuming

The state is stored after every move of the machine, together with the state that comes next, and
before what the move tells: what a crash leaves in the store is the step still to do. In a tool step
it is stored besides as each call starts and as its end is taken over. What a step writes is what
changed (see [STORAGE.md](STORAGE.md#what-a-state-tells-a-store)). When the agent is loaded
again, the turn is resumed:

*   `Planning` asks the model again with the turn so far - after what was said meanwhile, and
    after any activity due: one cut short, stored at `Planning` as it ran, is tried only once it is
    done, and carried out again.
*   `WaitingForUser` keeps waiting (issue 602): of the turns stored, the agent goes on with the one
    that goes on by itself (`AgentChannel::resumes_in`) - none while it sleeps -, the others
    wait. A call ready behind the one that waits is answered as *not
    executed*, as below.
*   A turn whose end is decided is ended, at whatever step it stands.
*   `ExecutingTools` is the exception, since running a tool again would repeat its effect (issue
    20). Each call is stored as running before it starts, and with its result as it is taken
    over, held behind an earlier call that runs beside it. A call found running ran as the agent
    was cut off, or had ended with its end held: it is answered as *interrupted*, with when it
    started, since it ran and may have taken effect; every call that was ready to run as *not
    executed*; and the model decides again. Results stored stay.

Unless its **membership** there ended or changed since what it stored began (issue 659): each part
of a thread belongs to the membership the agent's own join of it began, identified by where that
join was recorded (`AgentThreadState::membership`). As it starts, the agent compares that with
where its participant takes part now (`ActorRuntime::memberships`, `AgentBody::stale_threads`) -
let go from a thread, or from its channel, while it did not run, and maybe taken in again. Where
the membership differs, or is none it knows - a part begun before it took a join in, or stored
before this was kept -, it resumes nothing of before: it gives up the turn there, as it does when
it leaves (`GivenUpReason::Left`), and its part there goes where its membership ended, as taking
its leave in makes it go, or is kept for the new membership, what it was asked there before let go
(`AgentChannel::renew_memberships`); it stays asleep if it slept. An external agent gives up
every open task, the remote agent asked to cancel it. Where its participant takes part cannot be
read, or nowhere, nothing is changed (`AgentMachine::start`).

What the agent took in is stored with where it stands in its channel's history (`heard`, issue
223): taking in writes both into the state, so that every store after it - the machine's after
every move, as each call of a tool step starts and ends among them, a turn's end -
stores them together. When the agent runs again, its inbox
opens there: what was delivered to it and not stored - a message, a request, a change, a command, a
decision - is read from the history again, and what was stored is not. Nothing is taken in twice,
and nothing has to be idempotent for it (issue 385). What it took in and is yet to answer - what
came before a person's request of an operation (`Batch`, issue 645) - is part of the state, stored
with where it stands, and answered by the next run. The answers to questions are no part of the
history: a turn resumed asks again, as it asks again for its approvals.

An agent ends its task in one of two ways (see [CHANNELS.md](CHANNELS.md#ending-an-actor)):

*   **Stopped** - its session is stopped, or the process shuts down - it keeps its turn: the step
    under way is interrupted and the turn stored at the step it stood at, to be resumed as above
    when the session runs again (issue 377) - after a restart without anyone acting in it, unless
    the turn waits for a person (issue 388, see
    [CHANNELS.md](CHANNELS.md#starting-again-after-a-restart)). A model call is made again, and a
    tool call that ran is answered as interrupted because the session was stopped; a call that had
    not run yet is answered as not executed, as after a crash. An approval it waits for stays
    pending and is asked for again. Nothing is given up and nothing announced.
*   **Leaving** - removed from its channel, or the channel or its session deleted - it gives up a
    turn under way (`GivenUpReason::Left`), says so, stores itself idle and ends its task.

Either way the channel aborts the task only if it does not end within `STOP_GRACE`.

## What an agent saw

For every message an agent produced, it can be told what its model saw when it wrote it.

### The transcript as a tree

The `Transcript` is what the agent's context is built from: its own messages in full, with tool
calls and internal steps, and what others said as it received them. The `History` is all that was
offered to the agent and what it said, with how its turns ended. The history is informational: it is
the record of what was said and what it was produced from, for people to read, and it is never read
to build what the model is given - that is built from the transcript alone (issue 387). The history
is a `caelumora_domain::chain::Chain` of entries, the transcript a tree of the same nodes with a
head for every thread (`Transcript`, issue 602); each entry has a `Digest` over its content and the
digest before it, so one digest names everything up to that point by content. What a message's
digest in the transcript covers is what the model sees of it, not what only describes it afterwards
(`digest::message_chain`); the history's covers the event it records whole, but for the times in it
(`digest::history_chain`). A message does not name its predecessor: the same message is in several
chains with a different one in each, so the predecessor belongs to the chain.

Each chain holds one entry type, an enum of what can happen; what stands is read from the entries.
Notes and memory are ledgers of numbered items, each kept on a chain with the numbers handed out
for new items (see [MEMORY.md](MEMORY.md)).

A chain is only appended to:

*   Every entry follows the one added before it. Nothing is removed, and nothing changes an entry
    once added.
*   What the chain says is read from its entries, in the order they were added; looking up a
    message by id reads only as far back as it has to.
*   Every entry has a *position*, the order it was added in, beside its digest: the digest names
    what the chain held up to it, the position where it is. A range of the chain - the entries
    after a position, a page before one - is read by positions.
*   Whoever holds a chain in memory may hold only the part of it from a position on; the store
    holds all of it.

The transcript is a tree of the same nodes, the one that branches:

*   Appending makes the new entry the head of its thread; a compaction begins a branch anew, and
    what it replaces stays as a branch no head reaches. Nothing is removed, and nothing changes an
    entry once added.
*   A digest recorded earlier finds its entry on any branch, so a reference into a branch no head
    reaches still resolves.
*   An entry appended with the digest of one already there is that entry: the head moves to it.
*   Positions are counted across every branch.
*   An external agent's transcript starts anew with every call, since the remote agent keeps what
    it was given: every call before is a branch from the root.
*   Whoever holds a transcript in memory holds the branches its heads reach; the store holds all
    of it. A digest whose entry lies outside them is found in the store, and an entry appended
    with the digest of one only the store holds is added a second time - the same content after
    the same predecessors, which the store keeps both of (see
    [What is held in memory](#what-is-held-in-memory)).

The transcript has a head for every thread the agent takes part in (issue 602): the *branch* of a
thread is the path from its root up to its head, and what the agent's model is given in that thread.
Every method that reads or extends a branch names its thread; a change of a message is recorded on
every branch that holds it. The transcript gives every position, on whichever branch, so that its
threads never give one twice. An agent takes part in the threads its runtime names
(`ActorRuntime::threads`), which the channel changes as it takes the agent into a further thread or
lets it go from one, announcing it there; the agent follows them as it takes its own join or leave
in, in the order of what reaches it (`Threads::follow`): its branch of a thread it joined forks as
its branch of the thread that one hangs at stood at the message it hangs at, however far that branch
went on since (`ActorRuntime::origin_of`, `AgentChannel::join_thread`, `Transcript::fork`), or
begins at the root without a branch there, and its part and its branch of a thread it left go where
it no longer takes part there (`Threads::leaves`, `AgentChannel::leave_thread`) - a leave of
the channel ends its actor, and one read back as it joins again, of a thread it takes part in again,
leaves its state as it was kept -, with what it was asked there and has not answered yet. During a
turn its own join stops what the turn takes in, and its leave waits after what came before it of the
thread. What it takes in, answers again or carries out goes on the branch of the thread the envelope
happens in; what happens in a thread it does not follow - late, after it was let go from it, or by
name, read again from the history as it was before - it does not take in
(`Threads::is_unfollowed`) - so what was delivered of a thread before its leave goes on that
thread's branch, though taken in after the channel announced the leave; a nudge, a request to
answer again and a command are of a thread the agent takes part in, which the channel asks as it
admits them. A turn runs on the branch it was begun on (`TurnUnderWay::of`,
`Situation::branch_thread_id`), and the machine keeps the thread of the turn it works on (`Doing`).
Taking in goes by branch: a request to respond or to answer again on another branch than the
batch's ends the batch and waits, unheard, for a turn of its own; during a turn and as it ends,
what happens on another branch is passed over (`Intake::take_in_during_turn`, `drop_answered`).
With one thread, everything goes on its one branch.

Neither ending a turn nor changing a message moves a head: each is an entry after what it is about.
Nor does the end of what a compaction wrote, which is an entry of the transcript after it (see
[Compaction](#compaction)).

A digest is stored with its entry and never recomputed: it records what was sent to the model. Were
the scheme to change, old entries keep their digests and only new ones get the new scheme's.

### Changes to a message

A message once said can be modified or taken back by its author, and reclassified. None of these
rewrites it: the change is an entry of its own after it, in every chain that holds the message. A
chain that does not hold it, or where the message as it stands cannot be changed so, records
nothing. What stands is read by one rule, kept with the message (`Message::modify`, `revoke`,
`reclassify`):

*   a modified message keeps its place, id and time, and takes over content, reasoning,
    attachments, classification and mentions. Its tool calls and results stay, so that a call and
    its result cannot come apart;
*   a message taken back keeps its place and loses what it said. The history keeps it so, for
    whatever names it by id; the model is no longer given it;
*   a reclassified message takes over the classification alone; one taken back is not reclassified.
    A turn begun afterwards has seen the message as it stands, so a message released no longer
    raises the label of what follows.

In the transcript, a change applies only within the path that holds it, so a reference taken
before the change resolves to the message as the model saw it then, and one taken after to what
stands. In the history, a change applies to the message said before it, as a change made in the
channel does. Either way a change comes after what it changes, so the messages of a range of the
chain that runs to its end are read as they stand from that range alone: what asks for one message,
or for what a turn said, reads from where the message was said or the turn began, not from the start
(`ActorEvent::fold_into` is the history's rule).

An external agent's remote agent was given the message on a branch where the change is not recorded,
so the external agent tells it instead - the message as it was given read from the store, since that
branch lies before the one the actor holds: it appends a *notice* to its transcript, in the name and
role of the message's sender, given with the next call. The remote agent is told once, of the
message as it stands; a reclassification is not told, since it knows no labels. A notice only tells:
nothing in its wording asks the remote agent to disregard something, which a filter of the remote
side may take for an injection. An agent run here tells nobody.

### What is held in memory

An agent keeps no history of its own (issue 417): what it was offered and what it said is its
channel's history, which records every message it says - in full, with what it was produced from
(`Message::produced_from`) - and what it was given to read, when it stopped reading a prompt part
given, and when it compacted, as gone to nobody. Its actor tells the channel the latter after every
step, each in the thread whose branch it was recorded on (`AgentChannel::take_told`,
`MessageGiven`, `MessageWithdrawn`, `ContextCompacted`). What
a turn said is its answer, kept with the turn as it is said (`TurnState::answer`), since a
compaction in the middle of it may leave nothing of it on the branch it reads. What
reads further back - what the agent saw when it produced an old message, a page of what it was
offered and said - reads the channel's history in the store, as the agent, through the views.
Where it stands in the channel's history is its state's (`AgentChannelState::heard`, issue 223):
what its inbox opens at when it runs again, or when it joins again - unless the history it may
read begins later now. The last message it heard, said or was given is kept beside it
(`AgentChannelState::last_message`), for its notes and memory to anchor at, since a branch
begins anew with every compaction and every call of an external agent.

Of its transcript the actor holds what its heads reach, the branch of every thread from its root on
(issues 380, 602): right after a branch began anew - a compaction, an external agent's call -,
nothing of it. What no head reaches any more it lets go of once it is stored
(`Transcript::keep_window`): every position given has to reach the store. Every reader in memory
reads the branch of a thread: a turn and its next call, a compaction, how full the context is,
answering again, taking in a change of a message. What lies on a branch no head reaches is read
from the store (`TranscriptStore`): the path to a digest, for the context of an older message;
which messages reached the transcript, for a page of the agent's history; and, for an external
agent, a message as its remote agent was given it, before it tells of a change (`tell`, through
`ActorRuntime::transcript_message`). Its sums are parts of its state, not read over the branches:
the tokens used in each thread (`AgentThreadState::used`), the classifications the remote agent was
given (`RemoteState`), and the numbers its transcript gave attachments (`attachments`, see
[attachments](#attachments)).

Of the prompt texts and the tool sets, kept once by digest, the actor holds those its turns under
way name, and between turns none (issue 383): the turn's calls, how full its context is and the
tools its calls are checked against read them, and nothing reads them between turns - how full the
context is then is kept, not read (issue 390), answering again begins a turn that assembles its
parts anew, and an external agent tells what it gave by digest. A text kept again in the next turn
is written as the same. What the context of an older message names is read from the store, with the
path of its transcript (see [STORAGE.md](STORAGE.md#prompt-texts-and-tool-sets)).

### What is recorded

Every message a turn says is recorded in the history with what it was produced from, the turn's
`ContextRef` as it stood: the digest of the transcript before it, and the frame around it
(`FrameRef`) - the prompt parts, the digest of the tools offered, the knowledge read (see
[MEMORY.md](MEMORY.md)), the model's profile and the time zone. The transcript moves on with every
message, the frame only where the turn changes it - as it begins, with a step of a plan, with
knowledge read -, so the frame is kept once by digest beside the prompt texts (see
[STORAGE.md](STORAGE.md#prompt-texts-and-tool-sets)), and the message names both by their digests
(`Message::context_transcript`, `Message::context_frame`, issue 426). The turn's own messages are
those carrying its id. The `ContextResolver` resolves such a reference into what the model saw, in
the order it was given it.

### Tools offered

A turn offers its model the tools the agent's providers offer for its work as it begins: once it is
begun, and before its context is built, so that a provider can ask the turn's work - its place and
whose authority it acts with - which of its tools may be called there
(`AgentChannel::offer_tools`, see [TOOLS.md](TOOLS.md#tool-sets)). They are fixed in the turn
like its classification - a resumed turn keeps them. The model is told of a tool only its name,
description and parameters; whether its calls need approval, who sees them and how results are
classified stay with the kernel. A tool that changes during a turn is offered as it is from the next
turn on; a call of one that is gone fails as unknown. The tool sets offered are kept once per
digest, each tool whole with how its calls were treated: the same tools treated otherwise are
another offer. The model gets the tools from the resolved context, as it gets the messages, so what
it was offered and what is recorded as offered are the same.

A person's call turn has no model to offer tools to: it is offered what the person may invoke there
as their call is made (`StepEnd::Invoked`), and keeps that as a model's turn keeps its offer - a
call of either finds its tool in the set that offered it, also after waiting for an approval. A
frame records what its turn was offered: that of the agent's message carrying a person's call
records the person's offer, no model's.

### Reasoning given back

Which reasoning of earlier messages a model is given again is a property of the model, declared in
its `ModelProfile` - which the model's component provides as its `ModelProfileProvider` - as a
`ReasoningHistory`:

| Rule | The model is given |
|---|---|
| `never` | no reasoning at all |
| `current_turn` | the agent's own reasoning of the turn under way - the default |
| `always` | the agent's own reasoning of every turn |

A model is never given another actor's reasoning. The profile is fixed when a turn begins and
applied in one place, the `ContextResolver`, so a backend gets only what its model may see. The
stored transcript keeps all reasoning, and the digests name it, not a filtered copy.

### Who said what

What others say is given to an agent's model as `user` messages, whatever role it was said in
(`ModelProfile::as_said`, issue 652) - the transcript keeps it as heard -, and a model's input has
no place for their sender. So the sender is marked in the content, as the profile says
(`sender_format`, `sender_style`; which suits which model is in [LLM-MODELS.md](LLM-MODELS.md)):

| `sender_format` | A message of another participant is given as |
|---|---|
| `none` | its content alone |
| `prefix` - the default | `@alice: text` |
| `xml` | `<message from="@alice">text</message>` |

`sender_style` names the sender by `handle` (the default) or `name`, taken from the message, so that
a stored transcript reads the same after a renaming. Only what a user or another agent said is
marked, never the agent's own messages: a model whose own messages carry the marker imitates it and
continues the conversation as a transcript. The marking is applied by the `ContextResolver`, so the
stored transcript keeps the message as received. How messages are marked is explained to the model
with the roster ([who is in the channel](#who-is-in-the-channel)); without that, models imitate the
marker. An external agent is given what was said by the same rule.

Where the profile says so (`message_times`, the default of the components that configure it), the
marker says when the message was written too - `@alice (Sun 18 Oct 2026, 14:32): text`, `<message
from="@alice" at="Sun 18 Oct 2026, 14:32">` - in the session's time zone, in one form for every
language, and never on the agent's own messages: a model whose own messages carry a time begins its
answers with one of its own. Without the times, a model takes a message of days ago for one of now
(`work/message_times/RESULTS.md`). The time zone is fixed when the turn begins and recorded with the
context beside the profile (`FrameRef::time_zone`), so that what the model was given is told the
same after the session's changed. `read_history` writes the times of what it reads alike.

The calls heard in what another participant said - a command a person ran (issue 587), a call of
an agent's whose operation declares it heard (issue 652) -, with their results, are given in their
maker's words, marked as their message is: a model takes calls only from itself,
and results only of its own calls. The `ContextResolver` writes each call - its tool, its
arguments, what it answered - after what was said with it, an agent's result, which its tool message
carries apart, by itself, as the profile's variant words it (`kernel.calls_made`); the transcript
keeps the calls as heard. What the agent's own call turn carried out on a person's word
is worded alike, as a system message, never as the agent's own calls (`kernel.calls_invoked`).

A marker is a claim like any text: a participant can write another's into their own message, and
models believe it. Nothing with consequences may rest on whom the model believes said something.

### What is given to read

What the agent is given to read rather than told - a skill, a compaction's summary, a part at
`Given` -, each a `Given` entry of its transcript, is framed by the `ContextResolver` by one rule,
whoever gave it (`ModelProfile::given_to_read`, issue 539): as a system message where the model
keeps one, else as a user message, never marked as said by anyone. Its mark is its title in
brackets - `[Skill: release-notes]` -, which every text given has, and the explanation of the
markers says so (`kernel.framing`). One another participant gave - a skill given with `/skill`,
a message a delegate gave in their name (`GivenToRead`, issue 557) - says who: "@alice gave you
this to read:", then the text, named as senders are; the transcript keeps the giver as the
message's sender. A brief a thread's delegate gave (`Envelope::is_brief`) is taken in as one
(`GivenSource::Brief`, `AgentChannel::given_brief`, issue 619) and framed so: "@alice gave
you this brief:", the text, and that only the agent's answer to it - its last message, calling no
tool - goes back to @alice and is all @alice reads of its work (`kernel.given_brief`), so that
every personality started as a sub-agent knows it. An external agent's remote agent is given it so
too.

### Attachments

A message's attachments (issue 282) are noted after its text, whoever said it - the agent's own
messages too -, before the sender is marked: a marker in code, as the sender's is, one line each in
the form of the sender's. With `xml` `<attachment ref="a3" name="report.pdf" type="application/pdf"
size="2.3 MB" shown="no"/>`, else `[attachment a3: report.pdf, application/pdf, 2.3 MB, not shown]`.
A message of attachments alone has its note as its text. Every reader of a message for a model
that frames it passes the profile (`ModelProfile::as_said`): the turn's context, the decision
policy, an external agent's remote agent. `read_history`, which gives another channel's messages as
data, names each message's attachments there - name, type, size - without a number: they are none
of the agent's transcript.

*   **The number** (`a3`) is how the model names an attachment; each agent numbers the attachments
    as they enter its transcript, so that the same image may be `a3` to one agent and `a1` to
    another. What a tool's result gave its model is numbered as an attachment and noted after the
    result's text, what it showed again keeps the number it had. The number lies on the
    transcript's copy (`ContentRef::number`), covered by its digest, and the translation in the
    agent's record (`AgentChannelRecord::attachments`, an `AttachmentIndex`) - each number with the
    message that carries the attachment, through which a tool reads it as it stands -, since a
    number has to resolve beyond the window of the transcript the actor holds and beyond a
    compaction. A number is never given again: an attachment a modification keeps keeps its number
    (`AgentChannel::modify`), and one the transcript does not take is given none. Without a
    number - the decision policy reads the channel's history - the note has no `ref`.
*   **Given along** is an image, to a model that sees (`ModelProfile::max_images`,
    `ModelProfile::gives_along`), of the newest `max_images` of its context (issue 465), which the
    resolver marks once before anything is worded (`ContextResolver`, `ContentRef::left_out`), so
    that the note, the estimate, the label and what is loaded agree; the others are noted alone, a
    result that showed one too, and `view_attachment` makes one the newest again. It is given in the
    message it is attached to, or with the result of the tool that gave or showed it (see
    [TOOLS.md](TOOLS.md#content-a-tool-gives-its-model), [attachments](TOOLS.md#attachments)), with
    its content, for every call. The move that starts a call resolves what it is given
    (`TurnUnderWay::model_request`), and the call's step puts the content on what is given along
    (`Turn::load_attachments`, through
    `ActorRuntime::load_attachments`), from a cache of the process (`attachments.cache_bytes`) or
    the storage, checked against its digest. One that cannot be read fails the call: a model told of
    an image it is not given makes one up.
*   **Its label** counts for the turn as the model is given the attachment along, not as it is
    heard: the note tells what its message says. The turn sees it with the model's answer; what the
    call produces is classified so already - the call's copy of the turn sees it as it is loaded
    (`TurnSnapshot::see`) -, its partials and the results of the calls it admits included, and a
    call broken off raises no label (issue 667).
*   An image given along counts as 768 tokens in how full a context is estimated.

### Tokens used

Every message the model produces carries the measures of its call (`Message::measures`, a
`CallMeasures`): its tokens, its durations and the size of the context it had. What an agent used in
a thread of a channel is a running total kept with its part of the thread, counted as each of its
calls is recorded - by the message it said in a turn, by the summary a compaction writes, and by its
measures alone for a further call of the compaction's strategy, whose answer stands in no message
(`Replacement::further_calls`) - so that a call is counted once, the turn under way's included; it
is not summed over the transcript, whose older branches need not be at hand
(`AgentThreadState::used`). What it used in the channel, as a view and `/agent usage` show it, is
the totals of all its threads with the context of the thread whose context is fullest
(`AgentChannelState::used`, issue 602). Two groups mean different things:

*   **context** - how full the context is against its size (`TokenUsage::context_tokens`): the
    last call's prompt and answer, as counted. A compaction replaces it once, when it is made:
    the compaction's calls measured the old branch, so the new one is estimated then, by the
    `ContextResolver`, with what the turn's model is given next (issue 390). It is kept, never
    read anew however often it is asked for; what was added since the last call - a tool's
    result, what was heard - is not in it until the next call measures it. How full the context
    is before a call, the compaction reads for itself (`Branch::token_positions`): from
    the transcript alone, at a call's `prompt_tokens` before a message of the agent's model added
    where it stands - after where the compaction that began the branch ends, if one did
    (`TranscriptEntry::Compacted`) - and elsewhere estimated from what the model is given, as it
    is given it (`ContextItem::estimated_tokens`);
*   **usage** - the total of all calls: what was processed. Every call is given the whole context
    again, so the totals grow much faster than the context and are no measure of how full it is.

An external agent's calls report no tokens, so its usage is unknown, not zero. A call cut short -
cancelled, or failed midway - reports nothing to count. Two calls are not counted (issue 514): the
call of a summary that came back empty, whose compaction fails and gives the turn up
(`CompactionError::NoSummary`), and one whose message an `EmitOutProcessor` drops, which none does
today. Of a call whose answer stands in no message, the durations are kept nowhere: the totals sum
no durations, and only a message shows them.

### Compaction

All of this relies on nothing ever being removed from the transcript. A compaction
(`AgentChannel::compact`, through `TurnUnderWay::compact`, given a `BranchReplacement`)
produces a new context that came from the old one but does not continue it:

*   **A branch of its own.** The transcript begins anew from the root with what replaces the older
    messages - a summary, what is given again, each a `Given` entry, the summary without a source -,
    then copies of the parts given into the transcript and of the brief under way that stand before
    the part kept, and then copies of the entries kept, as they stand (`Transcript::compact`).
    Every copy gets a digest of its own, since what precedes it is another.
*   **The old branch stays**, in the store. Every reference recorded before resolves to what it
    did; the resolver does not know there was a compaction.
*   **Prompt parts are carried over.** A part the turn placed after an entry kept follows its
    copy, one placed after an entry replaced follows the replacement - the notes before the
    turn's input as well as the step of a plan. A part given into the transcript that stands before
    the part kept is copied as it stands after the replacement (`Transcript::carried_over`, issue
    537): what replaces the older messages leaves it as it is. A plan whose instructions were
    replaced is named again where its current step stood: its steps, which are done and which is
    under way, then the instruction (`TurnUnderWay::compact`).
*   **So is the brief under way.** The brief the agent works on - the last given on its branch
    after which no turn ended, as the delegate takes the first turn that ends after a brief as the
    one answering it - is copied as it stands after the replacement, framed as a brief, however
    long its turn works on it (`Transcript::carried_over`, issue 622): what the giver asked, in its
    words, and that only the answer goes back. A brief answered is replaced with the rest.
*   **The turn's answer is what it said**, kept with the turn (`TurnState::answer`), not read
    from the transcript, of which a part may have been summarised.
*   **Where its part ends** is an entry of the transcript, `TranscriptEntry::Compacted`, after the
    replacement and the copies: what comes before it on the branch was written by the compaction
    and carries the measures of calls made on another branch, what comes after was added where it
    stands. It gives the model nothing, and its digest covers its place alone. An earlier
    compaction's end is not copied, and an answer followed by one is not answered again: it may be
    in a summary already.
*   **Where it came from** - the old branch, the turn - is recorded in the history
    (`ActorEvent::ContextCompacted`).
*   **Counted once.** The tokens used count a message kept where it was first recorded.

The mechanism takes the replacement and the first entry kept, and whose the replacement is
(`BranchReplacement`); components decide the rest - those of the library `caelumora-compaction`,
which reads the branch it is given (`Branch`) and changes nothing itself. When the agent compacts,
where its context is cut and what is given again is its `compaction` component's; what stands in the
place of the part cut off, its one `CompactionStrategy`'s (issue 413), so that the rules every
compaction keeps cannot be exchanged with the strategy. The component is asked by two triggers with
the same code: the agent itself before a model call, by an activity of the component that invokes
its operation `compact` (issues 284, 464, 645), and `/compact`, a person's call of that operation
in a call turn of the agent ([A call turn](#a-call-turn)). An agent whose personality does
not list `compaction` does not compact at all. Before every call of a turn - the first of the next
turn as well, with what was heard since - the activity is due once the context fills `threshold` of
the model's context size, as soon as a call made on the branch measured it; a model that
reports no context size gives nothing to measure against, which the component says once. The agent
then compacts in the state `Busy` (see [In a turn](#in-a-turn)); the strategy's calls do not count
against `MAX_MODEL_CALLS`. A compaction that fails gives the turn up: the call it was to make room
for would not fit - told by why it failed. `/compact` tells of itself as a person's call does: its
result, and its failure, in the call's message.

A compaction keeps `keep` of the model's context size as it stands, less than `threshold`, or it
would free too little. It cuts only before a message, by the positions the resolver measured
(`token_positions`): within the turn under way before a call of its model but the first - before
that the turn's input would go and the turn stay -, before the turn before any message but a
tool's result, up to the turn's input; never into a turn given up as `Lowered`. So a tool's result
stays with its call, and the newest call with its results is never replaced. A part given into the
transcript, or the brief under way, that stands before the cut is carried over rather than replaced
(`Cut`): it counts as kept, so its tokens stay within `keep`, and a cut before which nothing else
lies replaces nothing. The strategy is given the rest as the agent's model would be, without any
part given into the transcript and without the brief under way
(`Branch::conversation_until`), and answers what stands in its place - the default,
`summary_compaction`, has the agent's own model summarise it. A replacement that holds messages of
the turn under way is the turn's (`Message::turn_id`) and classified as the turn's label - it holds
what the turn read, and goes with it if the turn is given up as `Lowered`; one of what precedes the
turn alone is no turn's and classified by what it replaces, since its call was given the transcript
alone. Either is classified at least as the attachments the strategy's call was given along, which
the turn sees only as the replacement is written: a compaction that fails leaves its label as it
was.

What the agent knew in the part replaced and does not still know in the part kept is given again
after the replacement, as it is now, by the component whose it is, if the agent still needs it: an
entity read whole - a `Given` entry of the transcript whose source is a `KnowledgeSource::Entity`
(issue 389), or what a tool read or wrote whole, kept on its result (issue 538) -, each once, by its
place within the entity where it has one. A `KnowledgeRestorer` (issue 323), a facet that names its
kind, answers which of the knowledge of that kind it can give again and as what text. Still known
means seen as the model sees it, the same entity, or the same place within it, whatever was read of
it - unlike what stands given for `TurnUnderWay::given`, which compares the text: a compaction gives
again what it takes away, not what changed since, which the model loads or reads anew if it needs
it. It is given again as whoever first gave it: a skill alice gave with `/skill` as alice's, framed
as given by alice, one the model loaded as the agent's. Whether the agent still needs it is the
strategy's to answer (issue 413): it is told what can be given again, by kind and name, and the work
still open is what it reads. `summary_compaction` has the summary leave its text out and asks its
model after the summary which of it the work still needs; an answer it cannot read, or no answer at
all, gives all of it again. What was given without a source - an earlier summary - is replaced with
the rest. The `skills` component gives the skills the agent may still load there
([SKILLS.md](SKILLS.md)), the `workspace` component the files of the workspace its channel may still
use, as they are now, each under its path, up to what a result holds
([TOOLS.md](TOOLS.md#the-workspace)); what no component gives again is not, and neither the
compaction nor its strategy knows a kind itself. What is given again takes at most half of the room
between `keep` and `threshold`, leaving the other half for the replacement and what the context
holds besides the transcript, so that a compaction does not give again what puts the context above
its threshold and is compacted again at once: what the agent knew last comes first, whatever its
kind, and each that still fits after one that did not. The strategy is asked only about what fits,
so that its replacement covers the rest. `/compact` tells the channel what was given again, what was
no longer needed and what found no room, by kind and name, and how much could no longer be given.

## Prompt parts

What the model is given besides the conversation - the system prompt, notes, what the agent
remembers - is a *prompt part*. The `ContextProvider` decides where the parts go; the turn records
what it was handed. A part is stored in the transcript only where its position gives it there
(`Given`, below), so that the transcript stays a stable prefix.

Every part the agents write has one form: a short title in brackets on a line of its own -
`[Who is in this channel]`, `[Your private notes]` - then what needs explaining, then the content; a
part configured with a title (`system_prompt`) is given the same form (`agent_body.titled`). A part
that says nothing is no part. The personality's own system prompt stays as written.

### The prompt catalogue

What the prompt parts say is kept apart from the code that fills them in, in the prompt catalogue
(`PromptCatalogue` in `caelumora-domain`, issue 57), so that a text can be tuned without a change of
code. Every crate brings its texts in a YAML file it compiles in - the prompt parts'
`caelumora-agent-body/src/prompts.yaml` - and adds them under its namespace when its plugin or
library registers (`KernelBuilder::prompts`, `LibraryBuilder::add_prompts`), or a plugin of the
microkernel provides them (`NamespaceTexts`), which the kernel collects:
`agent_body.channel_participants` is the roster. The catalogue is a service of the kernel. The
kernel's texts are the namespace `kernel` (`caelumora-domain/src/prompts.yaml`): what the
`ContextResolver` tells the model as it resolves a context - a turn given up, who joined or left -
and how the messages of others are marked (`ModelProfile::framing_explanation`).

**Variants.** The configuration may name variants of the texts (`prompts`, see
[CONFIGURATION.md](CONFIGURATION.md#the-texts-given-to-models)), and a model's component the one its
model is given (`prompt_texts`): its profile names it (`ModelProfile::prompt_texts`, a
`PromptVariant`). Every text is had through a view of the catalogue in a variant (`PromptTexts`),
which falls back to the default for what it leaves out:

*   A component that writes for the model takes the view when it is made, in the variant of its
    model's profile (`prompt::texts_of`; its kind declares what that takes,
    `prompt::writing_for_the_model`), and keeps it: a running agent's profile does not change, its
    components being built once, as its actor starts. Its tools are rendered then, for that variant
    alone.
*   What the work words itself - a plan's instructions, what was heard while it worked, the results
    of tool calls - is worded in the variant of the work's profile (`Situation::texts`): its
    model's, or the one a turn resumed after a restart was begun with.
*   The `ContextResolver` words a context in the variant it was recorded with (`FrameRef::profile`),
    each time it resolves it - also when what an agent saw is asked for afterwards, with the texts
    of that variant as they are then.

A text is a whole part, title and all: a template of `minijinja` (Jinja2), given its values by name,
that may branch and loop over them - the roster over the participants, the notes over their
sections. The code decides whether a part is given at all and with which values - whether an agent
is among the others, which name serves as the example, an introduction on one line -, the template
only how it reads. Names of tools are values, never text: they are identifiers. A template that does
not parse keeps the kernel from starting; a value it names and is not given fails the part
(`ContextError::Prompt`), as a provider's error does. The conventions of the templates - block tags
on lines of their own, `+%}` where one ends a line of text - are at the top of each file.

### The `ContextProvider`

The `ContextProvider` only answers: given the turn's `Situation` and the agent's state in its
channel, it returns the prompt parts, each where it goes, and the knowledge they hold - the state
tells where the turn's input stands, and what an external agent was given -, and the actor sets both
at once (`TurnUnderWay::set_context`). It runs once, at the start of a turn, so a part stays in
place across the tool loop. When it fails, the turn fails, whatever its fail policy: without a
context there is nothing to give the model.

### Parts and their position

A `PromptProvider` contributes a part at a `PromptPosition`:

*   **`Start`** - the system prompt, before everything, as a system message.
*   **`BeforeTurnInput`** - transiently before the newest message of the turn, as a user message.
*   **`Given`** - into the transcript, after the turn's input, as a system message of its component
    (issue 537): given where its text changed, and taken back where it stood once it changed or
    holds nothing, its component failed open, or the personality no longer has its component
    (`AgentChannel::give_parts`, `TranscriptEntry::Given` of a `GivenSource::Part`). The
    channel's history records both, the one taken back as withdrawn (`MessageWithdrawn`):
    where the agent stopped reading it.
*   **`End`** - transiently after everything each call of the model is given, after the parts
    placed after the last entry too, as a user message (`PromptAt::End`, issue 537): it moves on
    with every call, and is read last.

The distinction exists because many models cache the prompt up to the first change, and some merge
every system message into the system prompt. Information that changes often does not belong in the
system prompt. A part at `BeforeTurnInput` stands elsewhere in every turn, so a cache keeps nothing
of the turn before it - from its input on, with every call the turn made; one at `End` stands after
everything, so a cache of the prompt loses nothing but the part itself, from call to call as from
turn to turn - one that keeps what the model wrote after it too, as llama.cpp's does, loses that as
well; one at `Given` stays where it was given, so what the model is given grows only at its end,
and the cache is lost from where a part stood only when it changes. The model is never given what
no longer holds: a part at `Given` is judged anew in every turn as well, under the rights of that
turn, and taken back once it changes. What changes often - what the agent may recall where,
which depends on who asked as well - belongs at `End` or `BeforeTurnInput`: at `Given`, every
change would cost the cache from where the part stood, the further back the more. Which suits a
component is the personality's to say, by the component's `position` where its kind takes one: of
the two, `End` costs the cache less, and the model reads it last, after the tool results of the
turn too, rather than before the input.

The parts of `Start`, of `BeforeTurnInput` and of `End` are joined in the order of the
configuration, each position's into one; each part at `Given` stands on its own. Every part is
classified as its provider says, or as the channel; the turn has seen it. A part whose component
fails open is left out of that turn with a warning; one that fails closed fails the turn. At
`Given`, left out means taken back: the next turn gives it again, and the cache is lost from where
it stood, as for a change.

A `PromptProvider` is given a `Situation` (`TurnUnderWay::situation`), what every piece of work of
an agent has, so the same providers serve an external agent as well. What only reads takes a
`Situation`; a tool's call and an activity read the turn's view and bring what they
change with their output (issue 667).

The agents bring four parts of their own, which a personality wires in as components. They go into
the system prompt by default, since they change rarely.

An external agent's remote agent keeps its conversation, so it is given a part only when it changed,
and told when one it was given holds nothing any more (`PromptProvider::withdrawn`, see
[CHANNELS.md](CHANNELS.md#external-agents)); the language words its withdrawal.

### Who is in the channel

`channel_participants` lists the agent itself and every other current user or agent, with their
introductions, read at the start of every turn - each as the views describe it
(`ParticipantView::describe`), in the same `ActorDescription` a responder policy is given of a
running actor (see [CHANNELS.md](CHANNELS.md#moderators)). A person's introduction is marked as
written by them, so that it does not read as an instruction of the system, and kept to one line. It
also explains how the others' messages are marked, and what is given to read. Where the others
include an agent, it says when to write an `@handle` - or `@all` - and when a name (issues 438,
442): a handle only when that participant's answer or action is needed now, since it makes an
agent take a turn of its own; the name, without `@`, to greet, thank, praise, agree, answer or speak
about someone. It does not offer the handles as the way to address the others: to a model a mention
reads as a form of address, and agents that greet each other with `@` keep asking the next one to
answer.

### When to mention

Said once in the system prompt, the rule changes little: by the time the model writes, everything
said since stands between, full of handles. `channel_mentions` says it again, every turn, before
the turn's input or, as the seed has it, at the end of every call - an `@handle` only for an answer
or an action needed from that participant now; never to greet, thank, praise, agree with or refer
to someone, but the name - and only where another agent is in the channel: a mention of a person
asks no agent. Read last, it keeps the mentions that hand over work and drops those of courtesy
([work/quiet_agents](../work/quiet_agents/MENTIONS.md)).

That the roster changed is told where it happened: a transcript entry of someone who joined or left
is given to the model as the channel's notice - "Channel notice: @alice added @bob to the channel.",
"... joined", "... left", "... was removed", the agent itself as "you" - named in the `sender_style`
of its profile and unmarked by any participant, as a system message where the model keeps one
(`SystemMessages`), else as a user message. The ContextResolver words it, so that the transcript
keeps what happened rather than words; an external agent's remote agent is given the same notices,
kept as system messages (`ContextResolver::given_messages`). An external agent is told the roster
again as a whole when it changed, without an account of its own of what changed: that is the
notices' (issue 410).

### The channel's language

`channel_language` tells the agent the language its channel is held in - its own, else its session's
(see [CHANNELS.md](CHANNELS.md#its-language)) -, by name rather than by tag alone, since a model
follows a name more surely. Nothing is translated.

### The current time

`current_time` tells the agent the date and time as its turn's context is built, in the time zone
the turn records (see [who said what](#who-said-what)). With the times of messages alone a model
takes the last one's for now, which is wrong for a turn that comes later - after `/wakeup`, after a
long queue. It changes with every turn, so it goes before the turn's input or, as the seed has it,
at the end of every call, not into the system prompt, whose every change invalidates the cache.
Within a turn it stays as it was read when the turn began, also through a long plan.

### The session and channel

`channel_briefing` names the session and the channel, so that the agent can refer to the channel it
talks in and tell it from the others, and gives their ids - what the log carries and a session is
resumed by - and their summaries and briefings (see [CHANNELS.md](CHANNELS.md#what-it-is-for)). It
steers what the agent says, never what it may do: permissions and approvals are untouched by it.
The channel's name is part of the channel, so the part is classified as the channel is.

### The program's log

`program_log` tells the agent the file the program writes its log to, and that what it writes about
its session and its channel carries their ids, so that an agent asked what went wrong can search for
them there with a shell that reaches the file. Where the log lies only the program knows - its
`logging.file`, or its own default ([CONFIGURATION.md](CONFIGURATION.md)) -, so the kind is not
`AgentBodyLibrary`'s but `ProgramLibrary`'s, which the program builds with the file it logs to: the
terminal lists it, the REST server none. The log holds every session, user and channel of the
program, so the part comes only where a personality wires it, and says so.

### Where the program keeps its data

`store_directories` tells the agent the directory the program keeps its data below, and those of its
session and its channel, so that an agent asked how something was kept can look there with a
shell that reaches them. The layout is the store's: a backend beside it tells where it keeps what
lies in a scope ([STORAGE.md](STORAGE.md#in-a-home-directory)), and the kernel binds what the
work is told of it as a reader of its own, as it binds the workspace's
([PLUGINS.md](PLUGINS.md#what-a-system-service-offers-an-agents-work)). Where no backend tells
such directories - `json`, `postgres`, the stores in memory -, the part is empty. Below
the data directory lies every session, user and channel of the program, so the part comes only
where a personality wires it, says so, and says that the files are the program's to write.

### Its workspace

The prompt part of `workspace` describes the workspace the agent may use in its channel and names
the instruction files at its root (`AGENTS.md`, `CLAUDE.md`) for the agent to read - by name only,
so that the prompt does not change with their content. It is one kind with the tools it names, in
the library `caelumora-tool-workspace` ([TOOLS.md](TOOLS.md#the-workspace)).

### Instructions within a turn

While a plan is executed, the turn tells the model which step to work on next and, after the last,
to write the final answer, as the plan is adopted and as a step's answer without calls finishes it
(`Course::collected`, `Course::answered`): the course says which instruction, the turn places it
(`TurnUnderWay::collected`, `TurnUnderWay::answered`). Such an instruction is a prompt part placed
after the messages the turn has produced so far - never between a tool call and its result. It is
given again within its turn, never to later turns, which see the plan through the `create_plan`
call.

### Why the agent was asked

Every turn records why it was asked (`Work::asked`, issue 439): the reason of the request it
answers, the strongest of those it took in - `given` something to read (issue 557), `mentioned`,
`nudged`, `undecided` when the channel's responder policy could not choose, `chosen` by it (see
[CHANNELS.md](CHANNELS.md#moderators)) -, none for an answer given again. `request_reason` reads it
(`Situation::asked`) and tells an agent that was only chosen so, before the turn's input: that it is
asked because what was said last might concern it, and that with nothing to add - nothing new, only
agreement, a greeting, thanks, that it waits - it calls `silence` and writes nothing, or, where
`silence` is not offered, writes nothing. Without it, a model takes every request for an order to
answer, and greets back or writes that it has nothing to say. A mentioned, nudged or given agent, or
one asked because the policy could not choose, is told nothing: told when to stay silent, a
mentioned agent judged the message that mentioned it rather than what was its own to do, and stopped
working where it was only cheered on ([work/quiet_agents](../work/quiet_agents/RESULTS.md)).

### System messages

Some models' chat templates move every system message to the front, so that one in the middle loses
its place and the prompt cache. Where a model keeps them is part of its profile
(`ModelProfile::system_messages`):

| Rule | A system message after the system prompt is given |
|---|---|
| `only_at_start` | as a user message - the default, which holds for every model |
| `anywhere` | as a system message, where it stands |

The system prompt is the system messages among the parts at `Start` alone, which the resolver
places before everything (issue 539): a message of the transcript is none of it, also where it
stands at the start - the summary that begins a branch after a compaction, a channel's notice, what
is given after it -, so that a model that merges the system messages does not take it for
instructions, and a context given to it holds a user message after its system prompt.

### The turn's context and the resolver

What the model is given is not stored; it is resolved from what is (`caelumora_domain::context`):

*   **The turn's context** is the `ContextRef` of its next message: references only, the turn keeps
    no copy of the transcript.
*   **What a turn says** goes into the transcript at once, and to the channel with the digests of
    the context it was produced from (`Message::produced_from`), which its history records - its
    frame kept once by digest (`AgentChannelRecord::keep_frame`); the context moves on to the
    transcript's new head (`AgentChannel::said`). Nothing waits for the turn's end, a turn
    given up included.
*   **Prompt parts** placed into the frame are kept once per digest; their references go into the
    turn's context, where they count for the messages produced from then on. A part given into the
    transcript is a message of it.
*   **Resolving** - the `ContextResolver` resolves a reference against the transcript, the prompt
    texts and the tool sets, each as the profile gives it; what it resolves holds references to
    attachments alone, whose content the turn has put on what its model is given along before each
    call ([attachments](#attachments)). The turn's next call and every later
    question about a message go through it: the turn against the branch it reads, the texts
    and the tool sets the agent's record holds (`ContextResolver::of`), a question about an older
    message against the path, the texts and the tool sets its reference names, loaded from the
    store (`ContextResolver::on_path`). An external agent's remote agent is given the transcript's
    messages through it as well, each framed as the profile says
    (`ContextResolver::given_messages`).

What the model was given and what is recorded as given are the same reference, resolved by one
implementation, and therefore cannot diverge.

## Asking what an agent saw

What an agent saw is read through the views (`caelumora_kernel::session::view`), from the
participant of the channel that produced the message: the channel's history holds it once, and only
its sender is given what it was produced from.

*   `ParticipantView::context()` asks `ReadContextAgent`. Under the ownership policy only the
    agent's owner may, since a context holds more than the conversation: the system prompt, internal
    steps, tool results. It reads the agent's stored state, the same for both kinds of agent.
*   `context_of(message_id)` resolves what the message was produced from, as the channel's history
    records it with the message (`Message::produced_from`), read from the store as the agent - its
    frame read by digest (`TranscriptStore::context`) -, against the path of the transcript it
    names, loaded from the store on whichever branch it lies. For an external agent it is what its
    remote agent was given in the call that produced it, without prompt parts or tools, which are
    the remote agent's own.
*   `history_page_of(before, limit, filter)` is a page of the channel's history as the agent saw
    it - what went to it, what it said in full, what it was given, where it stopped reading a part
    given and when it compacted -, as the messages stand now, from where the history it may read
    begins, read from the store as the agent (issue 417), of the items that meet `filter`, as a
    channel's history is read.
    `in_transcript` tells which of a page's messages reached the transcript, on whichever branch -
    not those the perceive processors dropped -, asked of the store once for the page.

REST exposes it as `GET …/actors/{aid}/messages/{mid}/context` (see
[REST-SERVER.md](REST-SERVER.md)), the web UI in its context panel (see
[WEB-UI.md](WEB-UI.md#what-an-agent-saw)). So that a client offers it only where it works, every
participant of a channel response carries `can_read_context`, decided by the same policy question
when the snapshot is taken.
