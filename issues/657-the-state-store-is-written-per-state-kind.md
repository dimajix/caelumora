# 657 — The state store is written per kind of state, and every backend spells out each state's parts

**Status:** done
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
- **2026-12-01** — The rest cut anew with the maintainer, by backend, as "Decided" first ordered
  it: 3c the core of `StateStore` - `document`, one `write` per put (`StateWrite`: the document
  whole and its changes, whether it has work under way, the kept values, the chains' nodes and the
  items derived of them), `chain`, `kept`, `items`, `under_way`, `delete_channel`,
  `delete_held_by` -, the typed `get` and `put` over it, the declaration of what a chain derives,
  and `HistoryStore` and `TranscriptStore` each one implementation over the core, all in the
  memory store; 3d the JSON and home stores, 3e Postgres, each its own read sides gone; 3f the
  methods of each kind and `PerKind` deleted. Until then the methods of each kind answer by
  default over the core, and a backend not moved yet overrides them. `StateKey` stays bound to a
  channel: a state is what one actor writes in one place, alone (issue 215); what an agent knows
  across channels is a document of the `EntityStore`, written by many (its memory, its notes),
  and a state outside a channel comes with the locator of issue 556.
- **2026-12-01** — With the maintainer, what a chain keeps folded as it is written is named for
  what it is, a fold (`Fold`, `Folded`), not a derivation. Step 3c: the core of `StateStore` and
  the memory store on it. A chain declares what it folds as it is written (`ChainPart::fold`;
  the history's `HistoryFold`, with `StandingItems` and `Attendance` moved into the domain beside
  it); `ChainReader` is the reading a backend owes - `head`, `end`, `nodes` in an `Order`, `about`,
  without the name it had, which its callers add to an error -, and the paths of a chain are
  followed back over it once, in the domain, beside `follow_back` and `followed` (`chain::path`,
  `path_to`), as
  a node kept is read once (`Node::read`). The core adds to the agreed one `items_before` (what a
  page reads in batches, filtered by a `Filter<FieldPath>` as far as the backend judges it),
  `folded` and `refold`, which folds a chain anew in the backend under one lock or transaction.
  `get` and `put` are written once over it (`states`), and `HistoryStore`
  and `TranscriptStore` once each (`Histories`, `Transcripts`); the memory store keeps every state
  under one lock, and `KeptChain` is gone. Until JSON, home and Postgres move, `declared` tells a
  backend kept by its core from one kept by the methods of each kind, whose core methods fail;
  unlike the plan of the entry before, the methods of each kind do not answer over the core by
  default but fail in a backend kept by it, the typed methods choosing by `declared`;
  `under_way`, `delete_channel` and `delete_held_by` are methods of the core already, which those
  backends answer as before - deleting by a holder that is no agent fails there still, so the suite
  gains that case once they move. The suite checks a put sent again in every backend, a test the
  journal replayed onto a snapshot. `load_named_by_turns`, `kept_to_write` and the Postgres
  `Entry::about`, which 3a meant 3c to delete, go with the stores that still use them, in 3d and
  3e. No stored data changes yet: the JSON, home and Postgres stores keep their layout and tables
  until their steps.
- **2026-12-01** — Step 3d, agreed with the maintainer: the JSON and home stores on the core.
  `JsonStates` keeps a state by its kind and key in the directory of its channel - below that of
  its kind, under its holder's name, `channel` for the channel's own: `<holder>.json` and
  `<holder>.jsonl`, each part in `<holder>.<part>/` -, and `StateLayout` names only the directory of
  a channel (`channel`, `every_channel`) and that of the index of the work under way, whose entries
  are `<kind>.<channel>.<holder>`. A chain's segments keep each node with the message it is about;
  what it folds lies beside it (`items-<from>.json`, `folded.json`). Since the JSON store writes no
  transaction, the core keeps up to where a chain is folded (`FoldedDocument::end`, set by the
  store, not by a `Fold`), and a chain folded short is folded anew as its state is loaded
  (`refold`), so that a channel's loop reads who takes part whole as it starts, and a put folds
  on from there. What a crash left of a state before its first snapshot is not read, and a first
  put removes it; a torn last line of a journal is cut before the next is appended.
  Deleting by a holder works for every holder, which the suite checks
  (`states_are_deleted_by_their_holder`, not yet run for Postgres). The JSON store's own read sides
  and path logic are gone. Stored data to delete: the JSON store's `runtime/` and the home store's
  `state/` directories below the channels, with its index of the work under way.
- **2026-12-01** — Step 3e: Postgres on the core, in generic tables, its migration `0002_states`
  changed in place: `states` (the document, with `has_work_under_way` and its partial index),
  `state_chains` (a chain's head, and what is folded of it with up to where), `state_chain_nodes`,
  `state_folded_items` and `state_kept_values`, each row by the state's kind, channel and holder -
  `''` for the channel's own - and the name of its part; a put is one transaction, as before. The
  Postgres store's own read sides, its chains of a kind each (`Chains<E, H>`, `Entry::about`) and
  `load_named_by_turns` and `kept_to_write` are gone, and the suite checks deleting by a holder in
  every backend. With the maintainer: two programs over the same files hold a session apart
  (`SessionLocks`, issue 554, there already), so that the JSON store's `refold` without a lock is
  a deviation named where it is made. What folds anew a chain is written once (`states::fold_anew`)
  for every backend; Postgres keeps what a chain folds in a module of its own (`folded`), as the
  JSON store does, and its `refold` holds the chain's row first, so that no put comes between.
  The suite checks that a state put anew after its deletion reads its parts whole. Stored data to
  delete: a Postgres database migrated before.
- **2026-12-01** — Step 3f: the methods of each kind are gone from `StateStore`, with `PerKind`
  and `declared`; the methods of the core are what every backend implements, without a default,
  and `get` and `put` are the one way a caller reads and writes a state. `chain` answers its
  reader without an error, which only the failing default had; the rule by which a store takes in
  a chain's nodes is written once for the pairs a put brings (`states::new_nodes`), and
  `kept_chain` is gone, as is `Part::name`, which only a test used. Done: a new part or kind
  of state changes no backend's code - its `State` declares it -, the read sides of histories and
  transcripts are one each over the core, and `PersistenceBackend` is persistence alone.
- **2026-12-01** — With the maintainer, three steps more from the last review: 3g, 3h, 3i. Step 3g:
  `PersistenceBackend` loses `history_store` and `transcript_store`, which every backend answered
  alike since its own read sides went; `Persistence` makes both over the store of the states. A
  backend that keeps no states still refuses them all, by refusing `state_store` - what issue 448
  made each method fallible for.
- **2026-12-01** — Step 3h: the suite holds "Done when" by a kind of state of its own, which no
  backend knows of (`suite::Tally`: a document, a chain of its own name folded as a history, values
  kept by digest), put, read, folded and deleted in every backend; and everything the suite asks of
  the states runs from one entry, `suite::states_behave`, which makes the read sides over the store
  it is given - once per backend, over the JSON store's own layout, the one of the tests showing in
  a round trip that no place is assumed. A kind outside the domain declares a chain held from a
  position as the history does, so `HeldFrom` is public.
- **2026-12-01** — Step 3i: where a part of a state lies is a type of the domain, `PartKey` - the
  state's kind and key and the part's name, written as `the <part> of the <kind> of <key>` -, which
  the methods of the core take in place of three parameters each. Every backend keeps a part by it
  and names it by it where something fails, the same words in every backend and in the read sides,
  which name a history and a transcript by theirs (`history_of`, `transcript_of`); the memory store
  keys its maps by it, the Postgres store binds its columns of it.
