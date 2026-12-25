# 729 — A kind declares what it is keyed by, and goes with it

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** A service that keeps documents keyed by an entity of another kind writes a `Dependent` of that kind by hand and offers it to the service that makes the kind's lifecycle, so that a dependent forgotten, or offered for a kind whose lifecycle collects none, leaves the documents behind when the entity is purged, and nothing refuses it.

## The problem

What a service keeps for an entity of another kind is purged with it by a `Dependent<T>`
(`caelumora-entity/src/dependent.rs`): the notes keep one document per agent and channel
(`AgentNotesId::of(agent, channel)`) and offer a `Dependent<Agent>` and a `Dependent<Channel>`, the
memory one per agent and a `Dependent<Agent>`. The service that makes the lifecycle of `T`
collects them: `agents` the dependents of agents, `kernel` those of channels (issue
[727](727-the-kernels-plugins-into-plugins-of-the-microkernel.md), step 6).

In the words of a database, a `Dependent<T>` is a foreign key on `T` with `ON DELETE CASCADE`. Here
neither side declares it:

- The documents name their entity only inside their id or their body. Nothing says that the notes
  are keyed by a channel; the service writes its dependent by hand, and one that forgets it keeps
  the notes of a purged channel.
- The kind referred to supports the cascade only if the service that makes its lifecycle collects
  its dependents. A `Dependent<Workspace>` or `Dependent<Project>` is accepted by the microkernel,
  as a single provider of an interface, and never handed to anyone: the workspace is purged, the
  documents kept for it stay. Before step 6 of 727 `KeepsBehind` made this a compile error.

The documents left behind are found by nothing and refused by nothing; some may be confidential.

What lies in a scope already has this machinery: a document's address names its `Scope`,
`ScopeHolders::require_held` checks the holder as something is put into it, and the kernel's
cascade goes through every `HeldKind` as the holder goes (issue
[703](703-what-goes-with-an-entity-is-one-concept.md)). A document lies in one scope, though, and
the notes are keyed by two entities, one of which, the agent, holds no scope.

## Why it matters

The cascade is a rule that must hold for every kind, kept today by two conventions on two sides.
A case that does lasting harm and is rare is answered by a rule that prevents it, not by review.

## Considerations

- **The kind declares its keys.** A kind says in its type what it is keyed by, as a table declares
  its foreign keys: for example `KeyedBy<Agent>` and `KeyedBy<Channel>` on `Note`, each giving the
  id it is keyed by. The persistence, which knows every kind opened (`EntityStores`), keeps them as
  its schema: `Note` goes with `Agent` and `Channel`.
- **The machinery cascades.** The `Lifecycle` of every kind, in `caelumora-entity`, purges and
  follows the removal of what the schema keys by its kind, as a database engine does. No service
  offers or collects anything for it, and every kind with a lifecycle supports it, the workspaces
  and the projects too.
- **What remains a `Dependent`.** What is no stored document: the live controllers, an agent's
  states in the state store, the storage of a workspace. For these the microkernel refuses an
  interface that only services may reach and that no service uses, binds or collects: built and
  handed to nobody. This rule is a step of its own and may come first; it refuses a
  `Dependent<Workspace>` as it is offered today.
- **One concept or two.** A scope with a holder and a declared key both say "goes with that
  entity". Whether a scope becomes a key of its own kind, or the two stay apart (a scope also
  decides where something is found and who may put something there), is decided with 703.
- **Soft deletion.** An entity is marked deleted first and may be restored (`follow_removal`); it
  is purged later. The cascade follows both, not only the purge.
- **Not atomic.** The cascade runs across stores. A purge that fails leaves the entity deleted with
  its purge begun, and the next purge goes through its keys again, as the dependents do today.
- **Announced.** Each document purged by the cascade is announced as its lifecycle announces it.
  Whatever does the cascade must keep that.

**To be examined: the foreign keys of PostgreSQL.** The Postgres backend keeps each kind in a table
of its own (`entity_<kind>`, `caelumora-store-postgres/src/documents.rs`), made as the kind is first
opened, and already uses `REFERENCES … ON DELETE CASCADE` for a kind's access lists. Whether the
declared keys can become foreign keys of the database is to be examined:

- A key would need a column of its own, beside `body jsonb`, and the form of the tables
  (`KIND_TABLE_VERSION`) changes with it, for the tables already made too.
- Both kinds must lie in the same database. The kinds are assigned to storages by the
  configuration, so a kind may lie in another storage, or in the JSON backend, than the kind it is
  keyed by. The database could then hold only the keys within one storage, and the machinery the
  rest.
- The tables are made as their kinds are opened, so a table may be made before the table it refers
  to.
- The database cascades a deletion. It follows no marking of a removal, announces nothing, and
  deletes the rows before the lifecycle could purge what lies beside them.
- A foreign key also refuses a document whose entity is not there, which `require_held` asks for
  scopes today. That would hold the key as a document is written, not only as it is purged.

The result decides whether the database holds the cascade, a check of it only (the foreign key
without `ON DELETE CASCADE`, refusing a purge that would leave documents behind), or nothing.

## Done when

- A kind keyed by an entity of another kind declares it in its type, and goes with that entity as
  it is deleted, restored and purged, without a `Dependent` written by hand.
- An interface offered to services alone that no service takes is refused as the microkernel is
  built.
- The examination of PostgreSQL's foreign keys is recorded here with its result.

## History

- 2026-12-25 — Opened under [692](692-epic-a-service-architecture.md) from a finding of
  [727](727-the-kernels-plugins-into-plugins-of-the-microkernel.md) (step 6: a dependent of a kind
  whose lifecycle collects none is accepted and never purged), with the maintainer's request to
  examine the foreign keys of PostgreSQL.
