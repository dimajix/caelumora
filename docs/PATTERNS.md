# Patterns

The patterns Caelumora is built by, one rule each, with what it rules out and where it is
described. A plan names the entry each new piece follows; a piece that follows none is an
architecture question. Where an entry and its document differ, the document holds and the entry is
corrected. An entry the code does not keep yet says so and names its issue.

## Where to start

| To ... | use |
|---|---|
| keep a new kind of document | [Entity and store](#entity-and-store), [Manager](#manager) |
| change what an entity is: its name, rules, access | [Controller](#controller); a session's, `session::procedure::Update` |
| change what a channel's state records | [State controller](#state-controller) |
| change what has to hold other objects: a session's or shared project's lifecycle, a channel, a thread, someone's part | [Procedure](#procedure) |
| react to what another object announced | [Follower](#follower) |
| bring a stopped object in line with what changed | [Reconciled as it starts](#reconciled-as-it-starts) |
| show a client something | [View](#view) |
| check a permission | [Who acts enforces](#who-acts-enforces) |
| give an agent a capability | [Component and facet](#component-and-facet) |
| offer an agent's work a service of the kernel | [System service](#system-service) |
| add a kind in a plugin | [A plugin extends](#a-plugin-extends) |
| give some implementations of a trait more methods | [Optional capability](#optional-capability) |
| share code over kinds, hold a service, replace a flag, test | [AGENTS.md](../AGENTS.md#design-principles), [CODING-GUIDELINES.md](CODING-GUIDELINES.md) |

## Layers

Each layer uses what its row names, through what that offers.

| Layer | uses | never |
|---|---|---|
| **Frontends** (REST server, terminal) | views to read; procedures to change structure; managers for kinds without procedures; a shared controller for one act; the running channel they opened (`channel_for`) | a store, a policy; a controller kept beyond its act (but the terminal its user's) |
| **Views** | the stores and loops they reach, asking at every edge in the viewer's name | anything that acts |
| **Procedures** | the `Lifecycle` of a kind, controllers, the objects found (`SessionAt`, `ChannelAt`) and their building blocks; stores to read | another procedure; announcing |
| **Running objects** (`SessionLoop`, `ChannelLoop`, actors) | the controllers of their own objects | acting on other resources for callers; a second account of what a controller holds |
| **Managers and controllers** | stores, event bus, policies, held | a view or a loop as parameter |
| **Stores** | backends, the `Policies` | |
| **Agent side** | the kernel's API: `ActorRuntime`, `WorkRuntime`, `ComponentContext`, `Situation`, `Turn`, readers and writers | the kernel, `caelumora-security`, `caelumora-store` |

Who makes a procedure (a frontend, a command, a plugin's writer, the session follower) has the
`KernelExecutor` carry it out, or `Procedures` one across services. Details:
[ARCHITECTURE.md](ARCHITECTURE.md).

## Documents and state

### Entity and store

A long-lived document is an entity in the `EntityStore`; what changes while a session runs is state
in the `StateStore`. Access to an entity is checked once, in `caelumora-store`, for every backend.
**Not:** checks in a backend; reading the store past the views to show something.
[STORAGE.md](STORAGE.md)

### One writer

Every document and kind of state has one writer, which stores a change first and announces it
after. It writes on the revision it read; refused as outdated, it reads again and applies its
change once more.
**Not:** a second place that changes it; announcing before storing.
[ARCHITECTURE.md](ARCHITECTURE.md#state-and-persistence)

### Whoever changes announces

The method that makes a change announces it: a manager what it makes, deletes and restores, a
controller what it writes, a running object what it starts and stops.
**Not:** a procedure announcing.
[ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers)

### Manager

The one owner of a kind's lifecycle (`create`, `delete`, `restore`, `purge`), carried out by the
kind's `Lifecycle`, which does all that goes with the document unconditionally. It hands out the
controllers of its kind (`controller`). Where the changes hold objects against each other (sessions,
channels, shared projects) each verb is a procedure.
**Not:** verbs named with the kind; attributes written by the manager; a lifecycle changed past
its manager; what goes with a document ordered by hand; a register of what runs in a manager; a
manager of another kind's controllers.
[ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers)

### Deleting is an event

Deleting takes an entity out of everything it took part in; restoring brings it back as a new
event, where still possible. Not kept yet: a deleted agent rests in its channels (issue
[669](../issues/669-a-deleted-agent-rests-in-its-channels.md)).
**Not:** an entity left listed for every reader to check its mark; restoring as undoing.

### Controller

The one writer of an entity's attributes: live where running sessions hold it (`LiveDocument`),
as stored otherwise (`StoredDocument`). Every setter enforces what a change of its own document
asks, stores, takes it over and announces it. Its document is made by its kind's `Lifecycle`
(`live`, `stored`), so that it writes, asks and announces as the lifecycle does. Shared controllers
(agent, user, workspace, project) are made by their kind's loader and handed out by its
`SharedControllers`, only to who may read what they show, while their document is there.
**Not:** asking what concerns other objects (that is the procedure's); a frontend keeping one
beyond its act.
[STORAGE.md](STORAGE.md#controllers)

### State controller

The one writer of a channel's state (`ChannelStateController`) or a user's in a channel, running
or not; an agent's state is its actor's. It asks no permission: whoever asks it has asked.
**Not:** the loop changing or keeping the state beside it.
[STORAGE.md](STORAGE.md#controllers)

### One holder per fact

Every fact has one holder; everything else reads it or derives a projection where it is read.
**Not:** a copy kept in step by hand.
[ARCHITECTURE.md](ARCHITECTURE.md#state-and-persistence)

### Spec

What a caller chooses of a new entity is a `…Spec`: required parts to `new`, the rest public fields
with defaults.
**Not:** a spec holding what the manager sets; a parameter per option.
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#a-modules-manager)

### Records are not recomputed

Digests, resolved mentions, the recipients of a history entry and what a newcomer was given are
fixed when they arise and stored.
**Not:** deriving them anew when read.

### Stage, then commit

A turn stages what it changes of a service that keeps changes until the turn completes (notes,
memory) and commits with the turn, so a failed turn leaves nothing but the numbers it reserved for
new entries at once, which are never given again. Every other writer acts as it is called.
**Not:** a turn writing such a service as it goes.
[AGENT-TURN.md](AGENT-TURN.md#the-turnunderway)

## Running objects

### Loop

A running session or channel orchestrates what runs: actors, door, routing, delivery. It decides
when to call its controller and follows what it answers.
**Not:** state of its own beside the controller; acting on another resource for its callers.
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#running-objects-and-their-entities)

### Reconciled as it starts

What changes while an object does not run is stored; as it starts, it brings what it derives in
line by one function, as though the change had happened while it ran
(`ChannelStateController::reconcile_stored`, `ChannelLoop::reconcile`, `AgentMachine::start`).
**Not:** starting an object to change it; queuing the act.
[ARCHITECTURE.md](ARCHITECTURE.md#principles)

### Follower

A task that follows the announcements on the bus: for other objects by a procedure
(`SessionFollower`), for a shared controller by reading its document anew, each kind by a
subscription of its own (`SharedControllers`). Having lost announcements, it follows
everything again; what does not run reconciles as it starts.
**Not:** taking an event's content as the truth; a writer changing its document because of an
event; a follower without its counterpart at start.
[STORAGE.md](STORAGE.md#following-changes)

### One instance per session

A session runs in one instance with its channels, actors and controllers; agents and users run in
several, kept in step by the global events.
**Not:** state that holds only while one process serves everything.
[STORAGE.md](STORAGE.md#several-instances)

## Changes across objects

### Procedure

A guarded structural change: it holds the objects a `Key` names against other such changes, locks
top-down, checks what no single object does, carries the change out by the objects' building
blocks, and records each step's undo (`CompensationLog`); within a session it is an `InSession`.
A step several procedures take is a function of its subject's procedure module, `pub` where a
procedure of another crate takes it (`thread::open`).
**Not:** a procedure that starts a session to change it (but `session::procedure::Open`); a
procedure within another; an attribute change only its own revision conflicts with (but a
session's).
[ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers)

### Building block

A method of one object a procedure carries a step out by (a controller's, a `Lifecycle`'s, a
loop's). It enforces what it does and knows nothing of other objects, but for what goes with its
document unconditionally. One `pub` on a type plugins and frontends hold requires the proof of its
object's lock (`Locked`); those of a narrower reach, a `Lifecycle`'s among them, do not yet (issue
[706](../issues/706-a-members-reach-is-its-types.md)). One an undo would call returns its own undo
(`Compensated`).
**Not:** a building block that locks, undoes or announces across objects; one without the proof
`pub` on a type plugins and frontends hold.
[ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers)

## Reading

### View

A frontend reads through the views: a node the viewer stands on, whose methods are edges, each
asking its question in the viewer's name. A stored entity is one node (`EntityView`), alike for
every kind.
**Not:** a view that acts; a kind navigating to itself by hand.
[SECURITY.md](SECURITY.md#views)

### Two kinds of events

The event bus announces changes of entities: lossy, process-wide, made up for by reading anew. A
channel's record is the conversation: recorded first, replayed, per thread.
**Not:** relying on the bus for what must not be lost.
[EVENTS.md](EVENTS.md)

### Refusals do not reveal

What the caller may not see is answered exactly like what does not exist.
**Not:** an answer or error text that tells the two apart.

## Permissions

### Who acts enforces

What an object does it enforces in the method that does it; what spans objects the procedure
enforces; the store asks on every read and write. Whoever enforces asks the place that decides
(`AccessPolicy`, `Participation`, the domain's rules).
**Not:** a frontend asking the policy; a check at the caller; a rule of its own in a manager.
[SECURITY.md](SECURITY.md#where-permission-checks-go)

### Ask ahead, ask again

What a procedure must know before it changes or asks anything, it asks ahead; the object asks again
as it acts. The pair is the rule, not a double.
**Not:** a token telling the object it was asked.
[SECURITY.md](SECURITY.md#where-permission-checks-go)

### Offering is not permitting

Views, flags, filters and command lists ask to show (`may`); the act asks again to permit
(`Enforcement::require`).
**Not:** an act relying on having been offered.

### In whose name

Every act is asked in the name of who acts (`SecurityContext`): an agent acts with its principal's
rights, and who answers for something is a person. The kernel and the services act in the system's
name (`SecurityContext::system`) for their own acts and for consequences of an act already permitted
(an undo, a leave stored).
**Not:** the system's context in place of the caller's.
[SECURITY.md](SECURITY.md#who-acts-for-whom)

## Kernel and agent side

### Enforced or trusted

The kernel enforces access in the name of the actor it gave its API to; the agent side is trusted
for its honesty and designed as if it ran in a process of its own.
**Not:** the agent side holding a manager, store, controller or policy, or building a
`SecurityContext`.
[PLUGINS.md](PLUGINS.md#what-a-plugin-of-the-agent-side-is)

### Component and facet

An agent is made of components handed to each other by type; a capability is a facet (`…Provider`),
and what uses the ready providers has the permissions checked (`ToolExecutor`, `CommandExecutor`).
**Not:** a capability beside this pattern; a facet built in the system's name for the agent side
(but a `FunctionProvider`, which reaches nothing but its arguments). [COMPONENTS.md](COMPONENTS.md)

### System service

A service that extends the kernel (workspace, skills, artifacts, notes, memory) decides and keeps
by its manager, asking the kernel's policies; an agent's work reads by a reader and acts by a
writer, bound per work.
**Not:** rules beside the policies; a writer handed to what only reads.
[PLUGINS.md](PLUGINS.md#what-a-system-service-offers-an-agents-work)

### A plugin extends

A plugin with a kind asks about it by `may`, gives it an `EntityView`, adds views and conditions by
extension traits on `Views` and `Filter<…Field>`, and answers in the kernel's error types.
**Not:** a plugin's kind named in the kernel.
[PLUGINS.md](PLUGINS.md)

### Users and agents alike

Users and agents are treated alike, but that a person is a principal and an agent acts for one.
Another difference states its reason at the check.
**Not:** a difference by the kind of an `ActorId` without a reason.

### Steps read, the machine writes

An agent's steps take their input and bring their output as data; only the machine
(`AgentMachine`, `ExternalMachine`) writes the stored state, storing after every move before it
tells what the move did. Where the agent stands is derived.
**Not:** a step that writes the agent's state or blocks the run loop.
[AGENT-TURN.md](AGENT-TURN.md)

## Code

### Wired by the microkernel

A service declares the interfaces it provides, each with its reach, those it uses, the extension
points it collects (`collects`) and of which trusts, and what it binds (`binds`), handed to it once
its provider is made, where the two use each other; the microkernel makes it of what it declared,
and refuses a use not declared or its reach does not admit, a collected one used by another, a
provider of a trust its collector does not admit, and a reach of the agent side beyond its side. A
plugin claims its section of the configuration as it registers; one none claimed is refused. What it
opens is opened once all are made. A frontend is built alike.
**Not:** a service fetched from another past the wiring; a reach checked by convention; a factory
waiting on a network; a late binding bound by hand.
[ARCHITECTURE.md](ARCHITECTURE.md#the-microkernel)

### Optional capability

Methods only some implementations of a trait have are a trait of their own, without defaults,
reached by an accessor that is `None` by default (`Actor::turns`, `ChainPart::fold`). A single
method whose empty answer is true of every implementation stays with its default.
**Not:** defaults that answer falsely; a second handle to the same object; a table of facets
looked up at run time for capabilities the code knows.
[CODING-GUIDELINES.md](CODING-GUIDELINES.md#states-are-types)

### The machinery asks, the kind answers

Generic code asks what it needs of a kind it does not know through a trait of its own, answered by
the kind or its owner (`Memberships`, `DependentPart`, `Dependent`, `HeldKind`, `NamedGroups`,
`ControllerLoader`). The trait asks for a fact; the decision stays the machinery's rule.
**Not:** the machinery naming a kind, or handed the kind's store to find the answer itself.
[AGENTS.md](../AGENTS.md#design-principles)
