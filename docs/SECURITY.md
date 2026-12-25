# Security

Who may do what in Caelumora: the `AccessPolicy` and the policies it applies, ownership of stored
entities, where permission checks belong in the code, and where users, logins and secrets come from.
How far *information* may travel between channels is a separate question, answered by
classifications in [CONFIDENTIALITY.md](CONFIDENTIALITY.md). The settings mentioned here are listed
in [CONFIGURATION.md](CONFIGURATION.md).

## The security model

Security is a context that travels with every act, and explicit checks against it.

*   **`SecurityContext`** carries four identities: the *caller*, who acts; the *owner*, who answers
    for the caller; the *principal*, in whose name - with whose rights - the caller acts; and the
    *initiator*, who caused it (see [Who acts, for whom](#who-acts-for-whom)). It names who, not
    where: what an act concerns, and where that lies, a decision is given as its arguments. There is
    no delegation chain. It carries the *roles* of the owner and the roles the caller is limited
    to - an agent's personality's. What a decision needs to know of the subject is in the context,
    put there where the context is built - a user's by their `UserController`, an agent's by its
    `AgentController` from its owner's, each with the roles as they are now, and an agent's limit
    as its `LivePersonality` last took it in - and not looked up while the decision is made. A
    context continued for another caller (`SecurityContext::next`) carries no roles until whoever
    continues it gives them: the initiator lends none.
*   **`AccessPolicy`** authorizes actions: `check(context, action)`. For a verb on entities it may
    also give an **`Admission`** (`admission(context, kind, verb)`, issue
    [332](../issues/332-policy-as-a-predicate.md)): which entities it admits by their attributes
    alone - the actors an owner or an entry has to name, what an entry has to grant, the owner's
    roles and the caller's limit, whether what the system owns and an entry for everyone admit. A
    policy that gives one decides `check` on entities by it, so that what a store narrows a list by
    and the decision on one entity cannot come apart; one that gives none (`None`, the default)
    narrows nothing up front. One question asked of many contexts at once - the event bus asks
    every subscriber whether it receives an event - is `check_each(contexts, action)`: context by
    context by default; the ownership policy decides a verb on entities for all of them over
    memberships read once for the question (issue [503](../issues/503-bus-asks-every-stream.md)).
*   **`ActionType`** enumerates every securable action. An action on a stored entity carries the
    entity's `SecurityAttributes`, not the entity itself, and is asked alike for every kind (issue
    [323](../issues/323-kinds-enumerated-in-the-core.md)): `ActionType::Entity`, by the entity's
    kind and a `Verb` - `Get`, `Create`, `Update`, `Delete`, `ReadDeleted`, `HearDeleted`,
    `Restore`, `Purge` - and `ActionType::List` by the kind alone. It is named by both in the log
    and in this documentation: `GetSession`, `DeleteWorkspace`; a listing as `List(session)`.
*   **A kind's own verb** - using a skill (`access::USE`, the plugin's own), writing a workspace's
    files or adding an artifact's version (`WRITE`, the kernel's, which any kind may use, issue
    328), using a secret (`caelumora_secrets::USE`, issue 310) - is a `CustomVerb`, named likewise
    (`UseSkill`, `WriteWorkspace`, `UseSecret`). So is an act of the kernel on one entity (issue
    [642](../issues/642-kernel-acts-are-variants-instead-of-verbs.md)): cancelling, waking,
    opening a thread in, asking for another answer in and answering a question in a channel
    (`CANCEL`, `WAKE`, `OPEN_THREAD`, `RETRY`, `ANSWER`), approving an agent's calls (`APPROVE`),
    reading what it saw and what it was built from (`READ_CONTEXT`, `READ_COMPONENTS`), stopping a
    session (`STOP`), reclassifying what is stored as a whole (`RECLASSIFY`) - in the log
    `CancelChannel`, `ApproveAgent`, `ReadContextAgent`, `StopSession`. It says what entitles one
    to it, its `Entitlement`, in a right every policy knows: what an entry grants (`Read`, `Write`,
    `Join`), and to whom (`Grantee`) - the principal or the caller itself, with what the system
    owns, which is everyone's; or the principal's own right alone, without it -, or owning the
    entity (`Ownership`). A policy decides it by that, so a kind can map a verb onto a right but
    never invent one; a policy that decides one verb of one kind otherwise tells it by its kind and
    name. The verbs every kind has, and the actions of the kernel that concern no single stored
    entity, a policy decides one by one, so that a policy that forgets one does not compile.

### Who acts, for whom

Every action knows four things about who is behind it, also for the record (issues 255, 341). For
a person they coincide: a user acts themselves, answers for themselves, in their own name. For an
agent they fall apart - it is itself, it belongs to someone, it acts in someone's name, and someone
asked it. A bank's agent, asked by a customer, shows all four:

| | the question | a user | a bank's agent, asked by a customer | an agent acting on its own |
|---|---|---|---|---|
| `caller_id` | who acts? | the user | the agent | the agent |
| `owner_id` | who answers for it? | the user | its owner at the bank | its owner |
| `principal_id` | in whose name, with whose rights? | the user | its principal (`Agent::principal_id`): its owner for now, the bank once a team can be one (issue 340) | its principal |
| `initiator_id` | who caused it? | the user | the customer | the agent itself |

Each is read for its own questions, and only for them:

*   **The caller** for what is bound to the one acting: publishing, changing and revoking one's
    own messages, and what a participant may do in the place it takes part in, which it may do as
    itself (issue [642](../issues/642-kernel-acts-are-variants-instead-of-verbs.md)) - reading
    it, acting in the conversation (cancelling, waking, opening a thread, asking for another
    answer, answering a question), joining, writing, using a skill; a kind's own verb says whether
    the caller counts beside the principal (`Grantee`). What someone does as the one who answers
    for an agent or a resource needs the principal's own right, as using a secret does.
*   **The owner** for what the person responsible for the caller decides or bounds: the clearance
    (the context's roles are the owner's), the questions a tool puts to the agent's owner, and whose
    agent a user may take into a session (issue 221).
*   **The principal** for rights: the policy (`OwnershipPolicy::check`), the store filters
    and views, the owner of what is created, the credentials a call reaches with.
*   **The initiator** for the record, and for whom a tool's questions for the initiator are put to
    (see [APPROVALS.md](APPROVALS.md)) - never for rights. It is the root of the chain: when a
    customer asks agent A and A asks agent B, what B does is still initiated by the customer - who
    asked B directly is the sender of the message B answers. An agent that acts when nobody asked
    it initiates what it does itself; its owner caused nothing.

An agent stores its principal (`Agent::principal_id`) beside its owner. It is its owner when the
agent is made, and for now it stays so: the store refuses an agent acting in anybody else's name,
so that whoever may change an agent cannot lend it another's rights. Owner and principal are apart
so that every check says which of them it means; whom an agent may act for other than its owner -
a team, say - is issue [340](../issues/340-teams-as-owners.md).

### Three decisions

Every decision is made from the acting entity's `SecurityContext`, the verb, the object's
`SecurityAttributes`, the acting entity's clearances - its roles, in the context - and the object's
classification, and from nothing else. Nothing is looked up while a decision is made but the groups
an access list names. Three decisions are made apart, each by a function of its own, and an act
passes only where every one it needs says yes:

1.  **Security** - who may do what with the object: the `AccessPolicy`, from the context, the
    verb and the attributes. Access lists name actors, roles and groups (see
    [Access lists](#access-lists)).
2.  **Flow** - whether information may go where the act takes it, and who is cleared for it: the
    `ConfidentialityPolicy`, from the clearances, the object's classification and the
    destination's (see [CONFIDENTIALITY.md](CONFIDENTIALITY.md)).
3.  **Visibility** - what a client or an agent is shown: the views reach each thing by reading it
    (security) and, where it is classified, by the clearance for it (flow); what may not be reached
    is not found (see [Views](#views)). Reaching decides what is visible in a context, never
    whether something is permitted: an act that reaches an object by its id has exactly the
    rights of one that navigated to it.

### One manager per process

One `AccessPolicy` is built per process, by the service `policies`, and handed to everything that
checks - the stores, the `SecretManager`, the `Kernel` - as a constructor argument rather than built
where it is needed, so that a deployment's policy cannot be silently replaced by a default in one
corner of the kernel. The configuration's `security` section chooses the policy:

*   `ownership` - the default, `OwnershipPolicy` (see below);
*   `allow_all` - `AllowAllPolicy`, which allows every action to everybody; for tests and
    development only. The confidentiality rules apply beside it all the same.

What may flow where, and who is cleared for what, is decided apart from it, by one
`ConfidentialityPolicy` per process, handed to the kernel beside the `AccessPolicy` (see
[CONFIDENTIALITY.md](CONFIDENTIALITY.md#who-applies-the-rules)). The two are orthogonal: an act that
moves information asks both, its own permission first.

## Ownership

Every stored entity - session, channel, agent, personality, session template, component bundle,
workspace, project, skill, artifact, group - carries `SecurityAttributes`: an owner and an access
list. This is the one place ownership and access are recorded; see [Access lists](#access-lists).

*   A session and its channels are owned by the user they were created for, and read by their
    members: an entry naming the group of their participants (see [Groups](#groups)), which follows
    whoever takes part at the time.
*   An agent is owned by whoever created it, and has an empty list: it reads its own definition as
    its owner, whose rights it acts with.
*   A workspace is owned by the user it was made for, always a user; only its owner changes, shares,
    deletes and attaches it to a session (`UpdateWorkspace`). Its files are read by whom its list
    grants reading (`GetWorkspace`) and changed by whom it grants writing (`WriteWorkspace`) - by
    the workspace, wherever they act, cleared for its classification. One made for a session lets
    the group of the session's participants read and write it; one of its owner's grants nobody
    anything until shared. An agent uses it through a channel besides, where the channel uses it and
    the classifications let it (see [CHANNELS.md](CHANNELS.md#its-workspace)). A process of its
    shell is seen only in the channel it was started in, and ended there by whom may change the
    files there - who could have started it.
*   A skill is owned by the user it was made for - by an agent's tool, its owner - or by the system
    for a skill of the seed; whom its list grants reading read and use it. Using it is `UseSkill`,
    granted as reading: what the owner may read, the agent may follow. A user is shown one only if
    cleared for its classification; see [SKILLS.md](SKILLS.md#who-may-do-what).
*   An artifact is owned by the user the agent that published it acts for, always a user; only its
    owner describes, shares and deletes it. It lies in a project, and lives as long as the project
    (issue 467). Its own list grants reading it - its name, its
    description, which versions it has - and adding to it; each version has a list of its own,
    which grants reading that version. Reading a version needs both, as a file in HDFS or ADLS
    needs its directory (issue [316](../issues/316-store-checks-artifact-without-versions.md)),
    wherever one acts and cleared for its classification. Publishing a version gives the group of
    the participants of the channel it is published in reading of the version and of the artifact,
    so drafts published in a channel of few reach nobody who reads only the version published to
    many. Sharing the artifact hands whom its list newly names to every version there is, unless
    asked not to; a later version reaches the channel it is published in alone (a default for new
    versions is issue [339](../issues/339-default-access-of-new-versions.md)). Whom the artifact's
    list no longer names reads none of its versions. A version is added by whom the artifact's list
    grants `Write`; a version's list grants reading alone.
*   A team is owned by the user who made it; only its owner renames it, sets its members and deletes
    it, and its members read it by an entry of its own list that names it. The group of the
    participants of a session or channel is owned by the session's owner and changed only by the
    kernel, as someone joins or leaves.
*   Every entity has an owner, who answers for it (issue
    [491](../issues/491-every-entity-has-an-owner.md)): the store refuses one owned by nobody, an
    approver or a delegate (`SecurityAttributes::validate`). Initial data belongs to the system:
    what a seed file leaves without attributes is the system's (`SecurityAttributes::systems`).
*   **Whoever answers for something is a person** (issue
    [641](../issues/641-who-may-own-what-is-made-is-decided-in-twelve-places.md)): what is made
    belongs to the principal where it is a person - not to the caller, whose agent would own it,
    nor to the initiator, to whom what is made with the principal's rights would pass -, and to the
    system for a kind of configuration the system itself makes: personalities, templates, bundles,
    skills (`EntityKind::configuration`); nothing else may be made by anyone. An agent owns
    nothing - issue 491 allowed it to own a subagent, which nothing used. The rule is the policy's,
    `AccessPolicy::owner_of_new`: the manager of a kind asks it as it makes something
    (`EntityStore::owner_of_new`), and the store asks it again by `Create`, which admits that owner
    alone. The system itself may do anything: what the kernel makes in its own name - a session's
    own project and its channels, the groups of participants, a `User` record - gets the owner it
    derives from what was made under the rule, and is not asked again. The domain's kinds say
    where what they are may lie, and one thing more: an agent is never the system's, so that no
    context of an agent acts in the system's name (`Agent::validate`, issue 477). Whom something
    belongs to does not change: the store refuses a change of its owner, but the system's. An
    agent's memory and notes are its owner's, whoever's work makes them.
*   A `User` record belongs to the system, too: only the `UserManager` writes it, so that nobody can
    grant themselves roles. What a user writes about themselves - how they introduce themselves, the
    language they prefer - lives in a `UserProfile` of its own, whose owner is derived from the user
    rather than stored, so that nobody can write a profile of someone else that is theirs.
*   Introductions - a personality's, a user's profile's - are public: they are given to every agent
    in every channel their agents or their user take part in. A personality's introduction is
    written by whoever may change the personality; a user's by the user. The rest of a profile is
    read by its user alone - their rules on tool calls among it, which the kernel evaluates in their
    name, as their own answer.
*   What a session or channel is for - its summary and briefing - is written by whoever may change
    the place and given to every agent there whose personality includes it, also to agents owned by
    others. It steers what they say with the weight of the system prompt, never what they may do;
    the prompt part names it as the owner's. A session's purpose is public to everybody in it,
    external agents included; a channel's is classified as the channel.
*   Of an agent, whoever reads a channel it takes part in also learns, besides its introduction, the
    name of its personality - not the personality itself, which stays its readers' -, whether it
    runs here or elsewhere, and who owns it, by name, also when they share no session with the
    owner: the agent acts with its owner's authority, and who talks to it should know whose. All of
    it is read in the system's name, like the names of participants.

### The ownership policy

The `OwnershipPolicy` decides by those attributes and the context's principal - a user
themselves, an agent its owner (see [In whose name an agent acts](#in-whose-name-an-agent-acts)):

*   The owner may do everything. Whom an entry grants `Read` may read and use - write into a
    session, cancel or wake a channel, open a thread in it (`OpenThreadChannel`, issue 557), ask
    an agent in it to answer again (`RetryChannel`), answer the questions of an agent's call
    (`AnswerChannel` - whether they were asked is the agent's to check, not the policy's), also by
    a message that declines them (issue 690). What
    belongs to the system, everybody may read and use - but a secret, which its vault has to grant
    (see [Secrets](#secrets)).
*   An agent reads (`Get`) what its owner may read, and what it takes part in itself - as the
    caller, a participant of the channel or session. What it may do in the place it takes part in,
    it does as itself too: acting in the conversation - cancelling, waking, opening a thread,
    asking for another answer, answering a question -, joining, writing a workspace's files, using
    a skill; and what it said is its own (below). Everything else it does, it does as its owner:
    changing, deleting, stopping, approving and the rest are the principal's.
*   Creating is only allowed with the owner `owner_of_new` names (see [Ownership](#ownership));
    changing and deleting only for the owner.
*   What was deleted is the owner's to read (`ReadDeleted`) and to restore (`Restore`). Removing it
    for good (`Purge`) is the system's alone - the retention policy's - until there is an
    administrator. Being told of a deletion (`HearDeleted`) is allowed to whom reading it was
    until then, by the groups it was read by as well, though they went with it.
*   A message is its author's to modify and to take back: whoever said it - the context's caller,
    an agent for its own message even when it acts for its owner - not the channel's owner.
    Reclassifying a message or a note is the author's and the channel's owner's, as what is in the
    channel is. One action asks it, `ActionType::Authored`, naming what was written:
    `UpdateMessage`, `DeleteMessage`, `ReclassifyMessage`, `ReclassifyNote` in the log.
*   An agent's operation is invoked (`InvokeOperation`, issue 645) - asked for at the channel's
    door, and offered in lists and completion - by whoever reads the channel: its principal, or the
    participant who invokes it itself, as what it reads (issue 642). Whether one who does not
    answer for the agent needs the agreement of one who does is the call's question, the kernel's
    policy of calls (below). Who may not invoke one is not offered it either.
*   A command of the session is decided alike, by the channel it is run in (`ShowCommand`,
    `ExecuteCommand`): by whoever reads the channel - its principal, or the participant who runs
    it itself -, an agent's model calling it too, in the agent's context, as a call the kernel's
    policy of calls decides first (issue 645).
*   Calling a tool (`CallTool`) is always allowed. It stays an action so that another policy can
    decide it; what decides a call here is the tools offered and the kernel's policy of calls -
    the rules of its places, its tool's own flag, whether its invoker agreed, and whether anyone
    could decide it where a person is to (see
    [APPROVALS.md](APPROVALS.md#the-policy-of-calls)).
*   Using a secret (`UseSecret`) is granted by an entry of its vault's access list alone, not by
    the system's owning the vault (see [Secrets](#secrets)).
*   Deleting an agent is its owner's. The channels it takes part in are not changed: it rests in
    them, and that its actors stop there - and start again once it is restored - is done in the
    system's name, a consequence of the deletion, not a change of channels owned by others. A
    sub-agent its agent left without a word is closed with its thread and deleted in the system's
    name too (issue 598): a consequence of what its agent did with its own sub-agent, which it
    might have ended itself.
*   What lies in a session's or a channel's scope - personalities, session templates, component
    bundles, agents, workspaces, skills - is deleted and restored with it in the name of whoever
    deletes or restores it (issue 320), and so is what lies in a project's - artifacts - with the
    project, or with the session whose own it is (issue 467); only finding it is done in the
    system's name. Whoever deletes a session deletes what of its scope they may; if something is
    left - a contributor's agent, an artifact another participant published into its own project -,
    the session is kept, and they are told what is left, by kind and count (`ScopeNotEmpty`, raised
    by what holds the scope). What they may is deleted all the same, so that what is left to do is
    plain: its owners delete it. Whoever restores a session restores it and what of its scope they
    may; the rest stays deleted for its owner to restore. Purging is the system's anyway and done in
    the system's name.
*   The groups of the participants of a session and its channels are not among it: they go and come
    back with the session or channel in the system's name, as they are made and changed (issue 348,
    see [Groups](#groups)), whatever whoever deletes or restores it may do with groups. They are
    deleted at once after its mark, before what lies in its scope is deleted in the caller's name
    (issue 639): a policy that granted deleting by a group would no longer find that group there.
*   The kernel acting on its own uses `SecurityContext::system()`, which may do everything. This is
    deliberate and never a default: an empty context has no rights.
*   Only the system itself acts in the system's name (issue
    [477](../issues/477-only-the-system-acts-as-the-system.md)): what may do everything is the
    context whose caller, owner and principal are all the system (`SecurityContext::is_system`).
    The system acting on someone's behalf - its principal another - has that principal's rights,
    and the clearance of the roles it is given; no agent is the system's (`Agent::validate`), so
    none acts with the system's rights.

What may flow where is not the ownership policy's to decide: copying, publishing and the clearance
at a channel's door are asked of the `ConfidentialityPolicy`. Of a reclassification the policy
decides who may - a channel its owner, a message or a note its author or the channel's owner,
an entry of an agent's memory the memory's owner (`ReclassifyMemory`, by the kernel's verb
`RECLASSIFY`, as a channel's) -,
the `ConfidentialityPolicy` whether the new classification may be given there. Whether an agent may
reach the channel it copies from at all is the policy's, asked before, as `GetChannel`; see
[CONFIDENTIALITY.md](CONFIDENTIALITY.md#who-applies-the-rules).

### How stores check

The stores ask the same way for every entity kind and every backend (`caelumora_store::access`,
asked by the one `CheckedStore` over a backend's storage - no backend asks a policy, issue 446):

*   **Reads** are checked with the attributes as stored. An entity the caller may not read is
    reported as not found, so ids cannot be probed. What lies within an entity under a list of its
    own - an artifact's versions - is the views' to cut from what the store hands out
    (issue [316](../issues/316-store-checks-artifact-without-versions.md)).
*   **The clearance** is asked next of what is classified - a channel, a workspace, a skill, an
    artifact (`Stored::classification`, issue 322): who is not cleared for it does not find it
    either, for every access below, the deleted included. What the views read in the system's name
    they reach themselves: a channel from the reader's place (`confidentiality::channel_reading`) -
    an agent, or a person, may read in part one they are not cleared for as a whole - what of it was
    released to them (issue 655) -, and act nowhere in it.
*   **Lists** are filtered by what the caller reaches: what they may read and are cleared for. What
    a list returns is the store's to decide; a view does not filter it again.
*   **Changes and deletions** are checked against the attributes *as stored*, never against those of
    the new value, which the caller controls.
*   **Creations** are checked against the new entity's attributes.
*   **What was deleted** is not there for any of these. Reading it as deleted asks `ReadDeleted` and
    answers "not found" alike; restoring asks that and `Restore`, purging that and `Purge`. What is
    not marked is neither restored nor purged.
*   **Names** are checked against everything of the kind, also what the caller may not read: a name
    is unique in its name space or not at all. So a refusal (`NameTaken`) tells that the name is
    taken there - not by what, nor whose. For a name space of the caller's own that is nothing new;
    in the global scope it tells a little more than they may read, which is accepted.

### How sessions are checked

What is not a store call asks first and acts afterwards. The `SessionRegister` finds a session for a
caller in one place and checks a running session like a stored one - `GetSession`, answering "not
found" alike whether it runs or not. Stopping and deleting check before they stop anything, in the
procedures of a session (`session::procedure::Stop`, `delete`, issue 593); restoring and purging
reach only what was deleted: restoring asks `Restore` ahead by the session's lifecycle, since its
dependent parts come back before it (issue 639), and the store asks again; purging leaves `Purge` to
the store. A rename is stored first - which is where it is checked - and changes the live entity
only then.

### Access lists

An access list holds entries of a subject and a grant. It only adds to what the owner may do -
allow-only: the union of the entries, no denial, no precedence. The owner needs no entry and cannot
lose theirs.

*   **Grants.** `Read` - getting, listing, using - and `Write`, which covers reading and the content
    besides. `Join` lets one take oneself into a session or channel - whoever may change it takes
    in anyone they may name - and nothing else: who may join reads nothing of it before they did,
    and who reads it may not join by that; a personal `Join` entry is an invitation, used up as it
    is taken (see
    [CHANNELS.md](CHANNELS.md#taking-someone-into-the-session)). Leaving needs no grant: who takes
    part leaves a channel or a session, or takes their own agent out of it, by their own act
    (`LeaveChannel`, `LeaveSession`, see [CHANNELS.md](CHANNELS.md#leaving-a-channel) and
    [CHANNELS.md](CHANNELS.md#letting-someone-go-from-the-session)); the kernel's own context
    may have anyone leave so, asked in their own context - as it closes a thread with the agent it
    owns once its delegation was let go (issue 598). Changing the attributes, deleting and
    reclassifying stay the owner's.
*   **Subjects**, matched against the context's principal, and also against its caller for what a
    participant may do as itself (see [Who acts, for whom](#who-acts-for-whom)):
    *   `Actor` - someone: a user, an agent or the system, never nobody, an approver or a delegate
        (`SecurityAttributes::validate`, issue [491](../issues/491-every-entity-has-an-owner.md)).
        Whom an entry may grant a right is the policy's to say (`AccessPolicy::grantable`, issue
        [641](../issues/641-who-may-own-what-is-made-is-decided-in-twelve-places.md)): the store
        asks it of every entry of every list that grants access to what it stores, whoever writes,
        and refuses the rest. The default policy lets an entry grant a user alone, never an agent
        nor the system: an agent acts with its owner's rights, and an entry for it would let it
        reach what the person responsible for it may not.
    *   `Role` - as the context carries it: a user's own roles; an agent's owner's, and its
        personality's limiting roles besides - the one way an agent may do less than its owner. A
        limit is asked beside the owner's roles, as for a clearance (issue
        [605](../issues/605-a-personality-s-limit-means-two-things.md)): an entry covering the
        grant has to name one of the owner's roles, and one - the same entry or another - a role
        of the limit, which the owner need not hold. So an entry for a role admits an agent at
        most where it admits its owner, and at most where it would admit a holder of its limit's
        roles; an entry for the owner, a group of theirs or everyone, and owning, admit it as they
        admit its owner.
    *   `Group` - a team, or the participants of a session or a channel. A member counts wherever
        they act, not only in that place, and only while the group is there: a deleted group
        grants nothing - except that its members are told of a deletion (`HearDeleted`), since
        the participants' groups of a session go with it, before or after its deletion is
        heard of.
    *   `Everyone` - whoever may be granted a right (`grantable`) - every user -, an agent by its
        owner: a session anybody may join, a workspace anybody may read.
*   **What the policy learns.** Who belongs to a group is a fact neither the attributes nor the
    context carry. The policy asks a `Memberships` source - the store of groups, read in the
    system's name (`StoreMemberships`) -, only where an entry names a group, and only about that
    one group - never what an actor is a member of, which may be thousands of places. The source
    answers the group with its members, also one that was deleted; whether that still counts is
    the policy's to decide. The service `policies` binds the source, which the service `groups`
    provides of its store of groups, made of the policies in turn (`PoliciesPlugin`,
    `GroupsPlugin`). Until the source is bound, and once the store is gone, nobody is a member of
    anything.
*   **Who may name a group.** Whoever writes an access list names a group in it only if they read
    the group (`GetGroup`): naming one grants its members something, and nobody grants what they
    cannot tell to whom. It is asked after the permission to change the list, and only of a group
    the list did not name before.
*   **Entries for groups that are gone.** An entry naming a group that was purged - a team for good,
    the participants of a session or channel with it - grants nobody anything, but stays in the list
    until it is stored again: every change of a controller's document - a session, a channel, an
    agent, a project, a workspace - and every storing of an artifact drops such entries from its
    lists, an artifact's versions' included, told apart in the system's name as it is written
    (`prune_gone_groups` of the `Writing`, through `SecuredMut::access_lists_mut`; issue
    [347](../issues/347-entries-naming-purged-groups.md)). A deleted group keeps its entries,
    granting nothing meanwhile, since it comes back with what it belongs to, and so does one that
    cannot be looked up. Until then its owner sees the entry without a name.
*   **Roles by id.** What is stored names a role by its id; what is written by hand - the user
    backends' configuration, a seed - names roles and is resolved when it is loaded, an unknown
    name being an error.

### Groups

A group (`caelumora_domain::group::Group`, kept by `caelumora-groups`) is a list of actors that
access lists name as one subject, so that what is shared with a team or with a session's
participants follows who belongs to it, without a copy of the members in every list. There are three
kinds, told apart by where a group lies:

*   **A team** is made by a user and lies in the global scope or its owner's; it holds users only
    (an agent is reached through its owner). The `GroupManager` makes it, its one writer is its
    `TeamController` (issue 677); both leave every permission to the store.
*   **The participants of a session or a channel** lie in its scope and have its id, so that whoever
    names them needs nothing but the session's or channel's id. They hold users and agents; a
    channel's approver is no participant (issue 420). Their one writer is what changes the
    participants, writing in the system's name after the change it follows, which is the act that
    was permitted - a group written first would grant one the change then refuses. Who is let go,
    though, the group lets go first, while the session's or channel's controller holds its writing
    (`ParticipantGroups::removing`, issue 679): so that one removed reaches nothing by it once the
    removal is stored, and a group that cannot be written refuses the removal; whether the removal
    is permitted is asked before. The group is derived anew from the participants each time, so
    that a write that failed after an addition is corrected by the next. No `TeamController` is
    handed out for it.
*   **The members of a project** lie in its scope and have its id, as the participants of a
    session do. They hold users alone and change with the project's members alone, written after
    the change it follows, also where it takes members away (issue 679): where writing the group
    then fails - the store failing between the two writes, which is rare -, one taken away keeps
    what the group grants until the members change next. No `TeamController` is handed out for
    them, as for no group that is no team.

The groups of participants and members are stored, a copy of what their session, channel or
project holds, rather than resolved from it when the policy is asked (issue 679): so that teams and
participants alike are one `Subject::Group`, resolved by `Memberships` from one store, and the
store's filter by access in Postgres a join of one table of groups - resolved from its holder, it
would take a subject per kind of holder or a lookup in four stores, three more tables in that
filter, each with participants of its own shape, and the policy reading sessions, channels and
projects, deleted ones too. The copy costs one dependent part of their lifecycles and their
documents (`ParticipantGroups`).

The group of the participants of a session or channel goes and comes back with it (issue 348): the
session's or channel's own list names it, and its members reach it only while the group is there, so
a session or channel that is there has its group there, too. It is deleted and restored with its
mark, in the system's name like every other write of it - not in the name of whoever deletes or
restores the session, as what lies in its scope is (issue 320): it is derived from the participants,
nobody's to keep or leave behind. All of the groups go or none, and if they cannot go, the session
or channel is kept; if they cannot come back, it stays deleted. Its mark is the session's or
channel's (issue 469): the record of the deletion (`Removal::by`) names whoever deleted that, as for
everything that goes with it.

A project (issue 467) is its owner's: only the owner changes it (`UpdateProject`), sets its members,
lifts a session's own, or deletes it. Changing its members is asked before it is asked whether each
member exists, so that who may not change it learns nothing of who exists (issue 312). Its list
names the group of its members for reading, and the participants of each session that lies in it: a
session put into a project shares it with them in the system's name, since changing the session was
asked (`UpdateSession`, and reading the project, `GetProject`), and the entry goes as the session
leaves. Deleting a project deletes the sessions in it as deleting one does
(`session::procedure::delete`), each in the deleter's name, as what lies in a scope is (issue 320);
the group of its members goes and comes back with the project in the system's name, as the
participants' groups do.

The REST API names the participants of a session or channel by the session's or channel's id
(`kind: session`, `kind: channel`), a team by its own (`kind: group`).

### Not decided yet

*   Roles such as an administrator - a right without an object, a capability of a role.
*   What happens to an owner's entities when the owner is removed. For now they stay.

## In whose name an agent acts

An agent is its owner's delegate. It has no roles and no rights of its own, and whoever asks it
lends it none: it acts with its owner's rights in all it does - but in the place it takes part in,
where it reads and acts in the conversation as itself, and in what it said, which is its own (see
[Who acts, for whom](#who-acts-for-whom)). It is the model of a person one turns to because they
are entitled to something - they check the request, and carry it out with their own rights. In
three parts:

1.  **The agent acts with its owner's rights.** Every context an agent acts in names it as the
    caller, its owner as owner and its principal - its owner - as principal: the one it speaks in
    when nobody asked (`SecurityContext::of_agent`) and the one of a turn, the request's continued
    as the agent. The kernel builds the context it decides by, at every check, from the agent's
    record and its owner's roles as its controllers hold them; the agent, on the agent side (see
    [ARCHITECTURE.md](ARCHITECTURE.md#principles)), holds none and names none (issue
    [516](../issues/516-the-runtime-trusts-the-agents-linked-into-it.md)). The channel's door builds
    the context it admits an envelope in (see [What enters a channel](#what-enters-a-channel)), the
    agent's runtime the context of every call a piece of its work makes of the kernel - through the
    work bound once (`ActorRuntime::work`, a `WorkRuntime`, issue 644) -, from the participant the
    channel resolved, with the initiator the work names - for the record. A
    piece of work has one context: the views a turn navigates and the components it calls ask in the
    turn's; a component's own is only for what it reads while it is built. So what the agent reads,
    the tools it calls, the credentials they reach with and the clearance it is judged by are its
    owner's, whoever asked - within its session too: it reaches another channel if its owner may
    read it or it takes part in it itself, and copies from it what the flow rule lets into its own;
    what it knows itself - its memory, its private notes - it reaches through itself, by the flow
    rule alone. An agent must not see more than the person responsible for it, and it passes on
    whatever it read to whoever it answers next - so what it may read is fixed by its owner, not by
    who happens to ask.
2.  **The owner checks the request**, where a call is admitted (`ToolExecutor::admit`, which asks
    the kernel what is the kernel's, `WorkRuntime::admit_tool_call`): the policy, the owner's rules
    for the place - evaluated in their name, as their own answer - and the approval of the owner or
    whom the agent's list lets read it (see [APPROVALS.md](APPROVALS.md#who-may-approve)). A
    personality's limiting roles narrow the agent further. A tool that needs no approval is the
    owner's approval given in advance.
3.  **Whoever asks may ask** - today by taking part in the channel the owner put the agent into.
    What comes of it reaches them only as the flow rule lets it into the channel.

Whoever asked stays in the context as its initiator - the root of the chain, the agent itself when
nobody asked: for the record, and for which request a turn answers - never for rights. The questions
a tool puts to the agent's owner go to the owner, not to whoever asked. What the kernel asks in
someone's name on its own - whether a participant of a channel could still start a command there,
whom the approver counts as who may approve - has the system as its initiator.

There is no delegation chain. An agent that mentions another does not delegate to it: the other
answers for its own owner, bounded by the channel, with whoever began the conversation as its
initiator. Neither does a sub-agent (issue 558): it is an agent of whom its giver acts for - the
person who started it, or the owner of the agent that did (issue 690) -, acting for them, bounded by
its personality and the channel, and what is delegated to it carries the initiator of the chain that
delegated. It is started only of a personality limited at least as the giver is - where an agent
that starts it is limited, every role the personality names is named by its limit too
(`SecurityContext::covers_limit`, issue 597); a person is limited by nothing -, so that it is
admitted and cleared for nothing its giver is not: a check as it is started, not a chain of rights -
a personality widened later is not followed. Its tools and approvals are its personality's; which
personalities it may be of, the session's component `subagents` lists, and the kernel's command
checks (issue 690).

**What this accepts.** An owner who puts an agent into a channel without requiring approval lets
every participant read through it whatever the agent may read - within the channel's classification,
since nothing flows above it. That is the consequence of the owner's check, not a gap in the rule;
the answer is approval, rules of the place and limiting roles, not the asker's rights. Who may ask
an agent at all could later be decided by its owner, as an action of its own. The security suite
pins these rules.

## Where permission checks go

Every question has one of five reasons to be asked; a question with none is removed. Which act
asks what, in whose name and by which reason is mapped, check by check, in
[PERMISSION-CHECKS.md](PERMISSION-CHECKS.md).

1.  **The entity layer always asks.** The store asks `Read` on every read and the verb on every
    write, answering "not found" and "denied" (see [How stores check](#how-stores-check)). It is the
    last line, whether or not an act asked before.
2.  **An act asks before it stores only if it does something first** - changes another object
    (stops actors, deletes files, makes agents, sends something), or asks something about others
    that the actor could not learn otherwise (a participant's clearance, whether a user exists).
    Then it asks its verb in the order (see [Acts that check
    themselves](#acts-that-check-themselves)), and the store asks again when it stores. That
    pair is the rule, not a double; no token tells the store it was asked already. What it only
    reads before - the object it reached, the flow of what the actor asks for, a group the actor
    names - is no reason: the store's question is then the only one.
3.  **The channel decides what enters it**, once, as it takes it in (see [What enters a
    channel](#what-enters-a-channel)). Actors ask nothing for what they send - but a person's,
    which asks ahead whether they may say anything in the thread before their message or command
    acts on others (`ChannelLoop::require_may_say`, issue 690): it wakes agents, opens threads.
    The channel asks again as it takes the message in - ask ahead, ask again
    ([PATTERNS.md](PATTERNS.md#ask-ahead-ask-again)).
4.  **Every act has one owner, and only the owner asks, once**: a tool call the `ToolExecutor` as it
    admits it - a person's call of an agent's operation too -, a command of the session the
    `CommandExecutor`, a secret the `SecretManager`, a skill the `SkillManager` and its controller,
    an answer to an approval the approver, which holds the approval: the channel lets it in
    by its form alone (rule 3), and the approver asks whether its sender may approve the calls of
    the agent that asked as it counts it (issues 312, 567). A component reading beyond its channel
    leaves it to the views, and what a system service keeps - an agent's note, an entry of its
    memory - to the service, which decides as its writer commits it, and asks a reclassification of
    its writer in the turn's context.
5.  **Offering is not permitting.** The views, a snapshot's flags, the filters of lists, the
    approver's choice of whom to wait for, the visible commands, the event bus and the channel's
    choice of whom it gives what only an agent's owner sees (issues 628, 630, 651) ask
    to decide what to show or whom to wait for, never to permit; the act asks again when it is
    done, and that is no double. The form tells them apart: enforcing asks with
    `Enforcement::require` and `ConfidentialityQuestions::require_*`, offering with
    `AccessQuestions` and `ConfidentialityQuestions::may_*`. What the kernel offers of its own
    accord, no act of the person's - whom the approver counts, whom the channel delivers what
    only the owner sees -, it asks in the person's context on the system's word
    (`ChannelLoop::may_approve`, `context_readers_of`), so that it never counts as a refusal of
    their own after what was asked on their word (see *The order* in
    [Acts that check themselves](#acts-that-check-themselves), rule 3).

Who enforces is who acts; one place decides (issue 593). What an object does itself it enforces
itself, in the method that does it: a channel its `cancel`. An act across objects - taking
someone in, letting them go, creating, deleting or restoring a channel or a session, reclassifying a
channel, opening and closing a thread - is a procedure's, and the procedure enforces it, in the
order of the rules above; a store or a controller enforces as it writes (rule 1) - a controller,
besides, what a change of its own document asks beyond the store's verb, such as reclassifying a
channel (see [STORAGE.md](STORAGE.md#controllers), "Its permissions"). None of them
holds the decision: whoever enforces asks the place that decides - the `AccessPolicy` by
`Enforcement::require` for one action, `Participation` for participants (who may run, take part, act
for whom), `caelumora-domain` for the rules of a document - and turns a refusal into its own error.
A procedure that must know an answer before it changes another object asks the same place ahead, and
the object asks again as it acts - as opening a thread is asked ahead, before its founders are taken
into the session (`channel::require_opening`).

One enforcing site turns a refusal into an outcome of its own rather than an error: the
`ToolExecutor`, which answers a call refused by the policy as forbidden. It asks as every act does,
so that the refusal is logged alike. `session::procedure::channel::reclassify` asks `may_publish` of
the old classification into the new one to learn whether the channel was lowered: a question, not a
permission, and the same one an agent asks at its next step, so that both agree on what was lowered.

### Access questions

A pure access question - "may they?", asked from outside an entity to decide what to list or offer -
is a method of `caelumora_security::AccessQuestions`, not of the entity. They are asked by the
views, which decide what a client lists and offers; by the views an agent's turn navigates, deciding
what an agent may read of other channels, and by the readers of the system services - what an agent
may recall of its memory -, in the context of the turn; by an agent, deciding what it may put up for
approval; and by the approver, deciding whom it waits for - an answer it then checks as the
act it counts for. An act has no question of its own: calling a tool, changing a message,
reclassifying it are asked with `Enforcement::require` where they are decided.

The flow is asked alike of the `ConfidentialityPolicy`, through `ConfidentialityQuestions`: the
`may_*` to decide what to offer, the `require_*` for an act, answering a refusal with the act's own
error and logging it alike.

`AccessQuestions` is an extension trait on every `AccessPolicy`. A verb on one stored entity is one
question for every kind, `may::<Kind>(context, verb, attributes)`, named by its verb (issue
[640](../issues/640-views-and-access-questions-are-written-per-kind.md)): a plugin brings the verbs
of its kind (`CustomVerb`), not questions; an act of the kernel on one entity is a verb too (issue
[642](../issues/642-kernel-acts-are-variants-instead-of-verbs.md)). What asks about more than one
entity - an agent's tools in a channel - is named. Each question has one place, but only
translates into an `ActionType`. The decision stays with `check`, so no policy can answer a
question differently from the action.

### Acts that check themselves

An act that checks its permission as part of what it does - `ChannelLoop::cancel`,
`ChannelLoop::close_thread`, a store's `update_channel` - keeps that check itself. Only pure
questions go into `AccessQuestions`, and none onto the entities.

Such an act checks with `Enforcement::require(context, action, refusal)`, another extension
trait on every `AccessPolicy`. It answers a refusal with the act's own error and logs every
refusal alike, at `debug!`, naming the action and what identifies its object, never content such as
a tool call's arguments. `refusal` is handed what was refused, a `Refused` (`ActionType::refused`:
what the action is about - the kind of an entity, or `agent`, `command`, … for the kernel's own
actions - and the action as the log names it). The act's error carries it as its
source, so that whoever answers the error finds it in the chain, whatever wraps it (issue 323); an
act that answers a refusal as absent, so as not to tell that the object exists, drops it.

**The order.** An act reaches its object first; what tells the actor only about their own
request may follow; their own permission comes before anything of others and before anything is
changed:

1.  **Reaching** is reading the object (`Get…`) and, where the object is classified, being cleared
    for it - what the views ask (`channel_reading` for a channel). An act that names its
    object by id reaches it as one that navigated to it. Who may not reach it is answered "not
    found", so that nothing can be probed; a channel deleted is "gone" only to whom a live one
    would be there. What is read through the store is reached by it, the clearance included (see
    [How stores check](#how-stores-check)); what was deleted is reached as the store lists it.
2.  **The actor's own request** - its form, the structure of the reached object, the flow of what
    they ask for - may be asked next: it tells them nothing they could not know.
3.  **The actor's own permission** comes before anything of others and before anything is changed:
    who may not do it is refused before the rest is looked at, and learns nothing of the others on
    the way. Where nothing of the kind follows, it is the store's question alone (rule 2). Every
    refusal of a permission is "forbidden".
4.  **The others** - a participant's clearance, an agent's personality, whether a user exists -
    and what the act changes before it stores.

The store asks again as it stores (rule 2): that pair is the rule, not a double.

**Actors are controlled only through such acts.** `Actor::stop` and `end`, and the control
of an actor's turns - `Turns::cancel`, `retry_turn`, `interrupt_tool_call` and `wakeup` - check
nothing: they are the consequence of an act that was checked - cancelling or waking a channel or an
actor, interrupting a tool call, removing a participant or leaving, deleting a channel, stopping or
deleting a session, a request to answer again the channel admitted - and know no caller. Only the
channel calls them: the `Actor` and `Turns` traits are public, so that a kind of agent can be built
in a crate of its own (issue 370), but an
actor is handed out of the kernel to nobody - the `Moderator` trait that is handed actors and
`ChannelLoop::actor` stay crate-internal, and a frontend reaches its user's actor through
`ChannelLoop::user_actor` and acts through that actor's own methods, never the control methods.

**What is linked into the program is trusted by its level** (see
[ARCHITECTURE.md](ARCHITECTURE.md#principles)): a plugin of the platform, which brings what is the
kernel's, as the kernel, a plugin of the agent side for its honesty alone. The guarantee has two
levels (issue [656](../issues/656-a-library-is-promised-to-be-trusted-for-nothing.md)). What the
kernel enforces where its resources are touched protects against a mistaken plugin of the agent side
and against its model; what such a plugin states and does on its side is trusted, and it is reviewed
as kernel code is. So the kernel checks every call of the interface it gives the agent side in the
name of the actor it made it for; a decision the agent side needs (whether a tool call is admitted,
whether its tool set may be offered, whether it may recall what it read elsewhere) is a call of the
kernel, decided by the kernel; and what touches the kernel's resources (a secret, the workspace,
what is kept) is checked once more where it is touched, in the same name.

Against the agent side the kernel ensures two things: that it reads nothing it may not reach through
its channel and the views, and that nothing it says or keeps in its channel lies above the channel.
What it names of its channel is checked to be its channel's: an attachment to copy is read as the
channel holds it (`WorkRuntime::copy_attachment`); an attachment its model is given along is read
only from the channel's key space (`ActorRuntime::load_attachments`), and so is what a tool's result
gave and showed as the channel admits it (issue 549). What lies there and the agent did not hear, it
cannot name, since its key holds a random id.

What the agent side states and does is its word, which the kernel trusts and does not check: the
labels of what it writes below those bounds (its messages, the content it keeps), the classification
of the place it stages for (`WorkRuntime::commit_staged`), the bounds it checks on its side (a
tool's `requires_approval`, which it hands the kernel as the tool declares it, and
`CallVisibility`), that it asks the kernel whether a tool call is admitted and keeps to the answer
(`WorkRuntime::admit_tool_call`, `rule_denying`; a tool whose effect lies outside the system runs if
the agent side runs it), and an agent's transcript. Who invoked a call (`ToolCall::invoker`) is its
word, for admitting the call, for the model's and the agent's own calls alone: a call it says a
person invoked is admitted only as the one of the request the channel's door admitted of that
person, which the work answers, of its operation and with the arguments the operation's parameters
read of their line (`ChannelLoop::take_invocation`, issue 645), once, or else it is forbidden; which
request a work answers is the agent side's word, as the work is (`ActorRuntime::work`). That a
message it says carries a person's call is given that person whole, live and from the history
(`Envelope::apart`, `Recorded::as_seen_by`), is its word as well, as the visibility it withholds the
call by from everybody else is: a plugin that would hand a call to someone could as well publish it
to all. That what it writes is classified at least as what it has seen is kept by the agents' crates
(`Work::see`). The kernel would have to track every turn and read a plugin's configuration to check
these, taking the agents' logic over. What the kernel answers when asked (the policy, the rules of
the places) holds whatever the agent side's flags say, and the bounds above whatever it states. A
plugin of the agent side is designed as if it ran in a process of its own and reached the kernel
through its API alone (see [ARCHITECTURE.md](ARCHITECTURE.md#principles)): what its own code could
do in the program's process beside the API is not what the kernel defends against, but what its
review is for.

### What enters a channel

The channel decides what enters it: every event an actor sends is admitted or rejected by the
channel's loop, in order, as it takes it in (see [CHANNELS.md](CHANNELS.md)) - against the channel
as it is then, so that nothing changes between the check and the entry, and in a context the
channel builds for the sender itself, from its participants as the controllers hold them now,
with the initiator the event names (issue 516): an envelope carries none, and an actor's word on
its rights is never taken. The actor that sends asks nothing of the policy. So a message, a change
of one, a reclassification, a request to answer again and an answer to questions are each asked
once, in the sender's name - first whether it may act so, then the flow of what it carries -, and
what is rejected is answered to its sender alone (`EventRejected`), recorded to it alone; what was
rejected entered nothing and is not recorded (issue 417). An answer to an approval request names the
request alone, and the approver, which holds it, asks whether its sender may approve the calls of
the agent that asked (`ApproveAgent`), in the context the channel admits them in, and refuses
it to them alone otherwise (`EventRefused`, issue 567).

## The security suite

`caelumora-kernel/tests/security_suite.rs` runs the whole kernel with the ownership policy, as a
frontend does, with users of different permissions, and the `tests/security_suite.rs` of the agents'
kinds runs their actions in the same world with the agents' plugins. Its policy records every
question it is asked, with the context it was asked in and the answer it gave
(`caelumora_kernel::testing::Checks`): a decision as `yes` or `no`, a question that answers data -
how far someone is cleared, what of a channel may be copied (`Reading`) - with how far, `whole` or
the classifications of the bound (issue 655). Each test of an action asserts, for the action's
owner, someone taking part and a stranger, what the action comes to and the permissions it needs:
the questions asked in their name, each once, but the reaches answered yes - what one who acts for
themselves reads on their own word, and their own clearance, as long as it lets anything be read -,
which every allowed actor passes; a reach answered no stays, since it refuses. A clearance too
narrow for what is reached refuses by its bound, which a test looks for in the questions asked. The
suite is the record, in code, of which permissions each action needs; issue
[198](../issues/198-security-scenarios.md) says what is expected and why.

What the order protects is checked by one function over whatever a test records
(`Checks::assert_in_order`, issue 633): who is refused a permission of their own was asked nothing
of others on their word before. A test asserts the questions in order only where its point is
their order - among the questions of an action that succeeds: reaching first, its own permission
before the others - or how often one is asked; how often each is asked, the pair of rule 2 among
them, [PERMISSION-CHECKS.md](PERMISSION-CHECKS.md) records. A test whose point is that nothing of
something is asked - of an agent, of its personality - looks for it in the questions asked, since a
reach answered yes is no permission.

**Every new action that acts in someone's name is added to the suite**, with the permissions it
needs and what it answers to each of them; so is every change to what an existing action asks. A
change of a test's permissions is a change of the permissions an action needs, and is reviewed as
one; a change of the questions in order, where a test asserts them, is a change of the order. What
the kernel asks in someone's name on its own, while an action runs, is not the action's: the suite
leaves it out of the action's questions and records it in a test of its own.

The world the suite runs in - the kernel, the recording policy, the users alice, bob and carol, and
the helpers that put what the system starts from into the store - is `caelumora_kernel::testing`,
public behind the feature `test-support` (issue 323). It runs no agent; the actions of agents are
tested in the same world with the plugins of their kind, in the suite of each kind: an agent whose
model runs here with the models of a test (`caelumora-agent-internal/tests/security_suite.rs`, on
`caelumora_agent_internal::testing::world`), an agent that runs elsewhere with a scripted remote
agent (`caelumora-agent-external/tests/security_suite.rs`, on `with_remote_at_work`; issue 370). A
plugin's actions are tested in the plugin, in the same world, taken as a dev-dependency with that
feature, and follow the same rule. What a procedure carries out, the suites and the plugins' tests
call through the kernel's, the session's and the channel's methods for tests in the `testing`
modules (`Kernel::delete_session`, `Kernel::delete_project`), so that an act carried out another way
changes the tests in one place.

### Filters

`AccessPolicy::check` is called directly only by `AccessQuestions`, by `Enforcement` and by
filters: a store filtering a list, the commands a user is shown - and, through `check_each`, the
event bus choosing whom an event reaches.

## Views

What a frontend reads, it reads through the kernel's **views** (`caelumora_kernel::session::view`):
the sessions, their channels and their participants as one viewer navigates them. A view is a node
the viewer stands on; its methods are the edges to the next ones, and each edge asks its own access
question, in the viewer's name:

*   `Kernel::views(viewer)` is the root, from which the sessions the viewer may read are
    reached. An agent's root is its own session, through its turn; it reads from its channel by the
    confidentiality rules (see [MEMORY.md](MEMORY.md#reading-other-channels)).
*   A session reaches the channels the viewer may read - a user cleared for their classification, an
    agent also by its own taking part and as far as they may be copied into its channel - and, for
    an agent, the channels it takes or took part in through itself, of which the notes' plugin reads
    its own private notes (`channels_taken_part_in`).
*   A channel reaches its participants, also an agent that took part and left, so that what it saw
    stays readable.
*   A participant answers what may be read of it: an agent's context to whom may read it
    (`ReadContextAgent`); its tools to whoever reads the agent and every participant of the channel,
    since what an agent can do there is no secret among those it works with (`ReadAgentTools`); what
    it was built from to its owner alone, since that is configuration and the component bundles it
    includes may have been shared with its owner alone (`ReadComponentsAgent`).
*   Workspaces and artifacts are reached by their access lists, wherever the viewer acts, cleared
    for their classification; an artifact's view holds and hands out only the versions the viewer
    may read. Where a version was published and by whom is named only where the viewer reaches that
    channel, so that a version shared beyond it names nothing of it. The viewer's own list of
    artifacts holds those they own and those shared with them, a role of theirs or a team they
    belong to; what reaches them only as a participant of a channel is listed in that channel.
*   Projects are reached by their access lists (`GetProject`, issue 467): the viewer's list of
    projects holds the shared ones they own, work on or are shared; a session's own is reached
    through the session, whose snapshot shows the project its results go to to whoever reads that.
*   Agents are reached on their own by reading them (`GetAgent`), wherever they take part. An
    agent's view reaches the channels it takes part in only as the viewer reaches them through their
    sessions: reading an agent grants nothing of where it takes part. What it is made of is named in
    the system's name; the personalities listed to make an agent of are those the viewer may read.
*   `Views::channel_of` reaches the channel a recorded piece of knowledge names, or the one an
    artifact's version was published in, wherever it is, and answers whether it is there
    (`Reached::There`), gone - with who deleted it and when, if the viewer could read it were it
    there (`Gone`) - or never there to them (`Never`), so that nothing can be probed.

What is read as it is stored - agents, workspaces, projects, groups, session templates, a plugin's
skills and artifacts - is reached alike, as one node of a stored entity (`EntityView`, issue
[640](../issues/640-views-and-access-questions-are-written-per-kind.md)): by its id
(`Views::entity`), listed as its kind lists it to the viewer (`entities`), by a condition
(`entities_where`) and as deleted (`deleted`), each asked of the kind's store in the viewer's name.
Sessions, channels and participants, which a running loop holds, are navigated by hand.

What does not exist and what the viewer may not read are one answer, so that nothing can be probed:
for a session and a node of a stored entity `ViewError::NotFound`, named by the kind, as the
store's; for a channel, a participant, a message their own not-found.
A node is reached through the running loop where there is one and from the stores otherwise, so the
same navigation serves running and stopped sessions alike, and reaching a session does not start it.
Names are read in the system's name. Among what makes a name known: whoever may read something of a
user's scope learns whose it is, by name (`Views::scope_snapshot`, issue 475); whoever may change
a project, a workspace or an artifact sees by name whom its access list names, a user or an agent
among them even where they cannot read them (`Views::access_snapshots`).

A node answers with a **snapshot** (`caelumora_domain::snapshot`) for a client that lists and
offers, with flags such as `can_change` and `can_read_context` decided for the viewer. What else it
holds the caller chooses as `Detail` flags, combined freely, so that what reads every agent's state
is paid only where it is shown. A detail that cannot be read is left out, and the rest is answered.
The REST server only maps snapshots to responses and asks the `AccessPolicy` nothing. A frontend
never asks the access questions itself.

A node is data the viewer was allowed to reach; it decides nothing, and it does nothing: a view is
read, and offers nothing that changes something or acts in someone's name - not a workspace's files,
not a command, which is its owner's, the manager's, nor a running session or channel, which the
session register holds; a plugin's command is handed what it acts on by its context
(`CommandContext::session_loop`, `channel_loop`). An act never relies on a node: it checks its own
permission when it acts. Where it acts in a channel, it asks first whether the caller may read the
channel, as the views reach one: `confidentiality::channel_reading`, the one place that decides how
a channel is read.

The agent side reads through **readers** (`SessionReader`, `ChannelReader`, `ParticipantReader`,
issue [516](../issues/516-the-runtime-trusts-the-agents-linked-into-it.md)): the part of the views
an agent's work reads through, which the views implement. A turn is handed a reader of its session
(`WorkRuntime::session`), never a view, so that it reaches no policy, no manager and no context
through what it reads. What a system service offers an agent's work of its kind - the kernel for its
own, the workspace - it binds to every piece of work as its extensions (`WorkExtensions::reader`,
`writer`): traits of its own, made from the work's session as the work reads it, and so acting in
the work's context - a reader the situation hands out (`Situation::reader`), a writer the turn's
view (`Turn::writer`); see [PLUGINS.md](PLUGINS.md#what-a-system-service-offers-an-agents-work).

## Users

Where users come from and how their credentials are verified is pluggable, in the same way as
secrets. A `UserBackend` is one source of users; the `UserManager` holds an ordered chain of them,
configured in the `users` section, each of a type that a plugin may add (see
[CONFIGURATION.md](CONFIGURATION.md#backends)). The service `users` of `caelumora-users` makes the
manager (`UsersPlugin`) and hands it to the kernel, which offers it to the frontends
(`Kernel::user_manager`). The manager records the users in the stores and announces them on the
event bus. It hands out
the controller of a user (`UserManager::controller`) only to whom may read the user's profile, which
the controller shows.

Looking a user up and verifying a credential are separate acts. Verification never hands out
the stored credential, so backends that verify by binding (LDAP) fit the same trait as backends that
compare a hash. How a backend assigns `UserId`s is its own business; the only contract is that the
same user keeps the same id, across restarts included.

**The `UserManager` is the one writer of user records.** A backend says who a user is by its source
(id, name, roles) and writes nothing. What it answers at a login, and when the REST server asks
about the user on renewing a token, the manager compares with the record stored, stores what changed
and announces it, in the system's name. Every `UserController` follows these announcements, in every
instance, so that it holds the roles as they are stored - a role given or taken takes effect at the
next login or renewal, within half a token's lifetime. A user whose record was deleted, which no act
does and which is not supported, is shut out as one no backend knows: their login is refused as a
wrong password is, and the next renewal ends their session. Their record is left as it is. A backend
that finds its users by name in the store, as `accept_any` does, finds none under a name whose
record was deleted, and answers a new user under it.

### How the chain fails

The user chain fails as the fallbacks of a vault of secrets do (see [Secrets](#secrets)), and
hides who exists:

*   `Ok(None)` passes the question to the next backend.
*   A rejected credential or a failing backend ends it. A broken user file must deny, never fall
    through.
*   An unknown user is reported exactly like a wrong password.

There is no default backend. Two are built in:

*   **`file`** reads the users from a YAML file written by hand: per user an `id`, a `username`, an
    optional `email`, `roles` by their names and the `password_hash` - an Argon2 hash as a PHC
    string, never the password. The id is written down, not derived from the name, so that a user
    keeps it when renamed. The file is read anew at every question, so that a user added or
    removed counts without a restart, and once when the backend is made: a file that is missing,
    unreadable or invalid - an unknown field, a name or id twice, a role not configured, a hash
    that is no Argon2 hash - is refused at startup, and later denies every login rather than
    knowing nobody. A file that others may read, or others than its owner change, is warned of at
    startup.
*   **`accept_any`** is a development stand-in: it accepts any username, with any password or
    none, and finds users in the `EntityStore`. It must be enabled explicitly and warns at
    startup.

The roles a backend gives must be configured roles - refused when it is made otherwise; what roles
grant - clearances - is described in [CONFIDENTIALITY.md](CONFIDENTIALITY.md#clearances).

A user of the file is added by hand. The id is any new UUID (`uuidgen`), the hash is made with the
`argon2` command line tool, from a salt of its own for each user, e.g.:

```sh
read -rs PASSWORD; printf %s "$PASSWORD" | argon2 "$(openssl rand -base64 12)" -id -t 2 -m 15 -p 1 -e; unset PASSWORD
```

## Authentication

Users are authenticated by the frontend that serves them; the kernel only receives the
`SecurityContext` it builds. The REST server logs a user in through the `UserManager` and keeps the
login as a short-lived signed token in a cookie, renewed by use and bounded in its lifetime, since
it cannot be revoked (see [REST-SERVER.md](REST-SERVER.md#authentication)). The TUI acts for the
user its `--user` names, through the same `UserManager`, but without a password: it runs in the
kernel's own process and holds the stores itself, so it vouches for whom it acts for
(`Credential::Trusted`) - a secret would keep out nobody it does not already let in. Every backend
takes that for the users it knows, so that the chain answers it for a user where it would answer a
password.

## Secrets

Component configuration - such as an `mcp_server`'s `auth.secret` - may need to reference
credentials without embedding them in persisted configuration. A secret is named by its vault and
its key, `vault/KEY` (`SecretRef`); a key alone is no reference, so which credential is meant is
never left to a search. A vault is a named entry of the `secrets` section: a `SecretBackend`, where
its secrets come from, and what the core reads beside it - whom it grants their use (`acl`), where
they may be sent (`origins`) and the vault it falls back to for a key it does not have, in turn. The
fallback is followed only where the backend did not have the key; a backend that fails fails the
lookup, so that a vault that is down never lets another credential be sent in its stead. Fallbacks
that lead to a vault not configured or back to where they began, and a vault named `user`, the vault
of whoever acts (issue [343](../issues/343-users-bring-their-own-secrets.md)), keep the server from
starting. Built in are the backends of a JSON key/value file, re-read on every lookup so that
secrets can rotate without a restart, and of the process environment; a plugin may add others (see
[CONFIGURATION.md](CONFIGURATION.md#backends)). Every access to a backend is a read. The vaults, the
`SecretManager` that reads them and the service `secrets` that makes them lie in
`caelumora-secrets`.

Every lookup asks the `AccessPolicy` whether the vault may be used (`UseSecret`) before the vault is
asked, and each fallback alike once the vault before did not have the key: a fallback refused is
refused. A vault's attributes are the system's, with the access list the configuration gives it
(`acl`): an entry granting `read` lets its subject use the vault's secrets, an agent by its owner;
without one, the vault is the system's alone. What the system owns, which reading lets everyone
read, is not everyone's here (`Grantee::Principal`). The policy is given the vault's attributes,
never the key. Then the vault's origins are checked: a secret is resolved to be sent to a URL, and a
vault that names `origins` lets it go only where the URL's origin - its scheme, host and port - is
among them - an empty list lets them go nowhere, to what the server uses itself alone -; one
without, anywhere. What the server uses itself, sent nowhere - the signing key of its tokens, a
database's URL, which is the secret itself - is resolved with no URL. A refused origin, like a
refused use, is not passed over to a fallback. A process of a workspace storage that hands on the
program's environment (`environment: inherit`, for a program of one person, see
[WORKSPACE.md](WORKSPACE.md#storages)) reads it without asking, what the backend `env` reads among
it. A component of the agent side holds no `SecretManager`: it is handed the secrets that may be
read in the name of the work it serves (`Secrets`, bound by the kernel, `WorkRuntime::secrets`,
issue 516), and each read is checked in that name. What resolving asks of the vault a reference
names is asked three times: where a configuration that names it is written, in the writer's name,
before the verb; where it is built, in its owner's; and at every use, in the name of whoever acts
(`SecretManager::require_usable`, issue [310](../issues/310-secrets-have-no-owner.md)) - the first
two of each remote side a component's kind declares (`ComponentKind::extracts`), so that whoever
writes a component that names a secret may use it themselves, and an agent whose owner may not is
not built.
