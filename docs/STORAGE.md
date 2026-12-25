# Storage

Caelumora keeps two kinds of data apart: long-lived **entities** - definitions and identities - in
the entity stores, one `EntityStore<T>` per kind, and frequently changing runtime **state** in the
`StateStore`, with the histories the states hold read through the `HistoryStore`. This document
describes the stores, who writes what, and the controllers that hold the entities of a running
session live. How access to stored entities is checked is in [SECURITY.md](SECURITY.md); which
stores are used is configured in [CONFIGURATION.md](CONFIGURATION.md).

## The entity store

The entity stores (`EntityStore<T>`, in `caelumora-store`) keep the long-lived domain entities:

*   **Personalities**, the definitions of agents, **component bundles**, the components several of
    them include (see [Component bundles](#component-bundles)), and **session templates**, which
    sessions are made from.
*   **Identities**: agents, sessions, channels and users. A channel is a document of its own, which
    its session lists by id.
*   **User profiles**: what a user says about themselves - introduction, preferred language,
    answers given in advance. One per user, apart from the `User` record (see
    [SECURITY.md](SECURITY.md#ownership) for why).
*   **Workspaces**: a tree of files a user owns and attaches to sessions (see
    [WORKSPACE.md](WORKSPACE.md)). The document names the storage its files lie in; the files are
    no part of it.
*   **Projects**: what holds the results of sessions, each a user's (see
    [PROJECTS.md](PROJECTS.md)): a session's own lies in the session's scope, a shared one in the
    global scope or its owner's; each holds a scope of its own, where its artifacts lie.
*   **Skills**: instructions written down for agents, a kind of the plugin `caelumora-skills` (see
    [SKILLS.md](SKILLS.md)).
*   **Artifacts**: results an agent published, each a user's, with its versions, a kind of the
    plugin `caelumora-artifacts`. Their content lies in a storage of content (see
    [Content](#content)), not in the document.
*   **Groups**: lists of actors an access list names as one subject - a user's teams, and the
    participants of every session and channel (see [SECURITY.md](SECURITY.md#groups)).
*   **The kinds of the plugins** (see [PLUGINS.md](PLUGINS.md)), kept like the kernel's.

Each kind is kept by a store of its own, `EntityStore<T>` (issue
[323](../issues/323-kinds-enumerated-in-the-core.md)), with the same methods for every kind.

**A backend keeps, the store checks** (issue
[446](../issues/446-stores-check-access-each-and-are-enumerated.md)). A backend - `MemoryStore`, for
tests, or `JsonFileStore`, of the plugin `caelumora-store-json` - is a `PersistenceBackend`: it
keeps the documents of every kind, each kind in a `DocumentStorage` of its own, and the states with
their histories and transcripts, and asks nothing. It offers each part by a method of its own
(`documents`, `state_store`, issue [448](../issues/448-persistence-inherits-the-state-stores.md))
and is none of them, so that a backend that keeps only the one part - a database of the entities
alone - refuses the other; the memory store is the state store itself, the JSON store hands out its
`JsonStates`, which keeps them where a `StateLayout` puts them, so that another backend over files
keeps them in places of its own. The read sides of the histories and the transcripts are made over
the store of the states by `Persistence` (`Histories`, `Transcripts`), the same for every backend. A
storage keeps documents serialized, by id, and is not generic, so that a backend opens the storage
of any kind, a plugin's too, without knowing its type: the memory store keeps them in a map, the
JSON store one file per document in the kind's directory, `entities/<kind>/<id>.json`, as
`FileDocuments`, which keeps them where a `DocumentLayout` puts them and as a `DocumentFormat`
writes them, so that another backend over files keeps them in places and forms of its own; a write
holds the lock of a file, `entities/<kind>.lock`, against every process. What every kind's store
does - read the document as its type, ask the policies, order the steps - is written once, in
`caelumora-store` (`CheckedStore`, over `access`), for every backend alike.

A backend is made ready once, at start (`PersistenceBackend::open`, issue
[447](../issues/447-store-seam-not-fit-for-a-database.md)): after every plugin registered, so after
the kinds of the kernel and of the plugins were opened, and before anything reads or writes. A
database connects there - by a secret, which the backend is given when it is made -, applies its
migrations and makes what its kinds need; the memory and the JSON files need nothing. A kind opened
later is the backend's to make ready when it is first used. The service `stores` opens them as the
microkernel opens the services (`StorePlugin`); whoever makes stores of their own opens them
(`Persistence::open`), the backend of the states first, then that of the entities, if it is another
instance.

What the kernel holds is one `Persistence`, the stores, which the service `stores` provides
(`StorePlugin`, of `caelumora-store`): made of the backend the configuration names under
`persistence.entity_store`, the one it names under `persistence.state_store` - each a backend like
every other, the service's own `memory` or a plugin's, such as `json` (`dyn PersistenceBackend`, see
[CONFIGURATION.md](CONFIGURATION.md#backends)), the same type or two (`Persistence::new`;
`Persistence::over` for one backend in both roles). It takes the documents from the first, as their
kinds are opened, and the store of the states from the second when it is made, with the read sides
over it - so that a backend that keeps no states fails the start. It is made with the `Policies` -
the `AccessPolicy` and the `ConfidentialityPolicy` - and checks the store of every kind by them
(`Persistence::entity_store::<T>()`), whoever opens it; the kernel checks by the policies of its
stores (`KernelBuilder::new`), so that the policies come into the process at one place and nothing
checks by others (issue [449](../issues/449-runtime-given-the-policies-twice.md)). Whoever opens a
kind again, the kernel or a plugin, is given a store over the same storage; a kind whose name
another kind has is refused. The stores of the kernel's kinds are `EntityStores`
(`EntityStores::open(&persistence)`); a plugin asks the builder for the store of its kind while it
registers. A manager is made with `&EntityStores` - or the store of its kind - and keeps the stores
of the kinds it uses as fields, as every service is held. Tests make their stores the same way,
`Persistence::in_memory(policies)` for stores in memory, which cannot fail, since the memory store
is the state store itself, and give them to the kernel they run (`TestKernel::store`,
`StorePlugin::over`). What a test writes before it runs what it tests, it writes through those
stores, checked as the kernel checks, in the name of the system, which may do everything, as a seed
is written.

What goes with the stores without being one - what holds their sessions against other processes
(`SessionLocks`, of `caelumora-locks`), where they keep what lies in a scope on the host
(`StoreDirectories`) - is a backend of its own, made beside the entity store, of the type and the
parameters `persistence.entity_store` names, where that type has one (`Backends::knows`, issue 657):
the leases' by the service `locks`, the directories by `KernelBuilder::new` - `home` has both, the
others neither. So a kernel of stores of its own gets them too, and a test that shares its stores
with another process brings them by a plugin of the platform (`SharedStore`).

Every stored type says what it is to its store (`Stored`): its kind, `Stored::KIND`, an `EntityKind`
named by a string (`"skill"`) that is unique among the kinds; its id - a UUID under a type of its
kind's (`define_id!`), so that every store keys every kind alike - and the fields a query names; the
kind of its parent, `Stored::Parent` (a channel's is `Session`, every other kind of the kernel's
`NoEntity`), by which its address and its events name the parent (see
[EVENTS.md](EVENTS.md#the-form-of-an-event)); and, if its kind is `Scoped`, the name that is unique
in its scope (`Stored::unique_name`); and what the store keeps of it beside its content, one field
of every kind (`StoreRecord`, reached by `Stored::record`): its revision, the mark of its deletion
and whether its purge has begun (below), flattened into its stored form, so that a new concern of
the store changes that type and not every kind. The record travels with the entity through every
read and write, and only the store changes it. The stores take all of it from the type they read and
write: what is asked of the `AccessPolicy` (`ActionType::get(T::KIND, …)`), the name in errors, logs
and the JSON store's directory, and which names to keep unique. A stored type can be copied and
serialized (`Stored` requires it), which is all a backend needs to keep it. A new kind is added
without a change to the stores or to `EntityKind`.

### In Postgres

The plugin `caelumora-store-postgres` brings the backend `postgres`, which keeps the entities (issue
[03](../issues/03-postgres-entity-store.md)) and the states (issue
[04](../issues/04-postgres-state-store.md)): the entity store, the store of the states, or both,
over one pool.

*   **A table per kind**, `entity_<kind>`, the prefix keeping a kind clear of the words of SQL: the
    id (`uuid`, ordered bytewise, as `Uuid` orders it), the key of the name (`name_key`,
    `ScopedName::key`), the id of the deletion whose mark it carries (`removal_id`, `NULL` if it is
    there), and the body (`jsonb`). A partial unique index on `name_key WHERE removal_id IS NULL`
    keeps names unique across every process that writes, a partial index on `removal_id` finds what
    went with one deletion, a GIN index answers containment of the body. A subtype within a kind is
    a field of the document, not a table.
*   **The access entries of a kind** (issue [332](../issues/332-policy-as-a-predicate.md)),
    `entity_<kind>_access(subject, relation, entity_id)`: a row for the owner (`owner`) and one for
    each entry of the access list (`read`, `write`, `join`), the subject by its id alone - everyone
    by the largest UUID, what the system owns by the nil one -, written from the document's
    `SecurityAttributes` in the transaction that writes it and removed with it. A list is narrowed
    by them: the admission becomes a semi-join over the entries of the actors, the owner's roles
    and everyone, and over those of the groups an actor belongs to, found in `entity_group` by
    containment of the members in its bodies (`Filter::with_member`), a deleted group only where the
    admission counts it. Ids of different subjects that met would only let more through, which the
    store decides again; so does a caller's limit, which the semi-join leaves out - an entry for a
    role of the limit, besides one for the owner's, is asked by the store alone (issue
    [605](../issues/605-a-personality-s-limit-means-two-things.md)). Laying a kind out in a form of
    its own - the memberships of the groups in a table - is issue
    [460](../issues/460-kinds-kept-in-one-form-in-postgres.md).
*   **Tables made in code.** The table of a kind is made when the backend is opened at start, or
    when a kind opened later is first used, under a lock of the kind, and entered in
    `kinds(name, table_name, schema_version)`; one of a form this program does not know is refused.
    The kernel's kinds are made as a plugin's are, since every one has one form: a change of it
    counts `schema_version` up, and the tables of an older form are refused at start - they are
    deleted, as stored data that is no longer read is. The migrations checked in (`sqlx`, in the
    crate's `migrations/`) make the tables of the crate's own, `kinds` among them.
*   **A connection by a secret.** The configuration names the secret that holds the URL of the
    database, a schema - its tables there, as the `search_path` of its connections - and the size
    of its pool. The secret is resolved when the backend is opened, so that a wrong one fails the
    start; no message names the URL. One pool serves every backend of the plugin named by the same
    secret and schema.
*   **Filters in the query.** A scan asks the database what it can judge of a filter: each condition
    as `Filter::matches` judges it, of a document as serde writes it, an element of a collection by
    `jsonb_array_elements`, and what can be asked as containment as `body @> …` besides, for the
    index. What compares names folded is left to the store, and so is the negation of anything that
    is.
*   **The revision beside the body** (`revision`): a write in place of a document names the one it
    read in its `WHERE`, so that two processes that change one entity at once do not overwrite
    each other (issue [492](../issues/492-a-document-is-written-under-two-locks.md)).
*   **The states in generic tables**, made by the migrations, each row by the state's
    kind, its channel and its holder - `''` for the channel's own -: `states` holds each document
    whole, as serde writes it without its parts, with `has_work_under_way` and a partial index on
    it, the index of the work under way. A put writes it whole, in one transaction with its parts -
    the chains, what they fold, the values kept -, and the state is marked stored once the
    transaction is committed; so a crash leaves nothing to repair.
*   **A chain a row per node** (`chains`), every branch of a transcript, by the name of its part
    and its position: `state_chain_nodes`, each node written once with the message it is about,
    which an index finds it by, the heads in `state_chains`. A chain is read backwards in batches
    where the domain's rules follow it back - a path to a digest, the answer of a turn.

Its tests run against a database: `test/docker-compose.yml` starts one, and the variable
`CAELUMORA_TEST_POSTGRES_URL` names it, read as a secret; each test keeps its tables in a schema of
its own. Without the variable they are skipped.

### In a home directory

The backend `home` (`HomeStore`, in `caelumora-store-home`) is that of a program of one person: what
belongs to a session can be looked at, copied or removed as one directory. It keeps its documents
and states as the JSON store does (`FileDocuments`, `JsonStates`), in places of its own:

*   **A document** is the file `<kind>.json` in a directory named by its id, in `<kind>s` of the
    directory its scope says: `sessions/<id>` for a session's, `channels/<id>` within that for a
    channel's, the directory of the project for a project's, the data directory otherwise. A kind
    the program names in `within` lies beside the document of its id of another kind: `memory`
    beside its `agent`.
*   **A document stays where it was made**, also if it is renamed or its scope changes.
*   **The states of a channel** lie in `state/` of its directory, laid out as `JsonStates` lays
    out the directory of a channel, so that the document of a
    channel comes before its states, and they go before it: otherwise they would lie elsewhere.
    Removing a document removes what it leaves empty, never what is still in its directory.
*   **What lies where is searched for**, by the names of the directories, and what is found is
    remembered, never stored: the stores name a document by its id alone, and only this layout needs
    what lies above it. A channel no document names keeps its states in `channels/<id>`.
*   **A name is a link beside the directory of a document named by its id**, made anew when the
    name changes: one the backend never reads, so that one out of date or missing does no harm, and
    a platform without links loses nothing but the label. None is made for what lies beside another
    kind, in a user's or a group's scope, whose names share a directory with those of others, or
    under a name that is an id.
*   **The kinds the program names in `definitions` are files named by their names**: the skills,
    personalities, bundles and templates a person writes, in YAML or in Markdown, the text after the
    front matter a field. They lie in a directory of their kind, in the configuration directory for
    the global scope, in `users/<id>` and `groups/<id>` of the data directory for a user's and a
    group's, and in the directory of their scope otherwise, so that the names of different scopes
    never share a file. Their id is the field `id` of the file, or derived from their kind and name
    (`Uuid::new_v5`), the same on every start: a file moved by hand without an `id` is another
    definition, one with an `id` the same. What the file and its place tell, and what reading it
    without gives, is left out where the program writes it; an `id` once in a file stays. A deleted
    definition lies by its id in `.deleted`, so that its name is free. Two files of one id, or of
    one name as names compare, are both left out and logged, since which of them won would depend on
    the order of a directory. `caelumora id <file>` prints the id of a file, and whether its name
    derives it (`HomeStore::identity_of`): one a template or an agent refers to should have its own.
    What is wrong with the files of a kind, `HomeStore::problems_of` tells, which the terminal
    shows as it starts: each left out, as no definition of the kind or as one of two of an id or a
    name, and each read without fields it writes (`unread_fields`) - mistyped most likely, since a
    field its type does not know is ignored, and a type with a name in its fields cannot refuse one
    (`#[serde(flatten)]` beside `deny_unknown_fields`).
*   **Several programs may use one data directory at a time**: a lock of the file system per kind
    keeps their writes apart (`locks/<kind>`), and what one wrote the other finds when it next
    reads, though it hears of nothing. A session runs in one of them, held by the lock of its file
    `locks/sessions/<id>` (`SessionLocks`, see [Several instances](#several-instances)), which stays
    until the session is purged, or its creation is rolled back.
*   **It tells where it keeps what lies in a scope** (`StoreDirectories`, the backend `home` of its
    own beside the store's, made with the entity store's configuration): the data directory, and
    the directory of a session or a channel. The kernel tells an agent's work its session's and its
    channel's by a reader of its own (`StoreDirectoriesReader`), which the kind `store_directories`
    puts into the prompt where a personality wires it (see
    [AGENT-TURN.md](AGENT-TURN.md#where-the-program-keeps-its-data)); `json` and `postgres` tell
    nothing.
*   **Content lies with what it belongs to** (`HomeContent`, the storage of content `home`): a key
    whose key space the program names in `spaces` lies in `content/` of the directory of what its
    second segment names - `attachments/<channel>/…` in the channel's, `artifacts/<project>/…` in
    the project's -, found as the stores find it; any other key in `content/` of the data
    directory. Apart from the documents there, so that removing content never takes one along.
    The files are written as `local` writes them (`LocalContentStorage`).

### Content

Binary content - the versions of artifacts, the attachments of messages - lies in the storages
configured under `content`, each a `ContentStorage` (issue 282): bytes under keys, put, read and
removed without asking anything - a backend made by the factory registered for its `type`, `local`
the service's own (see [CONFIGURATION.md](CONFIGURATION.md#backends)). The service `content` of
`caelumora-content` (`ContentPlugin`) makes them, once for the process, and provides them by name
(`NamedBackends`) to the kernel, which hands them to the attachments, and to the service
`artifacts`, which uses them itself. What lies under a key is kept whole or not at all. Each owner
of content keeps it in a key space of its own, the first segment of its keys, and is the only code
that writes there; who may read what a key names is that owner's to decide, by what the key belongs
to. What one owner keeps of one thing lies under one prefix, removed with it at once.

The `ArtifactManager` keeps a version under `artifacts/<project>/<artifact>/<content>` - a
`ContentId` of the publication's own, which the version names (`ArtifactVersion::content`), so that
two publications of one artifact at once never share one (issue 492); the number is given as the
document is written, and an artifact stays in its project - and is the one maker of artifact
documents, their versions added by their controller (`ArtifactController`, issue 677): a version's
content is kept before the document says it exists, and removed again if the document cannot be
stored; an artifact is purged with its content, the content first. It knows no
workspace: where the content comes from is its caller's. Artifacts are entities, not state: each has
its own owner, permissions and a name unique in its scope, and is marked when deleted rather than
removed; one that is there outlives the session it was published in.

The `AttachmentManager` keeps an attachment under `attachments/<channel>/<id>`, in the storage
`attachments.keep_in` names. An attachment is no entity: it is part of the message that carries it,
read through the message (`ChannelView::attachment`, its content `attachment_content`) - where a
channel is read in part, as its own label is released -, and its reference (`ContentRef`) is
kept with the message in the channel's history. What an agent attaches of what it heard is a copy
(`ContentStorage::copy`): two keys, each removed on its own, the copy waiting for its message as an
upload does. How cheap it is, is the backend's: it may share the bytes between the keys - `local` by
a hard link where the file system makes one, one without links by keys it counts itself -, so that
nothing above it counts references. What waits for its message is held in
memory alone; what a restart loses lies under its channel's prefix until the channel's state is
purged with its session, which removes the whole prefix from every storage of content.

### Component bundles

A component bundle (`ComponentBundle`) is what personalities, templates and channels
include by `kind: "ref"` and its name: one or several component descriptors, kept as an entity like
a personality - with an owner, an access list and a name unique in its scope, marked when it is
deleted - so that a user who keeps personalities of their own may keep the bundles they include as
well. A descriptor inside a personality or template carries no attributes; it is covered by those
of what holds it.

### Names and scopes

Every entity has a name, and the fields that mean something for it:

*   **What is a scope** - a session, a channel, a user - has a name only; a project is a scope and
    lies in one.
*   **What lies in a scope** - a personality, a session template, a component bundle, an agent, a
    workspace, a project, a skill, an artifact - has a name and a `Scope`: where it is found by
    name. The store finds one in exactly its scope; from a place, `scope::find_by_name` finds the
    innermost of a name - in the place's scope, in those around it or in the user's own.
*   **What is offered for choosing** - a personality, a session template - has a `description`, a
    catalogue line.

What lies in a session's or a channel's scope is used only within it and goes with it; what lies in
a project's goes with the project, and is used nowhere yet (issue 467); a user's scope or the
global one only says where a name is found (see [CHANNELS.md](CHANNELS.md#sessions)).
A template asks for each agent in exactly the scope it names and reuses it only if it is of the
personality it names, so an agent's scope decides whether it is reused - one per user, with its
memory - or made anew for every session. A session template lies in no session's or channel's
scope. A workspace lies in a session's scope, its owner's or the global one - never a channel's,
since a session's channels share one - and belongs to a user wherever it lies. An artifact belongs
to a user too, and lies in a project's scope alone (issue 467).

**A name is an address, an id an identity.** Definitions and configuration may address what they
refer to by name; the address stays as written and is resolved when it is used. What is recorded of
a resolution is the id: what is state - a session, a channel, an agent, a history, a transcript -
refers by id alone. Who owns something, who may reach it and where it lies are identity, also
within a definition. So a template names its agents and its personalities and a personality its
bundles, and `Channel::components` and `Session::components`, configuration held by state, stay as
written; an agent keeps the id of its personality, and an owner, an access list and a scope are ids
everywhere.

**Of one kind, a name is unique in its name space**, and the store keeps it so: nothing is created,
renamed, moved or restored under a name another of its kind has there, compared as names are
(`StoreError::NameTaken`). A channel's name space is its session's scope, a user's the global one;
a session's name is not unique.

*   The check reads every one of the kind that is not deleted, also those the caller may not read
    (see [SECURITY.md](SECURITY.md#how-stores-check)). What is deleted holds no name: restoring it
    is checked as creating it is.
*   It is made by the storage, in the same step as the write - under the write lock in memory,
    under the kind's lock in the JSON files, by a unique index in a database -, so that it holds
    against every writer of the storage. The store hands the storage the name with the document
    (`Document`); a storage that keeps bodies alone reads it back with what it was given when it
    was opened (`DocumentOf`). Where a storage needs a name as one value - a column of a unique
    index -, it takes its key: its scope and its folded name in one text (`ScopedName::key`, issue
    447), equal exactly where the names are. The store suite states the rule for every kind.

**Every write is judged on the revision it read** (issue
[492](../issues/492-a-document-is-written-under-two-locks.md)). Every entity carries its revision
(`StoreRecord::revision`, a `Revision`), counted up by every write of it, and a write names the
revision it was read at: the storage writes only if that is still the one stored - in the same
step as the write, as it keeps the names unique, so that it holds against every writer of the
storage, also of another process - and refuses it otherwise (`StoreError::Outdated`). Nothing is
overwritten unseen, and the policy was asked about exactly what is replaced. `update` is given a
document the caller read and changed - noting when it was changed (`Stored::touch`) as it writes
it -, and leaves the refusal to the caller, who reads again and
makes the change again, on the document as written: a controller through `Writing::change`, which
reads the document again as stored and applies the change to that alone; a manager by
`EntityStore::change`, which reads the entity, has it changed and writes it, and reads it again
where it was refused - or, where it makes the entity with its first change, by reading it again
itself (`StoreResultExt::written` tells the refusal apart). A change is so written to no
document it was applied to before. `delete`, `restore` and `purge` read what they write themselves,
in the store, and do so again if it was changed meanwhile - what was restored while a purge was
asked about is then not the caller's to purge, and stays. Every write writes the revision after
the one read, `create` too: a new entity carries the first revision and is created as the one
after it, which `create` leaves in it, as `update` does. No stored document is at the first
revision, so that a copy never stored - one a writer made to create when there was none - is
refused as outdated when it is written in place of one created meanwhile, instead of replacing
it (issue [500](../issues/500-a-copy-never-stored-carries-the-first-revision.md)). A writer
that creates where it found nothing, and is refused because the entity was created meanwhile
(`StoreError::Conflict`, told apart by `StoreResultExt::created`), reads again, as after an
outdated write. A document written by hand, as seeds are, needs no revision. The store suite
holds every backend to it (`writes_are_judged_on_their_revision`).

Revisions are counted for a document, not for its id. A document created again under an id whose
document was removed for good - a seed at the next start after a purge, a user's record or
profile after it was removed from the store by hand - counts its revisions anew, so that a copy
read before the removal passes in place of the new document once that reaches the copy's
revision. It takes a removal and a new creation between the reading of a copy and its write; that
is accepted as a limit (issue
[500](../issues/500-a-copy-never-stored-carries-the-first-revision.md)).

**Values with rules.** A text whose content has rules - a `Name`, a `Language`, the free texts
people write for others (`Text<R>`) - has a type made only through its constructor and checked again
when a document is read, so that a stored document that does not fit fails to load (`ValueError`,
reported as `StoreError::Invalid`). A value is checked, never changed: it is kept exactly as
written, and what identifies something is compared by a key made from it. A `Name` is compared by
its ASCII form, regardless of case and of how whitespace runs, so "Zoë" and "zoe" are one name; none
of these types derefs to `str`, which would bypass that. Above the domain - loops, controllers,
events, REST requests - such a text is a string as given; the domain makes the value where it is
assigned.

### Queries

Every list of the entity store takes a query (`caelumora_domain::query`) and answers a page:

*   **A filter**, purely declarative, so that a database could push it into a `WHERE` clause. It
    names fields of the kind, each a path into the document as serialized. Values take the forms
    serde writes but are made without it, so that making a filter cannot fail; a tagged value meets
    an object that *has* its key with a matching value - containment, as `@>` in Postgres -, a
    variant alone (`FieldValue::variant`) an object that has its key or the string of a variant that
    holds nothing - as `?` in Postgres.
*   **A name** (`Filter::Name`) is sought as names are compared - regardless of case,
    accents and runs of whitespace -, by the beginning one has typed so far or as a whole name
    (`NameMatch`); **words in a text** (`Filter::Contains`) are compared the same way, for a search
    of what was written.
*   **A number** is compared with a bound (`Filter::AtLeast`, `Filter::Below`, together
    `Filter::within`) exactly, whatever its form - a negative one below every bound -, as `jsonb`
    compares numbers; what is no number meets no comparison. A position in a range of a history is
    one (issue [451](../issues/451-history-reader-judged-after-reading.md)).
*   **The conditions of a kind** are constructors of its filter, beside its fields (see
    [CODING-GUIDELINES.md](CODING-GUIDELINES.md#conditions-are-made-by-filter)): `Filter::teams`
    beside `GroupField`, `Filter::lying_within` and `Filter::seen_from` beside `ScopedField`.
*   **A limit and a cursor**, in the order of the entities' ids. A page cut short hands out the
    cursor to go on with; the page after it may be empty.
*   **Who may read what is narrowed first and asked afterwards**: the storage is handed what the
    policy admits the caller to by the attributes alone (see below), and the store asks entity by
    entity of what it hands out; a limit counts what the caller may read.

**A list reads in batches** (issue [447](../issues/447-store-seam-not-fit-for-a-database.md)). The
store asks the storage for the documents after the cursor, in the order of their ids - as `Uuid`
orders them, bytewise, as Postgres orders a `uuid` too, so that a cursor goes on alike in every
store -, among those there or those deleted (their `Presence`, below), meeting the filter and
admitted to the caller, a batch at a time (`DocumentStorage::scan`), the filter by the paths of its
fields (`Filter::by_path`). A storage may hand out more than it is asked for, never less: the store
judges every document against the whole filter again, reads it as its type and asks the policy, and
reads the next batch until the page is full. So a database translates what it can of a filter and
leaves the rest to the store - a name and words in a text, which compare as names are
folded -, and the JSON files judge the filter on each file and leave the mark of a deletion and the
admission to the store. What follows a page's limit is read only as far as its batch. A page that
stops at its limit hands out the cursor unless the storage showed that nothing follows. A document a
storage cannot read as it is kept - a file that is not JSON, or not named by an id - or one that
cannot be read as its type is left out of a list and logged; any other failure of the storage fails
the list. Finding by name asks the storage for the one document of the name that is not deleted
(`DocumentStorage::named`), and then the policy, as a list asks.

**A list is narrowed by who may read it** (issue [332](../issues/332-policy-as-a-predicate.md)). Who
may read is an aspect of its own beside the query, not a condition in it: the store asks the policy
for its `Admission` of reading them - by the verb of their `Presence` (below) -
(`AccessPolicy::admission`) and hands it to the scan beside the filter, `None` where the policy
narrows nothing up front, as for the system. A `Document` carries its `SecurityAttributes` for it,
as it carries its name and its mark. Memory narrows by them as far as it can tell without the groups
(`Admission::may_admit`): an entry for a group lets a document through, for the store to decide,
since a storage of one kind does not read the groups. The JSON files leave it to the store, as they
leave the mark: they know the attributes only of a body read as its type, which the store does next.
Postgres narrows by the access entries it keeps of every kind (below). What a list hands out is what
`check` decides of each entity; the store suite holds every backend to that
(`lists_admit_what_check_decides`).

Without an index - in memory and in the JSON files -, a list without a limit still goes through
every entity of the kind. Every list that narrows what it read says so in its query; what a query
cannot say yet - a lookup by normalized name, a viewer's clearance - stays code at the caller.

### Deleted entities

What a user deletes is kept, marked, and removed for good only by a purge - an administrator's act
or a retention policy's. Every kind is marked so - sessions, channels, agents, users, user profiles,
personalities, session templates, component bundles, workspaces, projects, groups and the kinds of
the plugins -, and carries who deleted it and when, in its record (`StoreRecord::deleted`, above).

A marked document is not there for the ordinary methods, before anything is asked: not read,
listed, found by name, changed or deleted again - also not by the system, so that no caller has to
remember to leave it out. Its id stays taken, so seeding does not bring back deleted demo data.
Nothing created or changed may carry the mark, nor have its purge begun: only deleting and
`begin_purge` set them. Deleting sets the mark it is given (`EntityStore::delete`): a deletion makes
its mark once - its id, who, when - and gives it to everything that goes with what it deletes, so
that what went with it is what carries its mark (issue 469), told by the mark's id (`RemovalId`),
not by its time, which not every backend keeps exactly: restoring takes back what carries the mark
of what is restored, and a restoring that fails puts the mark back as it was, so that it can be
tried again. The mark names the caller; only that of the system itself
(`SecurityContext::is_system`) names another, as it deletes the groups that go with a session in the
system's name, by whoever deleted the session (`Validation` otherwise). What was deleted is reached
by methods of its own, each with a permission of its own:

| Method | asks | does |
|---|---|---|
| `get_deleted`, `list_deleted` | `ReadDeleted` | read the marked documents, each with its mark (`Deleted`); what is not marked is not found |
| `list_deleted_with` | `ReadDeleted` | lists what was deleted with one deletion, by the id of its mark: what restoring takes back with what it restores |
| `restore` | `ReadDeleted`, then `Restore` | takes the mark away and returns the restored document |
| `begin_purge` | `ReadDeleted`, then `Purge` | marks the purge begun (`StoreRecord::purging`): no restoring takes it back from then on |
| `purge` | `ReadDeleted`, then `Purge` | removes the document for good - only if it is marked, also when it is removed |

Which of a kind's entities a method is about - those there, those deleted, or those deleted
with one deletion - is its `Presence`: it tells them by their mark and names the verb reading them
asks, `Get` or `ReadDeleted`, so that the store reads and lists all of them by the same checks. A
storage keeps the mark's id beside the body, as it keeps the name and the access entries
(`Document::removal_id`): it narrows a list to one deletion as it narrows it to what is there.

For what is classified - a channel, a workspace, a skill, an artifact -, every method also asks
whether the caller is cleared for it, the deleted alike (issue 322, see
[SECURITY.md](SECURITY.md#how-stores-check)): the store is given a `ConfidentialityPolicy` beside
its `AccessPolicy`.

Purging only what is still marked keeps a purge from removing what was restored meanwhile. Where
something goes with an entity as it is purged, its purge is begun first. What goes with it is its
dependents (`Dependent`), such as an agent's states in its channels and its memory, a workspace's
place, an artifact's content or a session's channels with their states and attachments; or, for a
holder, what lies in it, such as a project's sessions and what lies in its scopes (see
[CHANNELS.md](CHANNELS.md), `session::procedure::holder`). As its purge is begun (`begin_purge`,
issue [492](../issues/492-a-document-is-written-under-two-locks.md)), the entity records it, apart
from the mark of its deletion (`StoreRecord::purging`) - deleting and purging are two acts, each
with a permission of its own -, and no restoring takes it back from then on; then what goes with it
is removed, then the document. The order is written once, in `EntityStore::purge_with`, which every
such purge goes through: a manager's in its caller's name and in its own errors, what goes with the
holder of its scope in the system's name. A purge that fails between leaves it deleted with its
purge begun, for the next purge to finish; the record holds across every writer of the store, as no
lock in one process could. A channel is restored only through its running session, so the session's
purge begun keeps its channels too; and nothing that lies in a project - its sessions, what lies in
its scope - is restored while the project is deleted, so the project's purge begun keeps them.
Deleting, restoring and purging a session are procedures that hold it exclusively, as starting it
does (`session::procedure`, issue 593), so that a purge never meets it half deleted or half
restored - within one process, and against the others that share the store by the session's lease
(`SessionLocks`, see [Several instances](#several-instances)). Deleting, restoring and purging a
project hold the project and the sessions that lie in it exclusively (`project::procedure`), since
each goes through the project's sessions, its scope and its group; lifting a session's own holds the
project and that session. What the kernel removes for good that is not marked - the channels of a
session being purged, a document whose creation failed - it marks first, in its own name. The state
of what was deleted stays in the `StateStore` until it is purged (see [Deleting
state](#deleting-state)).

### Demo data

Demo data is not part of any binary. The files the configuration's `seed` names hold component
bundles, personalities and session templates as the stores keep them, with fixed ids, and the
sections of the plugins - `skills` among them -, each seeded by the plugin that brings it
(`SeedSection`); a section no plugin brings is an error before anything is stored. At startup both
binaries put into the stores whatever they do not have yet, by id, as the system
(`Kernel::seed`): restarting changes nothing, and a document changed in the store stays as
it is. So does one that was deleted, whose id stays taken: every seeder creates through
`seed::create_unless_taken`, which asks the store's `create` alone and takes a taken id for "there"
(issue 457). Only a purge frees the id, and the next start seeds the document again.

## The state store

The `StateStore` (in `caelumora-store`) stores the runtime state of channels and agents:

*   **`ChannelState`**: the channel's history (see [Histories](#histories)), and the threads open
    in it, from which it builds them again as it starts, each with how it was opened - where, by
    whom, its circle (issue 602) - and what was delegated into it and is not done (`threads`,
    `Opening`, `Delegation`, issue 557).
*   **`AgentChannelState`**: an agent in one channel, of either kind - its record
    (`AgentChannelRecord`: transcript, prompt texts, tool sets, frames and the numbers of its
    attachments, what the kernel reads of it), whether it sleeps, and its part of each thread: the
    turn under way at its
    step and the tokens its calls used (`AgentThreadState`, issue 602, see
    [AGENT-TURN.md](AGENT-TURN.md));
    its transcript, its prompt texts and its tool sets kept apart (see [Transcripts](#transcripts),
    [Prompt texts and tool sets](#prompt-texts-and-tool-sets)). It keeps no history of its own:
    what it was offered and said is its channel's history, as it saw it (issue 417) - and where it
    stands in it (`heard`, issue 223), written as it takes in and so stored with what it took in:
    what its inbox opens at when it runs again; with it what it took in and is yet to answer
    (`batch`, issue 645), which its next run answers.
    An external agent keeps instead what it keeps of the remote side: the remote conversation and
    the tasks not yet ended.
*   **`UserChannelState`**: a user in one channel - up to where they read each of its threads (see
    [CHANNELS.md](CHANNELS.md#what-is-new-to-a-user)).

### What a state tells a store

Every state is a `State` (issue 657): its kind (`StateKind`), what names one of the kind - the
channel it is of, and whom of it, an agent or a user in it (`StateKey`) -, whether it has work under
way (see [Work under way](#work-under-way)), and its parts kept apart from its document, each by its
name, in the order they are written - chains (`ChainPart`), loaded as far as the holder holds them,
with what each folds as it is written (`Fold`: a history's items and attendance, see
[Histories](#histories)) - a holder that keeps the fold's document live takes it in as the chain is
loaded, folded up to the chain's end (`ChainPart::take_folded`): a channel's state its attendance -,
and values kept by digest (`KeptPart`), loaded those it names -, each left out of the document.
That declaration is what a store writes and loads every state by; a kind of state declared outside
the domain declares a chain held from a position, folded as it is written, as the history does
(`HeldFrom`). A `StateKey` is bound to a channel: a state is what one actor writes
in one place, alone (issue 215); what an agent knows across its channels is a document of the
`EntityStore`, written by many (see [MEMORY.md](MEMORY.md)), and a state outside a channel comes
with a locator of where things lie
([556](../issues/556-what-an-id-lies-in-is-found-by-searching.md)).

A caller reads and writes a state of every kind by the same methods of the `StateStore`, typed by
the state: `get` - `None` for a state never stored, of whatever kind - and `put`; beside them
`under_way` and deleting by channel (`delete_channel`) and by holder (`delete_held_by`).

A backend keeps the states by one core of the `StateStore`, which knows no kind of state: a state's
document with its journal (`document`), one `write` per put (`StateWrite`: the document whole and
what changed, whether it has work under way, the values kept, the chains' nodes and what is folded
of them), its chains (`chain`, read through a `ChainReader`), its values kept by digest (`kept`),
and what is folded of its chains (`items`, `items_before`, `folded`, `refold`), each part addressed
by its `PartKey` - the state's kind and key and the part's name -, which a backend keeps it under
and names where it fails. `get` and `put` are written once above it: a put gathers what each part
added, reads what the nodes new to the store change of what is folded, folds them, writes everything
in one `write` and only then marks the state and its parts stored; a get replays the journal onto
the snapshot and loads each part as the state declares. The read sides are one implementation each
over the core (`Histories`, `Transcripts`), and the paths of a chain are followed back over its
`ChainReader` once, in the domain (`path`, `path_to`). Every backend keeps the states so: the
memory, JSON, home and Postgres stores. The store suite holds it with a kind of state of its own,
which no backend knows of (`suite::Tally`), beside the domain's, all of it run once per backend
(`suite::states_behave`).

`JsonStates` keeps the states of each channel in a directory of its own, which its `StateLayout`
names (`runtime/channels/<channel>` in the JSON store), each below the directory of its kind under
the name of its holder - `channel` for the channel's own: its document as `<holder>.json` with its
journal `<holder>.jsonl`, and each part in a directory `<holder>.<part>` beside it, such as
`channel_state/channel.history/` or `agent_channel_state/<agent>.transcript/`. Deleting a
channel's states removes its directory; deleting a holder's goes through every channel and removes
what has its name. What a crash left of a state before its first snapshot - parts written, the
document not - is removed with the next first put.

Every state is `Journaled`: it tells what changed since it was last stored, as a sequence of
changes, and replays such changes onto what was stored before. Its changes are one enum per state,
named "state change" on purpose: a change of the state - what was said, noted, remembered - as
against an update of the entity.

*   A growing part records what was added: a chain tells the nodes added since it was last stored
    and its head, a transcript the head of every thread, the same form the whole chain is stored in
    (see [AGENT-TURN.md](AGENT-TURN.md#the-transcript-as-a-tree)). Each node carries its position,
    and a node is merged only at the position it has, or at the one after the last if it is new. A
    position is a type of its own, `chain::Position` - its place in the order entries were added,
    across every branch of a transcript, written as its number -, and so is everything that
    addresses entries by one: a page and its cursor, a delivery, a mark of what was read, a
    participant's range, where a window begins.
*   A small part - an agent's part of each thread, with its turn under way at its step and the
    tokens its calls used there, whether it sleeps, an external agent's open tasks and the
    classifications it was given, where an agent stands in its channel's history and the last
    message it took in, what it took in and is yet to answer - is
    recorded whole: it is changed in place and bounded by a turn per thread, one exchange, the
    labels in use, or a batch per thread. What would be summed over a whole chain is kept as such
    a part instead, so that a chain is never read whole for it. Every part a state stores is among
    its changes: one left out is stored only with the next snapshot, and a state loaded again
    stands where that left it (issue 440).

Replaying is idempotent, and nothing replayed is a change to store again. Every reference between
parts is a digest or an id, resolved when read and never while replaying, so the order across parts
loses nothing.

A put stores the state, whole or only what changed, and marks it stored on success; on failure the
changes stay pending and come with the next put. `JsonStates` keeps a **snapshot** and a
**journal** per state: a put appends its changes to the journal, unless the journal has grown to the
size of the snapshot (and to `journal_floor`), when the state is written as a new snapshot and the
journal emptied. So the bytes written over a state's life are a small multiple of its final size
instead of growing with its square. What a crash leaves is read as it is: a torn last line is
dropped, and a journal that survived its snapshot replays onto it without effect.

### Histories

A channel's history (`History`, a chain of `Recorded`) grows with the channel, without a bound,
and is read almost only in pages. It is the one record of what happened in the channel, for every
participant (issue 417), and is kept apart from the channel state's document (issue 379):

*   **The chain is the truth.** It is only appended to, and a change of a message is an entry after
    it. A store keeps the chain whole, under the channel's id, written by the put of the channel's
    state: first the entries added since it was last stored, then the document. Every entry is the
    envelope it came in (issue 650) - its event as the history records it
    (`ActorEvent::as_recorded`), and its head, its context and when it was sent (issue 223): what
    it is delivered again as (`Recorded::delivered_at`) to an actor whose inbox fell behind -,
    recorded with the actor whose word it is and whom it went to, resolved as it is recorded into
    what a store filters by (`Recorded { envelope, sender, recipients }`, issue 417): every
    participant at the time that takes in the channel as it names - its watchers, its hearers -,
    the channel's approvers, and some by name (`Recipients`), by the rule every channel delivers
    by. Its digest
    covers what happened, in one scheme for every entry (`digest::history_chain`, issue 650): the
    event without the times in it, who sent it, their name and who caused it, whose word it is,
    whom it went to and in which thread - not when, nor in which chain of events. What an actor
    depends on receiving is recorded for that alone - a command or a request to answer again asked
    of an agent, approvals, questions asked and closed -: entries that are
    neither items nor changes, in the chain alone, never in a page.
*   **The items are folded as the chain is written.** Beside the chain the store keeps the items
    as they stand - every message with every change since folded into it by the one rule of folding
    (`ActorEvent::fold_into`), the marks of turns, steps, commands, activities, compactions and
    of who joined or left -
    each at the position of the entry that added it (`StandingItems`). So is who took part
    when and where (`Attendance`): each participant's ranges of positions, from the `from` of the
    `HistoryShared` before its `ParticipantJoined`, or else from its join, up to the `until` of its
    `ParticipantLeft` in that thread - where the channel stopped delivering to it -, each in the
    thread the context of its join names (`Attended`, issue 557); each range a membership, so that
    at most one is open in a thread, and several in several threads (issue 602), and a join
    recorded where one is open begins none (issue 659); beside them, each open membership with the
    position of the join that began it, its identity (`Attendance::memberships`). Both are
    folded entry by entry as the chain is written, as the history declares (`HistoryFold`, in the
    domain beside them), and folded anew from it at any time (`HistoryStore::rebuild`); the store
    suite checks that the items equal the chain folded, and what each reader is given.
*   **The read side is the `HistoryStore`**, handed out by the `Persistence` beside the
    `StateStore` - over the core, `Histories` -: a page of items before a position, of those that
    meet a filter, with the digest it was read from; the item that said a message, with what it was
    produced from; the chain from a
    position. Every read is a reader's (`Reader`): a participant, taking in the channel as told by
    whoever reads for it (`Takes`), given what went to them and what they sent - the latter in
    full; an
    outsider - a session's owner who takes no part, a reader from another channel -, given what
    went to every watcher; the channel itself, for its own checks.
    Whether a reader is given an entry is one predicate (`Recorded::seen_by`) over what the store
    keeps of it - its sender, its recipients, how far anything of it is seen, whose call it
    carries, its position, the thread it happened in - and where the reader took part: the channel
    everything; a participant what it sent, and of what is seen as far as it sees into what the
    sender sent (`Reader::visibility_of`) - of an agent whose context it may read
    (`Reader::Participant`, issues 630, 651), as far as the owner -, or what carries a call it
    invoked, what went to it by name or to every participant that takes in the channel as it does
    while it was one -
    one that hears its threads only what happened in its thread or in the whole channel (see
    [CHANNELS.md](CHANNELS.md#its-threads)); an outsider what went to every watcher. The domain
    gives the same rule as data (`Filter::seen_by`, issue
    [451](../issues/451-history-reader-judged-after-reading.md)), over an item as it is kept
    (`KeptItem`: the item as recorded, its position, how far anything of it is seen - by everybody,
    or by whoever may read its sender's context alone (`ActorEvent::visibility`) -, the person whose
    call it carries, its thread),
    which a test holds to `seen_by`; a database adds it to the `WHERE` of a page. A page counts what
    its reader sees.
    The filter is data too (issue 421): a `Filter` of the entity stores' queries over the fields of
    an item as it is kept (`HistoryField`) - a message said, its sender and words, what it
    carries and whether its calls and results are heard, whom it addresses, its level and
    compartments -, made by the reader's needs
    (`Filter::said_by`, `heard`, `containing`, `with_attachments`, `readable` for what a reader from
    another channel may read) and judged on the item before its form is chosen, so that a database
    adds it to the same `WHERE`. In which form is `Recorded::as_seen_by`: as it was recorded for its
    sender and the channel, and for anyone else as far as they see into what its sender sent
    (`Reader::visibility_of`, `Message::as_seen_by`) - with what only the owner sees for a
    participant that reads with its sender among the agents whose context it may read
    (`Reader::Participant`, issues 630, 651), as everybody was given it for anyone else -, with
    their calls whole for the person who invoked them. Whatever reads a
    history without holding it reads there, whether the channel runs or not: the views - a page over
    REST, a message, what an agent saw -, the checks before a change, an actor's inbox that fell
    behind, the tool that reads another channel. The answer of a turn, what its end carried as it
    was delivered, is read from the messages of the turn said before its end
    (`HistoryStore::answer`). Where the history a participant may read begins is the start of
    their first range (`HistoryStore::attendance`); who takes part now, and where, is whoever has a
    range open (`HistoryStore::attending`). A page is addressed by the position (`seq`) of its
    oldest item; a client passes it back without computing with it.
*   **The holder keeps a window.** The writer of the channel's state, its
    `ChannelStateController`, holds the history from `history_from` on, a small part of the
    document: the last `WINDOW` (200) entries. After every put it lets go of what
    lies before (`keep_window`, `Chain::keep_from`), and a state is loaded from there. What a holder
    reads in memory reads from the end and stays within its window (see
    [AGENT-TURN.md](AGENT-TURN.md#what-is-held-in-memory)); a change of a message before the window
    is recorded, and the store applies it.
*   **`JsonStates`** keeps a history in `channel.history/` beside its state's snapshot: the
    chain in segments of 256 positions (`chain-<from>.json`), each node with the message it is
    about, and `head.json` - the head and where the chain ends -, written after the segments; the
    items likewise (`items-<from>.json`) and `folded.json` - the attendance, and up to where the
    chain is folded -, written after the head. Entries a crash left past the head's end are not
    there; a chain a crash left folded short of its end (`FoldedDocument::end`) is folded anew as
    its state is next loaded, before its loop reads who takes part, and a put folds on from where
    folding stopped. What a crash left of a state before its first snapshot is not read. A message
    is found
    by scanning the items, and a fitting rewrites every items segment: slow where a database has
    indexes.
*   **In Postgres** ([04](../issues/04-postgres-state-store.md)) a history is the chain in
    `state_chain_nodes`, the items in `state_folded_items` - each as it is kept to be judged
    (`KeptItem`), found by the message it said through an index -, and the head and the attendance,
    whole, as `jsonb`, with up to where it is folded, in `state_chains`. The put of the channel's
    state reads the items the entries it adds change - every one for a fitting -, takes them further
    as `HistoryFold` says and writes them back, in its transaction. A page reads the items
    backwards in batches, asking the database for those its reader is given (`Filter::seen_by`,
    issue [451](../issues/451-history-reader-judged-after-reading.md)) that meet its filter, as far
    as SQL can judge it; in which form the reader sees each the domain decides
    (`Recorded::as_seen_by`, asked by `seen`).
*   **Reaching a channel read in part** asks its history for one item released to the reader - a
    page of one (`ChannelView::releases_any`, issue 655), for every such channel a list reaches. A
    store without an index for it, the JSON files, answers it by passing over the history back to
    the first such item, the whole history where there is none. Once that is felt, a question of
    its own on `HistoryStore` - whether one item meets a filter - is the remedy.

### Transcripts

An agent's transcript in a channel (`Transcript`, a tree of `TranscriptEntry` with a head per
thread) grows with every compaction and, for an external agent, with every call, each of which
begins a branch of its own; the model is given in a thread only the branch its head ends. It is
kept apart from the agent's state document as the history is (issue 380), with what differs:

*   **The same tree, nothing derived.** The put of the agent's state writes the entries added since
    it was last stored - also those no head reaches any more - and the head of every thread, by
    its position (issue 602), after the history and before the document; the store keeps every
    branch.
    What stands of a branch is read from it as it is loaded (`as_they_stand`).
*   **The read side is the `TranscriptStore`**, handed out by the `Persistence`: the path to a
    digest, on whichever branch - what the context of an older message names -, a message as it
    stands where it was given, and which of some messages the transcript holds. The views read
    there, and an external agent's actor when it tells its remote agent of a change.
*   **The holder keeps what its heads reach**, the branch of every thread from its root on, and
    lets go of what no head reaches after every put (`keep_window`, see
    [AGENT-TURN.md](AGENT-TURN.md#what-is-held-in-memory)). A transcript is loaded by its heads:
    the branch of every thread is followed back from its head to its root.
*   **A digest may be there twice.** The holder dedupes an entry by its digest only among what it
    holds, so a root given again after a branch began anew is a second entry where it would have
    been one. Both name the same content after the same predecessors; the store makes no
    digest unique, and a path is followed back from the newest entry with the digest.
*   **One way of keeping a chain.** Every backend keeps a history's and a transcript's chain alike,
    as the core asks, by position, each node with the message it is about, and its head: the
    `MemoryStore` as nodes, `JsonStates` in segments (`chains`) - of a transcript the heads of its
    threads -, the transcript in `<agent>.transcript/` beside the agent's snapshot, without anything
    folded of it. A path is followed back in batches, a message looked for in every segment: slow
    where a database has indexes. In Postgres a transcript is its rows in
    `state_chain_nodes`, with an index on the message an entry holds or changes, and the heads of
    its threads in `state_chains`, written in the transaction of the agent's state. A chain's head
    is kept as JSON (`head jsonb`), of whatever kind its chain has.

### Prompt texts and tool sets

The texts of the prompt parts an agent's model was given in the frame - one given into the
transcript is a message of it - and the tool sets it was offered are kept once by digest (`Kept`),
and named by digest from every `ContextRef`. A system prompt changes with every note and every
participant, so a new text is kept nearly every turn. Beside them the frames of the contexts its
messages were produced from (`FrameRef`, issue 426): what a message was given around its
transcript - references to the prompt parts, the tools and the knowledge read, the profile -, which
stays the same over most of a turn, while the transcript moves on with every message. A message in
the history names its frame by digest, beside the digest of its transcript, so that what its context
repeats is written once and not with every message. They are kept apart from the agent's state
document as the transcript is (issue 383):

*   **Written first.** The put of the agent's state writes the texts and sets kept since it was last
    stored before the history, the transcript and the document, so that nothing stored names a text
    that is not there after a crash.
*   **Once by digest, idempotent.** A text kept again - the same system prompt in the next turn - is
    written as the same: a digest there already is not written again. A text nothing names any
    more, that of a turn cut off before it said anything, stays.
*   **Read by kind and digest, through the `TranscriptStore`**: each kind is told by its
    `KeptKind` - the name a store keeps it under, and the type it is read as
    (`AgentChannelState::PROMPTS`, `OFFERED_TOOLS`, `FRAMES`) -, and one read serves every kind
    (`kept`): those of some digests that are kept. Composed of it, a message's context with its
    frame (`context`), and the texts and sets some `ContextRef`s name (`named_by`) - what the
    context of an older message is resolved with.
*   **The holder keeps what its turns under way name**, and lets go of the rest after every put
    (`keep_window`); between turns it holds none, and a state loaded holds those its turns name
    (as the state declares its parts), so that a turn cut off by a crash is resumed with them. A
    frame it lets go of at once: the turn under way holds its own whole, in its context.
*   **`JsonStates`** keeps each kind in a directory of its own beside the agent's snapshot,
    `<agent>.<kind>/`, one file per digest (`<digest>.json`), and looks for the file before it
    writes one. In Postgres they are the table `state_kept_values`, keyed by the state, its part
    (the `KeptKind`) and the digest, written with `ON CONFLICT DO NOTHING`.

### An agent's memory has one writer per process

What an agent remembers across its channels is no state but a document of the memory plugin's kind,
one per agent (see [MEMORY.md](MEMORY.md#agent-memory)). An agent may run in several channels and
sessions at once, each with its own actor, whose turns commit to that one document. The plugin's
`MemoryManager` hands out, per agent, the writer of its memory (`MemoryController`), which holds a
lock: a turn does not hold the memory, it reads what it may recall and stages changes; when it
completes, the controller reads the document as it is stored then, under the agent's lock, has the
turn's changes checked on it, applies and stores them, and announces that it did, without what
changed. No actor thus overwrites another's changes, and every next turn sees them. Numbers for new
entries are handed out at once, since turns in several channels may remember at the same time; the
highest handed out is stored with its ledger (`Ledger::reserve`), so that every process counts on
from it. Across processes, the document's revision refuses a write made on an outdated one, and the
controller reads it again, has the turn's changes checked again on it or reserves again, and writes
once more, as every writer of a document does. The notes of an agent in a channel have one writer
alike (`NotesController`, handed out by the `NotesManager` per agent and channel), with the numbers
of their two ledgers in their document: the actor's turns in the channel's threads may run at once.

### One writer per state

Every state has exactly one writer, and its puts never overlap. A store may keep only what changed
since the state was last stored, and what changed is known of the one instance that was stored: a
second writer would have its changes replayed onto what the first stored. A lock in the store would
not help; the rule is the kernel's to keep:

*   `ChannelState`: its `ChannelStateController`, one per channel in the instance, which the
    running channel records by;
*   `AgentChannelState`: the actor of that agent and channel, through its `AgentChannel`, the one
    owner of the state and of the rules it is kept by (`caelumora-agent-body`);
*   `UserChannelState`: its `UserChannelStateController`, one per user and channel in the
    instance;

each holding the state under a lock of its own while it changes and stores it.

This holds because a session starts only once, however many requests ask for it at the same time:
starting, stopping, deleting, restoring and purging a session are procedures that hold it
exclusively (`session::procedure`, issue 593), so a stop cannot miss a start under way, and a
deleted session cannot be started again meanwhile. Where
several processes share the store, the session's lease keeps it so between them (`SessionLocks`, see
[Several instances](#several-instances)).

Entities have no such rule: two requests may change one at the same time, and the second is refused
as outdated, for its writer to make again (see [The entity store](#the-entity-store)). The JSON
stores write every file through a temporary file of its own, so that neither write fails for the
other's.

### Work under way

What a restart is to start again is read from an index the state store keeps beside the states
(issue 388), not by loading every state: a put of a state enters it in the index of its kind while
it has work under way (`State::has_work_under_way` - an agent's in a channel, the only kind that
has) and takes it out with the put that has none, and deleting the state takes it out with it.
`StateStore::under_way` lists the channels of a kind. Since a turn is stored after every step, the
index is as current after a crash as after an orderly shutdown.

`JsonStates` keeps an empty file per entry, `<kind>.<channel_id>.<holder>`, in the directory its
layout names (`runtime/under_way` in the JSON store), written only when the entry comes or goes. It
is entered before the state is written and taken out after it: what a crash leaves between the two
is a session started for nothing, never work that is not started. The `MemoryStore` asks the
documents it keeps.

### Deleting state

Deleting a session or a channel keeps its state, hidden with it; purging removes the state too, with
its histories. The entity store and the state store may be different stores, so a purge deletes the
state explicitly - a channel's with that of every agent and user in it, an agent's in every channel,
each with the plugins' dependents of it (`Dependent`), an agent's memory say. It is never a side
effect of the `EntityStore`.

## Controllers

Every document changed through the kernel has a controller, its one writer (issue 677) - in the
module of its kind, a plugin's kind's in its plugin -, built on the machinery beneath the kernel
(`caelumora-entity`, issue 694): the `StoredDocument` and the `LiveDocument`
(`caelumora_entity::document`), the `LiveRegistry` (`caelumora_entity::registry`) and the
`SharedControllers` of a kind (`caelumora_entity::controller`). The live state of the entities of a
running session is held by theirs: `SessionController`, `ChannelController`, `AgentController`,
`UserController`, `WorkspaceController` and `ProjectController`, each handed out by the manager of
its kind (see [Controllers per instance](#controllers-per-instance)). A document nobody holds live
has a controller that writes it as stored (`StoredDocument`). The domain only defines the documents;
keeping them live, writing them and announcing changes is the controllers', on the machinery. What a
controller changes and what its entity's manager does is in
[ARCHITECTURE.md](ARCHITECTURE.md#managers-and-controllers). The first six points are about the
controllers of documents.

*   **Live state.** A controller of a live document holds its entity for atomic, lock-free reads
    of the current value; one of a stored document holds no copy, and reads it as stored.
*   **The document's access.** A controller wraps its document so that every change of it is
    stored and announced, and covers reading it as well: what it lets change by a `set_…` it lets
    read by a getter of the same name (`name` to `set_name`), beside its id - added as a caller
    needs it, as one of a field that never changes (`AgentController::personality_id`). `load()`
    hands out the whole document as a snapshot, an `Arc`, for what no getter covers (issue 659). A
    controller of a stored document covers no reading: it holds no copy, and its kind is read
    through the views. A setter is named `set_…` after the value it replaces, as Rust names
    replacing a value, not `update_…`: `update` is the word of a kind's update event, as which a
    name, a description and an access list are not announced (issue 677). One that replaces
    nothing keeps its verb (`share`, `add_approval_rule`, `mark_read`), and the building blocks of
    `Writing` keep the domain's (`rename`, `describe`).
*   **Its permissions.** Reading through a controller asks nothing: whoever holds it may read. The
    controller of an agent, a user, a workspace or a project is handed out by its kind's
    `SharedControllers`, the one way out of it, only to whom may read what it shows (its document, a
    user's profile). It is asked as its store asks it (`caelumora_store::require_readable`) at every
    hand-out; the kernel asks in its own name (`SecurityContext::system()`). A user's state in a
    channel is handed out to that user alone. The controller of a stored document is made anew at
    every hand-out, since nothing of it is live, and handed out only to whom reaches its document,
    read in their name, by the manager of its kind (`GroupManager::controller`,
    `ArtifactManager::controller`). A frontend keeps a controller no longer than the act it fetched
    it for, and reads what it shows through the views: a right taken away meanwhile reaches it at
    the next hand-out. The terminal alone keeps the user's own controller while it runs: it acts for
    one user, on their own profile, which no one takes from them. A session's and a
    channel's controller are not handed out so: they have a holding process, and are reached through
    their procedures (`session::procedure::Update`) or their running loop. Every setter enforces all
    that a change of its own document asks, in the caller's name, whoever calls it: the verb of its
    kind, asked by the store as it stores - and ahead by the `Writing`, of the access policy its
    document holds, where the change answers or asks of others before it stores: an access change,
    the members set (`reached_to_change`, issue 677) -, a verb of its own of its document, of the
    access policy it holds (`StoredDocument::require`), and a rule of its own by itself -
    reclassifying a channel (`ChannelController::require_reclassifying`), the classification a
    workspace's storage holds. A procedure asks the same ahead where it must know it before it asks
    or changes anything of others - reclassifying a channel asks its participants' clearance after
    it -, which is the pair of [SECURITY.md](SECURITY.md#where-permission-checks-go), not a double.
    What concerns other objects - the workspace attached, a participant's admission - a procedure
    asks, and the setter it calls says so ("the caller's to have asked"); so a join or a leave by
    one's own act (`JOIN`, `LeaveSession`, `LeaveChannel`), asked of the one who comes or goes, is
    stored in the system's name.
*   **One writer.** A controller is the one writer of its document. It holds a write lock while it
    changes a document it holds live, stores the change first - which is where the store asks its
    permission, beside what the controller asks itself (above) - and only then takes it over live
    and announces it. Every change of a `LiveDocument` or a `StoredDocument` goes through
    `Writing::change`, and the `UserController` changes the profile alike: one refused as
    outdated - the document was written elsewhere since the controller took it over - is read
    again as stored and applied once more (issue 492).
*   **Events.** Controllers publish their changes on the `EventBus` (see [EVENTS.md](EVENTS.md));
    those of agents, users, workspaces and projects take over changes announced elsewhere (see
    [Following changes](#following-changes)), while a session's and a channel's are the one writer
    of their document in the one instance where the session runs.
*   **One shape.** Every controller of a document holds it as a `LiveDocument` (issue 358), or,
    of a kind nobody holds live, as a `StoredDocument` (issue 677), each made by its kind's
    `Lifecycle` (`live`, `stored`). A `StoredDocument` begins each change from the document as
    stored and keeps no copy - a `LiveDocument` is a `StoredDocument` held live.
    A change of either is a `Writing`, begun on behalf of whom it is for (`write(ctx)`), whose
    reach and permissions it asks; a `StoredDocument`'s begins from the document as stored, read in
    the system's name, as a `LiveDocument`'s from its live copy - whether they reach it was asked
    as the controller was handed out, and is asked again where a change needs it
    (`Writing::reached`) and by the store. It does alike for every kind what is said of a change
    above: a change told by the kind's update event
    (`Updatable::apply`, in the domain) is applied, stored - with when it was changed, which the
    store notes as it writes (`Stored::touch`, `updated_at` where a kind keeps it) - without the
    entries of its access lists
    naming a group that is gone (see [SECURITY.md](SECURITY.md#access-lists)), taken over,
    announced - to who reached the document as it was classified and as it is - and logged, once, by
    the controller. A change of its name, its description or its access list is the `Writing`'s
    own, alike for every kind (`Writing::rename`, `describe`, and `change_access` with its uses
    `set_access`, `share`, `unshare`, issue 638), and announced as such (`EntityChange::Renamed`,
    `Described`, `AccessChanged`), not as an event of its kind - an agent, whose changes are all of
    these, has no update event of its own. So are the members of a team
    and of a project, users named by hand (`Writing::set_members`, `Membered`): asked
    whether they may be changed before whether each exists, and told to who left besides, as the
    kind's own change. What follows every change of a document once it is stored and before it is
    announced, such as the group of the participants of a session, a channel or a project, is a
    dependent part of its lifecycle, made once of the lifecycle of groups (`ParticipantGroups`).
    The lifecycle makes the document following it (`Lifecycle::live`, `DependentPart::follow`),
    whichever setter makes the change.
    One a session's or a channel's controller removes, the group lets go first, and puts back where
    the removal fails (`ParticipantGroups::removing`, issue 679).
    What a controller does besides - an event of its own, the
    checks of a workspace, which is changed as stored rather than as live - it does between the
    steps of a `Writing`, the change under way; what it changes of its lists along with the access
    list - an artifact's versions, read by whom the list newly names - is the change it hands the
    `Writing` (`change_access`, as every change of its lists someone asks for). A running channel's
    and session's loop hands its controller out (`ChannelLoop::controller`,
    `SessionLoop::controller`), through which their attributes are changed (issue 593). The
    `UserController` holds no `LiveDocument`: the user's record belongs to the system and is only
    kept current, and their profile is created with its first change and announced as it stands, to
    its user and the kernel alone. The `WorkspaceController` also holds the storage its workspace
    lies in and the confidentiality policy, which a new classification is asked of; the
    `ChannelController` holds the confidentiality policy, asked whether a new classification may be
    given at all. A personality
    has no controller (issue 406): personalities are changed in the store, and its `LivePersonality`
    only holds the one copy every running agent of a personality answers from (see below).
*   **The memory and the notes.** The writers of an agent's memory and of its notes in a channel
    (`MemoryController`, `NotesController`) hold neither a `LiveDocument` nor a `StoredDocument`,
    on purpose: their commit is a protocol of their own, which `Writing` does not know. The numbers
    of new entries are handed out and stored before a turn completes, and a turn's changes are
    checked on the document as stored under a lock (see
    [above](#an-agents-memory-has-one-writer-per-process)). Their managers keep them in a
    `LiveRegistry` as every controller per instance (below). They hand them out without reading
    ahead, since there is no document before the first number reserved, so that each read and
    write of theirs is asked by the store in the work's name.
*   **States.** A channel's state and a user's in a channel have controllers of their own, the
    `ChannelStateController` and the `UserChannelStateController` (issue 658), which hold it as a
    `LiveState`: loaded once, changed under its lock and stored with what changed of it, and what
    is announced of a change - a message said, a delegation let go - announced while the lock is
    held, so that it follows the order of the changes. Unlike a document, a state is changed in
    memory first and stored after: the state store writes what changed since the last put, which
    only the state changed knows (see [One writer per state](#one-writer-per-state)). It asks no
    permission - whoever asks the controller is asked by it -, readers wait for a change under way,
    and where a put fails, the controller decides: the channel's keeps the change, stored with the
    next, the user's sets the mark back. The `ChannelStates` keep one per channel, the
    `UserChannelStates` one per user and channel, each in a `LiveRegistry` (below); a channel's is
    reached by the controller of its document, which it announces through - the running channel's,
    which records by it. A channel's state holds who takes part where, of its whole history
    (`ChannelState::attendance`): loaded with it as its history's fold, and folded on as an entry is
    entered (`ChannelState::enter`, by which alone the history is entered), so that the running
    channel and its agents read it of the state, as stored once a put succeeds (issue 659). A
    view or an agent's runtime reads a channel's state without keeping a controller
    (`ChannelStates::read`), as a view reads a user's state in a channel
    (`UserChannelStates::read`, which asks whether it is that user's own): of the one that lives,
    else as its document is stored with what its history's fold keeps, as far as it is folded:
    nothing is loaded of its history and nothing folded anew (`StateStore::get_document`), so that
    it writes nothing beside the state's one writer.

### Controllers per instance

There is **one controller per session, per channel, per agent, per user, per workspace and per
project, one per channel's state and per user's state in a channel, one per agent's memory and per
agent's notes in a channel, and one `LivePersonality` per personality, in the instance**, each
kind in a `LiveRegistry`: made or loaded once when the first one needs it, however many ask at the
same time, shared by all that use it, and held only as long as one of them holds it. Each is kept
where its kind is:

| Of | kept by |
|---|---|
| a user, an agent, a workspace, a project | the `SharedControllers` of its manager (`AgentManager::controller`) |
| a personality | the `AgentManager` (`live_personality`) |
| a session, a channel | the `SessionManager` (`session_controller`, `channel_controller`) |
| a channel's state | the `ChannelStates` |
| a user's state in a channel | the `UserChannelStates` |
| an agent's memory, its notes in a channel | the `MemoryManager`, the `NotesManager` (`controller`) |

A session runs once, and its loop and its channels' hold
their controllers while it runs; an agent or a user takes part in any number of sessions, and a
workspace may be attached to several and is used directly too. Each thus has one writer per
instance. A session's and a channel's controller is given the document by whoever asks for it,
read with their own permissions - as the session or the channel starts, or is changed while it
does not run -, and takes it over: one that lives on, held by a loop of an earlier run that a
frontend still holds, so begins from the document as it is now (issue 658). A personality's
`LivePersonality` is held beside its agent's controller, not by it - an agent's personality is fixed
with the agent, and another one could make it another kind of agent, which only a new actor can be.
What an actor is called, an entity's current name or the fixed name of an actor that is none, the
`ActorDirectory` answers, which resolves the participants of a session to what they are here.

A shared controller lives on while anything holds it, also once its document was deleted. It then
knows so (`SharedController::is_deleted`) and is handed out to nobody until its document is
restored. The writers of an agent's memory and notes hold no document: one held as its document is
purged writes to none, and makes a new one only as the store admits it. A
deletion or a restoring made in this instance is taken in before it is announced: the registry of a
kind's controllers is a dependent of its lifecycle (`Dependent::follow_removal`), so that whoever
learns of it finds the controllers in step. One whose announcement was lost is taken in as the
controllers catch up; one another process sharing the store made is announced here to nobody. So
what reconciles the participants of a channel with the store asks the store whether an agent
exists (`AgentManager::exists`, `ActorDirectory::resolve`, `follow_agents`). A user is not deleted:
no act deletes one, and a record deleted in the store is not supported.

A missing record is `StoreError::NotFound`, which a lookup that expects it may be gone turns into
`None`; a channel then leaves that participant out (see [CHANNELS.md](CHANNELS.md)). What a store
keeps but cannot read as what it is to be - a state's document or journal, a chain's node or head,
a JSON file - is `StoreError::Unreadable`: the store answered, and asking again does not mend it, so
that a channel whose history is broken is left out as its session opens (issue 659), where a store
that failed (`StoreError::Backend`) keeps the session from opening.

### Following changes

Neither the actors nor the sessions take over changes of themselves - a running session's controller
is the one writer of it and holds every change live already; taken over again on top of what changed
since, a join would list one let go after it (issue
[590](../issues/590-a-session-lets-nobody-go.md)). A running session follows only whom it takes in,
whether its participants are renamed, which decides whom a mention addresses; whether its agents are
deleted or restored, which decides which actors run in its channels, the session follower follows
for every running session (`session::procedure::follower::SessionFollower`, see
[CHANNELS.md](CHANNELS.md)). The live controller of an agent, a user, a workspace or a project reads
its document anew as stored on every change announced about it (`SharedController::reload`), once
per instance - the place where changes made in other instances will arrive (see [Several
instances](#several-instances)). Each kind follows by a subscription of its own, which its
`SharedControllers` begins at its first hand-out, before it loads a controller, so that no change is
missed in between. One rule for every kind: an announcement need not carry what it changed - a new
access list does not -, and an instance's own change coming back changes nothing; it costs one read
of the store per change. Changes whose announcements a kind lost it makes up for by reading every
live controller of it anew the same way (issue 502). Reading anew holds the lock of a change, so
that a change of this instance under way is not set back by what was read before it.

No change of a personality is announced. Its `LivePersonality` takes in the personality as stored
whenever it is asked for - as an agent of it is resolved to take part, and by the `ProcessReaper` -,
read with its registry held, so that it is taken in in the order it was read, and from then on every
running agent of it answers by that: its limiting roles, who sees its reasoning, its introduction.
Only an agent's components stay as they were built, until its actor is built again.

## Several instances

The server is meant to run in several instances one day ([122](../issues/122-several-instances.md)).
The kernel is cut so that this stays possible:

*   **A session runs in exactly one instance**, with its channels, their actors and their
    controllers. Requests for a session go to the instance that runs it. Where several processes
    share one store - the terminal program, started in two terminals (issue
    [554](../issues/554-the-terminal-program-keeps-its-data-like-a-server.md)) -, the store holds a
    session for the process that runs it (`SessionLocks`, a backend made beside the entity store's
    with its configuration, where its type has one, by the service `locks`): a procedure holds it
    as it locks something of the session, and the session's run as long as it runs here, sharing
    the one lease of the process (`SessionLeases`, issue 659); a procedure on a session another
    process holds is refused (`SessionError::RunsElsewhere`). The backend `home` holds a session
    by the lock of a file of the file system, which the end of a process lets go of; `json` and
    `postgres` hold none, though `json` keeps its writes apart between processes: a session of
    theirs is held within its process alone.
*   **Agents and users run in several instances at once**, with an actor and a controller in each.
    Between instances they are kept in step through the global events, carried by an event bus the
    instances share.
*   **Writes across instances** cannot be serialised by a lock in one process. The stores refuse a
    write made on an outdated revision (issue
    [492](../issues/492-a-document-is-written-under-two-locks.md)); the shared controllers read
    what an event announces anew as stored, and so take nothing older from it - but a running
    session takes a participant's new name from its event, which will have to carry the revision
    it results in, so that an instance skips one older than what it has. A project's
    deletion and restoring are still serialised by a lock in one process alone: a project does not
    run in one instance, as a session does. Its purge holds by its record, as every purge does.
