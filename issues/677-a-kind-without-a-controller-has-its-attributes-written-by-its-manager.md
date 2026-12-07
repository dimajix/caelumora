# 677 — A kind without a controller has its attributes written by its manager

**Status:** done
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

With the maintainer on 2026-12-07, after step 7:

- **Members are set in one place**: a team's and a project's members - users named by hand and
  replaced as a whole - are set by `Writing::set_members`, a building block as `rename`,
  `describe` and `set_access` are, over a trait of the domain beside `Named` and `Described`
  (`Membered`): reached, asked whether whom it is changed for may change it before whether each
  member exists is asked (issue 312), stored and announced to who left besides. The policy and
  the store of users are handed to it, as only these two kinds need them. Not a function beside
  `existing_users` for the first half alone, which would leave who left and the announcing
  twice.

With the maintainer on 2026-12-07, after the review of step 8, which found that what follows a
change - a project's group of its members - was handed to `set_members` as a parameter of its own,
and an artifact's versions to `set_access_with` as another:

- **The companions of a document follow every change of it**: the companions of its lifecycle
  (`Companion`, issue 639) - the groups of participants - are handed to the document as it is
  built and follow each change once it is stored and before it is announced
  (`Companion::follow`), whichever setter makes it, rather than being kept by hand by each
  controller between the steps of a `Writing`.
- **An access change is one building block** (`Writing::change_access`): reached, the groups it
  names anew asked (`require_nameable`), changed as the kind says and announced as
  `AccessChanged`; `set_access`, `share` and `unshare` are uses of it, and an artifact builds its
  own on it, touching the lists of its versions where asked (`setfacl -R`) - and, with issue
  [339](339-default-access-of-new-versions.md), its default list (`setfacl -d`). Not versions
  inheriting the artifact's shares (NTFS), which would part the groups of its channels from its
  shares, make the check of a version and the store's filters depend on a flag of the version, and
  change the stored artifacts - for what issue 339's defaults give as well.

With the maintainer on 2026-12-07, after the review of step 9, which found each kind's group of
participants built twice - for its lifecycle by the kernel, for its documents by its controller -
and paired with its kind in both places:

- **The companions of the groups of participants are the `GroupManager`'s**, made once, which
  holds the one lifecycle of groups: the lifecycles and the documents of sessions, channels and
  projects are given the same (`GroupManager::participant_groups`), the kind saying which group is
  its participants' (`WithParticipants`). The `ControllerManager` is given the `GroupManager` rather
  than the lifecycle of groups. Not the three companions as parameters of their own, which would
  take the `ControllerManager`'s constructor past what clippy lets.

With the maintainer on 2026-12-07, after step 13, two findings of its review weighed and left:

- **The access policy held by a document and by its controller beside it** - the workspace's,
  the channel's, the artifact's and the skill's controllers keep the policies they ask verbs and
  flows of their own by, while their document holds the access policy `Writing` asks ahead of the
  store. Not the document holding all `Policies` and its controller asking through it: the double
  is one `Arc` of one service, used by two users, not a parameter passed on past its owner; the
  change would touch every place a document is built again, give the documents of agents, teams,
  projects and sessions a confidentiality policy nobody uses, and open the document's services to
  its controllers - the code not simpler afterwards, only otherwise spread.
- **`WorkspaceManager::reached_to_attach` beside `Writing::reached_to_change`** - both read a
  workspace and ask `UpdateWorkspace` ahead. Not the attaching reached through the workspace's
  controller: it would read once more at every attaching, bind it to the `ControllerManager`, and
  ask `UpdateWorkspace` as often, since sharing the workspace asks it ahead anyway - some eight
  lines saved for that.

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
- [x] 8. Members set in one place: `Writing::set_members`
- [x] 9. The companions of a document follow every change: `Companion::follow`
- [x] 10. The companions of the groups of participants made once: `GroupManager::participant_groups`
- [x] 11. One building block for access changes: `Writing::change_access`
- [x] 12. The memory and the notes: a controller per document
- [x] 13. Sharing that changes nothing asks the owner's act first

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
// caelumora-domain, beside Named and Described (step 8)
/// A document whose members are users named by hand and replaced as a whole - a team, the
/// members of a project (issues 286, 467).
pub trait Membered: Stored {
    fn member_subjects(&self) -> Vec<Subject>;
    fn set_members(&mut self, members: Vec<UserId>);
    fn members_changed(&self) -> GlobalEvent;
}
// Writing (step 8)
pub(super) async fn set_members<E: From<StoreError>>(&mut self, access_policy: &dyn AccessPolicy,
    users: &dyn EntityStore<User>, members: Vec<UserId>, unknown: impl FnOnce(UserId) -> E)
    -> Result<(), E> where T: Membered;
// caelumora-kernel, trait Companion (step 9)
async fn follow(&self, _had: &T, _document: &T) -> StoreResult<()> { Ok(()) }
impl<T: Stored + SecuredMut> LiveDocument<T> {
    pub(super) fn following(self, companions: Vec<Arc<dyn Companion<T>>>) -> Self;
}
// caelumora-kernel (step 10)
pub(crate) trait WithParticipants: Holder {
    fn participant_group(&self) -> Group;
}
impl GroupManager {
    pub(crate) fn new(groups: Arc<Lifecycle<Group>>) -> Self;
    pub(crate) fn participant_groups<H: WithParticipants>(&self) -> Arc<dyn Companion<H>>;
}
impl ControllerManager {   // `groups: Arc<Lifecycle<Group>>` becomes `groups: &GroupManager`
    pub fn new(stores: EntityStores, event_bus: Arc<EventBus>, policies: &Policies,
        storages: Arc<NamedBackends<dyn WorkspaceStorage>>, states: Arc<dyn StateStore>,
        histories: Arc<dyn HistoryStore>, groups: &GroupManager) -> Self;
}
// Writing (step 11), `set_access_with` gone
pub async fn change_access(&mut self, change: impl FnMut(&mut T)) -> StoreResult<()>;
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
8. **Members set in one place.** `Membered`, implemented by `Group` and `Project`;
   `Writing::set_members`, which `TeamController::set_members` is one call of and
   `ProjectController::set_members` calls before the group of its members follows - since the
   review, the group follows by step 9, and step 8 is committed with it. No change of behaviour.
   As built: `Membered` lies beside `Group`, in `caelumora_domain::group`, whose module docs name
   it; `members_changed` takes no members, since it is asked of the document once they are set;
   `set_members` answers nothing, the members' group following by step 9.
9. **The companions of a document follow every change.** `Companion::follow`, the groups of
   participants keeping their group where the participants changed; the documents of sessions,
   channels and projects built following the companions of their lifecycles; the controllers'
   calls of `keep_participants` go. No change of behaviour: a project's group of its members
   follows before the change is announced, as it did and as a channel's and a session's do. As
   built:
   the controllers of sessions, channels and projects build the companion they follow
   (`ParticipantGroups`) of the lifecycle of groups they are given, as the kernel builds it for
   the lifecycles: the `ControllerManager` is made before those lifecycles, which take what
   plugins keep behind a document, so `Lifecycle::companions` went unused and is not added;
   `following` takes the companions by value, and only `LiveDocument::following` is the crate's,
   no document written as stored having companions yet. A group follows only where the
   participants changed, so that a failed write of it is corrected by the next change of the
   participants; a companion that fails is warned of by `Writing::change`.
10. **The companions of the groups of participants made once.** `WithParticipants`, by which
   `Session`, `Channel` and `Project` say which group is their participants'; `ParticipantGroups`
   without its function; the `GroupManager` makes the three once and hands them out
   (`participant_groups`), to the lifecycles and, through the `ControllerManager`, to the
   documents. No change of behaviour. As built, after the review: one `ParticipantGroups` for all
   three kinds, the companion of each kind with participants (`impl<H: WithParticipants>
   Companion<H>`), not one per kind, since nothing in it depends on the kind, which says its group
   itself; so the `GroupManager` makes and holds one; `Companion` asks `Debug`, as the
   `ControllerManager` that holds it three times is; the controllers of sessions, channels and
   projects are given their companion rather than the lifecycle of groups, and the `GroupManager`'s
   test-only `lifecycle` goes, a test making controllers itself taking its companions instead -
   another crate's by `GroupManager::permitting`, as `Lifecycle::permitting`.
11. **One building block for access changes.** `Writing::change_access`; `set_access`, `share`,
   `unshare` and the artifact's `set_access` uses of it; `set_access_with` goes; issue 339 notes
   that handing an access change on to the versions is `setfacl -R`. No change of behaviour. As
   built: `change_access` takes the change alone, and reads off a copy it is applied to which
   groups it names anew, so that no caller says by hand what issue 286 asks; every access change
   is stored and announced, `share` and `unshare` keeping their own check that nothing changes -
   not a check in `change_access`, which would answer one who may not change the lists before the
   store asks them, and tell them so what the lists hold; an artifact's new list and what it hands
   on to the versions are one change of the artifact (`Artifact::set_acl`).
12. **The memory and the notes: a controller per document**, handed out by their managers;
   PATTERNS.md *Manager* and *Controller*. No change of behaviour. As built: the controllers lie in
   the plugins' crates (`caelumora_memory`'s and `caelumora_notes`' `controller`), as the
   artifact's and the skill's do, holding what the managers kept per document (`Kept`) and its
   reading, numbers and commits; the managers keep the lifecycle, hand the controllers out and
   drop them as their agent or channel is removed - the notes' by agent and channel, also where
   nothing was noted, so that none stays behind; the notes' manager still reads for the views in
   the kernel's name (`stored`), without keeping a writer, as a view reads a channel's state; the
   tests of the commits move to the controllers. STORAGE.md names why these two hold no document of
   `Writing`'s, are kept per process and are handed out without a check.
13. **Sharing that changes nothing asks the owner's act first.** `share` and `unshare` of
   `Writing` answer that nothing changes before the store asks whether the caller may change the
   document, so that one who reaches it but may not change it would learn from the answer whom it
   is shared with; not reachable today - the procedures ask the update first, the rest runs in the
   kernel's name, no route calls them -, but the public `share` and `unshare` of the workspace's
   and the project's controllers let a later caller miss it. Found in the review of step 11; the
   way to close it is planned with the maintainer before the step. As built, as decided then: a
   document holds the access policy beside its store and its groups (`StoredDocument::new`,
   `LiveDocument::new`), and `Writing` asks it where it answers, or asks of others, before the
   store asks (`reached_to_change`) - `share` and `unshare` before whether anything changes,
   `set_members` before whether the members exist -, rather than a parameter of each, or a check
   the store would offer of the policy's; the agent's and the session's controllers are given the
   policy for it, the skills' manager the policies, and the team's and the project's controllers
   keep none of their own. The review found `set_access` answering alike - `require_nameable`
   before the store asked, so that whether a group the caller cannot read is named already showed
   in the answer, by REST -; `change_access` asks the owner's act first as well. Changes: who may
   not change a workspace, a project or an artifact is refused any access change of it with
   `PermissionDenied` before anything of the list is answered or asked - also where nothing would
   change; `Update…` is asked ahead and by the store. `AgentController::new` is the crate's, as
   its signature changes anyway.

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
- **2026-12-07** — Decided with the maintainer after step 7 (*Decided*): members are set in one
  place, step 8; the memory and the notes follow as step 9.
- **2026-12-07** — Decided with the maintainer after the review of step 8 (*Decided*): the
  companions of a document follow every change of it (step 9), and an access change is one
  building block (step 10); versions inheriting the artifact's shares were weighed and left, issue
  339's defaults giving as much more simply. The memory and the notes follow as step 11.
- **2026-12-07** — Steps 8 and 9 done: a team's and a project's members are set in one place
  (`Writing::set_members`, over `Membered`), and the companions of a document follow every change
  of it (`Companion::follow`), the groups of participants among them.
- **2026-12-07** — Decided with the maintainer after the review of step 9 (*Decided*): the
  companions of the groups of participants are made once, by the `GroupManager` (step 10); access
  changes and the memory and the notes follow as steps 11 and 12.
- **2026-12-07** — Step 10 done: the companions of the groups of participants are made once, by
  the `GroupManager`, and handed to the lifecycles and the documents alike.
- **2026-12-07** — Step 11 done: an access change is one building block
  (`Writing::change_access`), which reads off the change what it names anew; `set_access_with`
  goes. Step 13 planned from its review.
- **2026-12-07** — Step 12 done: the memory of an agent and its notes in a channel are written by
  a controller per document (`MemoryController`, `NotesController`), handed out by their managers.
- **2026-12-07** — Step 13 done: a document holds the access policy, which `Writing` asks before
  it answers that sharing changes nothing, or asks whether new members exist.
- **2026-12-07** — Done: every kind changed through the kernel has a controller - teams, skills
  and artifacts writing as stored, the memory and the notes a controller per document -, its
  manager owning its lifecycle alone; two findings of the last review weighed and left
  (*Decided*). Opened from the steps: issues
  [683](683-rest-handlers-that-replace-a-value-are-named-two-ways.md) and
  [684](684-plugins-keep-their-controllers-past-the-kernels-registry.md).
