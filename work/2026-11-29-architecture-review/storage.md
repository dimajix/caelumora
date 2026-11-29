# Architecture review — area `storage`

Projects, workspaces, terminals, binary content, and the stores (entity store, state store,
history/transcript stores, persistence backends, queries, addresses). Read-only review; nothing was
changed.

## Scope read

**In full**

- Docs: `docs/STORAGE.md`, `docs/PROJECTS.md`, `docs/WORKSPACE.md`; `docs/ARCHITECTURE.md` skimmed.
- `caelumora-domain/src/store/mod.rs`, `query/{mod,field,filter}.rs`, `project.rs`,
  `workspace/mod.rs`, `workspace/command.rs` (head), `scope.rs` (to `found_from`).
- `caelumora-store/src/lib.rs`, `documents.rs`, `access.rs` (non-test part), `memory.rs`
  (non-test part), `transcript.rs`, `places.rs`, `sessions.rs`, `memberships.rs`; `history.rs`
  (trait + signatures of every pub item), `kept_chain.rs` (head + signatures).
- `caelumora-kernel/src/project/{mod,spec,manager}.rs`, `workspace/{mod,spec,manager,extension}.rs`,
  `workspace/reaper.rs` (to `changes_who_may_run`), `terminal/{mod,commands}.rs`,
  `content/mod.rs`, `content/local.rs` (head), `controller/{document,project,workspace}.rs`,
  `lifecycle.rs` (signatures), `behind.rs`, `procedure/mod.rs` (`Key`), `scoped.rs` (module docs +
  `ScopeMember`).
- `caelumora-api/src/{terminal,workspace}.rs`, `cache.rs` (head).

**Sampled / skimmed**

- `caelumora-store/src/suite.rs` (outline of the 20 suite functions = the backend contract),
  `testing.rs` (head), `caelumora-kernel/src/workspace/testing.rs` (setup weight),
  `terminal/local.rs` + `local_shell.rs` (outline), `caelumora-domain/src/config.rs` (struct
  outline), `value/*` not opened beyond what other files cite.
- Backends: `caelumora-store-json/src/states.rs` (`StateStore` impl), `layout.rs` (traits),
  file sizes of `caelumora-store-postgres`, `caelumora-store-home/src/content.rs` (`spaces`).
- `caelumora-artifacts/src/artifact.rs` (struct, update enum, fields), key constants in `lib.rs`.
- Issues read: 556 (full), 467 (concept + decisions), 492 (history), 65 (rejection), 358, 499
  (heads), 446/448/460 (summaries).
- Git history of 8 files (below) and `--stat` of 9 interface-changing commits.

## Responsibilities inventory

One sentence each; **⚠** marks an "and also" or method groups using separate fields.

| Type / trait | Responsibility | Note |
|---|---|---|
| `Stored` (domain/store/mod.rs:213) | What an entity is to its store: kind, id, address, unique name, validation, classification **and also** its store metadata (deletion mark, revision, purge flag) with getters/setters. | ⚠ two method groups: 6 of its 12 methods (`deleted/set_deleted/revision/set_revision/purging/set_purging`) are storage bookkeeping every kind implements identically (F1). |
| `Updatable` | A kind whose changes are told by an update event and applied by `apply`. | OK; per-kind enums repeat generic variants (F2). |
| `Enclosing`, `NoEntity`, `Address<T>` | How an entity is named where it lies, for events. | OK, but one of ~12 addressing schemes (F5). |
| `Journaled` | A state that tells its changes since last stored and replays them. | OK. |
| `EntityKind`, `Revision`, `StoreError`, `StoreResultExt` | Kind name; write counter; store failure; optional/written/created mapping. | OK. |
| `Query`, `Filter`, `Field`, `FieldPath`, `FieldValue`, `Cursor`, `Page` | A declarative list question translatable to SQL. | Good generic design, reused for history (`Filter<HistoryField>`). |
| `Presence`, `Deleted<T>` | Which of a kind's entities an operation is about; a deleted entity with its mark. | `Deleted` duplicates the mark the entity carries (lib.rs:102 says so itself) (F1). |
| `EntityStore<T>` | The checked operations on the entities of one kind. | OK; 11 methods, all one concept. |
| `CheckedStore<T>` | `EntityStore` over an untyped `DocumentStorage`, checks via `Access`. | OK. |
| `Access` (pub(crate)) | The access/confidentiality checks a store makes. | OK. |
| `Document`, `DocumentOf` | A document as handed to a storage: body + id, revision, name, mark, attributes. | `Document::of` and `Document::read` (documents.rs:57-86) build the same fields twice. |
| `DocumentStorage` | Untyped documents of one kind, by id, with uniqueness/revision checks in the write step. | OK. |
| `EntityStores` | The stores of the kernel's 11 kinds as fields. | Plugins get theirs through the builder: two ways to obtain a store (justified, see Rejected). |
| `PersistenceBackend` | Where the stores keep what they keep (documents + the three state stores) **and also** process-wide session locks **and also** host directories of scopes. | ⚠ `session_locks` (issue 554) and `places` (issue 577) are not persistence (F8). |
| `Persistence` | The stores over an entity backend and a state backend. | Carries the two extra facets through (F8). |
| `StateStore` | Get/put of three state kinds, two deletes, the index of work under way. | ⚠ family of per-kind methods; every backend re-implements each state's anatomy (F3). |
| `HistoryStore` | The read side of channel histories, always as a reader. | Justified specialisation (derived items, attendance, reader predicate). |
| `TranscriptStore` | Reads of an agent's transcript **and also** the digest-kept prompt texts, tool sets and frames. | ⚠ two concepts; three near-identical getters (F4). |
| `KeptChain`, `StandingItems`, `Attendance` | How a store keeps a chain; items derived from a history; who took part when. | OK. |
| `SessionLocks`, `SessionHold` | Holding a session for one process against others sharing the store. | OK in itself; placed on the backend (F8). |
| `StorePlaces` | Host directories of what lies in a scope. | OK in itself; placed on the backend (F8). |
| `StoreMemberships` | `Memberships` read from the group store (late-bound). | OK. |
| `ContentStorage` | Bytes under string keys, nothing of permissions. | OK; parallels `Terminal` (F6); keys untyped strings (F5). |
| `TerminalProvider` | A storage of workspaces: make/remove a place, hand out terminal and shell, list/end commands, destination. | ⚠ name says "terminal", concept is "workspace storage" (F6, F9). |
| `Terminal`, `TerminalReader` | Read/write access to a workspace's file tree. | Named after a terminal, is a file tree (F9). |
| `Shell` | Commands in a workspace as one scope sees them. | OK; its "scope" is a stringified `ChannelId` (F5, F9). |
| `Commands<C>`, `terminal::Kept`, `CommandKey` | The commands of one storage; what a shell keeps of one; `(WorkspaceId, String, String)`. | Tuple key with stringly scope (F5). |
| `WorkspacePath`, `FileEntry`, `ByteStream` | A normalised relative path; a directory entry; a byte stream. | `WorkspacePath` is the validated path that `ContentStorage` lacks (F6). |
| `WorkspaceReader` / `WorkspaceWriter` (api) | What an agent's work reads / changes of its channel's workspace. | OK (issue 516 cut). |
| `UsableWorkspace` / `WorkspaceUse` (kernel) | Implementations of the two above, bound per piece of work. | OK. |
| `WorkspaceManager` | Lifecycle of workspaces with their places. | Same shape as `ProjectManager` (F10). |
| `WorkspaceController` | One writer of a live workspace **and also** gatekeeper of its terminal/shell in a channel. | ⚠ two groups: name/description/classification/access (`LiveDocument`) vs. `reader*/terminal*/shell_in/usable_in*` (provider + policies). Justified by issue 344 (the controller owns use), but the first group is a copy of `ProjectController`'s (F2). |
| `ProjectManager` | Making shared and own projects, holding their `Lifecycle`. | Own-project special cases (F11). |
| `ProjectController` | One writer of a live project: name, description, members, access, lift. | Copy of workspace controller's generic group (F2). |
| `CommandReaper` | Ends commands nobody may run any longer. | Builds participants' contexts by kind (F14). |
| `LiveDocument<T>`, `Writing` | The document a controller is the one writer of; a change under way. | Good generic; could host the generic attribute changes (F2). |
| `Lifecycle<T>` | Create/delete/restore/purge of one kind, announced. | With `LiveDocument` = "store + announce" in two halves (Open questions). |
| `ScopeMember`, `KeptBehind<T>`, `KeepsBehind` | What goes with a scope's holder; what a plugin keeps behind an agent/channel. | Part of the "behind" family (F7). |
| `ExpiringCache<T>` | A remote value kept for a TTL. | OK; not storage (a component utility). |

## Families / duplications

1. **Store metadata accessors in every kind** — `deleted/set_deleted/revision/set_revision/
   purging/set_purging` plus three fields with serde attributes and three initialisers, in 15
   production kinds (11 in the domain — e.g. `project.rs:163-185`, `workspace/mod.rs:143-165`,
   `channel/mod.rs:187-227` —, plus `Skill`, `Artifact`, `Memory`, `Note`) and the test kinds.
   Generic concept: **the store's record of a document** (revision, deletion mark, purge flag).
   `Document` already is that record on the backend side (documents.rs:32-50), and `Deleted<T>`
   re-wraps the mark.
2. **`unique_name` / `address` boilerplate** — every `Scoped` kind writes
   `fn unique_name(&self) -> Option<ScopedName> { Some(self.scoped_name()) }`; every `NoEntity`
   kind writes `fn address(&self) -> Id { self.id() }`.
3. **Header of named, owned, shared entities** — `Workspace` (workspace/mod.rs:49-87),
   `Project` (project.rs:52-83), `Artifact` (artifacts/artifact.rs:89-128): id, flattened
   `ScopedName`, `description: Option<Description>`, `security_attributes`, `created_at`,
   `updated_at`, + the record of family 1; workspace and artifact also `storage: String` and
   `classification`. `validate` of workspace and project is the same match on the scope with one
   extra arm (project.rs:192-219, workspace/mod.rs:170-185).
4. **Generic update variants per kind** — `NameChanged(String)` in 8 kinds' update enums,
   `DescriptionChanged` in 4, `AccessChanged` in 3 (project, workspace, artifact).
5. **Controller attribute methods** — `update_name`, `update_description`, `update_access`,
   `share`, (`unshare`), `process_global_event`, `reload`, private `update`:
   `controller/project.rs:78-216,254-286` vs `controller/workspace.rs:275-438`, line for line
   but for the type; a third access setter in `caelumora-artifacts/src/manager.rs:454`.
6. **`store_error(id)`** — 7 copies mapping `StoreError::NotFound` to the kind's `NotFound(id)`:
   `kernel/{agent,group,project,session,workspace}/mod.rs`, `skills/manager.rs:37`,
   `artifacts/manager.rs:93`.
7. **Managers' create/find_or_create** — `ProjectManager::create/find_or_create`
   (project/manager.rs:147-187), `WorkspaceManager::create/find_or_create`
   (workspace/manager.rs:224-300), `AgentManager::find_or_create` (agent/manager.rs:125): user as
   owner → validate → store via `Lifecycle` → second step (group / place) → `discard` on
   failure; `found_or_made` for the lookup.
8. **Per-state store methods** — `StateStore::{get,put}_{agent_channel,channel,user_channel}_state`
   (lib.rs:472-525), each re-implemented by memory (memory.rs:379-479), JSON
   (json/states.rs:236-360), Postgres, with the parts kept apart spelled out per state
   (memory.rs:173-196 `document`/`agent_document`, json/states.rs:256-272).
9. **Digest-kept values** — `TranscriptStore::{prompts, offered_tools, frame}`
   (transcript.rs:68-90),
   and `KeptGiven { prompts, offered_tools, frames }` (memory.rs:52-57), `append_given`
   (memory.rs:141-157) handling the three alike: one concept `Kept<V>` instantiated three times.
10. **"What lies behind an entity"** — `store::purge_behind` (closure),
    `ScopeMember::remove_behind`,
    `KeptBehind<T>` (+ marker `KeepsBehind` for `Agent`, `Channel`), `StateStore::delete_*`,
    `TerminalProvider::remove`, `ContentStorage::remove_under`, `SessionLocks::forget`.
11. **Byte trees** — `Terminal` (workspace files, keyed by `WorkspacePath`) and `ContentStorage`
    (keys `&str`, validated inside each backend, content/local.rs:62-67): put/get/delete,
    a size limit, `destination()`, `write_whole` shared (content/local.rs uses
    `terminal::write_whole`); a workspace's place ≈ a key prefix (`create`/`remove` vs
    `remove_under`).
12. **Addresses** — see F5: ~12 representations of "where something is".

## Glossary

Concept names in this area; **≈** suspected synonym/overlap, **⚡** one word for several concepts.

- **Entity / document / kind**: `Stored`, `EntityKind`, `Document`, `DocumentStorage`,
  `DocumentOf`, `DocumentLayout`, `DocumentFormat`, `FileDocuments`, `EntityStore`,
  `EntityStores`, `CheckedStore`, `TypeKey`.
- **Record of a write**: `Revision`, `Removal`, `RemovalId`, "mark", `purging`, `Presence`,
  `Deleted<T>` ≈ `Document{revision, removal_id}`.
- **⚡ `Stored`**: the trait `store::Stored` (an entity kind) vs the struct `chain::Stored<E>`
  (chain.rs:129, a chain's nodes + head as stored) — two unrelated concepts, one name.
- **⚡ `Kept`**: `domain::kept::Kept<V>` (values by digest), `terminal::Kept` (trait: when a
  command ended, commands.rs:180), `cache::Kept<T>` (private, api/cache.rs:30); plus `KeptChain`,
  `KeptItem`, `KeptHistory`, `KeptGiven`, `KeptTranscript`, `KeptBehind`, `KeepsBehind`.
- **⚡ "storage"**: `DocumentStorage` (a kind's documents in a backend), `ContentStorage` (bytes),
  "storage of workspaces" = `TerminalProvider` (docs say storage, code says provider),
  `Workspace::storage`/`Artifact::storage` (a configured name), `StorageGone`.
- **⚡ "place"**: `confidentiality::Place` (channel + classification + privacy), the place a
  lookup is made from (`Scope` in `scope.rs`, `admits(place)`), a workspace's place in its storage
  (`TerminalProvider::create`), `StorePlaces` (host directories), `LocalContentStorage::place`
  (host path of a key), the viewer's place (`api::reader::place`).
- **⚡ "scope"**: `Scope` (name space / holder) vs a shell's scope (`&str`, `reaper::scope_of`
  = `ChannelId::to_string`) vs `ScopeField`/`ScopedField`/`Scoped`/`ScopeMember`/`ScopedKind`/
  `ScopedEntities`/`ScopeHolders`/`ScopeNotEmpty`.
- **Address-like**: `Address<T>`, `Enclosing`, `Within`, `NoEntity`, `procedure::Key`,
  `ScopedName` + `ScopedName::key`, `Scope::key`, `CommandKey`, content key strings, `Cursor`,
  `Position`, event `(kind, within, id)` strings — ≈ all "where something is" (F5).
- **State**: `StateStore`, `Journaled`, `ChannelState`, `AgentChannelState`, `UserChannelState`,
  `JsonStates`, `StateLayout`, "snapshot", "journal", "work under way".
- **History / transcript**: `History`, `Chain`, `Node`, `Position`, `Recorded`, `Reader`,
  `HistoryStore`, `HistoryPage`, `HistoryField`, `KeptItem`, `StandingItems`, `Attendance`,
  `Attended`, `Transcript`, `TranscriptEntry`, `TranscriptStore`, `ContextRef`, `FrameRef`,
  "given" (≈ `Kept<V>` values).
- **Workspace**: `Workspace`, `WorkspaceSpec`, `WorkspaceChoice`, `WorkspaceManager`,
  `WorkspaceController`, `WorkspaceReader`/`Writer`, `UsableWorkspace`, `WorkspaceUse`,
  `TerminalProvider` ≈ "storage", `Terminal` ≈ "files", `TerminalReader`, `Shell`,
  `WorkspacePath`, `FileEntry`, `Commands`, `CommandKey`, `CommandState`, `CommandStatus`,
  `CommandReaper`, `destination`.
- **Project**: `Project`, `ProjectSpec`, `ProjectManager`, `ProjectController`, "own project",
  `Project::OWN`, "lift", "shared project", `Scope::ProjectScope`.
- **Content**: `ContentStorage`, `LocalContentStorage`, `HomeContent`, "key space", `ContentId`,
  `ContentRef`, `ContentDigest`, `keep_digested`.
- **Lifecycle (cross-area)**: `Lifecycle`, `LiveDocument`, `Writing`, `Updatable`, `purge_behind`,
  `ScopeMember`, `KeptBehind` — `Lifecycle` + `LiveDocument` ≈ "an announcing store", split by
  verb.
- **Backends**: `PersistenceBackend`, `Persistence`, `Backends`, `NamedBackends`,
  `BackendConfig`, `MemoryStore`, `JsonFileStore`, `HomeStore`, Postgres.

## Change-history analysis

| File | Commits | Why its interface changed |
|---|---|---|
| `domain/store/mod.rs` | 150 | Deletion model reshaped 6× (164 → 456 → 469 → 472 → 478 → 498); revision 4× (492, 500 ×3); kinds opened (323, 455); `Presence` (459); crate moves/renames (517, 522, 523). |
| `store/lib.rs` | 153 | The backend seam restructured 5× in a row (446, 447, 448 ×2, 449); deletion + revision as above; then features added methods to the backend (554 `session_locks`, 577 `places`). |
| `store/documents.rs` | 26 | 447 (scan, name key), 459, 469/472/478 (mark), 492/498/500 (revision, purging). |
| `store/history.rs` | 46 | Feature-driven by channel semantics: 417, 421, 451, 524, 557, 568, 590, 595, 599, 602 (×6), 603, 630. |
| `store/transcript.rs` | 12 | 380, 383, 398, 426 (frames), 602 (×3, threads). |
| `kernel/terminal/mod.rs` | 21 | 251/253 series, 254, 296 (shell scope), 297, 324, 327, 516 (×4: reader/writer cut), 554. |
| `domain/workspace/mod.rs` | 35 | 23, 251/253, 286, 322, 323, 335, 358, 456, 467, 491, 492, 498, 499, 586. |
| `kernel/controller/workspace.rs` | 23 | 344, 351, 358, 365, 466, 468, 492, 493, 499, 502, 516 ×5, 517, 522. |

Sizes of the store-metadata changes: 492 "every write is judged on the revision" **70 files**
(+1177/−335); 498 "deleting and purging recorded apart" **28 files**, 13 kinds × 13 identical
lines; 469 "a deletion is one Removal" 29 files; 478 22 files; 456 24 files.

**Classification**

- *A new store concern needed a field in every kind* (164, 456, 469, 478, 492, 498, 500): the
  costliest churn. A store-owned record (F1) would have kept each to `caelumora-store` and
  `Document`; the 13-kind fan-out of 498 and most of the 70 files of 492 would not have happened.
- *Ownership moved / seam restructured* (446–449, 517, 522, 523): the backend seam is now sound
  (one `CheckedStore` over untyped `DocumentStorage`); later additions (554, 577) went onto the
  same trait instead of beside it (F8).
- *Security boundary tightened* (516 ×5 in the workspace controller, ×4 in terminal): the
  reader/writer cut. Not avoidable by generalisation; it was the right cut.
- *Feature needed a parameter/method* (history.rs: 557, 590, 602, 630): channel semantics (threads,
  attendance, reader rules) live in the store's read side by design (push-down to SQL), so every
  change of who-sees-what changes the store. Justified, but it shows the visibility rules are
  still moving; keeping them as data (`Filter::seen_by`, `KeptItem`) is the right hedge.
- *Duplication fixed after the fact* (358, 499): the controllers were unified twice, and the
  attribute methods are still copies (F2) — 358 itself proposed `process_global_event` "is the
  generic's too", which did not happen.

## Findings (ranked)

### F1 — The store's record of a document lives in every kind (high confidence)

**Where.** `Stored` (domain/store/mod.rs:254-273) requires `deleted`, `set_deleted`, `revision`,
`set_revision`, `purging`, `set_purging`; each of 15 production kinds carries `deleted:
Option<Removal>`, `revision: Revision`, `purging: bool` with serde attributes and implements the six
methods identically (e.g. project.rs:73-82, 163-185; workspace/mod.rs:77-86, 143-165). The same
values are copied into `Document` (documents.rs:57-86, built twice by `of` and `read`), and
`Deleted<T>` (lib.rs:99-116) carries the mark "as well" — its own doc says the entity carries it
too. STORAGE.md:453 says "The mark is the storage's … not a field of the kind's", which the code
contradicts.

**What is wrong.** Bookkeeping of the store is a responsibility of every domain type; every new
store concern fans out over all kinds and plugins (history above).

**Proposal.** One type for the store's record, `caelumora_domain::store::Record` (name to be
agreed; `revision`, `removal: Option<Removal>`, `purging`), owned by the store:

- *Step A (cheap):* each kind holds `#[serde(flatten)] record: Record`; `Stored` loses six methods
  for `fn record(&self) -> &Record; fn record_mut(&mut self) -> &mut Record`. Store format
  unchanged (flatten keeps the keys). Adding a concern later touches `Record` only.
- *Step B (cleaner, optional):* the record leaves the entity: the store hands out `Stored<T> {
  record, entity }` (≈ today's `Deleted<T>` and `Document`), writers pass back the record they
  read. `Deleted<T>` disappears; the entity type knows nothing of revisions. Costs every `get`
  /`update` call site and the `Writing::change` loop; best decided with the lifecycle reviewer.

Also fold family 2 into defaults: `unique_name` from `Scoped` (e.g. a `Stored::Name` assoc or a
blanket helper), `address` from `Within` + an `fn within_id()` so `NoEntity` kinds write nothing.

**Replaces.** 6 trait methods × 15 kinds (~360 lines), the two copies in `Document::of/read`, the
duplicated mark in `Deleted<T>`. **Cost.** A: one mechanical change, no data break. B: large API
change. **Conflicts.** None recorded; 492 named `Revision` but did not weigh where it lives.

### F2 — Name, description and access list are changed by copies per kind (high confidence)

**Where.** Family 3–6: identical `update_name/update_description/update_access/share/unshare/
process_global_event/reload` in `ProjectController` and `WorkspaceController`, a third access
setter in `ArtifactManager` (manager.rs:454); per-kind `NameChanged`, `DescriptionChanged`,
`AccessChanged` variants in 8/4/3 update enums; `Writing::change_access` (document.rs) needs the
caller to pass its kind's `AccessChanged`.

**What is wrong.** A name in a scope, a description and an access list are generic concepts
(`ScopedName`, `Description`, `SecurityAttributes` with `SecuredMut`), but changing them is
written per kind. Every new shared kind (a team, a workspace in a project, a skill catalogue)
copies 7 methods.

**Proposal.** Make the attribute changes generic in `LiveDocument`/`Writing`: `rename`,
`describe`, `set_access`, `share`, `unshare`, and `process_global_event` (reload as stored), over
small traits the domain already almost has (`Scoped`/`SecuredMut` + a `Described`). The events
carry them as generic changes — e.g. `EntityChange::Renamed(String)`,
`EntityChange::AccessChanged` — so each kind's `Update` keeps only what is its own
(`ClassificationChanged`, `MembersChanged`, `Lifted`, `VersionPublished`). The controllers keep
kind-specific checks as a hook (workspace: classification against storage; project: `lift`,
members).

**Replaces.** 2 × 7 controller methods, the artifact setter, 15 generic enum variants, 7
`store_error` copies if the kind errors take a generic `NotFound` (or `StoreError::NotFound`
already carries kind and id). **Cost.** Event wire format and web UI reading of
`…UpdateEvent::NameChanged` change (data break allowed). **Conflicts.** Continues 358 (which
expected `process_global_event` to become generic) and 499 (which unified `change_access` but left
the callers); the event shape is the lifecycle/events reviewer's to confirm.

### F3 — `StateStore` is a family of per-state methods, each backend re-implements each state's anatomy (medium confidence)

**Where.** lib.rs:472-525; memory.rs:173-196, 379-479; json/states.rs:236-360; Postgres
`states.rs`. Which fields are "kept apart" — `ChannelState::history`;
`AgentChannelState::{transcript, prompts, offered_tools, frames}` — is spelled out in each
backend, with the write order (given → transcript → document; history → document).
Inconsistent: `get_channel_state` answers `NotFound` (memory.rs:421-425, json/states.rs:301-308),
the other two answer the default.

**Proposal.** A `State` trait (`Journaled` + `type Key` + a declaration of its parts:
chains with their head type, digest-kept maps, an optional index flag such as "work under way"),
and `StateStore::{get,put,delete}<S: State>(key)`. A backend then writes "a document + its chain
parts + its kept parts, parts first" once, generically; a new part (as 383, 426, 602 added) or a
new state kind does not touch three backends. The read sides (`HistoryStore`, transcript reads)
stay specialised.

**Replaces.** 6 get/put methods × 3 backends and the per-state split helpers. **Cost.** Medium;
Postgres keeps state-specific tables (`agent_channel_state.has_work_under_way`), which the part
declaration must allow. **Conflicts.** Issue 65 (rejected 2026-10-13) refused a generic layer for
*component* state as provision for what had not come; here there are three state kinds × three
backends today, and 383/426/602 each had to edit every backend. Say so when proposing.

### F4 — `TranscriptStore` mixes the transcript with the digest-kept values (medium confidence)

**Where.** transcript.rs:66-127: `prompts`, `offered_tools`, `frame` (three getters of
`Kept<V>`), `context` and `named_by` (compositions), beside `path`, `message`, `in_transcript`.

**Proposal.** One generic read of kept values, `kept::<V: KeptKind>(agent, channel, digests)`
(or a `GivenStore`), where `KeptKind` names prompt texts, tool sets and frames; `context` and
`named_by` move to the domain/`ContextResolver` that composes them. With F3, the write side is the
"kept part" of a state.

**Replaces.** 3 methods × 3 backends, `KeptGiven`'s triplication. **Cost.** Small.

### F5 — Twelve ways to say where something is (medium confidence on the proposal)

**Map of addressing schemes**

| # | Scheme | Where | Says |
|---|---|---|---|
| 1 | typed id (`define_id!`, a UUID) | every kind | identity; a group shares its holder's UUID (`GroupId::of_session`, group.rs:44-57), so a bare UUID names no kind |
| 2 | `Address<T>` = `(Within::Id, Id)` | events, `LiveDocument`, artifacts | containment of a channel in a session |
| 3 | event `(kind, within: Option<String>, id: String)` | event.rs:38, 92 | #2 as strings |
| 4 | `procedure::Key` | procedure/mod.rs:56 | containment path Session › Channel › Thread, Participant(S, Actor), Project apart — for locks |
| 5 | `Scope` (+ `Scope::key`) | name space / holder | where a name is found and what something goes with |
| 6 | `ScopedName` (+ `key`) | uniqueness, `find_by_name` | name in a scope |
| 7 | state keys `ChannelId`, `(AgentId, ChannelId)`, `(UserId, ChannelId)` | 23 methods of the three state stores | containment of states, session lost (issue 556) |
| 8 | content keys `attachments/<channel>/<id>`, `artifacts/<project>/<artifact>/<content>` | strings; `HomeContent` parses them back by "spaces" | containment, stringly |
| 9 | shell scope `String` + `CommandKey (WorkspaceId, String, String)` | reaper.rs:46-54, commands.rs:171 | a channel, stringified, parsed back |
| 10 | `StorePlaces::directory_of(&Scope)` | places.rs | host path of a holder |
| 11 | `WorkspacePath` | api/terminal.rs | path inside a workspace |
| 12 | `Cursor`/`Position` | query, chain | position in a list / chain |

#2, #3, #4, #7, #8, #9 and #10 all encode the same **containment tree** (session › channel ›
thread/participant/state/attachment; project › artifact › version), each in its own type and
mostly losing the upper levels. #5/#6 are a different relation (**name space**), which for
session/channel coincides with containment (`ChannelScope { session_id, channel_id }` ≡
`Address<Channel>` ≡ `Key::Channel`).

**Proposal.** One typed **containment address** (call it `Locator` or keep `Address`): a path of
`(kind, id)` segments from the top, with the composed parts below an entity that are no entities
(thread, participant, an actor's state, an attachment, a version). It replaces #2, #3, #4 (a lock
key is a locator; `Key::parent` is its prefix), #7 (state keys become `Locator`s, the session
included), #8 (a `ContentKey { space, locator, id }` rendered to a string by the storage), #9 (a
shell's scope is a channel locator) and the argument of #10. `Scope` stays the name space, but its
`SessionScope`/`ChannelScope` variants hold a locator, so the coincidence is visible in the type.

What it does **not** solve, and should not: placement that changes (a lifted project, a session
moved into a project, an agent in a user's scope) is a value of the document, not of the address;
references held by id (`ActorId::Agent`, `personality_id`) still carry no locator. Only stable
composition (fixed for the entity's life) goes into the locator — exactly the cases where `home`
searches today (`sessions/*/channels/<id>`).

**Relation to issue 556.** This is option B (pass the address down) typed and unified, with
option C restricted to stable containment. 554 rejected B for its cost (21 state-store methods);
with F3 the state store has 3 generic methods, so the cost drops. Issue 335 rejected a
`ChannelAddress` *as the channel's `Stored::Id`* — the proposal keeps ids opaque and passes the
locator beside them. **Cost.** All callers of the state/history/transcript stores (most hold the
session already, per 556), content key construction (2 owners), `DocumentStorage` for kinds with
`Within`. **Confidence.** Medium: the unification of #2/#4/#7/#8/#9 is clear; whether
`DocumentStorage` should take locators too depends on whether `home` is to stop searching.

### F6 — Workspace storage and content storage: two byte stores, two path types, one misleading name (medium confidence)

**Where.** `TerminalProvider`/`Terminal` (terminal/mod.rs:48-99, api/terminal.rs:165-195) vs
`ContentStorage` (content/mod.rs:35-57). Both have a size limit, `destination()`, write whole or
nothing (`content/local.rs` calls `terminal::write_whole`), refuse `..`; `ContentStorage` keys are
`&str` validated per backend (content/local.rs:62-67), while workspaces have the validated
`WorkspacePath`. A workspace's place is a prefix in its storage (`create`/`remove`), content of one
thing a prefix too (`remove_under`).

**Proposal.** (a) One validated path type for both (`WorkspacePath` generalised, e.g.
`StoragePath`), so no backend validates keys again; the content key of F5 renders to it. (b) One
`destination()` concept (a trait or a shared field type) for "a storage bounds what may be put
into it", asked by the same confidentiality call. (c) Rename to what the docs already say:
`TerminalProvider` → `WorkspaceStorage`, `Terminal` → `WorkspaceFiles` (or `FileTree`),
`TerminalReader` → `WorkspaceFilesReader`; the shell keeps its name.

**Rejected part.** Merging both into one store: an object store (issue 272) has no directories,
`move` or shell; a workspace's storage may be a container (Open Terminal). Two services stay.

### F7 — "What lies behind an entity" has four registration routes (medium confidence; overlaps lifecycle)

**Where.** Family 10. `KeepsBehind` is implemented for `Agent` and `Channel` only (behind.rs:16-20);
`ScopeMember::remove_behind` for scoped kinds; the kernel's own state of an agent/channel is
removed by direct `StateStore::delete_*` calls; workspace places and artifact content by closures
passed to `purge_behind`.

**Proposal.** One per-kind registry of removers (`Behind<T>`: kernel state, plugin data, a
workspace place, content prefixes, session locks), used by `purge_behind` alone; plugins and the
kernel register alike. **Replaces.** `KeptBehind`+`KeepsBehind`, `ScopeMember::remove_behind`,
the ad-hoc closures. **Cost.** Medium; ordering (kernel state before plugin data, behind.rs:2)
must be expressible.

### F8 — `PersistenceBackend` carries session locks and host places (low–medium confidence)

**Where.** lib.rs:305-315, kept by `Persistence` (lib.rs:334-337, 401-412). Added by 554 and 577
because the `home` backend happens to provide them.

**What is wrong.** "Where the stores keep what they keep" **and also** "which process runs a
session" **and also** "where on the host a scope's files are". `Persistence::places` must even
caveat that the states may lie elsewhere.

**Proposal.** Register both as backends of their own services (the `Backends` pattern used for
`TerminalProvider` and `ContentStorage`), configured with the store they belong to, or keep them on
the backend but out of `Persistence`. **Cost.** Small. **Justification considered:** a lock
provider is naturally tied to the store it guards; that argues for the same backend crate, not the
same trait.

### F9 — Name collisions (high confidence, cheap)

`Stored` (trait) vs `chain::Stored<E>`; three `Kept`s; "storage" for three concepts; "place" for
six; "scope" for `Scope` and a shell's string; `Terminal` for a file tree. Proposals:
`chain::Stored` → `ChainChanges`/`StoredChain`; `terminal::Kept` → `CommandRecord`; F6 renames;
the shell's scope typed as the channel locator (F5); reserve "place" for one concept (the
confidentiality `Place` is the most precise) and call the workspace's directory its "root".

### F10 — Managers repeat the create/compensate/find-or-create shape (low–medium confidence)

**Where.** Family 7, `store_error` × 7. Each manager validates an owner user, creates through
`Lifecycle`, does a second step (group / place), discards on failure, and wraps `found_or_made`.

**Proposal.** A `Lifecycle::create_with(ctx, doc, second_step)` that compensates by `discard`, and
generic not-found mapping (the kind errors embed `StoreError`, whose `NotFound` already names kind
and id). Keep the per-kind validation. **Cost.** Small.

### F11 — Project vs workspace vs session scope (task a; low confidence on change)

**Analysis.** The abstract concept "a place where results live, with an owner and a classification"
is a **holder**: owner + access list (+ classification) + contents + lifecycle (contents go with
it). It varies by what the contents are: entities (`Scope`: session, channel, project, user,
group), a mutable file tree (workspace), immutable versions (artifact), messages (channel history).
Project and workspace are **two concepts**: one holds entities by name, the other bytes by path;
merging them would make a project choose a storage, which 467 rejected for good reasons. What they
share is the header and the attribute operations (F2), which should be generic.

The generalisation that is missing is **workspaces in a project's scope** (PROJECTS.md "Not done
yet"): with `Scope::admits` for project scopes and F2 in place, a project can hold workspaces,
skills and personalities without a new mechanism — the direction 467 itself names.

**Session's own project.** A justified specialisation under 467's decisions ("every session has a
project", "nothing moves"), but it costs: `Project::OWN`, `own_name`, `is_own`, three validation
arms (project.rs:196-213), `make_own`/`discard_own`/`purge_own`/`load_own`
(project/manager.rs:194-241), `Lift`, `move_to`'s new-own branch. Its root cause is in addressing:
artifact content keys include the project (`artifacts/<project>/…`, chosen so that `home` puts
content in the project's directory). With an artifact-keyed content locator (F5), an artifact could
change scope by a document write, and `Session::project: Option<ProjectId>` with artifacts in the
session's scope until a project exists would remove the own project. **Conflicts** with 467's
decisions ("Keeping is lifting", "no artifact is moved by itself"); to be raised as a question,
not a change.

### F12 — Reaper builds a participant's context by kind (low–medium; cross-area)

reaper.rs:178-205 matches `Participant::User` / `Participant::Agent` with different construction
(user controller vs agent + personality controller). "Users and agents alike": the
`ControllerManager` should offer one `security_context_of(participant, session, channel)`;
the same construction likely exists where channels build contexts.

## Rejected ideas / justified specialisations

- **One generic store for entities and states.** Rejected: entities have owners, access lists,
  names, revisions, soft deletion and many writers; states have one writer, journaling and no
  checks (STORAGE.md "One writer per state"). Two concepts, rightly two stores.
- **`HistoryStore` as a generic document query.** Rejected: derived items, attendance and the
  reader predicate (`Recorded::seen_by` / `Filter::seen_by`) are a read model of their own; the
  reuse of `Filter`/`Query` for it is already the right generalisation.
- **Digest-kept values in `ContentStorage`.** Rejected: they are written in the state's
  transaction (Postgres), small, JSON; a content storage has no transaction with the states.
- **`EntityStores` as a type map.** Considered; the typed fields are convenient and the plugin path
  (`KernelBuilder::entity_store`) covers the open set. Keep.
- **Query/Filter design.** Sound: declarative, by path, pushed down where a backend can, judged
  again by the store; no change proposed.
- **`CheckedStore` over untyped `DocumentStorage`.** The right seam (446–449); a backend never asks
  a policy.
- **`LiveDocument` as the one controller shape.** Right; F2 extends it rather than replacing it.
- **Backends registration** for `PersistenceBackend`, `TerminalProvider`, `ContentStorage` is one
  uniform pattern; `workspaces.storage` and `content.storage` in the config are parallel by design.
- **`WorkspaceController` holding the terminal gate.** Its "and also" (use in a channel) is issue
  344's deliberate decision: the one writer of the workspace also decides its use. Keep; only the
  attribute half is duplicated.
- **Full merge of project and workspace** — see F11.
- **Composite ids carrying their place** (556 option D): rejected as 335 did; ids stay opaque, the
  locator travels beside them (F5).

## Open questions

1. F1 step B: should the entity carry its store record at all, or should the store hand out
   `Stored<T>`? It decides how `Writing::change` and every manager read-modify-write look.
2. `Lifecycle<T>` (create/delete/restore/purge + announce) and `LiveDocument<T>` (update +
   announce) are two halves of "a store that announces"; should they be one type? (lifecycle
   reviewer)
3. F5: should `DocumentStorage` take locators for kinds with `Within`, so `home` stops searching,
   or only the state stores and content keys?
4. F11: is the session's own project worth its special cases once content keys no longer carry the
   project? (Conflicts with 467.)
5. Groups share their holder's UUID (`GroupId::of_session` etc.): with any "address derived from an
   id" scheme a bare UUID is ambiguous across kinds. Keep, or give groups ids of their own?
6. F3 vs issue 65: does the maintainer see three state kinds × three backends as the "second
   instance" 65 waited for?
