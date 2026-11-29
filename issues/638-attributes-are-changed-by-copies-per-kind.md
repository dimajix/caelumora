# 638 — Name, description and access list are changed by copies per kind

**Status:** open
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
