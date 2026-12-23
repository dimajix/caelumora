# Commands

A command is how a person invokes an operation, as a tool is how a model is offered one: the two
surfaces of one concept, described once ([TOOLS.md](TOOLS.md#one-description-of-an-operation)). A
command is contributed by a component and run by an executor that receives the ready providers and
checks permissions. This document describes the commands of the session, the operations of an agent
a person invokes, and the commands that come with Caelumora. How components are built is in
[COMPONENTS.md](COMPONENTS.md); how a call of an operation is approved, in
[APPROVALS.md](APPROVALS.md).

## User commands

A line that starts with `/` is a command, of the system or of an agent: `/help`, `/agent wakeup
[agent]`, `/participant nudge <participant>`, `/participant add <name>`. A command is not a message:
it never reaches an agent's context as something said. Of the commands of the channel, the history
keeps a channel-wide answer, and what one sends in the issuer's name as theirs - the call of
`/workspace run` ([below](#a-command-run-in-the-workspace)); what an agent carried out on someone's
word it keeps too (see [Operations of an agent](#operations-of-an-agent)).

A person types commands; a model invokes operations as tools - also the session's, where its
personality names them ([below](#the-sessions-operations-for-agents), issue 645). A person's command
is issued on their behalf by their actor (`UserActor::execute_command`), as messages and approvals
are - but for those the terminal carries out itself, which act on the terminal alone or through the
same actor ([below](#commands-of-the-terminal)). What a command does to the channel goes through the
channel's own, permission-checked methods; what it sends in the issuer's name, their actor sends,
since an actor sends only in its own name - so a command that sends something, `/participant nudge`
and `/workspace run`, is a person's alone; an operation of an agent is asked of the agent, which
makes a call of it.

### Recognised by the frontend

The client decides whether a line is a command and sends it as one rather than as a message; the
message API stays plain text. The rule is `caelumora_domain::command::parse_input`, mirrored in the
web UI: a leading `/` starts a command, and the rest of the line is sent, trimmed; `//` sends a
literal `/`. Only this lexical rule is repeated per frontend, in the web UI how a command's
parameters are written (`usageOf`, see below), and in the terminal what completes a command (issue
579): from the domain's rules - a name begun by what is typed (`OperationName::is_begun_by`), an
agent's command naming its agent by its first word (`command::addressed`, as a person's actor
reads it) -, its first argument by its kind, until the keyword of a later parameter is typed. Which
command of the channel a line is, what it means, who may run it and what it answers is decided in
one place.

### Commands of the terminal

The terminal (`caelumora-tui`) carries out a few commands itself, of what the channel's commands do
not offer - end the program, switch the channel or the session it talks in, follow a thread of the
channel, list, start, resume or delete the sessions of its directory, answer an approval or
questions - the one asked without an
argument, else the one whose id begins so (`beginning_with`, issue
[571](../issues/571-approvals-and-questions-in-the-terminal.md)) -, ask an agent to answer again
(issue [570](../issues/570-the-terminal-s-commands-and-its-sessions.md)). Each is an object of its
own, a `TerminalCommand` ([below](#commands-are-components)), found in the terminal's `CommandSet`,
which no component contributes to. They are named by the rules below as the
channel's are, and a line is tried against them before it goes to the channel: so no name or short
form of them may begin, or be the beginning of, one of the channel's - which a test holds for the
commands a session has by default, not for those a configuration, a template or an agent adds. One
that takes no arguments refuses them, by the rule of every command
([below](#commands-are-components)). `/help` lists them after the channel's, and tells of one of
them, or of a group of them, where the channel knows nothing of what is asked or no channel is
talked in. `/exit` (`/quit`) belongs to no group, as `/help` does: ending the program acts on no
entity of a channel.

In a channel, the terminal follows one thread at a time (issue 595): its line, or the one
`/thread follow` chose - by its number in the list `/thread list` showed last, or the beginning of
its id. It prints what the view of that thread shows (`Envelope::is_shown_in_line`,
`Envelope::is_shown_in_thread`), and, wherever it follows, the approvals and questions waiting for
the user, which they answer from any thread, and what addresses them; what is typed goes to the
thread followed. Following a thread whose circle is closed - a sub-agent's -, the user is told that
only those it was opened with speak there (issue 690): its giver gives a further brief, or ends it,
where they started it. The terminal offers its field all the same, for its own commands; a message
or a command of the channel typed there is refused as it is sent, with the channel's reason
(`UserActor::send_message`, `execute_command`) - of `/help`, followed by what the terminal's own
commands are. A thread
followed that closes - or found closed as the channel is caught up with - leaves the user in the
line again, told so, also from a channel not talked in.

A line beginning with `!` is `/workspace run` with the rest of it, in the terminal alone (issue
[587](../issues/587-a-person-cannot-run-a-command-in-the-workspace.md), `read_input`): the rule
`parse_input` - which the web UI mirrors - stays as it is, and `!!` writes a literal `!`, as `//`
writes a `/`. Nothing after `!` is completed. The terminal runs the command beside the channels it
follows, so that the user talks on until it ends - in another channel too, where how it ended and
the call's result are told as of the channel it ran in; one at a time. Its call is told as it
starts, its result once it ended - how it ended, or how it failed, told by the result alone (issue
690). Ctrl-C ends the command under way (below), its call answered as interrupted; a switch to
another session ends it too. `/help` tells of `!` after the terminal's commands, also where the
channel does not offer `/workspace run`, which `!` then says.

Two keys of the terminal end what is under way (issue
[627](../issues/627-no-key-of-the-terminal-ends-a-turn.md), `Talk::interrupt`). Ctrl-C ends the
first that applies of: the command run by `!`; the turns under way in the thread followed - in the
line, those of the whole channel -, as the web UI's stop ends them (`ChannelLoop::cancel`, issue
690): an act on the channel, not said in the thread - so also in a closed circle, where the user
says nothing -, and announced as no command, told the user as `/agent cancel` words it; the line
typed, which it clears; and the program, but only at the press after a warning. A press in a row -
no key pressed and nothing pasted since the one before - goes on after the stage the one before
reached, so that a cancel refused or finding nothing does not hold the user there. The terminal
cancels only where it knows of an answer under way in the thread followed: cancelling without one
keeps the thread quiet all the same. The line-by-line screen has no stage for the line typed, since
its editor drops the line as Ctrl-C is pressed, and tells nothing of the keys before. Esc, in the
full screen alone, ends the turns as Ctrl-C does, keeping the line typed, as the rule above the line
tells while an answer is under way - but where an approval or questions are asked of the user, shown
or put aside, it keeps putting them aside and taking them up, and where the candidates of a
completion are shown, it puts them away.

### Names

A command's name is an `OperationName`, the name of the operation it invokes (issue 645): its words,
from its group to itself (`channel list`), of lower case letters, digits and `-`, separated by
single spaces (issue [560](../issues/560-commands-are-not-grouped-by-what-they-act-on.md)). A
command may have other names, its short forms (`OperationDescription::aliases`). A line begins with
a name if the name's words begin it, whatever whitespace runs between them there; what follows is
the command's arguments, which its parameters read (below).

No name or short form of a set of commands is the beginning of another - `channel` beside
`channel list`, two equal names, a short form equal to another's name -, so that a line begins at
most one command of the set and no rule of the longest is needed. A set that breaks this refuses to
be built (`CommandSet::new`), as does a name the code gave unchecked
(`OperationName::fixed`). What is recorded and announced of a command is its name, whichever it was
issued by.

The commands of the channel are grouped by the kind of entity they act on, as command line tools
group theirs - `participant`, `agent`, `channel` -: the group is a command's first word, nothing of
its own, so that any component may contribute to any group. `/help <group>` lists the commands of a
group. What is done often keeps a short form of one word - `/add`, `/nudge`, `/wakeup` -: a second
way of issuing the same command, kept deliberately for a line typed while talking. `/help` belongs
to no group. An agent's operations group as their names do - `/help load` lists `/load skill`.

### Commands are components

A command is an object of its own (issue 583): it holds its `OperationDescription` - its names, what
it does in a sentence for a person (`summary`), what it takes -, the description a tool holds as
well ([TOOLS.md](TOOLS.md#one-description-of-an-operation)), and gives it as an `Operation`, the
trait every command implements (issue 645); how it is carried out is the trait of its kind, derived
from `Operation`: `ChannelCommand` for one run on the channel, given who issued it - the participant
acting, with the context its acts are asked in, how what it reads is read and, for a person, their
actor, through which it sends in their name (`CommandContext`, issue 645) - and the channel,
`TerminalCommand` for one the terminal carries out itself in the user's `Talk`; what a person
invokes of an agent is a `Tool` ([below](#operations-of-an-agent)). A component contributes commands
of the channel through the facet `CommandProvider`, beside `ChannelCommand` in the kernel, as a list
of them - mostly made as it is built, `Vec<Arc<dyn ChannelCommand>>` being one; the terminal's are
its own, of no component. A component that gives functions - operations that need no host
([below](#functions)) - gives commands of the channel too, through `FunctionProvider`. No provider
dispatches by a command's name: whoever runs a command finds the command itself. The channel's
commands come from two places:

*   `AppConfig::commands`, the global set - by default `/help` and the groups `participant`,
    `agent` and `channel`, a component each; an empty list switches them off (see
    [CONFIGURATION.md](CONFIGURATION.md)). The group `workspace`, of the component `shell` -
    `workspace` is the kind of the agents' tools on it -, is in no default: a command run with it
    acts wherever the workspace's storage reaches, so the terminal program, one person's on their
    own machine, adds it to the defaults of its configuration, and a server only where its operator
    does;
*   `SessionTemplate::components`, the components of a session, for commands that belong to what a
    session is for, copied into the session, so a running session keeps its set - also through a
    bundle (`ref`, see [COMPONENTS.md](COMPONENTS.md#sharing-components-between-personalities)):
    the seed's `session-basics` brings `/channel notes` of the notes' plugin to every session of
    its templates, and what is added to it reaches them when they start next.

Both are built once per session, in the name of its owner
([COMPONENTS.md](COMPONENTS.md#what-a-component-may-reach)), into a `CommandExecutor` shared by the
session's channels - the counterpart of an agent's `ToolExecutor`, which likewise receives ready
providers and is no component. Two commands a line could not tell apart keep the session from
starting - also where one of them is hidden from every person, as a command `ShowCommand` hides or a
function its model's alone is: it is in the set, and takes its name. What the session's commands are
held in is a `CommandSet`, generic over the kind of command and holding the commands themselves:
finding the command a line begins and refusing two that collide are the same whoever runs the
commands, the terminal's too. An agent's operations are its tools, told apart for a line by the same
rule (`told_apart`, [below](#operations-of-an-agent)). A command of the channel runs with the
session: the operations of the session as its issuer reaches them find it and ask whether they may
invoke and see it (`SessionOperations`: `Invokers`, `ShowCommand`), the executor whether they may
run it (`ExecuteCommand`); for an agent's operation the channel's door asks it as it admits the
request (`InvokeOperation`, issues 516, 645). What a command takes is described by its parameters
(issues 583, 645, `Parameters`), as a tool's are: each with its name, whether it is required, the
word that introduces it, if one does - `as` of `/agent create <personality> [as <name>]` -, the last
taking the rest of the line, and what it takes (`ParameterKind`, issue 579) - text, a participant or
an agent by its handle, an agent of the session, a channel, a channel the user takes part in, a
personality, a command, a session or a template -, which a frontend may complete it from. `/help`
and the web UI write them from that (`Parameters::usage`).

A line is read by the parameters, by one rule for every command (`Parameters::read_line`, issue
645): into the object of its arguments, each by its parameter's name, as a model gives a tool's
call. The parameters are read in their order: one a keyword introduces is given after the keyword,
where it stands as a word between two others, and the parameter before it takes what comes before
the keyword's last such place, so that a name may hold the keyword; another followed by a parameter
takes one word; the last takes the rest of the line. A value is typed as its parameter takes it - a
text as it is written, a number or a boolean read as one -, and a parameter not given is left out.
Whoever runs a command - a person's line before the operation it begins is invoked, so before
`ExecuteCommand` is asked, the channel's door as it admits a request of an agent's operation and the
agent as it makes the call, the terminal - reads its arguments so (`read_arguments`), and refuses a
line that gives arguments to a command without parameters, leaves out one that is required, gives a
value its parameter does not take, or would give a list or an object, which a line does not write
(`LineError`), so that no command splits its line or checks it itself; the command reads the object
as a tool reads its call's (`caelumora_api::operation::arguments`), the terminal's too. A request
for an agent's command keeps the line as it was typed, which the agent reads. What the arguments
name - whom, which channel - the command finds itself. How a command runs is the command's business,
and there is nothing about running commands to try out.

### Seeing and running

Seeing and running a command are separate permissions: `ShowCommand` decides whether it appears in
`/help` and in completion, `ExecuteCommand` whether it runs. Both carry the command and the
channel's attributes. The ownership policy grants them whoever reads the channel.

Both are asked through the operations of the session as their issuer reaches them
(`SessionOperations`, issue 645), the one interface to them: `SessionOperationsReader` lists what
the issuer may invoke (`Invokers`) and see - what `/help`, completion and the REST API's list of
commands show - and finds the one a line begins (`begun_by`); `SessionOperationsWriter` carries one
out by its name, in the issuer's context, as it is called, where it was invoked (`InvokedIn`, issue
690): in a thread of the issuer's channel and, for a model's call, the turn's call - the message
that carries it and the turn that made it (`TurnCall`) -, what a command is given to hang what it
does at, as an agent's tool knows it from its turn. A person's command is said in its thread, as a
message is: it runs only where they may say something, which their actor asks ahead, before the
command is looked for (`ChannelLoop::require_may_say`, issue 690) - in a thread closed, or one the
channel does not have (`ChannelError::ThreadNotOpen`), or in a closed circle they are outside of
(`ClosedCircle`), it fails as a message there does, having done nothing. So even a command that
only reads, as `/help`, runs nowhere a person may not speak: one rule for what a person says, by
word or by command.

**A call is recorded before what it does** (issue 690), a person's as a model's turn records its
calls: a command that records its call (`CommandContext::record_call`) sends the person's message
carrying it as it begins - before it opens a thread, runs a process -, under an id made as it is
issued (`calling_message`), and its result follows as a message of its own once it is known
(`CallRecord::ended`: what it gave, or how it failed - by the status and the reason a model is told
it too, `CommandError::ended`). The command records only where nobody records it else, a rule of the
context's (`CommandContext::records_its_call`): a model's call carries the turn that made it, which
records it, as every call of its model. The context makes the result itself - stamped as the call
was, at the time the call began and ended, classified as the command says -, and the command its
call, as its operation makes one (`OperationDescription::call`). A command dropped before its result
(the person gone, the request cancelled) leaves its call answered as interrupted
(`ToolResultStatus::Interrupted`), as a model's call is whose turn ended while it ran: what it did
before is done, whether it took effect is unknown. The call comes before what the command does by
two rules the kernel keeps anyway: the person's actor asks ahead whether they may say something in
the thread (`ChannelLoop::require_may_say`, the rule the channel's door asks again of every message,
asked of every message and every command of theirs), so that a command whose call the channel would
not take fails before it does anything; and it goes on only once the person's actor forwarded the
call into the channel's inbox
(`UserActor::until_forwarded`) - shown to the person first, as all they send; an actor that ends
before fails the command -, so that the channel, which takes what it is sent before the changes it
is asked for, records the call before the thread the command then opens. A refusal the asking ahead
cannot foresee - the channel lowered or the thread closed between the two - leaves what the command
did without its call ([CHANNELS.md](CHANNELS.md#its-threads)). A call the channel took and the
command then failed stays recorded with how it failed (heard by the agents where its operation is
heard, as `/workspace run`'s is), as a model's refused call stays in its transcript. **A command
that records its call answers by that call alone** (issue 690): its result is what it tells, so its
issuer is told nothing beside it, how it failed neither - the reply carries no output and no error
(`CommandVisibility::Call`, as `CallRecord::ended` answers); a model's call is answered by its
result as every call of its model.

A person's line goes wholly through the session's operations: the operation it begins, as far as
they may see it, its arguments read by that operation's parameters - which `/help` shows them
anyway -, then the operation invoked by its name, which asks `ShowCommand` again and then
`ExecuteCommand`; so a command they may see but not run refuses arguments it does not read before
it refuses them.

A command the user may not see is answered exactly like an unknown one, so hidden commands cannot be
found by trying names, by their names and their short forms alike, nor listed in a group. Whatever
the command does is checked on its own as well, in the issuer's context - the one their views of the
session read in, too (`UserActor::security_context`): `/agent wakeup` asks for `WakeChannel`,
`/agent cancel` for `CancelChannel`, as cancelling over REST does. `/participant nudge` asks nothing
more: it asks someone to respond, as an `@`-mention does, which asks nothing of the policy either.
`/participant add` asks what taking someone in asks
(`session::procedure::participant::TakeIn::added`: `UpdateSession` unless they are in the session
already, `UpdateChannel`), `/participant remove` what reading the channel and taking someone out of
it ask (`LetGo::removed` with the channel: `UpdateChannel`, `LeaveChannel` for oneself), `/agent
create` what making an agent asks (`AgentManager::create`), and `/agent delete` what reading the
session's agents and deleting one ask (`AgentManager::delete`: `DeleteAgent`), so whoever reads the
channel sees them, and those without the right are refused on running them. `/participant list` asks
what reading the channel asks, as its view does, and `/agent list` what reading the session's agents
asks (`SessionView::agents`): an agent the issuer may not read is neither listed nor deleted by
name. `/agent usage` asks what reading the channel asks, as `/participant list` does - nothing of
the agents themselves (`ParticipantView::usage`). `/channel list`, `/channel describe` and `/channel
notes` ask what reading the session's channels asks - the notes nothing of the agents that wrote
them (`AgentNotesBoard`, of the notes' plugin); a channel read in part shows what of it was released
(issue 655) -, and `/channel rename`, `summary` and `briefing` what changing the channel they are
issued in asks (`UpdateChannel`). `/channel create` asks what making a channel asks
(`session::procedure::channel::Create`: `CreateChannel`, `UpdateSession`), with the issuer alone in
it, `/channel delete` what reading the channel named and deleting it ask
(`session::procedure::channel::Delete`: `DeleteChannel`, `UpdateSession`), and `/channel join` what
joining it asks, through the session (`TakeIn::joining`: `JoinChannel`). `/channel leave` asks what
leaving asks (`LetGo::leaving`: `LeaveChannel`), and with an agent named what reading the channel
asks besides. `/workspace run` asks what an agent's tool asks in the workspace, in the issuer's name
(`WorkspaceController::shell_in`): reading the session and the channel, the workspace usable there,
`WriteWorkspace`; and its call what every message asks as the channel admits it.

A command is issued in a thread of its channel (`CommandContext::thread`, issue 602), the one its
issuer names, the line where none is named: what it sends happens there. A `/participant nudge` asks
in it, of someone who takes part there; a `/workspace run` says its call there; a command of an
agent is asked of an agent that takes part there, and rejected at the channel's door otherwise; a
channel-wide answer is announced there. `/agent wakeup` without an agent wakes the thread it is
issued in and ends its quiet - in the line, the whole channel (issue 595), as stopping from the
line's view stops the whole channel. `/agent cancel` without an agent ends the turns of that
thread - in the line, of the whole channel - and keeps it quiet, as the stop buttons of the web UI
do.

### Private or channel-wide answers

A command answers the issuer alone (`/help`, `/participant list`, `/participant nudge`,
`/participant add`, `/participant remove`, `/agent list`, `/agent create`, `/agent delete`, `/agent
usage`, the group `channel`), the whole channel (`/agent wakeup`, `/agent cancel`), or by the call
it recorded (`/workspace run`, `/start subagent`, `/ask subagent`, `/end subagent`, issue 690): its
result, where the call was made, how it failed included - the issuer is answered nothing beside it,
no error either (`CommandVisibility::Call`). That `/participant add` brought someone in or
`/participant remove` took someone out, the channel tells everyone anyway. A channel-wide answer is
announced by the issuer's actor as `CommandExecuted`, forwarded to the users only, and kept in the
history. The issuer gets the answer back from `execute_command` either way, since the channel never
routes an envelope back to its sender; the REST response carries it only when it is private, since
the web UI receives the announcement on its stream. An operation of an agent answers later, on the
stream, as the call's result; what only its invoker sees is routed to them, and to whoever may read
the agent's context.

### Naming an agent

Every command that names someone - taking part in the channel, or an agent of the session - names
them by one rule (`value::name::named`, `command::named_one`). The text is taken as a name first,
compared as names are; only if it is nobody's name is it taken as a handle, with or without its `@`,
normalised as a mention is. A handle is coarser than a name, so it can name several; a command then
refuses with their names rather than picking one. What it is sought among is the command's:
`/agent wakeup`, `/agent cancel` and `/participant nudge` act on an actor, and seek among those
running; `/participant remove` seeks among those `/participant list` lists, as the issuer reads the
channel, so that it also removes one that cannot run - but one that no longer exists, which has no
name to be named by; `/channel leave` among the agents of the issuer's own among them,
`/agent usage` among every agent of them; `/agent delete` seeks among the agents `/agent list`
lists, taking part or not. A channel is named by its whole name, which is the only one of its
session (`/channel describe`, `/channel notes`, `CommandContext::channel_view_or_named`); one the
issuer may not read is answered like one that does not exist. `/channel delete` deletes the channel
it is issued in as well, and `/channel leave` takes the issuer out of it: a command runs in the
issuer's call, not in the channel, so its answer still reaches them. `/channel join` alone does not
seek among the channels the issuer reads, since who may join a channel reads nothing of it before
they did ([SECURITY.md](SECURITY.md#access-lists)): it takes the running channel of that name, and
answers one the issuer may not join - by its access list, or not cleared for it -, or that does not
run, like one that does not exist.

Who is to be brought into the channel does not take part in it yet, so `/participant add` looks
further, by the whole name (`SessionView::candidates`, issue
[555](../issues/555-no-command-brings-an-agent-into-a-channel.md)): among the users and agents the
issuer may read, the nearest from the channel - the channel's scope, the session with its
participants wherever they lie, the issuer's own agents, the global scope with the users. One that
is shadowed by a nearer one of the same name is not reached by the command; the web UI's dialog
still lists it. Several equally near - a user and a global agent of one name - are refused with
their names. An agent of another user that does not take part in the session is not found, and a
name the issuer may not read is answered like one that does not exist. `/agent create` finds its
personality the same way from the channel (`Views::personality_named`), the innermost first. A
command that takes two names takes the last `as` as what separates them, by the rule of its line
(above): `/agent create Reviewer as Bob`; `/subagent`, whose personality is followed by the brief,
takes a personality of one word.

### A command run in the workspace

`/workspace run <command>` runs a shell command in the session's workspace, through the shell of the
channel it is issued in (issue 587) - as an agent's `run_command` runs, so the process is the
channel's, bounded and ended as every process there ([WORKSPACE.md](WORKSPACE.md#processes)). Both
run it the one way a command is run (`caelumora_api::workspace::shell::run`): the tool follows it
for a while and hands one still running back, this command until it ends. They are two operations
over that one effect - the model's work and a person's act told to the channel -, and stay two
([TOOLS.md](TOOLS.md#the-workspace)). `/workspace run` records the command as a call the issuer made
as it starts (`CommandContext::record_call`): their message without words, carrying the call of
`run_command` - its presentation `shell`, its description the tool's (`run_description`) -, and
once the process ended its result in a message of its own, the end of the process's output as the
tool gives it, classified as the workspace - or how it failed. The others hear both, the agents
too, and nobody is asked to respond (see [CHANNELS.md](CHANNELS.md#acting-in-a-channel)). It
answers the issuer by that call alone. Dropped before, it kills the process, and the call is
answered as interrupted.

### Functions

A function (`Function`, `caelumora_api::function`, issue 645) is an operation that needs no host:
neither an agent's turn nor the kernel. It is carried out alike whoever invokes it - an agent's
model calls it as a tool ([TOOLS.md](TOOLS.md#functions)), a person gives it as a command -, so a
component that gives functions (`FunctionProvider`) is configured where either host takes it: for a
personality, or among the commands (`AppConfig::commands`, `SessionTemplate::components`). Among the
commands, every function of a component is a command of the channel
(`command::function::FunctionCommand`), in the session's set: one a person may invoke (`Invokers`)
is found by its name, seen and run as every command is (`ShowCommand`, `ExecuteCommand`), given the
argument object its parameters read of the line, and its result told to the issuer alone, as the
function words it for a person (`Function::tell`: by default a text as it is, anything else as
JSON); what it fails with is the command's (`InvalidArguments`, `Failed`). `calculator` gives
`/calculate 2 + 2` so, telling `4`, `echo` `/echo <message>`, telling the message; neither is among
the default commands. A function an agent's personality names is its model's tool alone, never an
operation of the agent a person has it carry out: a person who wants a function gives it as a
command of the session, where it is among them. One a person may not invoke - its model's alone - is
a hidden command there: never found nor listed by a person, but in the set, taking its name, so that
another command of that name keeps the session from starting and an agent's operation of that name
is left out (`told_apart`).

### The session's operations for agents

An agent's model is offered the session's operations its personality names (issue 645): the
component `session_operations`, of `InternalAgentLibrary`, with the parameter `operations`, the
names a model calls them by (`channel_create`, `participant_add`) - none unless named, no "all". The
component asks the kernel which of them the agent may invoke and see in its channel
(`SessionOperationsReader`), as a remote side is asked for its tools, and each call is carried out
by the kernel (`SessionOperationsWriter`), bound to the agent's work as the workspace's reader and
writer are:

*   **in the agent's context** - the agent acting for its owner -, `ShowCommand` and
    `ExecuteCommand` asked as for a person, and whatever the command does asked so as well: an
    agent does only what its owner may;
*   **reading from its place**, as everything an agent's work reads: a channel its channel reads
    nothing of is none it finds, one it reads in part shows what such a channel shows (see
    [CONFIDENTIALITY.md](CONFIDENTIALITY.md#reading-a-channel-in-part));
*   **in a thread it takes part in** - another is answered as an unknown operation;
*   **as a call**, admitted and approved by the policy of calls
    ([APPROVALS.md](APPROVALS.md#the-policy-of-calls)): what changes the session - `channel create`,
    `delete`, `join`, `leave`, `rename`, `summary`, `briefing`, `participant add`, `remove`,
    `agent create`, `delete` - declares that it needs approval, which only a model's call reads; a
    place's rule holds as for every call. What it does in the channel it is invoked in -
    `participant add`, `remove`, `channel rename`, `summary`, `briefing` - is heard there with its
    result (`heard`, issue 652); the rest is work. Its result is what the command told, classified
    as the channel.

Bound to persons by their nature, and offered to no model (`Invokers::Person`): `/help` - a model
has its tools -, `/agent wakeup` and `/agent cancel` - which end or begin a thread's quiet and an
agent's own turn (issue 649) -, and what sends in the issuer's name, `/participant nudge` and
`/workspace run`, besides `/channel notes`, whose counterpart is the agents' `read_notes`. A channel
an agent makes is founded by the agent - the participant acting, not whoever began the chain -,
owned by its owner. Not offered: making a session, which is no command of a channel; and the
operations of other agents, which an agent does not invoke.

### Sub-agents

Sub-agents are operations of the session (issue 690), not tools: `start subagent`, `ask subagent`
and `end subagent`, commands of the session's component `subagents`, brought by the plugin
`caelumora-subagents` (issue 558), which a person gives as commands and an agent's model calls as
`start_subagent`, `ask_subagent` and `end_subagent`, where its personality names them in its
component `session_operations` ([above](#the-sessions-operations-for-agents)) - one implementation,
whoever gives them. They hand a task to a sub-agent: a new agent of one of the personalities the
session's component lists (`personalities`, required), which works on the brief apart, in a thread
of its own hung at the message that carries the call, and gives back only what came of it. Starting
does not block: the call returns at once, telling its giver - a person and a model alike, in one
result - the sub-agent's name and thread and that nothing more is needed until the answer, and what
the sub-agent answers is given to its giver to read where the thread was opened, once it is there -
as the kernel's delegate gives it (see [CHANNELS.md](CHANNELS.md#delegating-into-a-thread)): the
answer of its turn alone - its last message, calling no tool -, bounded in length (issue 619), never
the remarks it made on the way, so that the giver's context holds the result and not the steps of
the work. Of the agents, the giver alone hears it; every person sees it in the line. The sub-agent
is told so with each brief (see [AGENT-TURN.md](AGENT-TURN.md#what-is-given-to-read)); an answer it
writes in a message that calls a tool ending its turn (`turn_end`: `stop`, `bye`) is no answer and
is not given back, so the terminal's helper has none of them. `ask subagent` gives it more to read,
`end subagent` ends it: its thread, which owns it, closed with it
(`session::procedure::thread::Close`, issue 598) - let go from its channel and its session, the
agent deleted, never purged, the thread closed last. What is given back names the brief it is of, by
the message carrying the call that gave it, and what came of it (`GivenBack`, see
[CHANNELS.md](CHANNELS.md#delegating-into-a-thread)), so that a frontend shows each brief with what
came of it - told apart by that message and the sub-agent's thread, since one message of a model may
carry the calls of two sub-agents. Both name the sub-agent by its name (`curious-researcher`, unique
in its channel, since no name the channel had is given again) or by its thread. An agent asks again
in the turn that read its answer: one it leaves without a word then is let go (issue 598), named
again `NoSubAgent`, to be ended with its thread; a person ends no turn, so theirs waits for a
further brief or its end - until they end it or leave the thread it was opened at. A brief still
open as it is ended is dropped - if its leave came first, the giver is given back that it left
before it answered. Asked before it answered, what a sub-agent is given waits behind the brief and
is answered after it, on its own. A sub-agent is asked from the thread it was started in alone, as
the channel gives a delegated thread briefs from where it was opened alone, where what it answers is
given back (issue 690); and it is ended from there alone, the sub-agents' own rule
(`require_ended_from`), so that it is ended where its work is followed. Elsewhere, its giver is told
as a failure to do it there. In the turn that gave it a brief, asking it is refused - its answer
cannot come before that turn ends -, told the model as a failure with what to do instead (issue
616): an invocation carries the turn of a model's call (`TurnCall`), which the channel's delegation
keeps for its last brief (`Delegation::briefed_in`) and refuses a further brief from (see
[CHANNELS.md](CHANNELS.md#delegating-into-a-thread)); a person's brief has no turn. A sub-agent may
be an external agent too (issue 591): where its remote task outlives the request it was given the
brief in, the giver is first given back that the answer follows - no word of its own due on that -,
and the task's end later as the answer.

They act in the giver's context (`SubAgents`, built for each call from the command's context): the
giver gives, whom it acts for owns the sub-agent, made in the channel's scope, of the personality of
that name they find from the channel - the innermost they may read, as `/agent create` finds one -,
cleared no wider than the giver (issue 597: where an agent is limited, every role the personality
names is named by its limit too; refused as an argument, since another personality may do; a person
is limited by nothing), named by an adjective and the personality, never by a name the channel has
had. Only the giver asks or ends a sub-agent. They are bounded by the limits the operator sets in
the plugin's section of the configuration (`plugins.subagents`, issue 597): no more sub-agents open
at once in a tree of a channel - a giver and all that descend from it there, those let go not
counted - than `max_open`, refused as an argument, since ending one makes room; none deeper than
`max_depth`, refused as not permitted - a person is at depth 0; by default, a sub-agent starts none
of its own. What the access policy refuses is answered as a refusal, saying what was refused and not
by which rule; anything else as users are told it - a giver that may not reach its own channel
among them, which is not found, as a channel one may not reach is. The list of personalities is the
session's, one for everyone in it; what a model is told of the operations is written once for the
session, in the catalogue's default variant (`subagents.tools.subagents`), not in the variant of
its model.

A person starts one by `/subagent <personality> <brief>`, the short form of `start subagent`. The
line names the personality by its first word, compared as names are; the rest is the brief, so that
a personality whose name holds a space is started by a model alone. Their call is recorded as their
message as the command begins (`CommandContext::record_call`), which the agents do not hear - the
operation is no public act (`heard: false`) - and every person sees; the thread hangs at it, in the
thread the command was issued in, where what the sub-agent answers is given back to them, and its
result follows as a message of its own - how it failed, where it did. Their `ask subagent` and
`end subagent` are recorded alike. A start dropped before its result - the request cancelled - has
their call answered as interrupted, while the start, one procedure carried out in a task of the
executor's so that no sub-agent is left half started, runs on: the sub-agent is started all the
same, its thread hung at the call.

**Starting a sub-agent needs no approval**, unlike what else an operation of the session makes or
changes - a deliberate exception (issue 690): it is bounded by the session's list of personalities
and by the operator's limits (`max_open`, `max_depth`). A place's rules can still ask for a call of
it, as for every call ([APPROVALS.md](APPROVALS.md#the-policy-of-calls)).

**One result, told two ways.** The three answer a person and a model alike with one JSON object: the
sub-agent's name (`subagent`), its thread (`thread`), and under `started`, `asked` or `ended` the
catalogue's text that tells its model what to do meanwhile (issue 616) - a person by their recorded
call alone, as every command that records its call. Their calls are presented `subagent`
(`PRESENTATION`): where a frontend shows such a call - found by the operation's presentation, not by
its name -, it builds a person's sentence of the JSON - "curious-researcher works on the brief", "…
was asked", "… was ended" -, with the way to its thread - a link to its pane in the web UI, the
beginning of its id in the terminal -, not the words the model is told (`SubAgentTold` of
`caelumora-subagents`); the JSON as it is only where it cannot be read. This difference is
deliberate: a person and a model are given the same result, each in the words that serve them. The
web UI shows the brief a start or an ask gave as a task, with where it stands and what its giver
may do with it, as what is given back of it says ([WEB-UI.md](WEB-UI.md#a-channel)).

## Operations of an agent

Some commands act on an agent rather than on the channel. An agent's state in a channel has one
writer, its actor there, so such a command is not run by the session but carried out by the agent
itself, as the person's call of one of its operations (issue 645).

An operation of the agent's tools a person may invoke (`Invokers`) - `/skill` gives it a skill,
`/compact` compresses its context, `/memory` and
`/private-notes` show what it recalls, to whoever invoked them and whoever may read its context,
`/write note`, `/remember` and their kin write what it keeps - is one of its commands, by its name
and its short forms. A request for it is carried out as the person's call of the operation, in a
call turn of its own ([AGENT-TURN.md](AGENT-TURN.md#a-call-turn)): made with the arguments its
parameters read of the line, admitted, approved, run, classified and withheld as a model's call is,
the person who answers for the agent agreeing by invoking it
([APPROVALS.md](APPROVALS.md#the-policy-of-calls)), and recorded as the agent's message carrying the
call and its result. Where a tool and a person's own route reach one effect of the kernel, or where
a tool names what it reaches by the agent's transcript, the tool is the model's alone: the tools of
the workspace, as a person reaches the workspace in their own name, by `/workspace run` and the REST
server's files; the agent's reading of the notes and of another channel's history (`read_notes`,
`read_history`), as a person reads a channel's board and its history in their own name, by `/channel
notes`, the REST server, the web UI and the terminal; and the tools of the attachments, which name
an attachment by the number the agent's transcript gives it. Others stay anyone's: what acts on what
the agent alone keeps or knows - its memory, its notes, its skills, its context -; the tools that
reach outside - the web's, the images', MCP and OpenAPI -, until they become functions with a
context; `publish_artifact`, the only route to an artifact; and `create_skill` and `update_skill`,
which write a skill of the agent's owner's with a scope, no twin of the REST server's, which writes
a person's own.

*   **Of its tools.** A component of the personality offers them as tools (`ToolProvider`), each
    declaring who may invoke it (`Invokers`); there is no other kind of an agent's command. Of the
    operations a person may invoke, one that a line could not tell from one before it is left out
    (`told_apart`, issues 37, 645), and of that the agent warns once, as it is built, for the
    tools it has then; one a remote side discovers later is left out unlogged. One that a line
    could not tell from a command of the session is left out too, and of that the kernel warns
    once, as it builds the agent's actor, for the tools it has then. An external agent carries out
    no operation a person invokes - it has no turns of a call and no tools here. Of a line no agent
    here carries out for the person, one that could be an agent's operation and names one carrying
    out none they may invoke is refused, saying so; one that names none or several, or that is begun
    by a command of the session or one of its groups as the person sees them, is unknown - begun by
    a command they may not see, it is answered as one no command begins. Whom such a line names is
    the word after the operation, taken to be the words before its first handle where these may form
    an operation's name.
*   **Always addressed.** A command of an agent names its agent - `/memory @bob`; `@all`, or
    `@channel`, as for a mention, names every agent that carries it out and takes part in the
    thread the command is issued in (issue 602), as a handle names only such an agent. Without a
    handle, or with one that names no such agent, it is refused with the handles to choose from;
    with one that names several such agents, it is refused naming them.
*   **Invoked.** `InvokeOperation` carries the operation and the attributes of the agent and of the
    channel, asked in the issuer's context as they are offered the operation and again as the
    channel admits the request. Under the ownership policy it is granted to whoever takes part in
    the channel (see [SECURITY.md](SECURITY.md#the-ownership-policy)); whether a person's call
    needs the agreement of whoever answers for the agent is the call's question
    ([APPROVALS.md](APPROVALS.md#the-policy-of-calls)). Who may not invoke an operation finds it
    unknown, also at the door.
*   **Sent, then made a call.** The issuer's actor asks the session's commands first, then the
    agents of the channel, each splitting the line by its own operations: an agent is asked if the
    line begins with one of them and the word after it names the agent or a group of them. The
    request names the operation by its name. Which of an agent's operations the issuer sees, the
    channel answers from the agent's list (`ChannelLoop::commands_of`), so it answers at once while
    the agent is busy. Whether the issuer may ask for it is decided at the channel's door, as it
    admits the request (issue 516): only from a user, to an agent taking part that has the
    operation, and only if the issuer may invoke it; what is rejected is answered to the issuer
    alone (`EventRejected`). The moderator routes an admitted request to that agent alone. A quiet
    channel delivers it as well; one read back from the history for the agent is admitted again,
    with the issuer's rights as they are then, and left out if it is not.
*   **Where it came.** The agent takes in what it was told up to the request, makes the call, and
    takes in the rest once its turn ended or waits for a person, so that what was said before and
    after stands around it in its transcript as in the history. A request wakes nobody and is
    carried out asleep as well; the agent does not respond to it. One that comes during a turn
    waits for it.
*   **Answered and recorded.** The call's result is the answer, shown and withheld as its operation
    declares, the whole call to its invoker besides. What agents carried out as commands before
    (`CommandExecuted`, `CommandFailed` of an agent) stays in the histories as records of old;
    no agent sends them any more.
*   **Listed.** `/help` lists the agents' operations after the channel's commands, each with the
    handles of the agents that carry it out; the participant snapshots carry them for completion.

## Built-in commands

| Command | Short form | Of | Component | Arguments | Answer | What it does |
|---|---|---|---|---|---|---|
| `/help` | - | the channel | `help` | `[topic]` | private | Lists the commands the user may use - the channel's and the agents', and in the terminal its own -, those of a group, or describes one. |
| `/participant list` | - | the channel | `participant` | - | private | Lists who takes part in the channel: their names and handles, whether users or agents, and an agent's personality. |
| `/participant add` | `/add` | the channel | `participant` | `<name>` | private | Brings the user or agent named into the channel, and into the session first if not in it yet; they see the whole history ([CHANNELS.md](CHANNELS.md#taking-someone-into-the-session)). |
| `/participant remove` | - | the channel | `participant` | `<participant>` | private | Removes the participant named from the channel; they stay in the session. |
| `/participant nudge` | `/nudge` | the channel | `participant` | `<participant>` | private | Asks the participant named to respond to the conversation as it stands, without a message ([CHANNELS.md](CHANNELS.md#nudging-someone)). |
| `/agent list` | - | the channel | `agent` | - | private | Lists the agents of the session the user may read - those taking part, and those lying in its scope -, with their personalities and whether they take part in the channel, the session or neither. |
| `/agent create` | - | the channel | `agent` | `<personality> [as <name>]` | private | Makes an agent of the personality named, in the session's scope - in the channel's for a personality of the channel's scope -, named after the personality unless named; `/participant add` brings it in. |
| `/agent delete` | - | the channel | `agent` | `<agent>` | private | Deletes the agent of the session named, among those `/agent list` lists; one taking part rests in its channels until it is restored. |
| `/agent wakeup` | `/wakeup` | the channel | `agent` | `[agent]` | channel-wide | Wakes the sleeping agents of the channel - of the thread it is issued in, if not the line -, or the one named. |
| `/agent cancel` | `/cancel` | the channel | `agent` | `[agent]` | channel-wide | Ends the turns of the agents of the channel - of the thread it is issued in, if not the line -, keeping it quiet, or the turn of the one named, and tells whose turn it ended; they stay in the channel, and an approval a turn waited for is withdrawn. |
| `/agent usage` | - | the channel | `agent` | `[agent]` | private | Tells how full the context of each agent taking part in the channel is, or of the one named - its tokens against its size, where known - and the input and output tokens of all its calls; without an agent, adds up the calls of them all. |
| `/channel list` | - | the channel | `channel` | - | private | Lists the channels of the session the user may read: whether it is this one, whether the user takes part, and its summary - a channel they read in part marked "read in part", without its summary (issue 655). |
| `/channel describe` | - | the channel | `channel` | `[channel]` | private | Describes this channel, or the one of the session named: its summary, briefing, classification and language - of a channel the user reads in part neither summary nor briefing (issue 655). |
| `/channel notes` | - | the channel | `agent_notes` | `[channel]` | private | Shows what the agents noted in this channel, or in the one of the session named, by their authors - read as the channel's, as a notice board is ([MEMORY.md](MEMORY.md#notes)). Brought by the notes' plugin, in no default of the configuration: a session has it where its components name it - the seed's bundle `session-basics` - or the configuration's commands do, as the terminal's (issue 607). |
| `/channel create` | - | the channel | `channel` | `<name>` | private | Makes a channel of the session, with the user alone in it and an approver deciding by `Any`, as the web UI's dialog makes one. |
| `/channel delete` | - | the channel | `channel` | `<channel>` | private | Deletes the channel of the session named, also this one; it can be restored. |
| `/channel join` | - | the channel | `channel` | `<channel>` | private | Joins the channel of the session named, if the user may join it. |
| `/channel leave` | - | the channel | `channel` | `[agent]` | private | Leaves this channel, or takes the user's own agent named out of it; they stay in the session ([CHANNELS.md](CHANNELS.md#leaving-a-channel)). |
| `/channel rename` | - | the channel | `channel` | `<name>` | private | Renames this channel. |
| `/channel summary` | - | the channel | `channel` | `[text]` | private | Says in a line what this channel is for, its briefing kept; without a text, removes it. |
| `/channel briefing` | - | the channel | `channel` | `[text]` | private | Says what an agent should know before it works in this channel, its summary kept; without a text, removes it. |
| `/workspace run` | `!` in the terminal | the channel | `shell` | `<command>` | its call | Runs a shell command in the session's workspace until it ends, and puts it with its output into the channel as the user's call ([above](#a-command-run-in-the-workspace)). In no default but the terminal's. |
| `/start subagent` | `/subagent` | the channel | `subagents` | `<personality> <brief>` | its call | Starts a sub-agent of a personality the session's component lists on the brief, in a thread of its own hung at the issuer's call, recorded as theirs; what it answers is given back to them there ([Sub-agents](#sub-agents)). |
| `/ask subagent` | - | the channel | `subagents` | `<subagent> <brief>` | its call | Gives a sub-agent the issuer started more to read, named by its name or its thread, from where it was started; the call recorded as theirs. |
| `/end subagent` | - | the channel | `subagents` | `<subagent>` | its call | Ends a sub-agent the issuer started, named by its name or its thread, from where it was started: let go, its thread closed. |
| `/load skill` | `/skill` | the agent | `skills` | `@agent <name>` | channel-wide | A person's call of `load_skill`: gives the agent a skill, its text into the agent's transcript in the issuer's name ([SKILLS.md](SKILLS.md)). |
| `/list skills` | `/skills` | the agent | `skills` | `@agent` | channel-wide | A person's call of `list_skills`: lists the skills the agent may load here. |
| `/private-notes` | - | the agent | `private_notes` | `@agent` | the invoker, and whoever may read the agent's context | A person's call of `private-notes`: shows the private notes it recalls here - of this channel, and of the session's other channels as far as they may be told here ([MEMORY.md](MEMORY.md#private-notes)). |
| `/memory` | - | the agent | `agent_memory` | `@agent` | the invoker, and whoever may read the agent's context | A person's call of `memory`: shows what it recalls of its memory here, as far as it may be told here ([MEMORY.md](MEMORY.md#agent-memory)). |
| `/write note`, `/update note`, `/revoke note`, `/reclassify note` | - | the agent | `notes` | `@agent …` | channel-wide | A person's call of `write_note` and its kin: has the agent write, change, revoke or reclassify a note on the channel's board, as its model would ([MEMORY.md](MEMORY.md#notes)). |
| `/write private note`, `/update private note`, `/revoke private note`, `/reclassify private note` | - | the agent | `private_notes` | `@agent …` | the invoker, and whoever may read the agent's context | A person's call of `write_private_note` and its kin: has the agent change its private notes here ([MEMORY.md](MEMORY.md#private-notes)). |
| `/remember`, `/update memory`, `/forget`, `/reclassify memory` | - | the agent | `agent_memory` | `@agent …` | the invoker, and whoever may read the agent's context | A person's call of `remember` and its kin: has the agent change its memory ([MEMORY.md](MEMORY.md#agent-memory)). |
| `/compact` | - | the agent | `compaction` | `@agent` | channel-wide | A person's call of the operation `compact`: compacts the agent's context now rather than when it is too full, as the agent does on its own ([AGENT-TURN.md](AGENT-TURN.md#compaction)). |
| `/exit` | `/quit` | the terminal | - | - | - | Ends the program, the session shut down in order. |
| `/channel switch` | `/switch` | the terminal | - | `[channel]` | - | Talks in another channel of the session the user takes part in; without one, tells where the user could. |
| `/session list` | - | the terminal | - | - | - | Lists the sessions of the directory, the one spoken in last first, the one talked in marked. |
| `/session new` | `/new` | the terminal | - | `[template]` | - | Starts a session from the template named, or the program's, and talks in it; the one left is stopped. |
| `/session resume` | `/resume` | the terminal | - | `<id>` | - | Continues the session of the directory whose id begins so, and talks in it; the one left is stopped. |
| `/session delete` | - | the terminal | - | `<id>` | - | Deletes the session of the directory whose id begins so, not the one talked in; it can be restored. |
| `/agent retry` | `/retry` | the terminal | - | - | - | Asks for the answer under way, the turn given up, or the last answer of an agent in the thread followed again. |
| `/approval approve` | `/approve` | the terminal | - | `[id]` | - | Approves the call asked of the user, or the one waiting for approval whose id begins so ([APPROVALS.md](APPROVALS.md)). |
| `/approval deny` | `/deny` | the terminal | - | `[id]` | - | Denies the call asked of the user, or the one waiting for approval whose id begins so. |
| `/question answer` | `/answer` | the terminal | - | `[id]` | - | Asks the questions put to the user whose id begins so, or those put aside, one by one. |
| `/question decline` | `/decline` | the terminal | - | `[id]` | - | Declines the questions asked of the user, or those put to them whose id begins so. |
| `/thread list` | - | the terminal | - | - | - | Lists the threads open in the channel talked in, numbered: whose sub-agent's, who takes part, where it hangs - of one started by `/subagent`, no words, since it hangs at a call, which says nothing in words. |
| `/thread follow` | - | the terminal | - | `<thread>` | - | Follows a thread of the channel talked in, by its number in `/thread list` or the beginning of its id: what its view shows is printed, and what is typed goes there. |
| `/thread line` | - | the terminal | - | - | - | Follows the line of the channel talked in again. |
