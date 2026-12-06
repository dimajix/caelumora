# 640 — The views of stored entities and the access questions are written per kind

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The views of agents, workspaces, projects, groups, skills and artifacts are one navigation written six times with a not-found variant each, `AccessQuestions` and three plugin traits are 25 wrappers that differ in the kind they ask about, and `view/mod.rs` mixes the root of the navigation with the kernel's directory of names and the rule of reaching.

## The problem

- `Views::{agent, agents_of}`, `{workspace, workspaces}`, `{project, projects}`,
  `{group, groups}`, the plugins' `skill/skills`, `artifact/artifacts`, and
  `deleted_{agents,groups,workspaces,projects,sessions}` over the generic `deleted_of`; node types
  `AgentView`, `WorkspaceView`, `GroupView`, `ProjectView` with `of`, `id`, `may_change`,
  `snapshot` and the same `access_snapshots` for whoever may change.
  `ViewError::{SessionNotFound, WorkspaceNotFound, ProjectNotFound, GroupNotFound, AgentNotFound}`
  (`caelumora-api/src/reader.rs:155-166`) beside `StoreError::NotFound { entity, id }`.
- `AccessQuestions` (`caelumora-security/src/access.rs:77-225`) has 19 methods, most
  `check(get|update|delete|custom(KIND, attrs))` differing in the kind; `SkillAccess`,
  `ArtifactAccess` and `MemoryAccess` add six.
- `view/mod.rs` has 1,035 lines of code and 2,033 of tests driving whole sessions; 29 of its 48
  commits since 2026-11-01 touched only the tests. Its code mixes root navigation, the kernel's
  directory of names (`name_of`, `name_and_owner_of`, `group_name`, `access_snapshots`, and a copy
  in `GroupView::snapshot`), deleted listings and the reach rule (`channel_reading`, `Reached`).

## Why it matters

A new kind, or a plugin's kind, writes the navigation, its node, its not-found and its questions
again; AGENTS.md names "many similar methods differing only in the kind they handle" as the sign of
a missing generic.

## Considerations

- An `EntityView` trait (`type Entity: Stored; fn of(Views, Self::Entity) -> Self`) and
  `Views::get/list/deleted::<V>`; one not-found with kind and id. Session, channel and participant
  views stay hand-written: they hold run state and are read by `Reading`.
- One generic question over a kind, `may::<T: Stored>(context, verb, attrs)`; named methods remain
  for what is no verb on one entity. Conflicts with issue [71](71-access-helpers-on-entities.md)
  and 323 cut 3 (`SkillAccess`): the name moves into the verb, so 71's aim - one place, one name -
  holds.
- `view/mod.rs` split into root navigation, the names directory and the reach rule; each test moves
  to the node it tests.

## Done when

- The views of stored entities are one generic node and navigation; access questions about a verb
  on one entity are one generic question; `view/mod.rs` is split by concern.

## Plan

Decided with the maintainer on 2026-12-05. The positions of the problem, checked then:
the per-kind not-found of `ViewError` at `caelumora-api/src/reader.rs:146-157`, `AccessQuestions`
at `caelumora-security/src/access.rs:105-408`; `view/mod.rs` has 1,033 lines of code and 2,057 of
tests.

### Interfaces

One question for a verb on one entity, on `AccessQuestions`, in place of the 17 named per kind
(11 of the kernel, 6 of the plugins' `SkillAccess`, `ArtifactAccess` and `MemoryAccess`, which go)
and of `may_restore` and `may_purge`:

```rust
/// Whether `context` may do `verb` with an entity of kind `T` that has `attributes`.
async fn may<T: Stored>(&self, context: &SecurityContext, verb: Verb, attributes: &SecurityAttributes)
    -> bool;
```

A plugin names its verbs (`USE`, `RECLASSIFY`; artifacts use the kernel's `WRITE`), no questions.
The named questions stay for what is no verb on one entity: `may_read_agent_context`,
`may_read_agent_tools`, `may_read_agent_components`, `may_approve`, `may_retry_message`,
`may_cancel_channel`.

One node of a stored entity, which the nodes of agents, workspaces, projects, groups, skills and
artifacts implement; sessions, channels and participants stay written by hand:

```rust
/// A node of the views that stands for one stored entity, reached by reading it.
#[async_trait]
pub trait EntityView: Sized + Send + Sync {
    /// The kind it stands for.
    type Entity: Stored;
    /// The store its kind is read from, in the viewer's name.
    fn store(views: &Views) -> ViewResult<&dyn EntityStore<Self::Entity>>;
    /// What of its kind is listed to the viewer; all it may read, unless the kind narrows it.
    fn listed(views: &Views) -> Query<<Self::Entity as Stored>::Field> { Query::all() }
    /// The node of `entity`, which the viewer read.
    async fn of(views: Views, entity: Self::Entity) -> Self;
    /// The views it was reached by.
    fn views(&self) -> &Views;
    /// The entity it stands for, as read.
    fn entity(&self) -> &Self::Entity;
    /// Whether the viewer may change it (`Update`).
    async fn may_change(&self) -> bool { /* may::<Self::Entity>(Update) */ }
}

impl Views {
    /// The entity `id` of `V`'s kind as the viewer may read it.
    pub async fn entity<V: EntityView>(&self, id: <V::Entity as Stored>::Id) -> ViewResult<V>;
    /// The entities of `V`'s kind listed to the viewer (`EntityView::listed`).
    pub async fn entities<V: EntityView>(&self) -> ViewResult<Vec<V>>;
    /// Those of them that meet `query` - what lies in a holder, say.
    pub(crate) async fn entities_where<V: EntityView>(&self, query: &Query<…>)
        -> ViewResult<Vec<V>>;
    /// What of `V`'s kind listed to the viewer was deleted, with what the viewer may do with it.
    pub async fn deleted<V: EntityView>(&self) -> ViewResult<Vec<DeletedSnapshot<…>>>;
}
```

One not-found: `ViewError::NotFound { entity: &'static str, id: String }`, as the store's, in place
of `SessionNotFound`, `WorkspaceNotFound`, `ProjectNotFound`, `GroupNotFound` and
`AgentNotFound`; the REST server answers `{entity}_not_found`, as it answers the store's, so that
the codes stay. The plugins' views answer it too; `SkillError::NotFound` and
`ArtifactError::NotFound` stay their managers'.

`view/mod.rs` split by concern: `mod.rs` the root (`Views`, `Viewer`, the sessions and the
generic navigation), `names.rs` the directory of names (`name_of`, `name_and_owner_of`,
`group_name`, `access_snapshots`, `scope_snapshot`, `agent_of`, `deleted_agent_name`,
`agent_removal`), `reach.rs` the rule of reaching (`channel_reading`, `ReadingBasis`, `Reached`,
`may_copy_from`, `privacy_of`); each test moves to the node it tests.

### The steps

1. **One question for a verb on one entity.** `AccessQuestions::may::<T>`; the named questions of
   a verb and `SkillAccess`, `ArtifactAccess`, `MemoryAccess` go. No change of behaviour: every
   question asks the `ActionType` it asked.
2. **One node of a stored entity, one not-found.** `EntityView`, `Views::{entity, entities,
   entities_where, deleted}`; the per-kind methods of `Views` and of `SkillViews` and
   `ArtifactViews` go, as do the per-kind not-founds. Changed: the plugins' views answer
   `ViewError::NotFound` - the REST code stays `skill_not_found`, `artifact_not_found`.
3. **`view/mod.rs` split by concern**, its tests moved to the nodes they test; `GroupView` names
   its members by the directory of names. Changed: a group's deleted agent is named as everywhere
   else, by the name it had.

Each step names the documents it changes: CODING-GUIDELINES (*Rules for every change*, the rule of
access questions), SECURITY (*Access questions*, *Views*), PATTERNS (*A plugin extends*), PLUGINS,
SKILLS.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T1.4).
- **2026-12-05** — Planned with the maintainer (*Plan*): the question takes the attributes, not
  the entity, since an artifact's version and a running session are asked about by attributes
  alone; `ArtifactView` is a node like the others, so that `EntityView::of` is `async`; the
  generic navigation is named `entity`, `entities`, `deleted`. The decisions of issue 71 (option
  C, a named question per kind) and of issue 323, cut 3 (the skill questions in a plugin trait),
  are reopened so: what they wanted - one place, one name for each question - holds still, since
  the name moves into the verb.
- **2026-12-05** — Step 1 done: one question for a verb on one entity (`AccessQuestions::may`),
  asked of every kind, the kernel's and the plugins'; the named questions of a verb,
  `may_restore`, `may_purge` and the plugin traits `SkillAccess`, `ArtifactAccess` and
  `MemoryAccess` are gone. The access modules of skills and memory hold their verb alone (`USE`,
  `RECLASSIFY`), that of artifacts, which has none, is gone. The question of joining a session,
  asked by `check` past `AccessQuestions`, is asked by `may` too. No change of behaviour.
- **2026-12-05** — Step 2 decided with the maintainer: `EntityView::of` stays public - plugins are
  trusted, and a proof of reading would be a type of its own for no caller that needs it -;
  `listed` is `async` and may fail, since the artifacts listed to a viewer are found by
  `Views::subjects`, and serves `deleted` too; `entities_where` is public, so that a plugin lists
  what lies in a project as the kernel does.
- **2026-12-05** — Step 2 done: one node of a stored entity (`EntityView`, in `view/entity.rs`),
  which the nodes of agents, workspaces, projects, groups, skills and artifacts implement, and the
  navigation by it (`Views::entity`, `entities`, `entities_where`, `deleted`); the per-kind methods
  of `Views`, `SkillViews` and `ArtifactViews` go, those two keeping their manager alone, as do
  `ArtifactView::artifact` and `ProjectView::views`, which the node's `entity` and `views` are.
  One not-found, `ViewError::NotFound { entity, id }`, for the five per kind - a session's too.
  `Views::subjects` lists the viewer's teams through the nodes of groups, and `deleted_of` is the
  views' own. The artifacts published in a channel are still cut to its versions before each is
  asked whether it may be read, so that no version of another channel is asked about. Changed:
  the plugins' views answer `ViewError::NotFound`, and without the plugin `Failed` - the REST codes
  stay `skill_not_found`, `artifact_not_found` and a server error; what was deleted is listed by
  what is listed of its kind, so the deleted teams by `teams_of` the viewer, the deleted artifacts
  by owner or name - the same for a user, since only the owner reads what was deleted, fewer for a
  context of the system. Held by tests: a skill reached, listed and listed deleted, and not found
  by a stranger; the deleted teams and artifacts listed to their owner alone.
- **2026-12-05** — Step 3 done: `view/mod.rs` split by concern - the root (`Views`, `Viewer`, the
  sessions, `subjects`, what was deleted), the directory of names (`names.rs`), the rule of
  reaching (`reach.rs`, with `Views::channel_of` and what it answers, `Reached`, beside
  `channel_reading`) -, each test of it moved to the node it tests, the helpers they share in
  `view/testing.rs`. `Views::sessions_of` is `sessions_where`, as `entities_where` is named.
  `GroupView` calls its members, and the entries of an access list their users, by the directory
  (`Views::name_of`). Changed: a group's deleted agent is called by the name it had, as everywhere
  else, held by a test. The issue's *Done when* is met.
- **2026-12-06** — Done. Reported beside step 3 and left as they are: the doc of
  `Views::outbox_manager`, which begins with a sentence of `controller_manager`'s; SECURITY.md,
  which has `Views::channel_of` answer `None` where it answers `Reached`; the doc of `Views` and
  PLUGINS.md, which name `channel_reading`, private to the kernel, among what a plugin's views are
  built of.
