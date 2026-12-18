# Patterns

The catalogue of the patterns Caelumora is built by: each entry is the rule in a sentence or two,
what it rules out, and where it is described. It is read before every design, so that a new piece
is built like the ones there are. A plan names the entry each new piece follows; a piece that
follows none is an architecture question (see [AGENTS.md](../AGENTS.md#decisions)). The rules,
with their reasons and exceptions, stay in the documents linked; where an entry and its document
differ, the document holds, and the entry is corrected. An entry whose rule the code does not keep
yet says so and names its issue.

## Where to start

| To ... | use |
|---|---|
| keep a new kind of document | [Entity and store](#entity-and-store), [Manager](#manager) |
| change what an entity is: its name, rules, access | [Controller](#controller); a session's, `procedure::session::Update` |
| change what a channel's state records | [State controller](#state-controller) |
| change what has to hold other objects against such changes: a session's or a shared project's lifecycle, a channel, a thread, someone's part | [Procedure](#procedure) |
| react to what another object announced | [Follower](#follower) |
| bring a stopped object in line with what changed | [Reconciled as it starts](#reconciled-as-it-starts) |
| show a client something | [View](#view) |
| check a permission | [Who acts enforces](#who-acts-enforces) |
| give an agent a capability | [Component and facet](#component-and-facet) |
| offer an agent's work a service of the kernel | [System service](#system-service) |
| add a kind in a plugin | [A plugin extends](#a-plugin-extends) |

## Layers

Who may use what: each layer uses what its row names, and that only through what it offers.

| Layer | uses | never |
|---|---|---|
| **Frontends** - REST server, terminal | views to read; procedures to change structure; managers for the lifecycle of kinds without procedures; a controller of an agent, a user, a workspace or a project for one act; the running channel they opened (`channel_for`), for what they do in it | a store, a policy; a controller kept beyond its act - but the terminal its user's own |
| **Views** | the stores and loops they reach, asking at every edge in the viewer's name | anything that acts |
| **Entry points** - frontends, commands, a plugin's writer, the session follower | procedures, carried out by the `ProcedureExecutor` | carrying out a structural change by the building blocks themselves |
| **Procedures** | the `Lifecycle` of a kind, controllers, the objects found (`SessionAt`, `ChannelAt`) and their building blocks; the stores, to read | another procedure; announcing anything |
| **Running objects** - `SessionLoop`, `ChannelLoop`, actors | the controllers of their own objects | acting on other resources for their callers; a second account of what a controller holds |
| **Managers and controllers** | stores, event bus, policies - held, not fetched | a view or a loop as parameter: they take coordinates or documents |
| **Stores** | backends, the `Policies` | - |
| **Agent side** - libraries | the kernel's API alone: `ActorRuntime`, `WorkRuntime`, `ComponentContext`, `Situation`, `Turn`, readers and writers | the kernel, `caelumora-security`, `caelumora-store` (`scripts/library-deps.sh`) |

Details: [ARCHITECTURE.md](ARCHITECTURE.md),
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#running-objects-and-their-entities).

## Documents and state

### Entity and store

A long-lived document is an entity in the `EntityStore`; what changes while a session runs is state
in the `StateStore`. Who may do what with an entity is checked once, in `caelumora-store`, for every
backend alike.
**Not:** checks in a backend; reading the store past the views to show something.
[STORAGE.md](STORAGE.md)

### One writer

Every document and every kind of state has exactly one writer, which stores a change first and
announces it afterwards. A document's writer writes on the revision it read; refused as outdated,
it reads again and applies its change once more.
**Not:** a second place that changes the same document or state; announcing before storing.
[ARCHITECTURE.md](ARCHITECTURE.md#state-and-persistence)

### Whoever changes announces

The method that makes a change announces it: a manager what it makes, deletes and restores, a
controller what it writes, a running object what it starts and stops. An announcement need not
carry what changed.
**Not:** a procedure announcing.
[ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers)

### Manager

The one owner of a kind's lifecycle - `create`, `delete`, `restore`, `purge` -, carried out by the
kind's `Lifecycle`, which it holds: stored and announced, asked ahead, the holder of the scope
guarded, what is kept behind removed, the companions with it. Where its changes hold objects
against each other - sessions, their channels, shared projects -, each verb is a procedure carried
out by that `Lifecycle`, a holder's by the one cascade (`procedure::holder`).
**Not:** verbs named with the kind (`delete_agent`); a kind's attributes written by its manager -
they are its controller's; a kind's lifecycle changed past its manager;
companions, holders or what is kept behind ordered by hand; a register of what runs in a manager -
the sessions that run are the `SessionRegister`'s; the writers the memory's and the notes' managers
keep are none, they hold what a commit needs.
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#a-modules-manager)

### Deleting is an event

Deleting and restoring are events of an entity's lifecycle, visible with all their consequences:
deleting takes the entity out of everything it took part in, restoring brings it back as a new
event, where that is still possible. Not kept yet: a deleted agent rests in its channels (issue
[669](../issues/669-a-deleted-agent-rests-in-its-channels.md)).
**Not:** an entity left listed for every reader to check its mark; restoring as undoing.

### Controller

The one writer of an entity's attributes, for every kind changed through the kernel: holding it
live where running sessions hold it (`LiveDocument`), as stored otherwise (`StoredDocument`);
every setter enforces all that a change of its own document asks, stores, takes it over and
announces it. The shared ones - of an agent, a user, a workspace, a project - are handed out only
to whom may read their document, as a stored document's is, a plugin's kind's by its plugin's
manager; a session's and a channel's are reached by their procedures or their loop. The memory's
and the notes' hold no document of `Writing`'s but a commit of their own, and are kept by their
managers, one per document in the instance, as they hold its numbers and its lock - handed out
without a check, each read and write asked by the store.
**Not:** asking what concerns other objects - that is the procedure's, but for the companions its
document has follow each change (`Companion::follow`), and a session's or channel's taking one
it lets go out of the group of its participants first (`ParticipantGroups::removing`); a frontend
keeping one beyond its act.
[STORAGE.md](STORAGE.md#controllers)

### State controller

The one writer of a channel's state (`ChannelStateController`) or a user's in a channel, whether
its object runs or not; an agent's state in a channel is its actor's. It asks no permission:
whoever asks it for a change has asked.
**Not:** the running loop changing the state itself, or keeping an account of it beside the
controller.
[ARCHITECTURE.md](ARCHITECTURE.md#state-and-persistence), [STORAGE.md](STORAGE.md#controllers)

### One holder per fact

Every fact has one holder; everything else reads it, or is a projection of it, derived where it is
read.
**Not:** a copy kept in step by hand - who takes part where, held by the actor, the moderator and
the history at once.
[ARCHITECTURE.md](ARCHITECTURE.md#state-and-persistence)

### Spec

What a caller chooses of a new entity is a `…Spec`, taken by the method that makes it; required
parts go to its `new`, the others are public fields with defaults.
**Not:** a spec holding what the manager sets (id, owner, times); a parameter per option.
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#a-modules-manager)

### Records are not recomputed

Digests, resolved mentions, whom an entry of a history went to and what a newcomer was given of it
are fixed when they arise and stored, so that a later change of scheme, name or attendance cannot
rewrite the past.
**Not:** deriving them anew when they are read.

### Stage, then commit

A turn stages what it changes of a service that keeps what a turn changes until it completes - the
agent's notes, its memory - and applies it as it completes, so that a failed turn leaves nothing
behind: that service's writer commits with the turn. Every other writer acts as it is called - the
workspace's, the skills', the artifacts', the operations of a session - the sub-agents' among them.
**Not:** a turn writing a service that keeps what it changes as it goes.
[AGENT-TURN.md](AGENT-TURN.md#the-turnunderway),
[PLUGINS.md](PLUGINS.md#what-a-system-service-offers-an-agents-work)

## Running objects

### Loop

A running session or channel (`SessionLoop`, `ChannelLoop`) orchestrates what runs: its actors, the
door, routing, delivery. It decides when it calls its controller, and follows what the controller
answers.
**Not:** a loop holding or changing state of its own beside the controller; a loop acting on
another resource - a workspace, a manager - for its callers.
[ARCHITECTURE.md](ARCHITECTURE.md#state-and-persistence),
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#running-objects-and-their-entities)

### Reconciled as it starts

What changes while an object does not run is stored in its document or state; as the object starts,
it brings what it derives in line with it, by one function, as though the change had happened
while it ran (`ChannelStateController::reconcile_stored`, `ChannelLoop::reconcile`,
`AgentMachine::start`).
**Not:** starting an object in order to change it; queuing the act for later.
[ARCHITECTURE.md](ARCHITECTURE.md#principles)

### Follower

A task that listens to the announcements on the event bus and carries out what follows from them:
for other objects by a procedure (`procedure::follower::SessionFollower`), for a shared controller
by reading its own document anew as stored (`controller::follower`). Having lost announcements, it
follows everything again; what it cannot reach - a session that does not run - reconciles as it
starts.
**Not:** taking the content of an event as the truth; a writer changing its own document because an
event arrived; a follower without a counterpart where the object starts.
[STORAGE.md](STORAGE.md#following-changes),
[CHANNELS.md](CHANNELS.md#taking-someone-into-the-session)

### One instance per session

A session runs in exactly one instance, with its channels, actors and their controllers; agents and
users run in several, kept in step by the global events. Every design keeps several instances
possible.
**Not:** state that only holds as long as one process serves everything.
[STORAGE.md](STORAGE.md#several-instances)

## Changes across objects

### Procedure

A guarded structural change: one that has to hold the objects a `Key` names - sessions, projects,
channels, threads, someone's part in a session - against other such changes. It locks top-down,
checks what no single object does, carries the change out by the objects' building blocks, and
records how to undo each step (`Compensation`); within a session it is an `InSession`.
**Not:** a procedure that starts a session to change it (only `procedure::session::Open` does); a
procedure carried out within another; an attribute change that conflicts only with another write of
it - the revision keeps those apart -, but a session's (`procedure::session::Update`).
[ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers)

### Entry point

A REST handler, the terminal, a command, a plugin's writer and the session follower make the
procedure, as what they ask for, and have the `ProcedureExecutor` carry it out.
**Not:** an entry point carrying out a structural change by the building blocks itself, past the
procedure's locks.
[ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers)

### Building block

A method of one object that a procedure carries a step out by - a controller's, a `Lifecycle`'s, a
running loop's: it enforces what it does itself and knows nothing of locking or of the other
objects - but a `Lifecycle`'s of what goes with its document unconditionally: its companions, made,
announced and taken back with it, and the holder of its scope, asked before and after, which locks
nothing; and a controller's `Writing`, which has the companions of its document follow each change
(`Companion::follow`) - and the controller of a session or a channel, which lets one it removes go
from the group of its participants first and puts them back where the removal fails
(`ParticipantGroups::removing`, issue 679).
**Not:** a building block that locks, undoes, or announces across objects beyond that.
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#rules-for-every-change)

## Reading

### View

What a frontend reads, it reads through the views: a node the viewer stands on, whose methods are
edges to the next, each asking its own access question in the viewer's name. What is read as it is
stored is one node of a stored entity (`EntityView`), reached alike for every kind.
**Not:** a view that acts; a kind that navigates to itself by hand.
[SECURITY.md](SECURITY.md#views)

### Two kinds of events

The event bus announces changes of entities: lossy, process-wide, made up for by reading anew. A
channel's record is the conversation: recorded first, replayed, per thread.
**Not:** relying on the bus for what must not be lost.
[EVENTS.md](EVENTS.md), [CHANNELS.md](CHANNELS.md)

### Refusals do not reveal

Something the caller may not see is reported exactly like something that does not exist, so that
ids and names cannot be probed.
**Not:** an answer or an error text that tells a refused thing from a missing one.

## Permissions

### Who acts enforces

What an object does itself it enforces itself, in the method that does it; what spans objects the
procedure enforces; the store asks on every read and write, as the last line. Whoever enforces asks
the place that decides - the `AccessPolicy`, `Participation`, the domain's rules.
**Not:** a frontend asking the policy; a check at the caller instead of at the act; a rule of its
own in a manager.
[SECURITY.md](SECURITY.md#where-permission-checks-go),
[PERMISSION-CHECKS.md](PERMISSION-CHECKS.md)

### Ask ahead, ask again

What a procedure must know before it changes or asks anything of others, it asks ahead; the object
asks again as it acts. That pair is the rule, not a double.
**Not:** a token that tells the object it was asked already.
[SECURITY.md](SECURITY.md#where-permission-checks-go)

### Offering is not permitting

Views, flags, filters and command lists ask to decide what to show (`may`, `may_*`); the act asks
again to permit (`Enforcement::require`, `require_*`).
**Not:** an act that relies on having been offered.
[SECURITY.md](SECURITY.md#where-permission-checks-go)

### In whose name

Every act is asked in the name of who acts, through a `SecurityContext`: an agent acts with its
principal's rights - its owner, for now -, and whoever answers for something is a person. The
kernel acts in its own name for its own acts and for the consequences of an act already permitted -
an undo, a leave stored.
**Not:** the system's context in place of the caller's for what the caller asks.
[SECURITY.md](SECURITY.md#who-acts-for-whom), [PERMISSION-CHECKS.md](PERMISSION-CHECKS.md)

## Kernel and agent side

### Kernel and library

The kernel enforces access to its resources in the name of the actor it gave its API to; a library
of the agent side is trusted for its honesty. A library is designed as if it ran in a process of
its own: every method of the API passes the test "would this work across a process boundary?".
**Not:** a library holding a manager, a store, a controller or a policy, or building a
`SecurityContext`.
[ARCHITECTURE.md](ARCHITECTURE.md#principles), [PLUGINS.md](PLUGINS.md#what-a-library-is)

### Component and facet

An agent is made of components, wired by type; a capability is a facet (`…Provider`), and what
uses the ready providers has the permissions checked - for tools the `ToolExecutor`, for commands
the `CommandExecutor`.
**Not:** a new capability beside this pattern; a facet built in the kernel's name for a library -
but a function (`FunctionProvider`, issue 645), which a library may bring to a session's commands,
as long as it has no context and its kind needs no other component: it reaches nothing but the
arguments of its calls.
[COMPONENTS.md](COMPONENTS.md), [TOOLS.md](TOOLS.md), [COMMANDS.md](COMMANDS.md)

### System service

A service that extends the kernel - workspace, skills, artifacts, notes, memory - decides and keeps
by its manager, asking the kernel's policies; an agent's work reads it by a reader and acts by a
writer, each bound by the plugin per work.
**Not:** rules of its own beside the policies; a writer handed to what only reads.
[PLUGINS.md](PLUGINS.md#what-a-system-service-offers-an-agents-work)

### A plugin extends

A plugin asks about its kind by `AccessQuestions::may` and verbs of its own, gives its kind a node
(`EntityView`), reached as the kernel's kinds are, adds what else its views offer and its conditions
by extension traits on `Views` and `Filter<…Field>`, and answers the kernel in the kernel's error
types.
**Not:** a plugin's kind named in the kernel.
[PLUGINS.md](PLUGINS.md), [CODING-GUIDELINES.md](CODING-GUIDELINES.md#rules-for-every-change)

### Users and agents alike

Users and agents are treated alike; the one essential difference is that a person is a principal
and an agent acts for one. Where they differ otherwise, the reason stands at the check (issue
[649](../issues/649-users-and-agents-differ-without-a-reason.md)).
**Not:** a difference by the kind of an `ActorId` without a reason.

### Steps read, the machine writes

An agent's steps are given their input as data and bring their output as data; only the machine
(`AgentMachine`, an external agent's `ExternalMachine`) writes the stored state, and stores after
every move, before it tells what the move did. A signal is an input decided on the state
(`AgentControl`, `on_signal`). Of its own the machine keeps what it works on (`Doing`), no
standing: where the agent stands is derived (issue
[667](../issues/667-an-agents-state-machine-is-implicit.md)).
**Not:** a step that writes the agent's state, or blocks the run loop.

## Code

### Generic over kinds

What every kind has - store bookkeeping, name, description, access, lifecycle - is written once,
generically, and a kind adds what is its own.
**Not:** the same methods or variants copied for one more kind.
[AGENTS.md](../AGENTS.md#design-principles)

### Services are held

A type takes the services it uses when it is made and keeps them as fields, and is handed only what
it needs: a component a narrow context, not its actor's runtime; an actor its own channel, not the
session. A procedure alone is handed the kernel, as it is carried out.
**Not:** fetching a service through the kernel at every use; a service passed beside the object
that holds it.
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#services-are-held-not-fetched)

### Types over flags

Fields valid only in some combinations become an `enum`; a case with behaviour of its own becomes a
type or a trait implementation; a key looked up is a `Name`; a condition for lists a `Filter`.
**Not:** a `bool` switching a function; a `match` dispatching by name.
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#states-are-types)

### Optional capability

Methods only some implementations of a trait have - a group of them, on what those share - are a
trait of their own, without defaults, reached by an accessor of the trait that is `None` by default
(`Actor::turns`, `ChainPart::fold`); who has the capability answers `Some(self)`. A single method
whose empty answer is true of every implementation stays on the trait with its default
(`Actor::commands`).
**Not:** defaults that answer falsely for whoever lacks the capability; a second handle to the same
object kept beside it; a table of facets looked up at run time for a set of capabilities the code
knows.
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#states-are-types)

### Tests assert outcomes

A test checks what the code answers and does, through what it offers its callers.
**Not:** reading fields, or widening a visibility for a test.
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#testing)
