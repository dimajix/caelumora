# 657 — The state store is written per kind of state, and every backend spells out each state's parts

**Status:** open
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

## Done when

- A new part or kind of state changes no backend's code; the read side of histories and
  transcripts stays specialised; `PersistenceBackend` is persistence alone.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T8 and the
  storage reviewer's F3, F4, F8).
