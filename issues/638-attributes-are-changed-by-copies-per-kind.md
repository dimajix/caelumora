# 638 — Name, description and access list are changed by copies per kind

**Status:** in progress
**Type:** refactoring
**Priority:** medium
**Area:** Persistence
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** What every named, owned and shared entity has - a name in a scope, a description, an access list - is changed by methods and update variants written again for each kind, the registry of shared controllers is copied five times and the revision retry four times.

## The problem

- `ProjectController` and `WorkspaceController` share `update_name`, `update_description`,
  `update_access`, `share`, `process_global_event` line for line (`controller/project.rs`,
  `controller/workspace.rs`); `ArtifactManager` has a third access setter
  (`caelumora-artifacts/src/manager.rs:454`). About 20 one-line `update_x` wrappers stand on the
  controllers of sessions, channels, agents, workspaces and projects.
- `NameChanged` stands in 8 update enums, `DescriptionChanged` in 4, `AccessChanged` in 3.
- Seven copies of `store_error` map `StoreError::NotFound` to a kind's `NotFound(id)`.
- The get-or-load of shared controllers is copied five times (`controller/manager.rs:135-270`),
  with two four-way copies in its `Follower`.
- The revision retry stands in `Writing::change`, `UserController::change`, `GroupManager::update`
  and `keep_participants`.
- How a change made elsewhere is taken over differs per kind: agents and users from the event,
  workspaces and projects by reloading, personalities on every get (documented, issue 406).

Issues [358](358-controllers-apply-their-events-each-on-its-own.md) and
[499](499-two-controllers-write-the-same-change-of-an-access-list.md) unified part of it and
expected the rest.

## Why it matters

Every new shared kind - a workspace in a project, a team, a catalogue of skills - copies the same
seven methods again.

## Considerations

- Generic attribute changes on `LiveDocument`/`Writing` - rename, describe, set access, share,
  unshare, take over a change made elsewhere - over the traits the domain almost has (`Scoped`,
  `SecuredMut`, a `Described`). The events carry them as generic changes; each kind's update enum
  keeps what is its own (classification, members, lift, version). Kind-specific checks stay as a
  hook (a workspace's classification against its storage, a project's lift).
- One registry of shared controllers (`Registry<K, C: Live>`), one generic retry beside
  `Writing::change`, one generic not-found (`StoreError::NotFound` names kind and id already).
- One rule for changes made elsewhere: reload as stored on any change about it - one store read
  per foreign change, two code paths fewer, and no update event needs to carry its result.
- The event wire format and the web UI's reading of `…UpdateEvent::NameChanged` change; stored
  data may break.

## Done when

- Name, description and access list are changed by one generic implementation; the per-kind
  setters, update variants, `store_error` copies, registry copies and retry loops are gone.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T1.2).
- **2026-11-30** — Planned with the maintainer in five steps: one live registry and follower; one
  retry for a change read, made and written through the store; not-found without the copies of
  `store_error`, each kind keeping its own `NotFound` (323, CODING-GUIDELINES); one rule for
  changes made elsewhere; the generic changes of name, description and access list, whose wire
  format is decided with that step. 659 needs the first alone; when the others come is to be
  decided. Step 1 implemented, not committed yet: the objects of one kind this instance holds live
  and shares are kept in one `LiveRegistry` - named so, not `ControllerRegistry`, since a
  `LivePersonality` is no controller -, and the controllers of agents, users, workspaces and
  projects follow the changes made elsewhere by one trait, `SharedController` - not `Followed`, a
  name an enum of the procedures has -, which the follower (`controller::follower`) asks of every
  registry in turn; what kind and id are is the document's (`type Document`), and a change is
  followed by default where it is an update of it. A personality, read anew whenever it is asked
  for, is read with its registry held (`LiveRegistry::read_anew`), as before.
- **2026-11-30** — Step 1 committed. Steps 2 and 3 swapped with the maintainer: the generic retry
  answers what the store fails with through `From<StoreError>`, which has to make a kind's
  `NotFound` first. Step 3 implemented, not committed yet: `StoreError::not_found::<T>()` tells the
  id of a kind's entity that is not there, and each kind's error - of agents, groups, projects,
  workspaces, sessions, skills and artifacts - makes its `NotFound` of it in `From<StoreError>`,
  in place of the seven copies of `store_error` and their 40 calls. That checks the kind: a
  `NotFound` of another kind stays the store's, where `store_error` made any one the caller's own.
  Where that mattered, the owner now says what it means - `ScopeHolders::restore` answers the
  `NotFound` of what it restores when the holder of its scope went, not the holder's, as
  CODING-GUIDELINES asks of a restoring.
  After its review, a session's template is read the same way (`TemplateNotFound`), and the rule
  stands in CODING-GUIDELINES, *A module's manager*. Left to the maintainer: `From<anyhow::Error>
  for SessionError` makes a session's own `NotFound` carried through `anyhow` the store's, which
  REST answers 500 where `?` now answers 404; and the REST mappings and the plugins' routes answer
  a `NotFound` of another kind as their own kind's, `AgentError` as the store's, `SessionError` as
  a server error.
