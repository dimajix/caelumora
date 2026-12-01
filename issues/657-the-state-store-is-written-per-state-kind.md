# 657 — The state store is written per kind of state, and every backend spells out each state's parts

**Status:** in progress
**Type:** refactoring
**Priority:** medium
**Area:** Persistence
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `StateStore` has a get and a put for each of three kinds of state, which the memory, JSON and Postgres backends each implement with the parts kept apart and the order of writing spelled out per state, so that a new part or kind of state edits every backend, and `TranscriptStore` reads the transcript and, beside it, three near-identical kinds of values kept by digest.

## The problem

- `StateStore::{get,put}_{agent_channel,channel,user_channel}_state`
  (`caelumora-store/src/lib.rs:472-525`), re-implemented in `memory.rs:173-196, 379-479`,
  `caelumora-store-json/src/states.rs:236-360` and Postgres, each naming the parts kept apart
  (`ChannelState::history`; `AgentChannelState::{transcript, prompts, offered_tools, frames}`) and
  their order (parts first, then the document). `get_channel_state` answers `NotFound` where the
  other two answer a default. Issues 383, 426 and 602 each edited every backend.
- `TranscriptStore::{prompts, offered_tools, frame}` (`caelumora-store/src/transcript.rs:66-127`)
  are one concept, `Kept<V>`, read three times; `context` and `named_by` compose them.
- `PersistenceBackend` also carries `session_locks` (554) and `places` (577), which are not
  persistence (`lib.rs:305-315`).

## Why it matters

A live holder of kernel states (`LiveState<S>`,
[658](658-the-channel-loop-holds-state-and-runtime-at-once.md)) wants one way to load and store a
state; and the containment address of issue
[556](556-what-an-id-lies-in-is-found-by-searching.md) was rejected for its cost over 21 state-store
methods.

## Considerations

- A `State` trait - `Journaled`, a key, a declaration of its parts (chains with their head type,
  digest-kept maps, an index such as "work under way") - and `StateStore::{get, put, delete}<S>`. A
  backend writes "a document, its chain parts and its kept parts, parts first" once. Postgres keeps
  state-specific tables where the declaration allows it.
- One generic read of kept values over a `KeptKind`.
- `session_locks` and `places` as services of their own, configured with the store they belong to.
- Issue [65](65-generic-component-state.md) rejected a generic layer for component state as
  provision for what had not come; three kinds of state in three backends are here today.

## Decided

With the maintainer on 2026-11-30: the full rebuild, not a `State` trait over the methods per kind
of today. Every backend implements one untyped core of the states - a document with its journal,
chains, values kept by digest, items derived from a chain, the index of the work under way,
deleting by channel and by holder -, and the order of a put, the marking stored and the reading of
parts stand once above it, in `caelumora-store`. Both read sides become one implementation each
over that core: `TranscriptStore` folds over the nodes it reads, as its holder does
(`as_they_stand`, `known`); `HistoryStore` reads the items the put derived, folded as they are
written (`StandingItems`), since its pages are judged by a `Filter` on how an item stands now. In
steps, each a commit of its own: one read of the values kept by digest (`KeptKind`); `session_locks`
and `directories` out of `PersistenceBackend`; then the core, the memory store first, then the JSON
and home stores, then Postgres, then the read sides.

As recommended, also decided on 2026-11-30: one handle, `StateStore`, its object-safe core what a
backend implements and the typed methods generic on `dyn StateStore` (`get`, `put`, `under_way`,
deleting by channel and by holder), as `EntityStore::change` is; `get` answers `Option<S>`, so that
a state not stored is no error of one kind and a default of another; a put marks the state and its
parts stored once everything is written, as Postgres does today - appending a chain or kept values
again is idempotent; the JSON layout and the Postgres tables generic, a state's place told by its
kind, its channel and its holder; `session_locks` and `directories` kinds of backends of their own
in `Backends`, made with the configuration of the entity store.

## Done when

- A new part or kind of state changes no backend's code; the read side of histories and
  transcripts stays specialised; `PersistenceBackend` is persistence alone.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T8 and the
  storage reviewer's F3, F4, F8).
- **2026-11-30** — Step 1: the values kept by digest beside an agent's transcript are read by one
  method, `kept`, for every kind, told by its `KeptKind` (`AgentChannelState::PROMPTS`,
  `OFFERED_TOOLS`, `FRAMES`); the three getters are gone, and `context` and `named_by` are composed
  of it. The backends keep them by the name of their kind: the JSON store as
  `<kind>-<digest>.json`, Postgres in one table `kept_values`, its migration changed in place.
  Stored data to delete: the `<agent>.given/` directories of the JSON and home stores, and a
  Postgres database migrated before.
- **2026-11-30** — Step 1 verified against the test database of Postgres too. Step 2:
  `PersistenceBackend` is persistence alone. What holds the sessions and tells the directories of
  the store are backends of their own (`dyn SessionLocks`, `dyn StoreDirectories`), which `home`
  registers beside its store (`HomeLocks`, `Places`). With the maintainer, `KernelBuilder`
  holds them, not `Persistence`, which stays the stores alone: `KernelBuilder::new` makes them of
  the entity store's configuration where its type has them (`Backends::make_beside`), as it makes
  the storages and the user backends; the tests that share their stores with another process name
  the backends of a plugin of the tests there (`SharedStore`). No stored data changes.
- **2026-11-30** — The steps of the core cut anew with the maintainer, by layer, since the core
  takes the place of the trait every backend implements and no backend can go alone: 3a the domain's
  declaration, 3b the callers on the generic methods, 3c the core in every backend, 3d the read
  sides. Step 3a: every state is a `State` - its `StateKind`, its key (`StateKey`: its channel and
  whom of it), whether it has work under way, and its parts (`Part`): chains (`ChainPart`, loaded
  through a `ChainReader`; `Transcript` by its heads, a history `HeldFrom` its window) and values
  kept by digest (`KeptPart`, `Kept`), each named by a constant of its state
  (`ChannelState::HISTORY`, `AgentChannelState::TRANSCRIPT`, the `KeptKind`s). `has_work_under_way`
  is the `State`'s alone. No store uses it yet. The items a history derives are not declared yet:
  the chain part of a history grows a declaration of what is derived of it in 3d, with the read
  side. 3c deletes what the declaration repeats in the stores: `load_named_by_turns`,
  `kept_to_write`, the Postgres `Entry::about`.
- **2026-12-01** — Step 3b: every caller reads and writes the states by the typed methods on
  `dyn StateStore` - `get::<S>(key)`, answering `Option<S>`, `put(key, state)`,
  `under_way::<S>()`, the channels in which a state of the kind has work under way, each once,
  `delete_channel(channel)` and `delete_held_by(holder)` -, the store suite and the tests of the
  kernel and the plugins too. A state never stored is `None` of every kind: the channel's state
  answered `NotFound`, an agent's and a user's their default; the three getters of each kind
  answer `Option` already, and whoever means the default says so (`unwrap_or_default`). Until 3c
  the typed methods are answered by the methods of each kind, through a trait of the store's own
  (`per_kind::PerKind`) that 3c deletes with them; `delete_held_by` deletes the states of an agent
  alone until then. The tests of a backend's own files and journals keep calling its methods of
  each kind, which go with them in 3c. No stored data changes.
