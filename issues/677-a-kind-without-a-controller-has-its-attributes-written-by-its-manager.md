# 677 — A kind without a controller has its attributes written by its manager

**Status:** in progress
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Teams, skills, artifacts, the memory and the notes have no controller: their manager writes their attributes, or is itself the writer of their document, so that for these kinds the manager is maker and writer at once.

## The problem

Found while working on issue [639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md):

- Sessions, channels, agents, users, workspaces and projects have a controller, which stores a
  change of their attributes and announces it (ARCHITECTURE.md, *Managers and controllers*).
- Teams (`GroupManager`), skills (`SkillManager`) and artifacts (`ArtifactManager`) have none:
  their manager changes their attributes besides making, deleting, restoring and purging them.
- The memory and the notes have no controller either; their plugins' managers are the writers of
  their documents.

ARCHITECTURE.md states this as the rule ("a controller is made for a kind once something holds it
live, not for the sake of this split"), but the managers of these kinds then answer two
questions - what makes the kind, and what writes it.

## Why it matters

A manager is to be described in one sentence (AGENTS.md, *One owner per concern*). Where it is
the writer as well, the line between what its `Lifecycle` does and what its own methods write is
drawn per kind, and a new kind has no pattern to follow.

## Considerations

- Keep the rule of ARCHITECTURE.md and name the second role: the manager of a kind without a
  controller is its writer too - documented as the one exception, in PATTERNS.md *Manager*.
- A controller for every kind, held by the `ControllerManager` like the others, whether or not
  anything holds it live: one pattern, but types that hold nothing live.
- A writer type apart from the manager (`…Writer`) for these kinds: the manager stays the maker,
  but a third concept is added.

## Done when

- The kinds without a controller follow one decided pattern, and PATTERNS.md and ARCHITECTURE.md
  say which.

## Decided

With the maintainer on 2026-12-06:

- **Every kind with attributes has a controller**: live where running sessions hold it
  (`LiveDocument` - sessions, channels, agents, users, workspaces, projects), as stored where
  nothing holds it live (`StoredDocument` - teams, skills, artifacts). A manager owns its kind's
  lifecycle alone. The rule of ARCHITECTURE.md - a controller only once something holds the kind
  live - goes. Not a live controller for every kind (a live copy and a lock that nothing holds
  live, and the `ControllerManager` knows no kind of a plugin), nor a writer type apart.
- **`StoredDocument<T>`** beside `LiveDocument<T>`, in `controller/document.rs`: each change begun
  from the document as stored. `Writing` is written over both, so that a change - stored on its
  revision, pruned of the groups that are gone, announced to who reached it as it was classified
  and as it is, logged - and the changes every kind keeps alike (`rename`, `describe`,
  `set_access`, `share`, `unshare`, issue 638) are written once.
- **Who hands a controller out**: the `ControllerManager` that of a team (`team_controller`), a
  kind of the kernel's; a plugin's manager those of its kind (`ArtifactManager::controller`,
  `SkillManager::controller`), since the `ControllerManager` knows no kind of a plugin. A
  controller of a stored document is not cached - nothing of it is live - and is handed out only
  to whom reaches its document.
- **Setters answer nothing**, as those of the live controllers: every caller reads anew what it
  shows, as the user sees it; `ArtifactController::add_version` answers the artifact and the
  number of the version, which `publish` answers.
- **The memory and the notes have a controller per document**: what the manager keeps per memory,
  and per agent's notes in a channel - their lock and their numbers (`Kept`) -, is the controller
  of that document, named so (`MemoryController`, `NotesController`), cached per process as it
  holds state, and handed out by the kind's manager, which keeps the lifecycle: the document made
  with the first commit of its controller, removed with its agent or channel (`KeptBehind`).
  Handed out without reading ahead - there is no document before the first commit -, each read
  and write asked by the store in the turn's name. Their commit protocol stays as it is. The
  memory stays an agent's, over every session it takes part in; whether the notes of a channel
  stay an agent's in it is issue [606](606-no-notes-belong-to-the-channel.md)'s, not this one's.
- **The part an event is announced with is the entity's to say** (`Stored::part_announced`): step
  1 of issue [680](680-documents-are-made-past-their-lifecycle.md) moves here, since a version
  added by the `ArtifactController` is announced by `Writing`.

With the maintainer on 2026-12-07, after step 3:

- **A change is begun on behalf of whom it is for, held by its `Writing`**: `write(ctx)` of
  either document, and no method of `Writing` takes a context of its own. A `StoredDocument`
  begins from the document as stored, read in the kernel's name, as a `LiveDocument` reads
  nothing to begin: who reaches it was asked as its controller was handed out, and is asked again
  where a change needs it (`Writing::reached`) and by the store. No `Writing` acts in two names
  today; one that would needs a method of its own.
- **A controller's setters are named `set_…`**, after the value they replace, with a getter of
  the same name (`name` to `set_name`), not `update_…`: `update` is the word of a kind's update
  event (`Updatable`, `GlobalEvent::updated`), as which a name, a description and an access list
  are not announced (issue 638), and `set_` is Rust's for replacing a value, of a file or a socket
  too (`File::set_len`). Setters that replace nothing keep their verb (`share`,
  `add_approval_rule`, `mark_read`); the building blocks of `Writing` keep the domain's (`rename`,
  `describe`).

## Plan

Each step is reviewed and committed on its own, on the branch
`issue-677-writers-of-kinds-without-controller`, and names the behaviour it changes.

### State of the steps

- [x] 1. The part an event is announced with
- [x] 2. `StoredDocument`, and `Writing` over both
- [x] 3. Artifacts: `ArtifactController`
- [x] 4. A change begun on behalf of whom it is for: `write(ctx)`
- [x] 5. The setters of the controllers: `set_…`
- [x] 6. Skills: `SkillController`
- [x] 7. Teams: `TeamController`
- [ ] 8. The memory and the notes: a controller per document

### Interfaces

```rust
// caelumora-domain, trait Stored
/// The part of it whose readers alone are to hear of `change` - for a new artifact its first
/// version, for a version published that version (issue 316) -; `None` by default.
fn part_announced(&self, _change: &EntityChange) -> Option<SecurityAttributes> { None }

// caelumora-domain, trait EventPublisher - its one method, `publish` and `publish_classified`
// made of it; `EventBus` keeps none of its own
fn publish_classified_part(&self, event: GlobalEvent, attributes: SecurityAttributes,
    part: Option<SecurityAttributes>, classifications: &[Classification]);

// caelumora-kernel/src/controller/document.rs
/// A document nobody holds live, as its controller writes it: each change begun from the
/// document as stored, then changed, stored and announced as a `LiveDocument`'s is.
pub struct StoredDocument<T: Stored>;
impl<T: Stored + SecuredMut> StoredDocument<T> {
    pub fn new(document: &T, store: Arc<dyn EntityStore<T>>,
        groups: Arc<dyn EntityStore<Group>>, events: Arc<dyn EventPublisher>) -> Self;
    /// Begins a change of the document on behalf of `ctx`, from the document as stored (step 4).
    pub async fn write<'a>(&'a self, ctx: &'a SecurityContext) -> StoreResult<Writing<'a, T>>;
}
impl<T: Stored + SecuredMut> LiveDocument<T> {
    /// Begins a change of the document on behalf of `ctx`, holding its lock (step 4).
    pub(super) async fn write<'a>(&'a self, ctx: &'a SecurityContext) -> Writing<'a, T>;
}
// Writing (step 4): every method acts on behalf of the context it was begun with - `reached()`,
// `change(change)`, `apply(update)`, `rename(name)`, `describe(description)`, `set_access(acl)`,
// `set_access_with(acl, along)`, `share(subject, grant)`, `unshare(subject)`.

impl ControllerManager {
    pub async fn team_controller(&self, ctx: &SecurityContext, id: GroupId)
        -> GroupResult<TeamController>;
}
impl TeamController {
    pub async fn set_name(&self, ctx: &SecurityContext, name: &str) -> GroupResult<()>;
    pub async fn set_members(&self, ctx: &SecurityContext, members: Vec<UserId>)
        -> GroupResult<()>;
}

impl SkillManager {
    pub async fn controller(&self, ctx: &SecurityContext, id: SkillId)
        -> SkillResult<SkillController>;
}
impl SkillController {
    pub async fn set_name(&self, ctx: &SecurityContext, name: &str) -> SkillResult<()>;
    pub async fn set_description(&self, ctx: &SecurityContext, description: &str)
        -> SkillResult<()>;
    pub async fn set_body(&self, ctx: &SecurityContext, body: &str) -> SkillResult<()>;
    pub async fn set_classification(&self, ctx: &SecurityContext, classification: Classification)
        -> SkillResult<()>;
}

impl ArtifactManager {
    pub async fn controller(&self, ctx: &SecurityContext, id: ArtifactId)
        -> ArtifactResult<ArtifactController>;
}
impl ArtifactController {
    pub async fn set_description(&self, ctx: &SecurityContext, description: Option<&str>)
        -> ArtifactResult<()>;
    pub async fn set_access(&self, ctx: &SecurityContext, acl: Vec<AclEntry>,
        versions: VersionAccess) -> ArtifactResult<()>;
    pub(crate) async fn add_version(&self, ctx: &SecurityContext, version: ArtifactVersion)
        -> ArtifactResult<(Arc<Artifact>, u32)>;
}

impl MemoryManager {
    pub(crate) async fn controller(&self, agent: AgentId) -> Arc<MemoryController>;
}
impl MemoryController {
    pub(crate) async fn read(&self, ctx: &SecurityContext) -> StoreResult<AgentMemory>;
    pub(crate) async fn reserve_id(&self) -> StoreResult<MemoryId>;
    pub(crate) async fn is_reserved(&self, id: MemoryId) -> StoreResult<bool>;
    pub(crate) async fn apply<E, Judged>(&self, ctx: &SecurityContext, origin: MemoryOrigin,
        after: MessageId, check: impl FnMut(AgentMemory) -> Judged) -> Result<(), E>;
}
// The notes alike: `NotesManager::controller(agent, channel)`, `NotesController`.
```

### The steps

1. **The part an event is announced with.** `Stored::part_announced`,
   `EventPublisher::publish_classified_part`; `Announcing` asks it; the artifact answers its first
   version for `Created`, the version for `VersionPublished`; `publish` announces both by
   `announce`. No change of behaviour. As built: `EventPublisher` has the one method, which takes
   the part as an `Option` - `publish` and `publish_classified` are made of it, and the bus's own
   copies of them went -, as the maintainer decided after the review.
2. **`StoredDocument`, and `Writing` over both**; the building blocks of the controllers public;
   ARCHITECTURE.md and STORAGE.md say the rule. No change of behaviour. As built: a
   `LiveDocument` is a `StoredDocument` held live; `StoredDocument::new` takes the document, whose
   id an `Address` does not give, and `LiveDocument::new` no longer takes its address apart;
   `Writing` announces by `Announcing::announce_changed` - the classification the change began
   with, and the part it concerns asked in one place -, as decided after the review of step 1;
   of `Writing`, what the controllers of steps 3 and 6 use is public, `share`, `unshare` and
   `announce_also_to` are the kernel's controllers' alone; PATTERNS.md *Controller* says the rule
   with this step, as ARCHITECTURE.md does, naming what is not kept yet. Step 7 takes
   `Announcing::announce_also_to` away, whose last caller is the `GroupManager`.
3. **Artifacts.** `ArtifactController`, handed out by `ArtifactManager::controller`; a new
   version in `publish` by `add_version` - `WriteArtifact` asked ahead by `publish`, again by the
   controller -; the manager's `change`, `describe`, `set_access` and `add_version` go. No change
   of behaviour. As built: whom a new list newly names reads the versions by `Artifact::hand_on`,
   handed to `Writing::set_access_with` - `set_access` with what a kind changes along with its
   list -, as `VersionAccess` says rather than a flag (`set_access(…, versions: VersionAccess)`),
   as the maintainer decided after the review; whom a version's list names reads the artifact as
   it is added (`Artifact::add_version`, `Artifact::new` alike), so that neither `publish` nor the
   controller grants it; `Lifecycle::store` answers the `Arc`, which a manager hands a stored
   document, and `Writing::current` is public, of which `add_version` asks `WriteArtifact`.
   Changes: `WriteArtifact` is asked twice for a version of an existing artifact, ahead and by
   the controller, and taken back between the two refuses the version, whose content is
   forgotten; describing reads the artifact three times (hand-out, begun as stored, store),
   sharing four, since `Writing::set_access` reads a stored document again after `write` - a
   finding, to be taken before step 4; a change is logged as every controller's is; a description
   that does not fit is the store's `Invalid`, found after the controller is handed out, so that
   who does not reach the artifact learns `NotFound`; a list changed elsewhere meanwhile is not
   asked `require_nameable` again, as for every kind.
4. **A change begun on behalf of whom it is for.** `LiveDocument::write(ctx)` and
   `StoredDocument::write(ctx)`, the context held by the `Writing`, whose methods take none; a
   `StoredDocument` begins from the document as stored, read in the kernel's name. Changes: an
   artifact is read once less as it is described or shared - as a workspace and a project are, as
   its controller is handed out, where a change needs it, and by the store.
5. **The setters of the controllers.** `update_…` becomes `set_…` in every controller
   (`set_name`, `set_description`, `set_access`, `set_members`, `set_classification`,
   `set_language`, `set_time_zone`, `set_privacy`, `set_purpose`, `set_approval_rules`,
   `set_uses_workspace`, `set_profile`, `set_workspace`, `set_project`), the artifact's
   `describe` too (`set_description`); STORAGE.md says the rule. `caelumora_store::StoredDocument`,
   a state's document with its journal as a backend keeps it, becomes `JournaledDocument`, beside
   `FoldedDocument`, so that `StoredDocument` names the controller's document alone - as the
   maintainer decided after the review of step 4. No change of behaviour.
6. **Skills.** `SkillController`, handed out by `SkillManager::controller`; the manager's writes
   go. Changes: a skill's change drops the entries naming a group that is gone (issue 347). As
   built: `Skill` keeps its attributes as `SecuredMut`, which `Writing` changes; the
   `SkillManager` takes the store of groups, which its controllers prune their lists of; the
   `SkillWriter` of an agent's work answers nothing of `reclassify`, `describe` and `rewrite`, as
   the setters it calls, since nobody read what they answered; whether a skill may be classified
   so and its maker is cleared for it is asked by one function, as the skill is made and as it is
   reclassified (`require_classification`, as the workspaces'). Changes besides: a change is logged
   as every controller's is; a new classification's flow is asked after the controller is handed
   out, so that who does not reach the skill learns `NotFound` first; a value that does not fit is
   reported as the store's `Invalid` (`SkillError::Store`) rather than the skill's, as the
   artifact's is, which the REST server answers alike and the `update_skill` tool tells the model
   as a parameter it may correct.
7. **Teams.** `TeamController`, handed out by `ControllerManager::team_controller`; the
   `GroupManager`'s writes go. Changes: as for skills. As built: `Group` keeps its attributes as
   `SecuredMut`; the `GroupManager` holds the lifecycle of groups alone, its users, policy and
   bus gone with its writes; `Announcing::announce_also_to` goes, its last caller gone - a leave
   is announced by `announce_changed`, as `Writing::announce_also_to` does; the test of a team
   changed once more moves to the controller, beside one that who leaves a team learns so;
   `set_members` reaches the team before it asks anything of others, as a project's does.
   Changes besides: a change is logged as every controller's is; the setters answer nothing, as
   every controller's, where the manager's answered the team, which no caller read.
8. **The memory and the notes: a controller per document**, handed out by their managers;
   PATTERNS.md *Manager* and *Controller*. No change of behaviour.

## History

- **2026-12-05** — Opened from the findings of issue 639.
- **2026-12-06** — Decided with the maintainer and planned (*Decided*, *Plan*): a controller for
  every kind with attributes, live or as stored; taken before issue
  [680](680-documents-are-made-past-their-lifecycle.md), which follows it.
- **2026-12-06** — Step 1 done: what an event is announced with is the entity's to say, a part
  of it too (`Stored::part_announced`); `EventPublisher` has one method.
- **2026-12-06** — Step 2 done: a document nobody holds live is written as stored
  (`StoredDocument`), a `LiveDocument` is one held live, and `Writing` changes either.
- **2026-12-06** — Step 3 done: an artifact is written by its `ArtifactController`, handed out by
  its manager, which makes it; a version is added by the controller.
- **2026-12-07** — Decided with the maintainer after step 3 (*Decided*): a change is begun on
  behalf of whom it is for, held by its `Writing`, and the setters of the controllers are named
  `set_…`; steps 4 and 5 added for them, skills, teams, the memory and the notes follow as 6 to 8.
- **2026-12-07** — Step 4 done: a change is begun on behalf of whom it is for, which its
  `Writing` holds; a document nobody holds live is begun from as stored, read in the kernel's name.
- **2026-12-07** — Step 5 done: the setters of the controllers are named `set_…`, and the store's
  document of a state with its journal `JournaledDocument`.
- **2026-12-07** — Step 6 done: a skill is written by its `SkillController`, handed out by its
  manager, which makes it.
- **2026-12-07** — Step 7 done: a team is written by its `TeamController`, handed out by the
  `ControllerManager`; the `GroupManager` makes it.
