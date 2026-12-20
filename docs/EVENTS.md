# Events

Changes in Caelumora are announced on an event bus: the creation, change or deletion of a session,
channel, agent or user. This document describes the form of an event and the `EventBus`: how it is
subscribed to and how a subscriber receives only what it may read. The server-sent event streams
through which clients follow these events are part of [REST-SERVER.md](REST-SERVER.md); what happens
inside a channel is in [CHANNELS.md](CHANNELS.md). The bus is a service of the microkernel
(`EventsPlugin`), made of the program's policies.

## The form of an event

Every event is about an entity - a session, a channel, an agent, a user, a user's profile, a
workspace, a project, a skill, an artifact, a group, or a kind of a plugin - and has one form,
`GlobalEvent { kind, id, parent, change }` (issues 323, 345). `kind` is the `EntityKind`, `id` the
entity's id as text, `parent` the id of its parent, and `change` an `EntityChange`:

*   `Created`, `Deleted`, `Restored` - the same for every kind;
*   `Updated(value)` - what changed, in the form of the kind's update event (`SkillUpdateEvent`,
    `ArtifactUpdateEvent`, …); a profile comes as it now stands, an agent's memory with nothing,
    since what it holds is its owner's to fetch;
*   `Renamed(name)` - renamed, the same for every kind that has a name of its own - a session, a
    channel, an agent, a user, a workspace, a project, a group, a skill (issue 638) -, with its new
    name;
*   `Described(description)` - described anew, the same for every kind that has a description of
    its own - a workspace, a project, an artifact, a skill (issue 638) -, with what it now says,
    `null` for none;
*   `AccessChanged` - its access list changed, the same for every kind that keeps one - a
    workspace, a project, an artifact (issue 638) -, without the list, which only its owner sees;
    with `Updated`, `Renamed` and `Described`, what `EntityChange::changes_attributes` names a
    change of what the entity is;
*   `Custom { name, data }` - something particular to the kind, under a name its module defines:
    `session::STARTED` and `STOPPED`, a channel's `STARTED`, `STOPPED` - as its session stops,
    before the session's, or as it is deleted or taken back as its founders cannot join, since a
    channel does not stop by itself (issue 593) -, `JOINED` and `LEFT` - with the `ActorId` of who
    joined or left -, the notes' `NOTES_CHANGED`, with the agent's id (issue 607), and `SAID`, with
    a message others hear as it was said and its thread (`Said`: of the line, or of another where
    it mentions a user, issue 557; see [CHANNELS.md](CHANNELS.md#what-is-new-to-a-user)), and
    `WAITING_CHANGED`,
    with the `ActorId` of the user for whom what waits in the channel changed (issue 594; see
    [CHANNELS.md](CHANNELS.md#what-waits-for-a-user)), and `DELEGATION_LET_GO`, with the thread
    whose delegation was let go, to be closed with the agent it owns (issue 598; see
    [CHANNELS.md](CHANNELS.md#delegating-into-a-thread)).

What happens to a channel's participants is a change of the channel: its readers are the ones who
hear of it, and it carries the participant in its data.

`parent` is there for a kind whose entities have a parent: a channel's parent is its session, and
its events name the session, by which the web UI finds the channel and the event bus picks whom an
event reaches. Each kind says the kind of its parent, `Stored::Parent`, or `NoEntity` for none (see
[STORAGE.md](STORAGE.md#the-entity-store)); `parent` is absent for such a kind. Like `id` it is
text, since the kernel does not know the id types of a plugin's kinds; who reads it knows the kind,
and with it what `parent` is the id of.

An event is made by the kind it is about, at its address (`Address<T>`), which is its id or its
parent's id and its own: `GlobalEvent::created::<Skill>(&id)`,
`updated::<Session>(&id, &update)`, `custom::<Session>(&id, session::STARTED, &())`,
`custom::<Channel>(&(session_id, channel_id), channel::JOINED, &actor)`. It is read the same way:
`event.about::<Agent>()` answers the agent's id and the change, `event.about::<Channel>()` the
session's id and the channel's together with the change, or `None` for an event about another
kind; `change.update::<SessionUpdateEvent>()` answers what an update says, and
`change.data::<ActorId>(channel::JOINED)` what a custom change says. Who asks about any kind - the
event bus, which kind of entity a receiver must be allowed to read - takes the fields themselves.
What an update does to its entity is the entity's own rule: `Session::apply`, `Channel::apply` and
`Project::apply` make what it says into the entity's values (issues 248, 353), where it is made;
what every kind keeps alike - its name, its description, its access list - is changed alike for
every kind (issue 638). A
change made elsewhere is read anew as stored, not made of its event (`SharedController`, see
[STORAGE.md](STORAGE.md#following-changes)).

Written as JSON, an event is an object of these fields, `parent` absent for a kind without a
parent, a change without data written as its name alone (`"change": "Deleted"`,
`"AccessChanged"`), a rename as `{"Renamed": "<name>"}`, a description as
`{"Described": "<description>"}` or `{"Described": null}`, an update as `{"Updated": …}`:

```json
{"kind": "channel", "id": "<channel id>", "parent": "<session id>", "change": {"Custom": {"name": "joined", "data": {"User": "<user id>"}}}}
```

An event about something other than an entity, should one ever be needed, is a decision of its own
(issue 345).

An event is read back as it is written: it is what the instances of a deployment will tell each
other (issue 122). That is why an update is carried as a JSON value rather than as a type of the
kind: a reader takes it the same way whether it was published here or in another instance, and an
instance that does not know a plugin's kind passes its events on all the same. The name of a kind
and of a custom change are read back as the constants that define them (`intern`); one no code
here defines is one nothing waits for.

## The event bus

The `EventBus` (`caelumora-events`) carries `GlobalEvent`s: every significant change in the
system, such as the creation, update or deletion of a session, channel, agent or user. It lets the
REST server, the TUI and the controllers react to changes without being coupled to whoever made
them.

### Subscriptions

Every subscription is made the same way: `subscribe(context, topics)` names whom it receives for and
the `SubscriptionTopic`s it follows - everything, or a session, agent or user -, and receives the
matching events that context may read through an `EventSubscription`; `follow` adds a topic later,
through the subscription's `Following`, which can be kept apart from its receiver. An event about a
session, an agent or a user goes to its topic; one about a channel - and so about its participants -
to the session's it lies in, which the bus reads from the event's address. Other kinds have no topic
of their own. The kernel's own subscribers - the controllers, a running session, the
`ProcessReaper`, the session follower - subscribe as the system (`subscribe_all`,
`subscribe_session`, …), which the bus does not ask about: they receive everything on their topics.

All subscriptions are served by one dispatcher task, in the order the events were published, so that
every subscriber receives what it shares with others in the same order - the place where the events
of other instances will enter ([122](../issues/122-several-instances.md)). The policy is asked
asynchronously, and `publish` must not wait for it; a subscriber has an event a moment after
`publish` returns. Whoever subscribes, or follows another topic, receives what the bus has yet to
deliver - also what was published a moment before. A test that reads what it caused waits for the
bus to deliver it (`EventSubscription::settled`, `EventSubscription::drain`).

What waits for the dispatcher waits in a queue without a bound, since `publish` cannot wait for
room. The dispatcher measures how long each event waited, and says in the log when it falls behind
and when it caught up (`Backlog`), so that a bus falling behind, and memory growing with its queue,
is seen before it is felt (issue [508](../issues/508-bus-queue-unbounded.md)).

Each subscription is a broadcast channel of its own, of bounded capacity. A subscriber that falls
too far behind loses the oldest events, and it is the subscriber that learns so
(`RecvError::Lagged`), not only the log. Every subscriber makes up for what it lost by reading anew
what it keeps (issue 502) - a loss between instances will be the rule, not the exception:

*   each kind of shared controller (agents, users, workspaces, projects) follows by a
    subscription of its own, and reads every live controller of its kind again as stored
    (`SharedControllers`, see [STORAGE.md](STORAGE.md#following-changes));
*   the session follower looks at the agents of every running session again, and at the
    delegations let go in their channels (`session::procedure::follower::SessionFollower`, issues
    593, 598), and a running session has its channels build the handles of their participants anew
    from their actors - whom it takes in it follows as it takes them in, which loses nothing - (see
    [CHANNELS.md](CHANNELS.md)); its own document it does not read again, since a session runs in
    one instance and its controller is the one writer of it there, which holds every change of it
    live already;
*   the `ProcessReaper` checks the processes, as at any event that may concern them;
*   a stream sends its client a fresh snapshot (see [REST-SERVER.md](REST-SERVER.md#streams));
*   the terminal follows every channel of its session its user takes part in that it does not
    follow yet, and no more those it follows that they no longer take part in (`Channels`,
    `caelumora-tui`).

So only tests skip a loss: `EventSubscription::recv`, which logs it and goes on, is built for them
alone (`test-support`). A test of what a subscriber does at a loss causes one by publishing more
than a subscription holds (`EventBus::publish_past_capacity`, `test-support`, so that a subscriber
outside the kernel - the terminal - tests it too).

### Publishing with attributes

`publish(event, attributes)` takes, next to the `GlobalEvent`, the `SecurityAttributes` of the
entity it is about: the session's, the channel's, the agent's, or, for user events, attributes owned
by that user. The bus keeps both together internally; subscribers only ever receive the
`GlobalEvent`, and the attributes never leave the process.

What is classified - a channel and what happens in it, a workspace, a skill, an artifact - is
published with `publish_classified(event, attributes, classifications)`: its classification as
well, or, as it is reclassified, the one it had and the one it has (issue 312). Both are made of the
one method every `EventPublisher` implements, `publish_classified_part`, which takes the attributes
of a part of the entity besides, for an event about the part (below).

An event about an entity as it stands is published with `announce(event, &entity)` (`Announcing`,
on every `EventPublisher`, issue 351): it reads the attributes and, of a classified kind, the
classification from the entity, so that what an event reaches is the entity's to say, not its
caller's. Where the change concerns a part of it that is read apart - an artifact made with its
first version, a version published (issue 316) -, the entity says which (`Stored::part_announced`),
and the event reaches only whoever reads that part too (`publish_classified_part`). A leave reaches
whoever left besides (`announce_changed`, issue 23). Assembled by hand
are only the events that reach differently, and say why: a reclassification, with both
classifications.

### Who receives an event

A subscription in someone's name receives the events about the entities its context may read. The
bus asks the `AccessPolicy` the same question the `EntityStore` asks for reading them. The events of
a channel - its creation, change, start and stop, who joins and leaves it, an agent's state in
it - go by the channel's attributes and are asked as reading the channel. A user's record is
everybody's to read, their profile only theirs, so an update of a `user_profile`, which carries the
profile, reaches nobody else. A deletion is decided by the attributes it was published with, since
the entity is gone by then, and asked as `HearDeleted`: whoever read it until then hears of it, also
by a group that went with it - announced as it is marked, by whoever marks it (issue 593), a
deletion may be asked of before or after the groups of its participants are deleted, and
`HearDeleted` counts an entry for a deleted group as one for a group that is there. What a deleted
session or channel announces as it stops (`session::STOPPED`, `channel::STOPPED`) is asked as
reading it and reaches its owner alone, since it is stopped only once its groups are gone (issue
[458](../issues/458-deleted-while-it-runs.md)); its participants learn of it by the deletion.

An event published with classifications reaches only who is also cleared for one of them, as the
views reach a classified entity as a whole: a reader of a channel they are not cleared for hears
nothing of it - neither what is said in it nor that it changes or is deleted -, also where they read
in part what of it was released to them (issue 655), which they are shown as it is when they fetch
it. A reclassification reaches who was cleared for it before or is now, so that whoever no longer
reaches it learns so.

Each event is asked of all subscriptions in someone's name at once (`may_reach_each`, by
`AccessPolicy::check_each`, issue [503](../issues/503-bus-asks-every-stream.md)): the ownership
policy reads a group the event's attributes name once for all of them, not once per open stream -
for an event about a part, once for the whole and once for the part.

## Who follows the bus

The REST server's global stream (`GET /events`) is a subscription of the logged-in user to
everything, and the web UI's session list follows it. How the stream starts with a snapshot,
resynchronises and ends with its token is described in [REST-SERVER.md](REST-SERVER.md#streams). A
channel's stream carries the channel's envelopes, not global events; it is described there too.

The terminal subscribes to its session in its user's name, before it reads the session's channels,
and follows a channel the user joins (`channel::JOINED`) once they are announced to have joined it,
and one they take part in once it is announced restored (issue
[561](../issues/561-the-terminal-shows-one-channel-of-a-session.md)): the user can follow what
their actor in a channel shows from the moment the channel lists them, whether the actor runs yet
or not. They are told what waits for them there as the terminal begins to follow it - at its
start, or as they join -: the approvals the agents' turns wait for and the open questions put to
them, read after the watch began; and what comes after. Where what a channel showed may have
been lost - its watch lagged, or a run of their actor began -, the terminal reads anew what waits
for them and tells what it did not know, as the channel stream of the REST server starts again
from a snapshot. That they left a channel it learns from the end of their actor's run there, as a
live stream of a channel ends (see [CHANNELS.md](CHANNELS.md#how-others-learn-of-it)).
