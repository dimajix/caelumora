# 638 — Name, description and access list are changed by copies per kind

**Status:** done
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
- **2026-11-30** — Step 3 committed. Decided with the maintainer on its two open points, as step
  3b, implemented, not committed yet: every error type answers a `NotFound` of another kind it
  carries as `AgentError` did, `<that kind>_not_found`, naming what is missing - the REST mappings
  of workspaces, groups, projects and sessions, and the routes of skills and artifacts, which
  answered it as their own kind's or, for a session, as a server error; REST-SERVER.md says so.
  And `From<anyhow::Error> for SessionError` makes a store's error the session's through
  `From<StoreError>`, so that a session's `NotFound` carried through `anyhow` is its own.
- **2026-11-30** — Step 2 implemented, not committed yet: `EntityStore::change` reads an entity,
  has `change` make it anew and writes it on the revision it read, again where it was written
  meanwhile. `change` is given the entity by value and gives it back with an answer of its own, as
  `Writing::change` answers one: a closure that borrows it would not be `Send` (an `AsyncFnMut` is
  not general enough for `async_trait`). `GroupManager::update` and the artifacts' `set_access`,
  `describe` and `add_version` use it - the last reads the artifact once more than before, as it
  was handed one read already. Left as they are, with their reasons: `Writing::change`, which
  changes the live copy; `keep_participants`, which also makes or restores the group; and the
  memory, the notes and a user's profile, made with their first change by their kind's lifecycle,
  which the store does not know - the memory's and the notes' loops being copies of each other.
- **2026-11-30** — Steps 3b and 2 committed, and the findings of their review fixed in a commit
  of its own: an artifact's pruning of the entries naming a group that is gone (issue 347) has its
  one owner again, a private `ArtifactManager::change` around the store's; the doc comments of
  `From<StoreError>` and `From<ProjectError>` for `ApiError` say what they do now; tests hold a
  `NotFound` of another kind in the errors of projects, groups and artifacts, and that a change
  that fails writes nothing. Step 3b also changed the detail of `SessionError::Store` holding a
  refusal, now the refusal's own text where it was "permission denied". Left to the maintainer: a
  personality missing while a session is loaded answers 404 through a procedure of the session
  and 500 where it is passed on bare; `purge_behind` is a free function beside the method
  `EntityStore::change`; whether `EntityStore::change` should touch the entity, as
  `Writing::change` does.
- **2026-11-30** — Step 4 implemented, not committed yet: every shared controller reads its
  document anew as stored on a change announced about it, as workspaces and projects did -
  agents' and users' no longer apply the event. `SharedController` keeps one method for it,
  `reload`, for an announced change and for changes whose announcements were lost alike;
  `LiveDocument::take_over`, the free `take_over` and `UserController::process_global_event` are
  gone. It costs one read of the store per change, also for one of the instance's own changes
  coming back. Events still carry what changed, for whoever else reads them - a running session
  takes a participant's new name from it. Tests that announced a change without storing it now
  store it first, as every writer does; `testing::World::take_roles` stores, announces and waits
  for the user's controller.
  After its review: `impl Updatable for User` goes, which nothing applied any more -
  `SharedController::Document` is a `Stored` kind, and by default a controller follows every
  update of it -; the bounds `take_over` needed on `LiveDocument` go; `Follows::take` is
  `reload_changed`; EVENTS.md no longer says a change made elsewhere is made of its event, and
  STORAGE.md says which reader of an event still needs the revision it results in.
- **2026-11-30** — Step 4 committed. Decided with the maintainer, as step 3c, implemented, not
  committed yet: a `StoreError::NotFound` passed on bare in `anyhow` answers as one an error
  carries, `404 <kind>_not_found`, so that one failure - a personality missing as a session is
  loaded - answers alike whichever way it reaches the server. `ApiError::of_store`, left with one
  caller, folds into `From<StoreError>`.
- **2026-11-30** — Step 2b, decided with the maintainer on the two remaining points of step 2,
  implemented, not committed yet: `purge_behind` is a method beside `change`
  (`EntityStore::purge_behind`), and the store notes when an entity was changed as it writes it:
  `touch` moves from `Updatable` to `Stored`, which every kind keeping `updated_at` implements -
  groups, skills and artifacts too, which are not `Updatable` -, and `EntityStore::update` calls
  it, so that `Writing::change` and the managers no longer set it by hand.
  After the review of 3c and 2b: a store's error passed on bare is answered as a type the kernel
  knows (`answer_as!`), so that a refusal in it reads as one passed on by `?` does, and the REST
  handlers that turned a `StoreResult` into `anyhow` only to have its `NotFound` answer 500 pass it
  on by `?`; `SkillManager::update`, a retry loop of its own that step 2 missed, uses
  `EntityStore::change`; `EntityStore::update` says that it notes the change, and a test of the
  store holds it. Left to the maintainer: that what was changed when could be the store's own
  record (`StoreRecord`) rather than a field and a method of six kinds - nothing reads
  `updated_at` but one test.
- **2026-11-30** — Steps 3c and 2b committed. `updated_at` stays as it is, a field of the six kinds
  that keep it, noted by the store as it writes, though nothing but tests reads it today; neither
  moved into `StoreRecord` nor removed. Step 5 waits for 659, as planned.
- **2026-12-04** — 659 done; step 5 planned with the maintainer: what every kind that has it keeps
  alike - its access list, its name, its one description - is changed by one implementation and
  announced as a change of its own in `EntityChange`, the same for every kind, no longer as a
  variant of each kind's update event; a session's and a channel's purpose (`summary`, `briefing`,
  issue 245), another concept, stays theirs; the controllers keep their setters, symmetric to their
  getters, each a call of the one implementation. In three steps: 5a the access list, 5b the name,
  5c the description. Step 5a implemented, not committed yet: `SecurityAttributes::share` and
  `unshare` hold the rule of an entry widened or taken away, answering whether anything changed;
  `Writing::set_access`, `share` and `unshare` reach the document, read the groups newly named
  (`require_nameable`), change it and announce `EntityChange::AccessChanged` - in place of the
  copies of `ProjectController` and `WorkspaceController`, whose setters are each one call of them
  now, and of `Writing::change_access`. The variants `AccessChanged` of the workspaces', the
  projects' and the artifacts' update events are gone; the artifact announces the generic change.
  `EntityChange::changes_attributes` names a change of what an entity is - its kind's update, or
  the change of an access list -, which the follower of the shared controllers, the
  `UserController` and the reaper of processes now ask, so that a new list is followed as before.
  EVENTS.md and the web UI's type of a change name the new one; no reader of the web UI read the
  old variant. After its review, with the maintainer: `share` and `unshare` are of the list alone -
  the entry is the subject's own, so that `unshare` takes back what `share` gave, whatever else
  lets the subject reach the entity, which is the policy's to decide -, which their docs now say;
  `is_update` is `changes_attributes`, as "update" named the kind's own update besides; the names
  `update_access` of the controllers and `set_access` of `Writing` and the artifacts stay.
- **2026-12-04** — Step 5a committed. Step 5b implemented, not committed yet: a name is changed by
  one implementation. The domain's `Named` gives a kind its name in the scope it lies in -
  sessions, channels, agents, workspaces, projects, groups and skills, not a user, whose name its
  backend gives and the `UserManager` stores -, and `EntityChange::Renamed`, with the new name, is
  announced alike for every kind (`GlobalEvent::renamed`), in place of the variants `NameChanged`
  of eight update events. `Writing::rename` renames a controller's document - the store asking its
  owner's act and whether the name is taken - and the controllers' `update_name` are each one call
  of it; the managers of groups and skills rename by `Named` in their store's change, and say a
  team's or a skill's change by a private type of their own, since a rename is no update event of
  theirs any more. The agent, whose only update was its name, has no update event and is no
  `Updatable`: `LiveDocument` and `Writing` ask `Stored` alone, `Updatable` only where an update
  event is applied. The running session follows a participant's rename by `Renamed`, the web UI
  renames a session in its list by it, `changes_attributes` names it a change. EVENTS.md,
  STORAGE.md and the web UI's type of a change say so; tests hold the event, the scope kept, and a
  name that is none refused unchanged. After its review: a channel renamed has the web UI's session
  list fetch the session again, as before (`renamedTo`, with a test); `Writing::rename` answers
  nothing, as the access list's changes do; the doc comments that described a kind's update event
  stand again at its `impl Updatable`, and those of the renames say their own steps and errors;
  EVENTS.md names the rename's JSON; tests hold that a project, a team and a skill announce
  `Renamed`. A skill is `Updatable`, as the maintainer decided: what its update event says is
  made into its values by the skill itself (`Skill::apply`), as for the other kinds, and its
  manager only asks a classification before, stores and announces. That a name that is none is
  now refused (`Invalid`) before the store is asked whether the caller reaches the entity
  (`NotFound`) stays, as the maintainer decided: the answer tells nothing of the entity.
- **2026-12-05** — Step 5b committed. Step 5c implemented, not committed yet, and with it the
  issue done: a description is changed by one implementation. The domain's `Described` gives a
  kind its description - workspaces, projects, artifacts and skills; a skill, which cannot be
  without one, refuses none -, and `EntityChange::Described`, with what it now says, is announced
  alike for every kind (`GlobalEvent::described`), in place of the variants `DescriptionChanged`
  of four update events. `Writing::describe` describes a controller's document, and the
  `update_description` of projects and workspaces are each one call of it; the managers of
  artifacts and skills describe by `Described` in their store's change. Personalities and
  templates have a description too, which nothing changes, and are no `Described`. A session's
  and a channel's summary and briefing stay theirs (issue 245); that they are named a description
  nonetheless is issue [674](674-a-sessions-purpose-is-named-its-description.md). As decided with
  the maintainer: `ProjectController::update`, whose last caller was the description, is gone,
  and with it its asking whether the caller reaches the project, which the store asks as it
  writes; `WorkspaceController::update`, left with the classification alone, is
  `update_classification`. EVENTS.md, STORAGE.md, PERMISSION-CHECKS.md and the web UI's type of a
  change say so; tests hold the event, an empty description taking it away, one that does not fit
  refused unchanged, and a skill left with its own. After its review: the security suite holds
  that a description, as a name, is refused as not found to who does not reach the project or the
  workspace - its owner no longer cleared included -, denied to a reader, asks `UpdateProject` or
  `UpdateWorkspace` alone and is heard by who reads it; the doc comments of `Writing`, of the
  renames and descriptions of projects and workspaces, of `Description` and of the artifact's
  update event say what they now do. As decided with the maintainer, beside the change: an
  artifact described is logged, as every other change is; PERMISSION-CHECKS.md names all the
  errors of a workspace changed - `Invalid`, `NameTaken`, `StorageGone` were missing.
