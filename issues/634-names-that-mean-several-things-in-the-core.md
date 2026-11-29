# 634 — Names in the core mean several things, and some code and documents have no reader left

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Several words of the core name more than one concept - `Terminal` a workspace's files and the terminal frontend, `…Provider` facets and backends, "command" a user's and a shell's, two `Stored`, three `Kept`, place, admission, reader, delegate -, and some variants, fields and module docs describe what no longer exists.

## The problem

The architecture review collected the collisions (T10 and the glossary, section 9):

| Word | Meanings | Proposal |
|---|---|---|
| `Terminal`, `TerminalReader`, `TerminalProvider` | a workspace's file tree and its storage; the terminal frontend | `WorkspaceFiles`, `WorkspaceFilesReader`, `WorkspaceStorage` |
| `…Provider` | facets (`ToolProvider`) and backends (`SecretProvider`, `UserProvider`, `TerminalProvider`, `LanguageModelProvider`) | `…Backend` for backends |
| command | a user command; a shell command (`CommandState`, `CommandReaper`, `RUN_COMMAND`) | "shell command" or `Process` in the workspace's names |
| `Stored` | the entity trait; `chain::Stored<E>` | `StoredChain` |
| `Kept` | values by digest; `terminal::Kept`; a private cache type | `CommandRecord` for the terminal's |
| place | confidentiality `Place`; `StorePlaces`; a lookup's scope; a workspace's directory | keep `Place` for confidentiality; `StoreDirectories`; a workspace's root |
| admission | `security::Admission`; the channel's door; `admit_tool_call` | rename `security::Admission` |
| delegate | the thread's courier; an agent as its owner's delegate | goes with [661](661-delegation-is-followed-twice.md), else rename the courier |
| `Actor::leave` | ending an actor for good, beside leaving a channel | `end` |
| `ActorChange` | the run loop's commands, three not about actors | `RunCommand` |
| `ActorState` | an agent's turn step | `TurnStep` (with [643](643-the-actor-trait-is-an-agents-trait.md)) |
| `ActorManager` | users' outboxes | `OutboxManager` |
| `PersonalityController` | a live copy, no writer | `LivePersonality` |
| `owners_only` | anyone the agent's list lets read it | goes with [646](646-a-persons-invocation-of-an-agents-operation-is-a-command-turn.md) |
| `caelumora-api/src/guard.rs` | `EndOnDrop`, no guard | `end_on_drop.rs` |
| `USE` | two constants (skill, secret) | qualify |

Without a reader: `MessageEvent::EndOfTurn` is matched but never constructed
(`caelumora-domain/src/message.rs:622`); component tags are passed `None` by every caller
(`caelumora-domain/src/component.rs:33`). Stale module docs: `caelumora-kernel/src/agent/mod.rs:1-4`
names moved modules; `caelumora-domain/src/history/mod.rs:1` says "as an agent keeps it" (since 417
it keeps none); `caelumora-domain/src/role.rs:1-7` names the wrong policy; the docs of `Actor` and
of `kernel/actor` call approver and delegate participants.

## Why it matters

A name that means two things makes a reader find the wrong code and a writer extend the wrong
concept; AGENTS.md asks for one name per concept.

## Considerations

- Each rename is mechanical and a commit of its own; `issues/` is left alone.
- `LibraryBuilder::section`/`provide_erased` have no user either, but were kept by the
  maintainer's decision in issue [525](525-image-models-are-a-tool-s-own.md); not touched here.

## Done when

- The renames of the table are made in code and documents, the code without a reader is deleted
  and the stale module docs are corrected.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T10).
