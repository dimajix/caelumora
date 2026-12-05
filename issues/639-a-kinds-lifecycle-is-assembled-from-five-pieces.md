# 639 — A kind's lifecycle is assembled by hand from five pieces at every manager and procedure

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** What happens when an entity is made, deleted, restored or purged is spread over `Lifecycle`, `ScopeHolders`, two names for what lies behind it and the group of its participants ordered by hand at 61 call sites, so that five managers look alike, the cascade of a scope's holder is written three times for each verb, and the `SessionManager` is a register, a guard and two lifecycles at once.

## The problem

- `Lifecycle` (`caelumora-kernel/src/lifecycle.rs:18`) stores and announces; `ScopeHolders`
  (`scoped.rs:368`) guards the holder before and after a write; `ScopeMember::remove_behind`
  (`scoped.rs:131`) and `KeptBehind` (`behind.rs:26`) remove what lies behind - one concept, two
  names; the companion group (`keep_participants`, `delete_participants`, ...) is ordered by hand
  at 61 call sites outside `group/`. Hence `ProjectManager::make_own/discard_own/purge_own`,
  `SessionManager::purge_channel`, `record_discarding_group`, and the near-identical lifecycles of
  `AgentManager`, `WorkspaceManager`, `SkillManager`, `ArtifactManager` and teams.
- The cascade of a scope's holder - mark, record the undo, delete what lies in the scope, check
  `ScopeNotEmpty`, delete the groups - is written for sessions, channels and projects, three times
  each for delete, restore and purge (`procedure/session.rs:649, 738, 909`, `procedure/channel.rs`,
  `procedure/project.rs:54, 139, 388`).
- `SessionManager` (`session/manager.rs:35`) is the register of running sessions, the
  cross-process holds, the lifecycles of sessions and channels and `purge_channel`.
- Rollbacks are written by hand beside `Compensation` (`GroupManager::delete_participants`,
  `take_into_channel`'s `taken_back`, `make_from_template`, `WorkspaceManager::create`).

Issue [607](607-an-agent-s-notes-are-built-into-the-kernel.md) had to add a `KeepsBehind` impl and
a `SessionManager` field for the notes of a channel.

## Why it matters

Every new kind that lies in a scope, and every plugin that keeps something behind an entity,
assembles the pieces again, in the right order, by hand.

## Decided

With the maintainer on 2026-11-29 (answer 10 of the architecture review): the session's own
project stays, as issue [467](467-projects-hold-what-outlasts-a-session.md) decided; its lifecycle
becomes the session's companion, as the group of its participants is.

With the maintainer on 2026-12-05, as the plan was put before him:

- **What lies in a holder is the domain's to say, in one place.** A `Holder` - a session, a
  channel, a project - holds a scope (`holds`); what of a kind lies in a holder is the kind's
  condition (`LiesIn<H>::lying_in`): by its scope for every kind that has one, a session in a
  project by `Filter::in_project`, since where a session lies can change and stays a value of its
  document. What lies in a holder that is a holder itself - a session's own project, a project's
  sessions - lies in it with what lies in that one. Today the kernel writes these conditions
  itself, at four places (`held_by` and `lying_in` in `procedure/session.rs`, `in_project` in
  `procedure/project.rs`, `GroupManager::lying_in`, the list of channels in
  `procedure::session::remove_behind`). The containment as one address (review T8) is left to
  [556](556-what-an-id-lies-in-is-found-by-searching.md).
- **How a kind goes with its holder is the kernel's**, by one of three relations: what lies in it
  (`ScopedEntities` - deleted and restored as far as the caller may, what is left refusing the
  holder's deletion, purged in the kernel's name: the members of scopes and a project's
  sessions), a companion (in the kernel's name, all or none: the groups of participants, a
  session's own project), and what lies behind it (`KeptBehind` - removed as it is purged or
  discarded: a session's channels, an agent's state, a workspace's place, the plugins' documents).
- **The cascade of a holder is written once, in the procedures** (`procedure::holder`), generic
  over the holder, asking the domain and the three relations; not on `Lifecycle`, as the review
  proposed (T7.4): there it would need the kernel - to delete the sessions of a project, to stop a
  running one -, `Compensation` and `ScopedEntities`, and close a cycle between the lifecycles of
  sessions and projects.
- **A manager stays the one owner of its kind's lifecycle, `Lifecycle<T>` its tool**, made
  complete: stored and announced, asked ahead, the holder of the scope guarded, what lies behind
  removed, the companions with it. The manager says only what its kind adds - making a document
  from its spec with the services of its kind, the rules of its kind on the verbs, its error type -
  and keeps its verbs (`delete`, `restore`, `purge`); making them generic is a simplification for
  later, not part of this. Where the verbs hold objects against each other - sessions, channels,
  projects - they are procedures, carried out by the `Lifecycle` the kind's manager holds. There is
  no lifecycles context, against the consideration below.
- **The register of running sessions becomes an object of its own**; the `SessionManager` keeps
  the lifecycles of sessions and their channels, as the `ProjectManager` keeps the projects'. This
  meets the aim of *Done when* - no object is a register and a lifecycle at once -, not its
  wording.
- **One `Lifecycle<Group>`**, owned by the `GroupManager`; the controllers and the companions are
  given it. The controllers' keeping the groups in step with the participants stays outside this
  issue.
- **One order for every companion**: made and restored before what it goes with, deleted at once
  after its mark - before what lies in its scope is gone through -, purged after what lies behind
  it; `Lifecycle` does it in one call for each verb, and the cascade does not see the companions.
  Today the groups are deleted after the cascade and a session's own project is made and restored
  after the session, a shared project before its group. What changes: a refused deletion
  (`ScopeNotEmpty`) announces the groups deleted and restored, as it announces their holder; under
  the `OwnershipPolicy` no right changes - what lies in the scope is deleted in the caller's name,
  and `Delete` is the owner's, not granted by a group -, and who is told of a deletion is admitted
  by the groups deleted with it (`HearDeleted`). The order is written into SECURITY.md, for a
  policy that grants deleting by a group.
- **`Lifecycle` asks ahead itself** where its kind has a companion, which goes first: `Create` as
  it makes, `ReadDeleted` and `Restore` as it restores; the store asks again. It offers what it
  asks of a new document (`require_creatable` - `Create`, and the holder of its scope) to the
  managers, which ask it before anything else is read (issue 312).
- **The `KernelBuilder` makes every `Lifecycle`**, the kernel's and the plugins' alike, asked by
  the kernel's policy and announced on its bus: `lifecycle(store, behind)`, and
  `scoped_lifecycle(store, behind)` for a kind that lies in scopes, guarded by their holders and
  going with them; `scope_holders()` and `scope_member` go. What a plugin keeps behind a kind of
  the kernel's stays a registration of its own (`keeps_behind`): two relations - a kind going with
  its holders, a hook at another's kind -, and a hook reaches only a kind whose `Lifecycle` is made
  after the plugins registered, which `KeepsBehind` marks. One registration, as considered below,
  would need the hooks bound late, for nothing that needs it. What lies behind an entity is
  removed by whoever keeps it - an artifact's content by the storages that keep it, not by the
  `ArtifactManager`, whose `Lifecycle` would otherwise hold it.
- **What lies behind answers in the store's type**: every hook answers `StoreResult`, a failure to
  remove what lies behind - a storage gone or failing - as `StoreError::Backend`, as purging with
  the holder answers it today. A workspace or an artifact purged alone so answers 500
  (`internal_error`) instead of 503 (`storage_unavailable`), as it does purged with its holder; no
  client tells the two apart, and neither is shown to users. A variant of `StoreError` for what is
  unreachable would answer 503 on both ways, for every store - once a client needs it. What a
  workspace or an artifact answers as it is read or written stays as it is.
- **What `Lifecycle` answers for, and what not.** Its companions wholly - made, deleted, restored
  and purged with what they go with -; of what is kept behind a document, the removing alone,
  since whoever keeps it makes it as it needs it (a channel's state as it runs, the memory as it is
  first written); of what lies in a holder's scopes, nothing - those are documents of their own
  kinds and owners, which go as far as the caller may, by the cascade. A workspace's place is made
  by the `WorkspaceManager` and removed by its keeper: a counterpart of `remove_behind` would have
  that one user, and the storage chosen and a failure taken back are the maker's.
- **Where `Lifecycle` ends and a procedure begins.** What goes with a document unconditionally, in
  the kernel's name, is its `Lifecycle`'s; what depends on the caller's rights to other objects,
  has to hold objects against other such changes, or touches what runs is a procedure's - the
  cascade among it. The guard of the holder of a scope is the one check of another object in
  `Lifecycle`: it locks nothing, asks before and after, and every kind with a scope needs it, also
  where no procedure makes it. ARCHITECTURE.md is to say so (step 7).
- **`Lifecycle` uses `Compensation` in its implementation, not in its interface**: each `create`,
  `delete` and `restore` is whole or nothing by itself, its companions with it, by
  `all_or_nothing`, and a procedure records the counterpart of each step as it records a
  controller's. A log in the interface would leave a step half done wherever a caller lets its
  failure pass - what lies in a scope and does not come back, a session of a project that is not
  deleted - unless every such caller wraps it, and it would make `Lifecycle` the one building block
  that records its own undo. `Compensation` and `all_or_nothing` move out of `procedure` into a
  module of the kernel's own, a tool of every change of several steps (step 4).

## Considerations

- `Lifecycle<T>` holds the kind's behind-hooks (the owner's and the plugins' alike), the holder
  guard for scoped kinds, and an optional companion; `create`, `delete`, `restore` and `purge` do
  everything. `KernelBuilder` gets one registration instead of `scope_member` and `keeps_behind`.
- A `ScopeHolder` trait on sessions, channels and projects; the cascade with its compensation once,
  parameterised by what differs per holder.
- `SessionManager` keeps the register of running sessions and their run-lifetime holds; the
  lifecycles move to a lifecycles context (with
  [636](636-a-procedure-is-defined-as-a-lifecycle-change.md)).
- Rollbacks by `all_or_nothing`.
- Issue [461](461-scope-members-repeat-their-loops.md) rejected a generic member calling the
  managers' operations; this goes the other way, the managers' operations become the generic's.
  593 R3c made `Lifecycle` the one place; this completes it.

## Plan

Planned with the maintainer on 2026-12-05 (*Decided*). This section is the working plan: it is
kept as the steps are done - their state below -, so that the work can be taken up from it and
*Decided* alone. Each step is reviewed and committed on its own, on the branch
`issue-639-lifecycle`, and names the behaviour it changes, held by its tests.

### State of the steps

- [x] Prototype in `work/` (before step 3)
- [x] 1. What lies behind an entity is one concept
- [x] 2. Discarding and taking back are one purge with what lies behind (with step 1)
- [x] 3. The guard of the holder in `Lifecycle`
- [x] 4. The companions, and asking ahead, in `Lifecycle`
- [x] 5. What lies in a holder is the domain's to say
- [x] 6. The cascade of a holder once
- [x] 7. The register of running sessions apart; the documents

### Where the pieces are, as planned

- `Lifecycle` - `caelumora-kernel/src/lifecycle.rs`: `create`, `delete`, `restore` (crate),
  `discard` (crate, purges the document alone), `purge(ctx, id, remove_behind)` with a closure,
  `purge_for_good`.
- `caelumora-kernel/src/scoped.rs`: `ScopeMember` (`lifecycle`, `remove_behind`), `ScopedKind`
  with the three loops, `ScopedEntities`, `Unowned`, `ScopeHolders` (`require`, `keep_made`,
  `restore`), `ScopeNotEmpty`, `found_or_made`.
- `caelumora-kernel/src/behind.rs`: `KeepsBehind` (Agent, Channel), `KeptBehind<T>` with
  `remove_behind(id)`.
- Members of scopes: `AgentManager` (state store, plugins' `KeptBehind<Agent>`),
  `WorkspaceManager` (`remove_place`), `SkillManager`, `ArtifactManager` (`remove_content`);
  personalities, session templates and component bundles by `Unowned`, listed in
  `KernelBuilder::build`.
- Plugins: `caelumora-skills` and `caelumora-artifacts` take `scope_holders()` and call
  `scope_member`; `caelumora-memory` and `caelumora-notes` call `keeps_behind` (`Agent`, and
  `Channel` for the notes).
- The groups of participants: `GroupManager::{keep, discard, purge, delete,
  restore}_participants`, `group::keep_participants`, `procedure::session::record_discarding_group`;
  a `Lifecycle<Group>` each in `GroupManager` and the controllers of sessions, channels and
  projects, which keep the groups in step with the participants (14 of the 42 lines).
- The own project: `ProjectManager::{make_own, discard_own, purge_own, load_own, lifecycle}`.
- The cascades: `procedure/session.rs` (`delete`, `to_delete`, `restore`, `to_restore`, `purge`,
  `remove_behind`, `held_by`, `lying_in`), `procedure/channel.rs` (`Delete`, `mark_deleted`,
  `Restore`, `to_restore`, and `Create`'s undo, which deletes the channel's state by hand),
  `procedure/project.rs` (`Delete`, `Restore`, `Purge`, `delete_sessions`, `remove_behind`,
  `in_project`, which `Filter::in_project` already is).
- `SessionManager` - `session/manager.rs`: the register (`start`, `find`, `stop_running`,
  `running`, `running_ids`, `holds`, `kernel`), and `session_lifecycle`, `channel_lifecycle`,
  `purge_channel`, `groups`, `kept_behind`.
- Undone by hand beside `Compensation`: `WorkspaceManager::create` (its place),
  `make_from_template` (a workspace made for it), `take_into_channel` (`taken_back`),
  `GroupManager::{delete, restore}_participants`.

### Interfaces

What lies behind, and what goes with an entity (`caelumora-kernel`):

```rust
/// What a keeper keeps behind the entities of kind `T`: removed as one is purged or discarded.
#[async_trait]
pub trait KeptBehind<T: Stored>: Send + Sync {
    /// Removes what it keeps behind `entity`, whose purge is begun or which is discarded;
    /// nothing to remove is no error.
    ///
    /// # Errors
    /// Whatever its store reports; `StoreError::Backend` for what else it keeps.
    async fn remove_behind(&self, entity: &T) -> StoreResult<()>;
}

/// What goes and comes back with an entity, in the kernel's name, all or none: the groups of
/// participants lying in its scope, a session's own project.
#[async_trait]
pub(crate) trait Companion<T: Stored>: Send + Sync {
    /// Makes the companion of `entity`, before it is stored.
    async fn make(&self, entity: &T) -> StoreResult<()>;
    /// Marks the companion of `entity` deleted with `removal`, at once after it is marked.
    async fn delete(&self, entity: &T, removal: &Removal) -> StoreResult<()>;
    /// Restores the companion of `entity` that carries `removal`, before its mark goes.
    async fn restore(&self, entity: &T, removal: &Removal) -> StoreResult<()>;
    /// Removes the companion of `entity` for good, after what lies behind it.
    async fn purge(&self, entity: &T) -> StoreResult<()>;
    /// The scopes it holds for `entity`, whose content goes with `entity` - a session's own
    /// project's -; none by default.
    async fn holds(&self, entity: &T) -> StoreResult<Vec<Scope>>;
}
```

`Lifecycle<T>`, the manager's tool, made by the builder:

```rust
impl<T: Stored> Lifecycle<T> {
    /// The lifecycle of the documents in `store`, asked by `policy`, announced through `events`.
    pub(crate) fn new(store: &Arc<dyn EntityStore<T>>, events: Arc<dyn EventPublisher>,
        policy: Arc<dyn AccessPolicy>) -> Self;
    /// The same, removing what `behind` keeps as a document is purged or discarded.
    pub(crate) fn keeping_behind(self, behind: Vec<Arc<dyn KeptBehind<T>>>) -> Self;
    /// The same, made, deleted, restored and purged with `companion`.
    pub(crate) fn with_companion(self, companion: Arc<dyn Companion<T>>) -> Self;
    /// The store of the kind, for what is read and changed apart from its lifecycle.
    pub fn store(&self) -> &dyn EntityStore<T>;
    /// Requires that `ctx` may make `document`: `Create`, and the holder of its scope there, as
    /// `create` asks again - for a manager that asks before anything else is read (issue 312).
    pub async fn require_creatable(&self, ctx: &SecurityContext, document: &T)
        -> StoreResult<()>;
    /// Stores `document` with its companions, kept only while the holder of its scope is there.
    pub async fn create(&self, ctx: &SecurityContext, document: &mut T) -> StoreResult<()>;
    /// Marks `document` and its companions deleted; `false` if there was nothing to mark.
    pub async fn delete(&self, ctx: &SecurityContext, document: &T, removal: &Removal)
        -> StoreResult<bool>;
    /// Takes the mark of `id` and of its companions away, kept only while its holder is there.
    pub async fn restore(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<T>;
    /// Takes back what was made a moment ago, with its companions and what lies behind it.
    pub async fn discard(&self, document: &T) -> StoreResult<()>;
    /// Purges the deleted `id`: begun, what lies behind it, its companions, then it.
    pub async fn purge(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<bool>;
    /// Purges `id` in the kernel's name, deleted first if it is not.
    pub async fn purge_for_good(&self, id: T::Id) -> StoreResult<bool>;
}

impl<T: Stored + Scoped> Lifecycle<T> {
    /// The same, putting a document into a scope only while its holder is there.
    pub(crate) fn guarded(self, holders: &Arc<ScopeHolders>) -> Self;
}
```

`create`, `delete` and `restore` log what they did by `T::KIND`, so that a manager's verbs need
not. Where the kind has a companion, `create` asks `Create` ahead and `restore` asks
`ReadDeleted` and `Restore` ahead; the store asks again.

The builder (`KernelBuilder`):

```rust
/// The lifecycle of the documents in `store`, asked by the kernel's policy and announced on its
/// bus, removing what `behind` keeps as one is purged or discarded.
pub fn lifecycle<T: Stored>(&self, store: &Arc<dyn EntityStore<T>>,
    behind: Vec<Arc<dyn KeptBehind<T>>>) -> Lifecycle<T>;
/// The same for a kind that lies in scopes: guarded by their holders, and going with them.
pub fn scoped_lifecycle<T>(&mut self, store: &Arc<dyn EntityStore<T>>,
    behind: Vec<Arc<dyn KeptBehind<T>>>) -> Arc<Lifecycle<T>>
where T: Stored<Within = NoEntity, Field: ScopedField> + Scoped;
/// Makes what `keeper` keeps behind the entities of the kernel's kind `T` go with them.
pub fn keeps_behind<T: KeepsBehind>(&mut self, keeper: Arc<dyn KeptBehind<T>>);
```

What lies in a holder (`caelumora_domain::scope`):

```rust
/// A document that holds a scope - a session, a channel, a project -: what lies in it goes with
/// it.
pub trait Holder: Stored {
    /// The scope it holds.
    fn holds(&self) -> Scope;
}

/// A kind that lies in holders of kind `H`, found by a condition of its own.
pub trait LiesIn<H: Holder>: Stored {
    /// What of the kind lies in `holder`.
    fn lying_in(holder: &H) -> Filter<Self::Field>;
}
```

By its scope for every kind with one (`Filter::lying_within(&holder.holds())`), a session in a
project by `Filter::in_project`. Whether one generic implementation for the kinds with a scope
stands beside `LiesIn<Project> for Session`, or one per kind, the prototype settles.

The cascade (`caelumora-kernel/src/procedure/holder.rs`), generic over the holder:

```rust
/// Deletes `holder` with what lies in it; refuses with `ScopeNotEmpty` what is left.
pub(crate) async fn delete<H>(log: &mut Compensation, kernel: &Kernel, ctx: &SecurityContext,
    holder: &H, removal: &Removal) -> Result<bool, H::Error>;
/// Restores `id` and what was deleted with it, as far as `ctx` may.
pub(crate) async fn restore<H>(log: &mut Compensation, kernel: &Kernel, ctx: &SecurityContext,
    id: H::Id) -> Result<H, H::Error>;
/// Purges the deleted `id` with what lies in it.
pub(crate) async fn purge<H>(kernel: &Kernel, ctx: &SecurityContext, id: H::Id)
    -> Result<bool, H::Error>;
```

A holder the cascade goes through says only its lifecycle and what lies within it apart from its
scopes; the scopes it holds are its own and those its companions hold (`Companion::holds`), and
it purges what lies in them by `Lifecycle::purge_with` (the prototype, below):

```rust
/// A holder the cascade goes through.
pub(crate) trait Cascaded: Holder {
    /// Its lifecycle, as the kernel's managers hold it.
    fn lifecycle(kernel: &Kernel) -> &Lifecycle<Self>;
    /// What lies within it apart from its scopes, and goes with it as a whole; nothing by default.
    fn within(kernel: &Kernel) -> Vec<&dyn Within<Self>>;
}

/// What lies within a holder apart from its scopes - a project's sessions, each by its own cascade.
#[async_trait]
pub(crate) trait Within<H: Holder>: Send + Sync {
    /// Deletes what lies within `holder` as far as `ctx` may, each whole or not at all; how many
    /// are left.
    async fn delete_within(&self, kernel: &Kernel, ctx: &SecurityContext, holder: &H,
        removal: &Removal) -> Result<usize, H::Error>;
    /// Restores what lies within `holder` and carries `removal`, as far as `ctx` may.
    async fn restore_within(&self, kernel: &Kernel, ctx: &SecurityContext, holder: &H,
        removal: &Removal);
    /// Purges what lies within `holder` and is deleted.
    async fn purge_within(&self, kernel: &Kernel, holder: &H) -> Result<(), H::Error>;
}
```

What stays with each
procedure: locking, reading and asking (`to_delete`, `to_restore`, `ProjectDeleted`), and what
belongs to what runs - stopping a running session, the process reaper, a channel taken off its
session's list and back, letting go whom the session let go, `holds().forget`.

A typical manager afterwards, `AgentManager`: it holds `Arc<Lifecycle<Agent>>` and the
personalities' store, nothing else (no `holders`, `states`, `kept_behind`, `access_policy`, no
`ScopeMember`); `create` builds the agent from its spec, asks `require_creatable`, reads the
personality, checks its scope and calls `Lifecycle::create`; `delete`, `restore` and `purge` call
the lifecycle and answer the kind's error type. `find_or_create` stays. No manager offers `get`.

### The steps

1. **What lies behind an entity is one concept.** `KeptBehind<T>` takes the entity; `Lifecycle`
   holds the hooks and runs them in `purge` - which keeps its closure for what the procedures
   remove besides until step 6 - and in `purge_for_good`. The keepers implement it: the state
   store (an agent's states, a channel's state), the `AttachmentManager` (a channel's
   attachments), the storages of workspaces and of artifacts, the memory, the notes, and the
   channels of a session as a hook of `Lifecycle<Session>`. `ScopeMember::remove_behind`,
   `remove_place`, `remove_content` and `SessionManager::purge_channel` go; teams and skills are
   purged through their `Lifecycle`. Changes: a workspace or an artifact purged alone answers 500
   for a storage gone or failing, not 503. As built: `purge(ctx, id)` runs the keepers alone, and
   the procedures of sessions and projects remove what else lies behind by `purge_with`, which
   step 6 takes away; the channels of a session stay a loop of `procedure::session::remove_behind`
   (each channel's group, then the channel by `purge_for_good`) until step 4 makes the group a
   companion and the channels a keeper of `Lifecycle<Session>`.
2. **Discarding and taking back are one purge with what lies behind.** `Lifecycle::discard`, and
   what `ScopeHolders::keep_made` takes back, run the hooks; `procedure::channel::Create`'s undo
   no longer deletes the channel's state by hand, and removes its attachments and what the
   plugins keep behind it too. Changes: a hook that fails leaves the document deleted, its purge
   begun, instead of purged. As built: done with step 1 - `discard` purges by `purge_for_good`,
   which the channels of a session needed with their keepers -, in one commit.
3. **The guard of the holder in `Lifecycle`.** `Lifecycle::guarded`; `ScopedKind` implemented
   for `Lifecycle<T>`; `ScopeMember` and `Unowned` go; `KernelBuilder::lifecycle` and
   `scoped_lifecycle` make every lifecycle, `scope_member` and `scope_holders()` go; the managers
   hold `Arc<Lifecycle<T>>`, the `GroupManager` the one `Lifecycle<Group>`, which it gives the
   controllers. No change of behaviour. As built: `require_creatable` comes with this step, the
   builder making every lifecycle with the kernel's policy, so that the managers lose their
   holders at once - a workspace and a skill are asked `Create` before the holder of their scope
   is read, and by the store again (the agent was before); a workspace's place is made before its
   document, so that a taking back finds it to remove; the artifacts make their documents past
   `Lifecycle::create` and ask the holder alone for a new version, by `require_holder` and
   `keep_made` (a finding below); the other crates' tests make a lifecycle by
   `Lifecycle::permitting` (test support), `new` and `keeping_behind` being the kernel's.
4. **The companions, and asking ahead, in `Lifecycle`.** The groups of participants lying in the
   scope of a session, a channel or a project, and a session's own project, as `Companion`s, in
   the one order of *Decided*; `require_creatable`. `GroupManager::{discard, purge, delete,
   restore}_participants`, `ProjectManager::{make_own, discard_own, purge_own}` and
   `record_discarding_group` go; `keep_participants` stays for the controllers; the channels of a
   session become a keeper of `Lifecycle<Session>`; `Compensation` and `all_or_nothing` move to a
   module of their own, which `Lifecycle` uses for its companions. Changes: the order of
   *Decided*. As built: the companions are `group::ParticipantGroups` (the groups lying in a
   holder's scope) and `project::OwnProject`; the own project a session is made with is the
   domain's to derive (`Session::own_project`, of the id the session names), so that
   `SessionTemplate::build` returns the session and its channels alone; the `ProjectManager` no
   longer holds the `GroupManager`; the asks of `Restore` that only stood before the groups were
   restored by hand go from the procedures of sessions and projects, the lifecycle asking them
   ahead now - a channel's restoring keeps its own, which stands before its participants'
   admission; `Lifecycle::create` validates a document ahead (`Stored::validate`, its attributes)
   where it makes companions, so that what the store would refuse makes no group - but a name
   taken meanwhile, after which the group made is taken back, announced deleted. Left for steps 5
   and 6: the own project is found three ways (`OwnProject`, `ProjectManager::load_own`,
   `procedure::session::lying_in`), which `LiesIn` and `Companion::holds` replace; a procedure
   restoring a holder reads it as deleted and checks its purge as its lifecycle does again, so
   that `ReadDeleted` is asked twice ahead - the cascade takes both over; the companion of a
   session's groups purges its own group alone, its channels' going with the channels, which are
   kept behind it and purged first.
5. **What lies in a holder is the domain's to say.** `Holder` and `LiesIn`, and the conditions
   written by hand in the kernel replaced by them. No change of behaviour. As built:
   `LiesIn<Session> for Channel` by a constructor of `Filter` (`Filter::in_session`), as a
   session lies in its project by `Filter::in_project`; CODING-GUIDELINES names `LiesIn` as the
   one condition that is a function of the kind. Where only a project's id is known - its
   sessions enumerated and locked before it is read -, `Filter::in_project` is asked by the id;
   the own project is found by its scope (`OwnProject`), and by its name still in
   `ProjectManager::load_own`, which step 6 leaves to the companion; the artifacts plugin's view
   keeps its condition by scope, `ProjectView` offering a plugin no document. Left for step 6:
   the scope of a channel built by hand in its procedures (`procedure::channel`).
6. **The cascade of a holder once.** `procedure::holder`; the procedures of sessions, channels and
   projects delete, restore and purge by it, `Lifecycle::purge_with` the cascade's alone; what is
   undone by hand goes to `all_or_nothing`, `WorkspaceManager::create` and `make_from_template`
   among it. Differences found between the three cascades written today are named in the step.
   As built, apart from the interfaces above: restoring is two calls, `holder::restore` and
   `holder::restore_lying_in`, since a channel is listed and run again before what lay in its
   scope comes back; `holder::restore` takes the deleted holder its procedure read by
   `Lifecycle::deleted` - `ReadDeleted` asked once, its purge checked in one place, for channels
   too -, and `Lifecycle::restore_deleted` restores it; `Cascaded::lifecycle` answers
   `&Arc<Lifecycle<Self>>`, which a compensation holds beyond the call, `Cascaded::Error` the
   holder's error, `Within::kind` what is counted as left; the sessions of a project are
   `procedure::project::SessionsOf`. The own project is found by one condition, its scope
   (`OwnProject`, `Companion::holds`, `ProjectManager::load_own`) - listed still in four places,
   which step 7 brings together where `load_own` goes. Left for step 7, as decided with the
   maintainer: `taken_back` and `roll_back_at_once` of `procedure::participant`, undone by hand
   beside `Compensation`. `Cascaded::within` takes no kernel, which nothing within a holder needs.
   Differences found:
   *   a project's restoring read its sessions before it was restored, now after - a read that
       fails is logged, and the project is back all the same, as for what lay in its scope; it
       records the undoing of its mark now, though nothing after it can fail;
   *   a session's purge read it as deleted before its lifecycle did, now only its lifecycle;
       deleting a session reads its own project after its mark, not before;
   *   restoring a channel whose purge is begun - left so as a channel taken back is discarded
       and a keeper fails - is refused as `ChannelNotFound` before anything is asked, no longer
       as `NotFound` by its lifecycle after `Restore` and its participants' admission;
   *   the undoing of a channel's restoring finds nothing to mark again silently, where
       `mark_deleted` logged it as not undone - only if another process purged it meanwhile;
   *   the workspace made for a session from a template is taken back by the procedure's
       compensation, after the undoing of `complete`'s steps, none of which needs it, and before
       the session's creation is rolled back - by hand before, ahead of all of them;
   *   what is undone is logged by the name of the step, without the id it logged by hand.
7. **The register of running sessions apart; the documents.** The register becomes an object of
   its own (`SessionRegister`, its name decided in the step), and what holds sessions and locks is
   renamed where it meets `Holder` and `holds` (`procedure::locks::Holder`,
   `SessionManager::holds`, decided with the maintainer on 2026-12-05); the `SessionManager`
   keeps the lifecycles of sessions and their channels; `ProjectManager::lifecycle` and
   `load_own` go where nothing needs them, and the own project is listed in one place; what
   `procedure::participant` undoes by hand (`taken_back`, `roll_back_at_once`) goes to
   `Compensation`. Then the documents, as *Done when* names them. Decided with the maintainer on
   2026-12-05, one commit for code and documents:
   *   `SessionRegister` (`session/register.rs`, `Kernel::session_register`): `start`, `find`,
       `running`, `running_ids`, `stop_running`, `leases`, `kernel`; `find` is the register's, as
       it answers where a session is - running here, or stored. The `SessionManager` keeps
       `session_lifecycle` and `channel_lifecycle`.
   *   `SessionHolds` becomes `SessionLeases` (`lease`, `release`, `forget`), the store's
       `SessionHold` `SessionLease` (`SessionLocks` stays), `procedure::locks::Holder` `Locker`.
   *   `OwnProject` is the one finder of a session's own project (`find`, `deleted_with`, `of`),
       held by the `ProjectManager` (`own_projects`) and given to the session lifecycle as its
       companion; `load_own` and the listing in `procedure::session::to_restore` go.
   *   `procedure::participant` takes the document back by `all_or_nothing` where the one step
       of taking someone in - the document, then the actor or the join - fails, and
       `roll_back_at_once` goes. As built: not recorded in `log` apart, as the plan had it, since
       the document is to be stored back before the actor leaves or the leave is recorded (issue
       603), which two records would undo the other way round.
   *   Changed in behaviour: a take-back that fails is logged by the name of its step, without the
       participant and the channel; `OwnProject` deletes and restores the one own project it
       finds, where it went through all - at most one lies in a session's scope.
   *   Left, as found in the review: `procedure::session::move_to` still makes and discards a new
       own project by the lifecycle of projects, and decides by hand whether a project is the
       session's own, past `OwnProject`; the `SessionManager` holds two lifecycles and no verb of
       its own; `SessionRegister::kernel` hands the kernel out for the undo of a creation.

A prototype in `work/` checks the bounds before step 3: the guard and the companion over
`Lifecycle<T: Stored>` with the channel as holder (`Within = Session`; `Session` is not
`Scoped`), `LiesIn`, and the bounds of the cascade. Done
([work/2026-12-05-lifecycle](../work/2026-12-05-lifecycle/README.md)): `LiesIn` is generic
beside `LiesIn<Project> for Session`, the guard erased at construction, the companions and the
cascade take the channel as they take the others; what stays per holder is `Cascaded` above;
`purge_with` stays, for the cascade - what lies in a holder's scopes cannot be a keeper of its
`Lifecycle` without the lifecycles of sessions and projects holding each other.

### Tests

Those of `scoped.rs`, `procedure/{session,channel,project}.rs`, `kernel/builder.rs` and of the
memory and notes hold what does not change. New: discarding a channel removes its state, its
attachments and the notes kept behind it; a purge whose hook fails stays begun; a workspace purged
alone whose storage is gone answers `StoreError::Backend`; the companions are announced in the
one order; a creation refused leaves no group behind; what lies in a holder by `LiesIn`, in the
domain.

### Findings to open as issues of their own

- Teams, skills, artifacts, the memory and the notes have no controller: their manager writes
  their attributes, or is the writer of their document.
- "Manager" names four roles: the maker and entry of a kind, a register of live objects
  (`SessionManager`, `ControllerManager`), the writer of a document without a controller, the
  authentication (`UserManager`) - review T10.
- The groups of participants are a copy of the participants, kept in step by the controllers,
  against *One holder per fact*.
- An artifact is made past `Lifecycle::create` (`ArtifactManager::publish`): its making is
  announced to the readers of its first version, which `Announcing` does not offer - what an event
  is announced with is to be the entity's to say -, so that `Lifecycle` offers `require_holder` and
  `keep_made` for it alone, and a new version asks the holder before `CreateArtifact` where the
  other kinds ask `Create` first.
- `WorkspaceManager::reached_to_attach` is an access question, not the maker's; the `store()`
  accessors of the `SkillManager` and the `ArtifactManager` let their views read past them;
  `ArtifactManager::content_of` is a read.

## Done when

- A kind's lifecycle is complete in its `Lifecycle`; no manager or procedure orders companions,
  holders or what lies behind by hand; the cascade of a holder is written once; the register of
  running sessions is an object of its own, apart from the lifecycles (*Decided*).
- Discarding what was made for a procedure that failed (`Lifecycle::discard`) removes what lies
  behind it, as purging it does.
- The documents state the cut, sharpened where they describe it otherwise: what a manager is and
  what its `Lifecycle` is (CODING-GUIDELINES, *A module's manager*; PATTERNS, *Manager* and
  *Building block*; ARCHITECTURE), what lies in a holder and how it goes with it (CHANNELS,
  PROJECTS, STORAGE), what a plugin registers (PLUGINS), and where the holder of a scope is asked
  (PERMISSION-CHECKS).

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T1.3,
  T7.4, T7.5), with the maintainer's answer to its question 10.
- **2026-12-04** — From issue 659, step 9i: `Lifecycle::discard`, which takes back a document made
  for a procedure that failed, purges the document alone (`purge_for_good`) and leaves what lies
  behind it, which a purge removes. Taking back a channel's creation (`procedure::channel::Create`)
  so left its state in the `StateStore`; since 659 it deletes it by hand
  (`StateStore::delete_channel`), but not its attachments nor what plugins keep behind it
  (`KeptBehind`) - nothing is said in a channel before its founders have joined, but in the moment
  a running channel is listed before they all have. What lies behind a channel is listed by hand in
  two places so: there and in a session's purge (`procedure::session::remove_behind`, then
  `SessionManager::purge_channel`). With the behind-hooks in `Lifecycle<Channel>`, `discard` runs
  them too, and both lists go.
- **2026-12-05** — Planned with the maintainer (*Decided*, 2026-12-05, and *Plan*): what lies in a
  holder is the domain's to say, how it goes with it the kernel's by three relations, the cascade
  once in the procedures; a manager stays the owner of its kind's lifecycle, `Lifecycle` its tool;
  the register of running sessions becomes an object of its own. The documents are sharpened at
  the end of the work (*Done when*). Counted again, the companion groups are ordered by hand in 42
  lines of 9 files outside `group/`, 14 of them the controllers keeping the groups in step with
  the participants, not 61.
- **2026-12-05** — Decided with the maintainer: the one order of the companions, `Lifecycle`
  asking ahead, the builder making every `Lifecycle`, and the store's type for what lies behind
  (*Decided*). The plan written out with its interfaces, the places of today's pieces, the tests
  and the findings, and kept with the state of its steps (*Plan*), so that the work can be taken
  up from the issue.
- **2026-12-05** — Steps 1 and 2 done, in one commit: what is kept behind an entity is one
  concept (`KeptBehind<T>`, given the entity), held by `Lifecycle` and removed by its `purge`,
  `purge_for_good` and `discard`; `ScopeMember::remove_behind`, `SessionManager::purge_channel`
  and the hand-made removals of a place, a content and a channel's state go. Changed: a workspace
  or an artifact purged alone answers `StoreError::Backend` for a storage gone or failing; a
  channel taken back as it is made takes its attachments and what the plugins keep along; every
  purge is begun before it, keepers or not; a channel of a session purged has its group purged
  before its document, so that a purge that fails finds it again.
- **2026-12-05** — The prototype
  ([work/2026-12-05-lifecycle](../work/2026-12-05-lifecycle/README.md)) bears the design out, its
  six scenarios passing; it adds `Companion::holds`, the shape of `Cascaded` and `Within`, and
  keeps `Lifecycle::purge_with` for the cascade (*Plan*).
- **2026-12-05** — Decided with the maintainer: what `Lifecycle` answers for, where it ends and a
  procedure begins, and `Compensation` in its implementation, not its interface (*Decided*).
- **2026-12-05** — Step 3 done: the guard of the holder in `Lifecycle` (`guarded`), `ScopedKind`
  for `Lifecycle<T>`, `ScopeMember` and `Unowned` gone, the builder making every lifecycle
  (`lifecycle`, `scoped_lifecycle`), one `Lifecycle<Group>`, and `require_creatable` with it.
  Changed: a workspace and a skill are asked `Create` before the holder of their scope is read; a
  workspace's place is made before its document.
- **2026-12-05** — Step 4 done: the companions in `Lifecycle` (`Companion`), the groups of
  participants (`ParticipantGroups`) and a session's own project (`OwnProject`), in the one order
  of *Decided*, asked and validated ahead, all or none by `all_or_nothing`, which moved with
  `Compensation` into `crate::compensation`; a session's channels kept behind it. Changed: the
  groups go at once after the mark, before what lies in the scope; a session's own project and a
  shared project's group are made before them; the lifecycles ask `Create…`, `ReadDeleted` and
  `Restore` ahead.
- **2026-12-05** — Step 5 done: what lies in a holder is the domain's to say (`Holder`, `LiesIn`,
  `Filter::in_session`), the conditions the kernel wrote by hand - in the procedures of sessions
  and projects, the companions, the channels kept behind a session and the views of sessions and
  projects - replaced by them; no change of behaviour.
- **2026-12-05** — Step 6 done: the cascade of a holder once (`procedure::holder`, `Cascaded`,
  `Within`, `Companion::holds`), by which sessions, channels and projects are deleted, restored and
  purged; a holder restored is read once (`Lifecycle::deleted`, `restore_deleted`); a workspace's
  place and a workspace made for a session from a template are taken back by `Compensation`.
  Changed: the differences named in step 6.
- **2026-12-05** — Step 7 done: the register of running sessions apart (`SessionRegister`), the
  `SessionManager` keeping the lifecycles of sessions and channels; `SessionLeases`, `SessionLease`
  and `Locker` renamed so; the own project found by `OwnProject` alone; what
  `procedure::participant` undid by hand by `all_or_nothing`; the documents sharpened
  (ARCHITECTURE, CODING-GUIDELINES, PATTERNS, CHANNELS, PROJECTS, STORAGE, SECURITY, PLUGINS,
  PERMISSION-CHECKS).
- **2026-12-05** — Done. The findings to open as issues of their own and those left in steps 6
  and 7 are opened:
  [677](677-a-kind-without-a-controller-has-its-attributes-written-by-its-manager.md) (kinds
  without a controller), [678](678-manager-names-several-roles.md) (the roles "Manager"
  names), [679](679-the-groups-of-participants-are-a-copy-of-the-participants.md) (the groups of
  participants as a copy), [680](680-documents-are-made-past-their-lifecycle.md) (an artifact
  made past `Lifecycle::create`, a new own project made past `OwnProject` - what *Done when* is
  not met in for), [681](681-managers-answer-questions-that-are-not-the-makers.md) (managers
  answering what is not the maker's), [682](682-what-is-left-of-the-session-manager.md) (the
  `SessionManager`, the register's kernel, an undo's log). *Done when* worded as decided: the
  register apart from the lifecycles. `ProcedureError::Unheld` renamed `Unleased`, with the
  leases; the take-back of someone whose join a channel that does not run cannot record is held
  by a test (`FailingStates`, from the tests of `ChannelStateController`).
