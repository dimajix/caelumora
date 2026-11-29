# Architecture review of the core - 2026-11-29

Review of the crates `caelumora-domain`, `caelumora-api`, `caelumora-kernel`, `caelumora-store`
and `caelumora-security`, on `main` at `bdba2710`, with the crates around them as callers. Nothing
in the repository was changed, no issue was opened. The review proposes; every decision listed in
[section 11](#11-decisions-for-the-maintainer) is the maintainer's.

## 0. Summary

**The question.** Work on the project kept changing the core and its interfaces. Is that a sign
that concepts and interfaces are not mature - too special, not general enough - and where would a
generalisation simplify the architecture?

**The answer in one paragraph.** Partly yes. Since the crates got their names (2026-11-01), half of
all commits touched the core, and 107 of the 294 core commits that name an issue belong to
refactorings - more than a third of the work on the core went into reshaping it. The churn has
three causes, and only one of them is "too special" (no measurement weighs them against each
other):

1. **Facts held in several places.** A new axis - threads (602), the owner's reasoning for context
   readers (628/630), a new event kind (621) - had to be threaded through every holder of the same
   fact: who takes part in a thread is kept in four places, who may see a message is decided by
   method pairs on five types, one happening has four representations.
2. **Missing generics for what every kind has.** The store's bookkeeping, name/description/access,
   the lifecycle with what lies behind and in a scope, the views, the access questions are written
   per kind. A new store concern touched 70 files (492) or the same 13 lines in 13 kinds (498).
3. **Ownership moving to its place, and tests coupled to the how.** 593 (procedures), 516/517 (the
   trust boundary), 601 were the architecture maturing, and most of that is done. But the security
   suite asserts literal question transcripts and the views' tests drive whole sessions, so a
   behaviour-preserving refactoring shows up as dozens of changed tests.

The generalisations that would have absorbed most of the churn are few: **one machinery for entity
kinds**, **one actor contract with capabilities instead of kinds**, **one operation model for
tools and commands**, **one recorded envelope with one audience projection**, and **one owner per
runtime fact in the channel**. Procedures, views, controllers, components and the kernel/library
cut are sound concepts; they need sharper definitions and generic helpers, not replacement.

**The ten themes, ranked by what they remove:**

| # | Theme | Removes (examples) | Cost | Confidence | Conflicts |
|---|---|---|---|---|---|
| T1 | [One machinery for entity kinds](#t1-one-machinery-for-entity-kinds) | store record in 15 kinds, 2×7 controller methods, 15 update variants, 5 cooperating lifecycle pieces, ~20 access questions, 4 view types' boilerplate | medium, stepwise | high | 323 cut 3, 71, 461 (partly) |
| T2 | [The actor is a member; turns are a capability](#t2-the-actor-is-a-member-turns-are-a-capability) | 10 agent methods on every actor, `Any` downcasts, ~12 kind checks in the channel, 12 repeated `initiator` parameters | medium | medium-high | 516 decisions 9/13 (names), 594 D2 |
| T3 | [One operation model for tools and commands](#t3-one-operation-model-for-tools-and-commands) | 7 pairs of parallel types, ≥4 duplicate tool/command pairs, the command turn | medium-large | high (diagnosis), medium (shape) | **28**, 583 (open point) |
| T4 | [Approvals and questions are one *ask*](#t4-approvals-and-questions-are-one-ask) | 2 request types, ~10 events → ~5, 2 registries | high | medium | none |
| T5 | [One record of what happened](#t5-one-record-of-what-happened) | `HistoryEntry` (37 variants), 2 mapping functions, 37 digest schemes, audience method pairs at 5 levels | large | medium-high | **223**, 211, 395 |
| T6 | [One owner per fact in the running channel](#t6-one-owner-per-fact-in-the-running-channel) | 4 mirrors of thread membership, two concurrency models, a 185-line admission match | medium | high (problem), medium (cut) | 557 T3, 174 |
| T7 | [Procedures: sharpen the definition, generalise the steps](#t7-procedures-sharpen-the-definition-generalise-the-steps) | 4 participation procedures → 2, 3×3 cascade bodies, 10 copies of "open the session" | small-medium | high | 593 (wording, hold) |
| T8 | [One containment address](#t8-one-containment-address) | 7 of 12 addressing schemes | large | medium | 335, decides 556 |
| T9 | [The security model: fewer special acts, assert outcomes](#t9-the-security-model-fewer-special-acts-assert-outcomes) | 9 of 20 kernel acts, most literal transcripts | medium-large | high (cost), medium (remedy) | **198**, 323 cut 1, 133 (question) |
| T10 | [Names and small cleanups](#t10-names-and-small-cleanups) | ~15 collisions, dead code, an inconsistent registry | small | high | 525 (kept API) |

The reviewers' full reports, with the file and line of every finding, and the list of every place
the core tells users from agents, are kept as raw material in
[2026-11-29-architecture-review/](2026-11-29-architecture-review/).

## 1. Assignment and method

**Asked:** an architecture review of the core - similar concepts that a generalisation can unify,
large types that can be split, clear responsibilities, sensible cuts, general public interfaces,
apt and consistent names -, with the entities actors; sessions, channels, threads; events, messages
and attachments; projects and workspaces at the centre, users and agents interchangeable where no
technical reason forbids it, commands possibly offered to agents. The implementation concepts
events, views, controllers, components, the kernel/library cut and procedures are assessed as
such. Existing decisions, the security model included, may be questioned; stored data may break.
The answer is a target picture with a migration path.

**How.** Seven reviewers, each one concept across all five crates, read the docs on their subject
and the production code of their area in full, the tests for setup weight only: actors and
runtimes; the running channel; lifecycle, managers, controllers and procedures; events, messages
and records; security and views; components, the API and commands; projects, workspaces and stores.
Each listed responsibilities, families of near-identical code, names, the change history of its
main files, and checked its proposals against the issues for recorded decisions. Their reports are
the evidence behind this one; their findings are listed in
[Appendix A](#appendix-a-findings-by-area).

**Verified by me.** The claims that carry a theme were checked in the code:

- the `Actor` trait's methods (`caelumora-api/src/actor.rs:46-173`);
- `CommandContext::issuer: &UserActor` (`caelumora-kernel/src/command/mod.rs:80`);
- the six bookkeeping methods of `Stored` (`caelumora-domain/src/store/mod.rs:254-273`) and their 21
  implementations;
- `HistoryEntry` with 37 variants beside `ActorEvent` with 50, `Envelope::entry`
  (`envelope.rs:237`) and `HistoryEntry::event` (`entry.rs:728`);
- `ChannelLoop`'s 20 fields, one of them for tests;
- `ActorRuntime`'s 28 methods, 12 taking `initiator`, 9 of those also `classification`;
- `Backends::register` replacing silently (`caelumora-kernel/src/backend.rs:158-174`);
- `Moderator` `pub(crate)` with one production implementation;
- `MessageEvent::EndOfTurn` never constructed;
- `Message::is_a_persons_call` testing the role (`message.rs:380`);
- `Clearance::sees` (`clearance.rs:25`) against `Classification::flows_to`
  (`classification.rs:187`);
- `CommandRequested` and `NudgeRequested` admitted from users alone (`run.rs:1044-1059`);
- `SessionLoop::update_workspace` asking the policy and storing (`session/mod.rs:541`);
- `ProjectController` and `WorkspaceController` sharing their attribute methods;
- `AccessQuestions` with 19 methods;
- seven copies of `store_error`;
- `HistoryStore::answer` (`caelumora-store/src/history.rs:86`).

I read the decision text of the issues that carry the main proposals: 28, 133, 174, 198, 211,
223, 323 (cut 1), 557 (T1-T6 and the rule on threads at the line), 594 (D2); and checked the
decisions of 65, 71, 335 and 593 (the guards beside the procedures) by their status and decision
lines. That 520 put the model's facets into the API is the components reviewer's reading. Everything
else is the reviewers', marked so where it matters.

**Not covered.** The plugin crates, `caelumora-agents`, the REST server, the web UI and the TUI only
as callers, sampled. Nothing was run; behaviour claims rest on reading. Construction patterns and
error types got a short pass only (T10).

**Earlier reviews.** The structure reviews of 2026-09-28 and 2026-09-30 and their epics (74, 151)
are done. Two of their themes return here in a new form: `AgentChannelState` mixing what lasts with
the turn's rules (2026-09-28, §3; here T5), and the asymmetry of commands and tools, which they left
standing with issue 28 as its reason (here T3). A theme that returns after its refactoring is a
sign that the refactoring treated a symptom.

## 2. Why the core keeps changing

**The window.** The core crates carry their names since the rename of 2026-11-01/02 (516, 522).
Since then, 315 of 662 commits touched the core - half of all work. Per-file counts without
`--follow` therefore cover four weeks: `channel/run.rs` 67, `channel/participants.rs` 61,
`session/manager.rs` 53, `channel/mod.rs` 49, `view/mod.rs` 48. With `--follow` across the renames,
among the most changed are the kernel's security suite (293 commits since 2026-10-02),
`view/mod.rs` (252 since 2026-10-01), `domain/agent/channel_state.rs` (235 since 2026-04-24),
`kernel/kernel/builder.rs` (228), `kernel/actor/user.rs` (178) and `session/manager.rs` (157).

**By issue.** 294 of the 315 core commits name an issue. By area: code structure 94, sessions and
channels 67, user interaction 64, context and knowledge 33, the rest below 15. By type: feature
149, refactoring 107, bug 23, question 15. The issues with most core commits: 593 (32, how
lifecycle changes are guarded), 602 and 567 (14 each), 586 (11), 590, 560, 557, 554 and 526 (9
each).

**What a change cost.** Measured on single commits and issues (reviewers' measurements):

| Change | Files | What had to change |
|---|---|---|
| 492, every write judged on its revision | 70 | a field and two methods in every kind |
| 498, deleting and purging recorded apart | 28 | the same 13 lines in 13 kinds |
| 621, one new event kind (`ffebf009`) | 26 | two enums, ~13 exhaustive matches, a digest scheme, REST, two frontends |
| 630, one new audience for reasoning (`ee738a02`) | 27 | method pairs on `Message`, `ActorEvent`, `Envelope`, `HistoryEntry`, store flags, the reader |
| 602, an actor in several threads | 14 core commits | the `Actor` trait every actor implements, four holders of thread membership, two new procedures |
| 593, procedures | 32 commits | 7 of its 14 security-suite commits changed literal transcripts with unchanged outcomes |

**Diagnosis.** Of the drivers, three are structural and could have been absorbed:

- **Per-kind fan-out.** A concern every kind has - a revision, a removal mark, a name change, a
  lifecycle hook - is written into every kind (T1). Every such change is as wide as the number of
  kinds.
- **One fact, several holders.** A new axis has to visit every holder: thread membership (four
  places, T6), audience (five types, T5), user-or-agent (decided by kind at ~60 sites, of which ~10
  without reason, T2).
- **Tests coupled to the how.** The security suite (6,626 + 4,726 lines) asserts the exact ordered
  questions; 38 of its 86 commits since the rename changed transcript lines. `view/mod.rs` has
  1,035 lines of code and 2,033 of tests that drive whole sessions; 29 of its 48 commits touched
  only the tests (T9).

What could not have been avoided: 602 (a new concept), 593 and 516/517 (ownership moving where it
belongs - the executor and the trust boundary themselves have been stable since), and features that
add a genuinely new field.

**Large types, by production lines.** The file sizes overstate the problem; much of it is tests.

| Type | File | Production lines | Note |
|---|---|---|---|
| `ChannelLoop` | `kernel/channel/` (8 files) | ~130 functions, 19 fields (+1 for tests); `run.rs` 1,582 of 4,539 | the one real god object |
| procedures | `kernel/procedure/session.rs`, `participant.rs` | ~1,277 and ~1,188 | many types, one file each |
| `Views` and its root | `kernel/view/mod.rs` | 1,035 of 3,068 | a service locator of 15 fields |
| `AgentChannelState` | `domain/agent/channel_state.rs` | 935 of 2,904 | the agent side's rules in the domain |
| `ComponentRegistry` | `kernel/component/registry.rs` | ~800 of 1,805 | a registry and a planner |
| `Kernel` | `kernel/kernel/mod.rs` | 31 accessors | a service locator, justified for procedures |
| `Envelope` | `domain/actor/envelope.rs` | ~600 | five concerns in one impl |
| `Message` | `domain/message.rs` | ~600, 23 fields | six stages of a message's life |

## 3. The target picture

### 3.1 What it is about

Asked of each thing "what is this really?", the core reduces to five concepts and their operations:

| Concept | What it is | Its general operations | Today spread over |
|---|---|---|---|
| **Actor** | someone who takes part: a person (principal) or an agent (its owner's delegate) | be taken in, hear, speak in its own name, end | `Actor` (agent-shaped), `UserActor`, kind checks, `ActorRuntime` (agent-only) |
| **Conversation place** | session ⊃ channel ⊃ thread: who takes part where, and the record | take in, let go, record, deliver | `Session`/`Channel` membership code twice, four holders of thread membership, `ComingIn`/`Entry`/`ThreadEntry` |
| **Record** | what happened: an event, addressed, recorded with whom it reached, seen by each reader as they may | append, project for a reader | `ActorEvent`, `Envelope`, `HistoryEntry`, `Recorded`, audience method pairs |
| **Operation** | something an actor may invoke, by a model's call or a person's line, checked, carried out, recorded | describe, admit, carry out, answer | `Tool`, `AgentCommand`, `ActivityProvider`, `ChannelCommand`, `TerminalCommand`, two description models |
| **Holder** | an owned, shared, classified container: a project of entities, a workspace of files, a session or channel scope | create, change attributes, share, delete with what lies in it | per-kind managers, controllers, views, access questions |

The difference between users and agents that remains essential is one: **a person is a principal,
an agent acts with its owner's rights** - the four-field `SecurityContext` (caller, owner,
principal, initiator) already models it. From it follow the rules of human judgement: only a person
approves (an agent would approve its siblings' calls), only a person answers questions in person,
and only a person reads an agent's context live (an agent would pass it on). Everything else that
differs is a capability (has turns, watches a frontend) or a policy, and should be keyed as such.

### 3.2 The implementation concepts

| Concept | Verdict | What changes |
|---|---|---|
| **Events** | Two concepts, rightly apart: the bus announces entity changes (lossy, resync, process-wide); the channel delivers conversation (recorded first, replayed, per thread). | The channel's record becomes the event itself (T5); the bus gets one generic custom announcement instead of one method per name. |
| **Views** | Sound: one navigation, an access question per step. | Stored-entity nodes become one generic node (T1); `view/mod.rs` split by concern; views stop handing out running loops. |
| **Controllers** | Sound: `LiveDocument`/`Writing` is a good generic. | Attribute changes and the registry of shared controllers become generic (T1); `PersonalityController` is no writer and is renamed. |
| **Components** | Sound: wiring by type, facets, kinds. | `ComponentRegistry` split into registry and planner; one rule for "registered once" across all registries. |
| **Kernel / library** | The crate cut is cheap and worth it. | The API holds the boundary alone (model facets to their plugin); `ActorRuntime` becomes per-work; the guarantee "trusted for nothing" is restated (T9). |
| **Procedures** | The mechanism is mature; the definition and the vocabulary above it are not. | Defined as "a guarded structural change"; steps within a session as a type; participation in a place as one pair (T7). |

### 3.3 Concepts removed and added

| Removed or merged | Added |
|---|---|
| per-kind store bookkeeping, `Deleted<T>` duplicate mark | `Record` (the store's record of a document) |
| `KeptBehind`, `KeepsBehind`, `ScopeMember::remove_behind`, public `ScopeHolders`, own-project lifecycle helpers, `purge_channel` | behind-hooks, holder guard and companion group on `Lifecycle<T>` |
| per-kind `NameChanged`/`DescriptionChanged`/`AccessChanged`, 2×7 controller methods | generic attribute changes on `LiveDocument` |
| four stored-entity view types' boilerplate, 5 `ViewError::*NotFound`, ~20 `AccessQuestions` | `EntityView`, one generic question over a kind |
| 10 agent methods on `Actor`, `Any` downcasts | a `Turns` facet |
| `initiator`/`classification` on 12 methods | a per-work runtime |
| `AgentCommand`, the command turn, `CommandDescription` and its six partners | one operation description; a person's invocation is a call |
| `ApprovalRequest`/`QuestionRequest` and ~5 parallel events | `Ask` |
| `HistoryEntry`, `Envelope::entry`, `HistoryEntry::event`, 37 digest schemes | the recorded envelope (`Recorded` holding the event) |
| `published`/`published_with_reasoning`/`for_context_readers` pairs | one audience tier, one projection |
| `Moderator` as a facet, `ModeratorActors`, `Routing::audience` | - (the runtime `Thread` owns its members) |
| `DelegateActor`, `ActorId::Delegate`, `Carrying` (if T6.4 holds) | delegation effects followed by the channel |
| `TakeIntoThread`, `LetGoFromThread`, three entry enums | `TakeIn`/`LetGo` over a locator |
| 7 addressing schemes | `Locator` |
| 9 kernel acts as `ActionType` variants | kernel `CustomVerb`s |

### 3.4 The entities named as the centre

- **Actors.** The right centre, but today the concept is shaped like an agent (`Actor`,
  `ActorRuntime`) and differences are keyed by kind. Target: member plus capabilities (T2); the one
  essential difference is principal vs delegate.
- **Sessions, channels, threads.** Three concepts, not one recursive one: the session is the
  working group and the unit that runs, the channel the boundary of security and record, the thread
  a conversation without a boundary of its own (557). What they share is a membership (session and
  channel: one `Membership` value) and participation as one pair of procedures over a locator (T6,
  T7, T8).
- **Events, messages, attachments.** Events and messages are one record seen at three moments
  (T5). Attachments are well cut: no entity, part of their message, their content's lifecycle the
  `AttachmentManager`'s (kept, claimed, removed with the history); the only proposals touching them
  are the per-copy transient fields on `ContentRef` and content keys as locators (T8).
- **Project and workspace.** Two concepts: a project holds entities by name, a workspace files by
  path; merging them would make a project choose a storage, which 467 rejected for good reasons.
  What they share - the header of a named, owned, shared entity and its attribute operations - goes
  generic with T1. The generalisation that is missing is workspaces (and skills, personalities)
  lying in a project's scope, the direction 467 itself names; with T1 that needs no new mechanism.
  The session's own project is a justified specialisation under 467, at a visible cost (question 10
  of section 11).

## 4. The themes

Each theme: the concept behind it, the evidence (**V** verified by me, **R** reported by a
reviewer), the proposal, what it replaces against what it adds, the recorded decisions it touches,
and which steps restructure without behaviour change (**S**) and which change behaviour (**B**).

### T1. One machinery for entity kinds

**The concept.** Every stored kind has an identity, a record of its writes, a name in a scope,
perhaps a description and an access list, a lifecycle with what lies in its scope and behind it, a
view, and access questions. Today each kind writes each of these itself.

**Evidence.**

- **V** `Stored` asks every kind for `deleted`, `set_deleted`, `revision`, `set_revision`,
  `purging`, `set_purging` (`domain/store/mod.rs:254-273`): 21 implementations, the same three
  fields with serde attributes in each. `Document` copies them again (`store/documents.rs:57-86`,
  built twice), `Deleted<T>` carries the mark a third time. STORAGE.md says "the mark is the
  storage's, not a field of the kind's" - the code contradicts it.
- **V** `ProjectController` and `WorkspaceController` share `update_name`, `update_description`,
  `update_access`, `share`, `process_global_event`; `ArtifactManager` has a third access setter.
  **R** `NameChanged` stands in 8 update enums, `DescriptionChanged` in 4, `AccessChanged` in 3.
- **R** A kind's lifecycle is completed by five pieces assembled by hand: `Lifecycle` stores and
  announces, `ScopeHolders` guards the holder, `ScopeMember::remove_behind` and `KeptBehind` remove
  what lies behind (one concept, two names), and the companion group is ordered by hand at 61
  call sites (`keep_participants`, `delete_participants`, ...). Hence five near-identical manager
  lifecycles (agent, workspace, skill, artifact, team), `ProjectManager::make_own/discard_own/
  purge_own`, `SessionManager::purge_channel`.
- **R** The stored-entity views - agent, workspace, project, group, and the plugins' skill and
  artifact - are one navigation written six times; `ViewError` has five per-kind `NotFound`
  beside the generic `StoreError::NotFound { entity, id }`. **V** seven copies of `store_error`.
- **V** `AccessQuestions` has 19 methods, most `check(get|update|delete(KIND, attrs))` differing
  in the kind; the plugins add three traits of their own.
- **R** The registry of shared controllers is get-or-load copied five times; the revision retry
  loop four times.

**Proposal.**

1. **S** A `Record` type in `caelumora_domain::store` (revision, removal, purging). Step A: each
   kind holds it as one flattened field, `Stored` asks `record()`/`record_mut()` - no change to
   stored data. Step B, optional: the entity no longer carries it; the store hands out record and
   entity together, which replaces `Deleted<T>`.
2. **S** Generic attribute changes on `LiveDocument`/`Writing`: rename, describe, set access,
   share, unshare, and taking over a change made elsewhere, over the traits the domain almost has
   (`Scoped`, `SecuredMut`, a `Described`). Each kind's update enum keeps only what is its own
   (classification, members, lift, version). One generic retry for revisions. One registry of
   shared controllers (`Registry<K, C>`).
3. **S** `Lifecycle<T>` made complete: it holds the kind's behind-hooks (the owner's and the
   plugins' alike), the holder guard for scoped kinds, and an optional companion group, so that
   `create`, `delete`, `restore` and `purge` do everything. `KernelBuilder` gets one hook
   registration instead of `scope_member` and `keeps_behind`.
4. **S** An `EntityView` trait and `Views::get/list/deleted::<V>`; one generic access question
   over a kind (`may::<T: Stored>(context, verb, attrs)`), named methods only for what is no verb on
   one entity.

**Replaces / adds.** Replaces ~360 lines of accessors, 15 update variants, 2×7 controller methods,
three behind-concepts, five manager bodies, ~14 view methods and five error variants, ~20 access
methods and three plugin traits. Adds `Record`, a behind-hook trait, `EntityView`, a `Described`
trait. Every future store concern, attribute or kind touches one place.

**Decisions touched.** 323 cut 3 and 71 (one named question per place, `SkillAccess`): the name
moves into the verb, so 71's aim - one place, one name - holds. 461 rejected a generic member that
calls the managers' operations; this goes the other way (the managers' operations become the
generic's). 593 R3c made `Lifecycle` the one place - this completes it. 358 and 499 expected the
generic attribute handling and did not finish it.

**Cost.** Medium, in four independent steps, each a refactoring of its own. Step 1A and 2 are
mechanical; 3 touches plugins (skills, artifacts, memory, notes); 4 touches the plugins' view
extensions.

### T2. The actor is a member; turns are a capability

**The concept.** An actor is a member of a channel: identified, heard, speaking in its own name,
ended. Having turns - being asked, cancelled, retried, interrupted - is what an agent can do. A
person's frontend watches the whole channel. These are capabilities, not kinds.

**Evidence.**

- **V** `Actor` (`api/actor.rs:46-173`) has 19 methods; 10 are an agent's (`tool_sets`,
  `components`, `commands`, `wakeup`, `cancel`, `takes_part_in_several_threads`,
  `interrupt_tool_call`, `turn_under_way`, `answering_in`, `retry_turn`) with "none for a user, an
  approver" defaults; `state()` returns an agent's turn step. **R** `UserActor`, `ApproverActor`
  and `DelegateActor` override none of them; `Actor: Any` exists for two downcasts; 6 of the 10
  commits to `actor.rs` since the API exists changed these methods (602 twice in a row, 611, 595,
  583) - each an edit of every actor for behaviour only agents have.
- **V** `ActorRuntime` has 28 methods; 12 take `initiator`, 9 of them also `classification` - the
  piece of work, which `Situation` and `Turn` curry back together. `secrets(initiator)` binds once:
  two styles for one concept. **R** The trait is agent-only by its methods (`agent()`,
  `personality()`, `load_channel_state() -> AgentChannelState`), while `ParticipantRuntime` serves
  the approver, which is no participant, and the user's actor calls ~10 `ChannelLoop` methods
  directly.
- **R** About 60 sites branch on user or agent (the list:
  [actors-branch-sites.txt](2026-11-29-architecture-review/actors-branch-sites.txt) and §6 of the
  actors report). ~25 pick the right store or controller (technical), ~20 follow from the
  principal/delegate model or human judgement (justified). Two are recorded decisions that this
  review proposes to reopen: a mentioned user is not asked while a mentioned agent is (594 D2), and
  a person opens a thread only at the line (557, "a person branches once"). The rest have no stated
  reason: the nudge restricted to users, `Addressee::Handle` asked only of users,
  `ApprovalRequest::agent_id` typed as an agent though a person makes calls since 587, user
  deletion not followed as agent deletion is, and the typings of `Actor` and `CommandContext`.
- **V** `Message::is_a_persons_call` is `role == MessageRole::User && !tool_calls.is_empty()`: the
  kernel's record decides "person" by the chat role of a model (more in T5).
- **R** In the channel, `Recipients { users, agents }` is stored in every history entry; what it
  means is *watchers* (a frontend that shows everything) and *hearers* (who take in their threads).
  Turn events are admitted "from an agent" where "from something with turns" is meant.

**Proposal.** One shape, reconciling three reviewers:

1. **S** `Actor` keeps what every member is: `id`, `name`, `describe`, `event_filter`, `run`,
   `heard`, `stop`, and `leave` (renamed, see T10). A facet `fn turns(&self) -> Option<&dyn Turns>`
   takes `state`, `wakeup`, `cancel`, `retry_turn`, `interrupt_tool_call`, `turn_under_way`,
   `answering_in`, `takes_part_in_several_threads`, `tool_sets`, `components`, `commands`.
   `ActorState` becomes the facet's (`TurnStep`). The channel keeps typed handles to its user
   actors beside the `dyn Actor` table, so `Any` leaves the trait.
2. **S** `ActorRuntime` keeps identity, threads, the actor's state, `build_components`, `prompts`;
   `fn work(&self, work: &Work) -> Arc<dyn WorkRuntime>` returns the per-work interface (readers,
   writers, content, the kernel's decisions, `commit_staged`). The kernel still builds the context
   at every call, so 516 holds.
3. **B** The channel keys by capability: *answers* (has `Turns`: may send turn events, is a policy
   candidate, its messages count hops) and *watches* (a person's frontend: given the whole channel,
   told notices). `Recipients { watchers, hearers }`. The behaviour of 557 D5 is kept; only its key
   changes.
4. Each of the ~10 unreasoned differences becomes either a written reason at its check or a
   change - a decision per difference, listed in [section 11](#11-decisions-for-the-maintainer).

Not proposed: users and agents as one entity kind (a principal from an identity provider is not a
delegate made by a manager); agents approving; letting the user's actor run on `ActorRuntime` now -
worth it once a second bridge actor (a messenger contact, 614/618) is built, since `UserActor` and
`ExternalAgentActor` are already the same concept: a bridge to a party outside.

**Replaces / adds.** Replaces 10 defaulted methods, three `Idle` stubs, the downcasts, 12 parameter
pairs on both sides of the boundary, ~12 kind checks in the channel. Adds `Turns`, `WorkRuntime`.

**Decisions touched.** 516 decisions 9 and 13 chose the runtime names "as other actors of
applications may come"; the split keeps the names and narrows the traits.

### T3. One operation model for tools and commands

**The concept.** An operation an actor may invoke: described, with typed parameters, checked,
carried out, answered and recorded. Who invokes it - a model by a tool call, a person by a command
line, the agent itself when something is due - is a property of the invocation, not of the
operation.

**Evidence.**

- **R** `Tool::execute(params, answers, &mut Turn)`, `AgentCommand::execute(args, &mut Turn)` and
  `ActivityProvider::carry_out(&mut Turn)` all run in an agent's turn; they differ only by who
  triggers them. The same capability is written twice: `/skill`↔`load_skill`,
  `/skills`↔`list_skills`, `/subagent`↔`start_subagent`, `/compact`↔the compaction activity,
  `/workspace run`↔`run_command` - each with its own error translation.
- **R** The two description models were born the same day (583, 584): seven type pairs
  (`ToolDescription`/`CommandDescription`, parameters, visibility, output, error, set, executor)
  and five policy actions for invoking (`ShowCommand`, `ExecuteCommand`, `ShowAgentCommand`,
  `ExecuteAgentCommand`, `CallTool`).
- **R** An agent command's answer is not classified or withheld as a tool's result is
  (COMMANDS.md); the safety of `/memory` or `/private-notes` rests on each command reading only
  through readers.
- **V** `CommandContext::issuer` is `&UserActor`; **R** the 23 channel commands use of it only the
  security context (~20×), the id (3×) and sending in its own name (2×) - all of which an agent's
  actor has. **V** `CommandRequested` is admitted from users alone (`run.rs:1044-1046`).
- **R** Issue 587 already records a person's `/workspace run` as a `ToolCall`: the precedent.

**Proposal.**

1. **S** One description of an operation: name, short forms, description, typed parameters (the
   `ToolParameters` tree with an optional kind hint and the order and keyword of each parameter for
   the line form), and policy flags. A generic parser turns a command line into the argument object;
   `/help`, completion and the model's tool list are written from the same data; one set finds by
   name and refuses collisions.
2. **S** `CommandContext::issuer` becomes the acting participant (id, security context, a sender
   in its own name).
3. **B** Operations in an agent's turn become one trait. A person's request is a call made in the
   request's context, run by the `ToolExecutor` with the same classification and withholding of its
   result; an activity is a trigger that invokes one of its component's operations. The command
   turn and its three events go.
4. **B** The session's channel commands are offered to agents as an operation set through one
   kernel extension, so that the kernel keeps running them; a model invoking `/channel delete` goes
   through approval like any call.

**Admission.** `CallTool` answers yes under `OwnershipPolicy`; the real decision on a call is the
approval rules. Folding `ExecuteAgentCommand` into `CallTool` would lose its `owners_only` check
(today: anyone the agent's list lets read it). The invocation action must therefore carry the
invoker and the flag - one `ActionType` for invoking an operation, decided by the policy with who
invokes it - and the approval rules should be named as the third policy they are (T9).

**Replaces / adds.** Replaces `AgentCommand`, `ActivityProvider::carry_out`, `ActivityError`, the
command turn, `CommandDescription`, `CommandParameter`, `ParameterKind`, `CommandVisibility`, two
of five actions, ≥4 duplicate pairs and their double error translations. Adds a parser and an
invoker in the call's context.

**Decisions touched.** **Issue 28**: "Commands are for users, tools for agents. Letting the model
invoke commands would re-open every question about approvals that tools already answer." Its other
reason, "no `TurnContext`", stopped holding for agent commands with 269. Dressing a command as a
tool call answers 28's concern - the call goes through the approvals - rather than reopening it.
Issue 583 asked for "commands and tools stay different, with the reason named"; none was recorded.
Channel commands keep their own run context (channel and session, not a turn); only description,
issuer and invocation are unified.

**Cost.** Steps 1-2 medium; 3 medium-large (7 agent commands, 3 activities, the executor, stored
`CommandExecuted` entries); 4 large and of low priority until agents are to coordinate sessions
(612, 617, 618).

### T4. Approvals and questions are one *ask*

**The concept.** A call waits for people: the request is put, answered, declined, withdrawn or
decided. Two deciders remain: the approver, by a strategy over who may approve; the asking agent,
by the first answer of those asked.

**Evidence (R).** `ApprovalRequest` and `QuestionRequest` share six fields; ~10 `ActorEvent`
variants follow parallel lifecycles; `UserActor` keeps two registries (594/603 built the approval
registry after the question registry); `Turn` has two `pending_*`; parallel arms in
`Envelope::concerns`, `ActorEvent::is_waited_for` and `HistoryEntry::recipients`. The terms are
inconsistent: `ActorState::WaitingForUser` covers both, `ToolCallStatus::WaitingUser` only
questions.

**Proposal (B).** One `Ask { id, place, asker: ActorId, tool_call, kind }` with
`kind: Approval { .. } | Questions(..)`; events put, answered, withdrawn/closed, decided; one
user-side registry; one count of what waits. `asker: ActorId` also covers a person's call (587).
The deciders stay two; sensitivity stays a property of questions.

**Replaces / adds.** Two request types, ~5 events, a registry, a `pending_*`, four sets of parallel
arms; adds `Ask`. **Cost.** High: wire and stored formats, both frontends, the tool executor.
**Decisions touched.** None recorded.

### T5. One record of what happened

**The concept.** An event is said, travels with its causal head, and is recorded with whom it
reached; each reader is given it as they may see it. That is one thing at three moments. The
transcript is a second, essential log: the agent's record of what its model saw (516, 387, 602).

**Evidence.**

- **V** `HistoryEntry` (37 variants) mirrors `ActorEvent` (50); `Envelope::entry`
  (`envelope.rs:237`) and `HistoryEntry::event` (`entry.rs:728`) convert back and forth.
  **R** `Recorded` stores the envelope's head beside the entry, and the fields every entry variant
  adds (`actor`, `by`, `by_name`, `at`, `issuer`) are, for every variant traced, the head's sender,
  sender name, timestamp and initiator; the exceptions are three. About 13 exhaustive matches and
  37 digest schemes follow, and nothing recomputes or verifies the history digest.
- **R** Who may see what is a set of parallel methods: `published`, `published_with_reasoning`,
  `for_context_readers` on `Message`, `ActorEvent`, `Envelope`, `HistoryEntry`, and two booleans
  on `KeptItem` and in `HistoryField`. The channel applies the rule live by its own mechanism
  (`context_readers` cache, three branches in `route_event`), the history by
  `Recorded::as_seen_by` - although 628 decided "one rule, `Recorded::as_seen_by`".
- **V/R** A person is told from the chat role (`is_a_persons_call`); hearing rewrites the role
  (`as_heard`). `Message` serves six stages (said, heard, transcript copy, stored with provenance,
  streaming piece, notice) with 23 fields.
- **R** `AgentChannelState` (935 production lines) holds the agent side's turn-recording rules
  (`perceive`, `said`, `give_parts`, `compact`, `retried`, ...): every production caller of these
  is on the agent side. It imports `ContextResolver`, which imports it - a cycle.
- **R** Smaller: `Intermediate*Generated` variants encode `Message::internal`; three approval
  outcome variants where the history records one; the turn's context reference moved to the branch
  head by hand in six places.

**Proposal.**

1. **B** The recorded envelope is the history's entry: `Recorded { event, context, timestamp,
   sender, recipients }`. `HistoryEntry` goes; the classifiers move to `ActorEvent`; one small
   `ActorEvent::as_recorded` keeps what the mapping does today (transient events and answers to
   questions are not recorded; `TurnFinished` is recorded without its messages and refilled by
   `HistoryStore::answer`, as 223 and 261 decided). One generic digest scheme over the event's
   canonical form for new entries; stored digests stay ("records are not recomputed").
2. **B** One audience tier - sender and owner ⊃ readers of the agent's context ⊃ everybody - with
   one projection on `Message` that every level delegates to; the store keeps the widest tier that
   sees anything. The live path and the history use the same projection, with the existing
   `history::Reader` as the viewer, which carries out 628's decision in the live path too. Its name
   is to be agreed: `Audience` (the moderator's) and `Visibility` (the per-part flag the tier is
   computed from) are taken.
3. **B** The record says what kind of utterance a message is - words, public acts (calls made in
   the channel, heard with their results), work (an agent's internal calls), given to read, notice -
   and the resolver derives the chat role. This makes a person's call and an agent's command run in
   the channel the same thing (T3), and is the precondition for agents making public acts.
4. **S** `AgentRecord` (transcript, kept prompt texts, tool sets, frames, attachment index) as the
   part kernel and agent side both read; `ContextResolver` takes it, which breaks the cycle. The
   recording rules move to `caelumora-agents`; `to_tell` becomes a return value, not a field of
   stored state.
5. **S** Smaller: the `Intermediate*` variants into `Partial`/`Said` with the message's flag, one
   approval-decided variant, `MessageEvent::EndOfTurn` deleted, the six context moves into one
   private append, the four hand-written journals implementing `Journaled`.

What the records reviewer recommends is a change of *form* for the audience (step 2). Extending the
owner's-reasoning rule to owner-only tool arguments and results - the security reviewer's F4, a
behaviour change - is listed as a question, not a recommendation.

**Replaces / adds.** Replaces `HistoryEntry` (~1,000 lines with its classifiers), two mapping
functions (~350), ~270 lines of digest schemes, 8 audience methods and 2 stored flags, the role
tests in ~6 predicates. Adds `AgentRecord` and an utterance kind.

**Decisions touched.** **223** chose the two-way mapping deliberately ("with a test that the two
round-trip"); 393 declined a constructor, not the removal. **211** decided "the state's rules move
to the model, in the small form" on 2026-10-03 - before 370 (agents a library), 516 (the boundary)
and 417 (the agent keeps no history); its reason - keeping transcript and history consistent in
one place - no longer applies since the history is the channel's. 395 rejected a `MessageChange`
type; after step 1, two of its three enums are one. 587 implemented a person's call through the
role; step 3 keeps its rule and changes what it is decided by.

**Cost.** Large for 1-3 (stored histories, item shapes, REST mapping, both frontends, 48 role uses
in the agents' turn code); medium for 4; small for 5.

### T6. One owner per fact in the running channel

**Revised by the maintainer's answer to question 8** ([section 12](#12-answers-of-the-maintainer)):
the cut below runs along "stored state or runtime". A `ChannelStateController` becomes the one
writer of the channel's state - history, threads, attendance, delegation -, reachable whether the
channel runs or not; the running loop only orchestrates its actors (supervision, door, routing,
delivery) and reconciles as it starts and as its state changes. Steps 1-3 below are carried out
through it, not through `run`. The evidence and the remaining steps stand.

**The concept.** The channel is the one serialiser of its record. What it holds - who takes part
where, the threads, the history, delegation - should each have one owner, changed by `run` alone,
read as snapshots.

**Evidence.**

- **V** `ChannelLoop` has 19 production fields and one for tests; **R** ~130 functions across
  eight files, an error type of 25 variants, and 19 functions taking
  `running: &HashMap<ActorId, RunningActor>` only to pass it on.
  Its responsibilities: supervision, roster, door, record, routing, replay, thread lifecycle,
  delegation, control, reclassification, reconciling, participant queries.
- **R** Two concurrency models side by side: `run` is meant to be the one writer, but `adopt`,
  `open_thread`, `drop_actor`, `reclassify` and `rebuild_mentions` change state from the caller's
  task first. Checks exist only to compensate (`still_taken_in`, the re-check on close,
  `building_mentions`). The state lock is held across store writes; `run` awaits a decision model
  inline, up to 5 s, while every actor waits.
- **R** Who takes part in a thread is kept in four places: `ChannelActor::threads` (shared as
  `Arc<ArcSwap<BTreeSet>>` with the runtimes), each thread moderator's `ModeratorActors`, the
  history's attendance, and the document. 602 restructured all of them; the history's
  `Attended { thread, range }` had been per-thread all along.
- **V** `Moderator` is `pub(crate)` with one production implementation; **R** `Routing::audience`
  is set only by test moderators; `PolicyModerator` keeps its own copy of the last messages, lost on
  restart. What is actually extended is `ResponderPolicy` (used by `caelumora-decision`) - the
  best-cut abstraction of the area.
- **R** Delegation runs as two state machines with an actor between them: `Delegation` and five
  `ChannelState::follow_*`, and `DelegateActor`'s `Carrying`, which follows the same entries from
  its inbox; the door checks that both agree.
- **R** `admission` is a 185-line match mixing sender kind, policy action, state precondition, the
  flow of parts and claiming attachments; 557, 567, 594 and 602 each grew it.

**Proposal.** The cut must pay for itself in concepts; so not six types at once, but in this order:

1. **S** All mutation of roster, threads and state through `run` as commands; `ActorChange` renamed
   to what it is (`RunCommand`) with one attendance command instead of five. The compensations and
   `building_mentions` go. Synchronous controls (cancel, stop, wakeup, retry) stay past the queue,
   as CHANNELS.md requires.
2. **S** A run-owned supervisor holding the running actors, which removes the `running` parameter
   from 19 functions.
3. **S** The runtime `Thread` owns its members; an actor's set of threads is a projection the
   roster publishes; the moderator is given the members per call. `ModeratorActors`,
   `Moderator::add_actor`/`remove_actor` and three mirrors go. 557's four reasons for "a thread is
   state, not an entity" all still hold; this only gives that decision a runtime owner.
4. **S** Admission as data: the sender rule and the action are the event's (`ActorEvent::sent_by`,
   `ActorEvent::action`), the precondition stays a small match.
5. **B** Delegation carried by the channel as its own word: following a recorded entry yields
   effects, which `run` announces. This removes `DelegateActor`, `Carrying`, `ActorId::Delegate`,
   `SecurityContext::of_delegate`, `admit_given` and the delegate cases in `Recipients` and
   `is_internal`. Precondition, to be checked first: the channel must read a turn's answer as
   published - `HistoryStore::answer` gives it as a reader may see it (verified that it exists, not
   that a suitable reader is at hand) - and must derive an effect lost by a stop between recording a
   turn's end and what is given back. If either fails, the smaller fix is the actors reviewer's:
   list the delegate as an `InternalActor`, so that "internal" has one definition.
6. **B or none** `Moderator` demoted to the kernel's routing of a thread, `ResponderPolicy` the one
   facet, the policy's conversation read from the record - or `Moderator` made public with the
   members passed in, if a plugin moderator is wanted.

Further types (door, record, router, replay) only where step 1-4 leave a group of fields that still
needs one. `Session` and `Channel` share a `Membership` value (take in, let go, undo, lists), which
removes the duplicate code; a recursive session ⊃ channel ⊃ thread *entity* is rejected - they
differ in record, security boundary and unit of running.

**Decisions touched.** 593's decision of 2026-11-18 ("building blocks for running actors become
requests to `run`") is carried further, not contradicted. **557 T3** ("`ActorId::Delegate` as a new
kind of actor", recommended and taken) is reopened by step 5; 598 D2 ("the channel decides, not the
agent") supports it. **174** chose the whole moderator as the facet over the recommendation;
issue 147 then made it `pub(crate)`, so the freedom it bought is out of reach.

**Cost.** Steps 1-4 medium, mechanical, testable through the facade; 5 medium with a restart case
that needs care; 6 small.

### T7. Procedures: sharpen the definition, generalise the steps

**Decided** ([section 12](#12-answers-of-the-maintainer), answers 8 and 9): procedures change
stored state and documents and no longer start a session to change it; a procedure that changes a
session it does not run holds it against every process sharing the store through the lock table,
which takes over the procedure-lifetime part of `SessionManager::hold`. Step 8 below is answered
so.

**The concept as the code applies it.** "A procedure is an operation over objects of the
session/project tree that must hold some of them against other such operations: it enumerates and
locks them, checks state and permissions, and carries the change out step by step with a
compensation log, in a task of the executor's." The docs say "a change of a lifecycle"; but
`channel::Reclassify`, `session::Move` (attribute changes), `channel::Start`, `session::Open` and
`Stop` (what runs) and `participant::Follow` (a reaction) are no lifecycle changes. The criterion
the code applies - **does the change conflict structurally with another** - is the right one; the
name should say it.

**What holds (R, read against 593).** Entry points make procedures (REST, terminal, commands, the
follower, plugin writers); the executor runs them in its own task and refuses nesting; `Key`
locks top-down with deferral; compensation undoes. The executor and lock table have barely changed
since 593: the mechanism is mature. "Building blocks neither lock nor check" holds for locking, not
for checking - 593 R5r has building blocks enforce on purpose, so "checks once" in the docs
overstates.

**Should procedures be the mechanism for every guarded change?** For **structural** conflicts, yes;
revisions (492) are the mechanism for **attribute** conflicts, and are orthogonal - they work
across processes and no procedure orders two attribute writes. Of the 14 guards counted, the
revision check, `purging`, the removal id, name uniqueness and `building_mentions` are justified
as they are. Two are structural and stand outside procedures only because the executor is
in-process: the procedure-lifetime part of `SessionManager::hold` and `ScopeHolders`. They should
stop being separate *concepts* - `ScopeHolders` folds into `Lifecycle` (T1), the hold into the lock
table - and could become locks if the lock table becomes cross-process, which is worth it only if
several instances (122) are pursued.

**Procedures, commands and the channel's `run`.** Three layers, rightly apart: the request (a
command, a REST handler, a tool, the follower), the guarded change (the procedure), the step inside
one object (a request to `run`, answered). Nothing in the procedure layer tells users from agents;
a tool that runs a procedure is the same entry point as a command. Procedures and requests to `run`
are the same shape at two levels ("ask, get an answer once carried out") and could name it alike.

**Evidence of the vocabulary above it (R).** Verbs × kinds is not the real family:

- Create/delete/restore/purge × session/channel/project share the **scope-holder cascade** - mark,
  record the undo, delete what lies in the scope, check `ScopeNotEmpty`, delete the groups - written
  three times each for delete, restore and purge.
- Take in/let go × session/channel/thread share **participation in a place**: three entry enums
  (`ComingIn`, `Entry`, `ThreadEntry`), four procedure types where two would do, parallel
  `require_*`, `take_into_*`, `let_go_from_*`. 602 added the thread by copying the pair.
- 11 of 24 procedure types begin by locking the session to open it, 10 by opening it - a convention
  held by copy, which also hides that the procedure may start the session.

**Proposal.**

1. **S** Docs and module doc: "a guarded structural change".
2. **S** A step type for procedures within a session (`InSession<P>`, `InChannel<P>`): locking and
   opening once, the step's own locks and work beside it. 593's "never nested" holds - a wrapper
   composes, it does not nest.
3. **S** One `TakeIn { at, participant, entry }` and one `LetGo { at, participant, exit }` over a
   locator (T8), walking down the path so that a newcomer to a thread is taken into channel and
   session first, as `thread::open` does by hand today. One `Entry` and one `Exit`. The thread level
   changes no document; that asymmetry stays visible in one match.
4. **S** The scope-holder cascade once, on `Lifecycle` (with T1), parameterised by what differs per
   holder.
5. **S** `SessionManager` keeps the register of running sessions and their run-lifetime holds; its
   two lifecycles move to the lifecycles context; `purge_channel` dissolves into the channel
   lifecycle's hooks.
6. **S** The kernel's surface in context objects: a crate-private lifecycles context handed to
   procedures, and a small public facade of verbs that build and run procedures, replacing the
   test-only facade (11 methods) and 33 spelled-out `procedures().run(...)` calls.
7. **S** `SessionLoop::update_workspace` - which asks the permission, stores and shares on the loop,
   against the guideline on running objects - becomes a procedure or a controller method.
8. **B, question** Should a procedure start a stopped session in order to change it? Ten do. The
   principle "reconciled as it starts" (590) says the stored document changes and the session
   reconciles when it starts; `let_go_where_not_running` already follows it.

**Decisions touched.** 593's *Done when* named the holds as a guard beside the procedures; this
reopens that only for the procedure-lifetime part, and only with 122. 461 rejected a related
generic (see T1).

### T8. One containment address

**The concept.** Where something lies: session › channel › thread, participant, state, attachment;
project › artifact › version. Today twelve schemes say "where something is"; seven of them encode
this same tree, each in its own type, mostly losing the upper levels: `Address<T>`, the event's
`(kind, within, id)` strings, `procedure::Key`, the state-store keys, the content key strings, the
shell's stringified channel scope with `CommandKey`, and the argument of `StorePlaces`.
`Scope` (a name space) and `ScopedName` are a different relation that coincides with containment
for sessions and channels.

**Proposal (B).** One typed `Locator` - a path of segments from the top - passed beside opaque ids,
for stable composition only. It replaces `Address<T>`, the event strings, `Key` (a lock key is a
locator; `Key::parent` its prefix), the state keys (the session included), the content keys (a
`ContentKey { space, locator, id }` the storage renders) and the shell's scope. `Scope` stays the
name space, its session and channel variants holding a locator. Placement that can change - a
lifted project, a session moved - stays a value of the document.

The name `Place` is not used: the word has four to six meanings already (T10).

**Decisions touched.** It answers open issue **556** - option B (pass the address down), typed and
unified, with option C restricted to stable containment. 554 rejected B for its cost (21 state-store
methods); with a generic state store (`StateStore::{get, put, delete}<S: State>`, the storage
reviewer's F3) the cost drops. **335** rejected a composite id; ids stay opaque here. 65 rejected a
generic layer for component state as provision for what had not come; there are three state kinds
× three backends today, and 383, 426 and 602 each edited every backend.

**Cost.** Large; best decided within 556.

### T9. The security model: fewer special acts, assert outcomes

**What holds.** Three decision mechanisms - the access policy with its inputs, the confidentiality
policy with three rules (flow, clearance, privacy), and history attendance, which PERMISSION-CHECKS
does not name as a concept - plus about a dozen side rules. The store's one `Access` for every kind
is the best-cut part of the area. Access and confidentiality stay orthogonal (304); privacy is
consent, not sensitivity; agents are not in access lists. The crate cut of 516/517 is cheap and
worth it; it accounts for 5 of the suite's 87 commits since the rename.

**Proposal.**

1. **S** **The suite asserts outcomes and the set of permissions, and checks the order as a
   property.** 151 + 36 literal transcripts; 593 changed them in 7 of 14 commits by adding reach
   questions every allowed actor passes, with unchanged outcomes, and in the other 7 by how the
   suite calls operations. Assert per role the outcome (allowed, not found, forbidden) and the set
   of actions asked and answered yes; check the order rule (reach, own request, own permission,
   others) by one function over the transcript; drive operations through one facade of the suite.
   Literal transcripts only where order is the point. **Conflicts with 198**, which asserts "the
   exact questions in order: that is the record, in code, of which permissions the action needs" -
   but a set records *which* permissions, and the order property keeps what the order protects.
   This is the change that most reduces the churn of refactorings.
2. **S** **Nine kernel acts become kernel `CustomVerb`s**: `CancelChannel`, `WakeChannel`,
   `OpenThread`, `RetryMessage`, `AnswerQuestion` (read of the channel), `StopSession`,
   `ReadAgentContext`, `ReadAgentComponents` (owner), `ApproveToolCall` (read of the agent). Each
   new act added a variant and arms in `describe`, `refused`, `check` and the recorder. **Caveat**:
   the six read-granted ones are decided by the principal alone, while `Requirement::Grant` admits
   the caller too; `Requirement` must say whether the caller counts. **Conflicts with 323 cut 1**,
   which kept them as variants as "no act on one stored entity" - they carry one entity's
   attributes and are decided by its rights.
3. **S** Authored acts (modify, revoke, reclassify a message or a note) as one action;
   `Reclassified::Note`, a plugin's concept since 607, leaves the core.
4. **S** The approval rules named as the policy of tool calls they are (`CallTool` is always yes),
   with the invoker in the context - needed by T3.
5. Documents only: **"trusted for nothing" restated as two levels** - the kernel enforces access to
   its resources in the actor's name; a library is trusted for honesty (the labels and content of
   what it writes, the bounds it checks) and reviewed as kernel code is. Then 559 and 604 are
   accepted under that statement, or only what is cheap moves (604's list to the writer).
6. **S** `Views` stops handing out running loops (`SessionView::session_loop`, used by the
   sub-agents' writer): the kernel gives a writer what it acts on when binding it. **Conflicts with
   557 T2**.
7. **S** `SecurityContext::session_id`/`channel_id` are read by no decision, only by the sub-agents'
   writer to find its channel; the work's place has it.
8. **S/B** **Who may own what is made, decided in one place** (found while answering question 1,
   verified). The rule "rights belong to those who answer for them" is written in about twelve
   places that disagree: `SecurityAttributes::validate` admits a user, an agent or the system as
   owner; the managers of sessions, projects, workspaces and teams demand a user as principal; the
   `SkillManager` a user or the system; the `ArtifactManager` a user and not the system;
   `Group::validate` holds four variants; `OwnershipPolicy::granting` lets `Everyone` count only
   where an actor is a user. Every manager reads `context.principal_id` as the owner of what it
   makes. Proposal, decided in answer 1: the domain checks structure alone (an owner is someone,
   not nobody, an approver or a delegate); the `AccessPolicy` answers in one question whether
   something of a kind may be made in a context and whom it belongs to, and to whom rights may be
   granted. `OwnershipPolicy` answers: the principal where it is a person, the system for kinds of
   configuration (personalities, templates, bundles, skills), refused otherwise.

**Questions, not recommendations** (security semantics):

- **Clearance and flow (133).** A clearance with a compartment does not see general information,
  while general information flows into every compartmented destination (`flows_to` returns true
  for a source without compartments). So a person cleared `confidential {hr}` alone may not read a
  general `confidential` channel, but reads its messages once they are published into a
  `confidential {hr}` channel. 133 decided this deliberately: "a person *belongs* to compartments,
  while a channel is *published* to them, so this is not the flow rule". Is the asymmetry meant to
  protect something the flow rule lets through?
- **Owner-only parts.** Since 628/630/631, owner-only reasoning reaches whoever may read the agent's
  context, live and in the history; owner-only tool arguments and results do not, though the same
  readers see them in the context view. Should all owner-only parts follow one rule?
- **Partial reading.** An agent reads the released entries of a channel it may not read whole; a
  person who may read a channel but is not cleared for it reads nothing. Should a person see
  released entries too?

### T10. Names and small cleanups

**Collisions (R, partly V).**

| Word | Meanings today | Proposal |
|---|---|---|
| `Terminal`, `TerminalReader`, `TerminalProvider` | a workspace's file tree and its storage; also the terminal frontend | `WorkspaceFiles`, `WorkspaceFilesReader`, `WorkspaceStorage` (what the docs already say) |
| `…Provider` | facets (`ToolProvider`) and backends (`SecretProvider`, `UserProvider`, `TerminalProvider`, `LanguageModelProvider`) | `…Backend` for backends, as AGENTS.md reserves `…Provider` for facets |
| command | a user command; a shell command (`CommandState`, `CommandReaper`, `RUN_COMMAND`) | "shell command" or `Process` in the workspace's type names |
| `Stored` | the entity trait; `chain::Stored<E>` | `StoredChain` for the latter |
| `Kept` | values by digest; a command's record (`terminal::Kept`); a private cache type; plus `KeptItem`, `KeptChain`, `KeptBehind`, ... | `CommandRecord` for the terminal's; `KeptBehind` goes with T1 |
| place | confidentiality `Place`; the scope a lookup is made from; a workspace's directory; `StorePlaces`; the rules of a place | keep `Place` for confidentiality; `StoreDirectories`; a workspace's "root" |
| admission | `security::Admission`; the channel's door; `admit_tool_call`; `require_admitted` | `security::Admission` → `VerbPredicate` or similar |
| reader / reading | `history::Reader`; the agent side's readers; `confidentiality::Reading` | decide one; `history::Reader` is the viewer of T5 |
| delegate | the thread's courier (`ActorId::Delegate`); an agent as its owner's delegate | goes with T6 step 5, else rename the courier |
| `Actor::leave`, `stop` | "end for good" vs leaving a channel (`LeaveChannel`) | `Actor::leave` → `end`; membership verbs *take in* / *let go*, task verbs *start* / *end* |
| `ActorChange` | the run loop's commands, three not about actors | `RunCommand` |
| `ActorState` | an agent's turn step | `TurnStep`, on `Turns` |
| `ActorManager` | keeps users' outboxes | `OutboxManager` |
| `PersonalityController` | a live copy re-read on every get, no writer | `LivePersonality` |
| `owners_only` | admits anyone the agent's list lets read it | `for_answerers` |
| `caelumora-api/src/guard.rs` | holds `EndOnDrop`, no access guard | `end_on_drop.rs` |
| `USE` | two constants (skill, secret) | qualify |

**Cleanups (V unless marked).**

- `Backends::register` replaces an earlier factory "in place of one registered before"
  (`backend.rs:158-174`) - the one registry outside 521's rule; a plugin can replace the kernel's
  `local` storage. One generic once-only registration for components, singles, services,
  extensions, committers, sections, seed sections, agent kinds and backends; one `Backends::make`
  instead of four (R).
- `MessageEvent::EndOfTurn` is matched but never constructed - delete.
- Component tags: every caller passes `None` (R) - delete. `LibraryBuilder::section`/
  `provide_erased` have no user since 525 but were kept by decision - flagged only.
- Per-kind `*NotFound` error variants beside `StoreError::NotFound { entity, id }` and seven copies
  of `store_error`: one generic not-found (with T1).
- `ComponentRegistry` is a registry and a planner over disjoint fields; every test that registers a
  kind must build a bundle store and a `SecretManager` (R). Split.
- `ComponentKind::reaches` reads a parameter named `endpoint` by convention (R):
  `Params::endpoints()`.
- The model facets live in `caelumora-api` while skills, notes, memory and artifacts put their faces
  in their own crate's `api` feature (R); following that pattern would stop model changes from
  touching the kernel's API. Conflicts with 520 step 1.
- `PersistenceBackend` also carries `session_locks` (554) and `places` (577), which are not
  persistence (R).
- Agent kinds are a registry keyed by the closed domain enum `PersonalityKind`, and the A2A
  agent's `RemoteState` is a field of the domain's agent state (R): a library cannot add a kind.
- Stale docs (R): `kernel/agent/mod.rs:1-4` names moved modules; `history/mod.rs:1` "as an agent
  keeps it" (since 417 it keeps none); `domain/role.rs:1-7` names the wrong policy; api and kernel
  actor docs call approver and delegate "participants".

**Error types and construction.** 28 error enums in the core; trait methods answer specific types
except the named exceptions (`Library::register`, `Actor::run`, ...), as CODING-GUIDELINES says.
`…Spec`, managers named by lifecycle verbs and constructor injection are followed consistently in
what was read; the deviations found are the per-kind not-found variants above and `Kernel` as a
service locator (T7).

## 5. Answers to the six questions

**Similar concepts that a generalisation can unify.** Entity kinds (T1); tools, agent commands,
activities and channel commands (T3); approvals and questions (T4); event, envelope, history entry
and record (T5); the audience pairs (T5); participation in session, channel and thread (T7); the
scope-holder cascade (T7); seven addressing schemes (T8); nine kernel acts (T9); seven registries
with "registered once" (T10). Rejected after checking: one log for history and transcript, one
event type for bus and channel, a recursive session/channel/thread entity, users and agents as one
entity kind, backends as components, merging the access and confidentiality policies.

**Large classes that can be split.** `ChannelLoop` (T6), `Views` (split by concern, generic nodes),
`SessionManager` (register vs lifecycles), `ComponentRegistry` (registry vs planner),
`AgentChannelState` (record vs agent-side rules), `Kernel` (lifecycles context and a facade),
`Envelope` (the history mapping goes with T5), `Message` (utterance kind, provenance grouped).
Large but one concept: `KernelBuilder`, `PolicyModerator` once it loses its roster, the procedure
files.

**Clearly bounded responsibilities.** The reviewers marked every type whose one-sentence
description needs an "and also". Most of the core passes. Those that do not:

- `ChannelLoop`, `SessionManager`, `Views` and `ComponentRegistry`;
- `Actor` (member and worker) and `ActorRuntime` (seven groups);
- `Envelope` (five concerns) and `Message` (role as person marker);
- `PersistenceBackend` (locks, places), `TranscriptStore` (the transcript and kept values),
  `UserController` (two writers), `ChannelController` (also the channel's announcer) and
  `ControllerManager`;
- `ConfidentialityPolicy` (also the registry of roles and compartments) and `SecurityContext`
  (also a place no decision reads).

**Sensibly cut.** The crate cut holds. The cuts that do not: agent-side rules in the domain
(`AgentChannelState`), a plugin's concept in the core (`Reclassified::Note`), plugin facets in the
API (models), the actor runtime cut by kind instead of capability, the boundary procedure/building
block/controller drawn differently per kind (workspace attachment on the loop, agents without
procedures, groups in both).

**General public interfaces.** The least general are the most changed: `Actor` (agent-shaped),
`ActorRuntime` (agent-only, per-call work parameters), `CommandContext` (`&UserActor`),
`AccessQuestions` (per kind), the per-kind views and errors, `StateStore` (per state kind). General
and stable: `Plugin` (3 methods), `ResponderPolicy`, `EntityStore`/`CheckedStore`, `Query`/`Filter`,
`LiveDocument`, `Inbox`/`Behind`, `Chain`, `Ledger`, `Kept`, `Procedure` and its executor.

**Apt and consistent names.** Mostly; the collisions are listed in T10, and the merged glossary is
in [section 9](#9-glossary).

## 6. The two theses

### Users and agents are interchangeable

**Verdict: nearly, and the code is closer than its typings suggest.** Messages pass the channel's
door the same way for both, the views read both through the same policy (chosen by whether the
viewer reads from a place, not by kind), and the procedure mechanism - executor, locks,
compensation - tells them apart nowhere. What differs falls into three groups:

- **Essential**: a person is a principal, an agent acts with its owner's rights; hence only persons
  approve, answer questions in person, read an agent's context live; only an agent has turns, a
  transcript, a personality. Keep, and write the reason at each check.
- **Capability keyed as kind**: turn events, policy candidates, hops, watchers vs hearers, the
  `Actor` trait, `ActorRuntime`, `CommandContext`. Re-key (T2).
- **Policy recorded in an issue**, proposed to reopen: a mentioned user is concerned by a predicate
  of the frontends while a mentioned agent is asked (594 D2); a person opens threads only at the
  line (557).
- **Policy without a stated reason** - each a decision for the maintainer:
  - the nudge restricted to users (the technical part: a nudge counts no hop, so an agent sending
    nudges would escape `max_agent_hops` - count one, then drop the check);
  - handle questions asked only of users;
  - the asker of a call typed as an agent;
  - user deletion not followed.
- **Ownership** (corrected after the review, see answer 1): the `OwnerNotAUser` checks read the
  principal, not the caller, and an agent's principal is its owner (`SecurityContext::of_agent`).
  What an agent makes therefore already belongs to its owner, with the agent as the one who acts;
  the checks refuse only a principal that is no person, the system for most kinds. What 612, 617
  and 618 lack is an operation by which an agent makes a session, and work that begins outside a
  channel - not ownership. The rule is written in about twelve places, which disagree (T9.8).

### Commands could be offered to agents

**Verdict: yes, and dressed as a tool call it keeps every approval rule.** What blocks it is
smaller than issue 28 says: the issuer's type, the user-only admission of `CommandRequested`, a
command's answer not being classified, and 28 itself. The trust boundary needs one kernel entry -
an operation set the kernel offers through an extension - since channel commands are kernel code.
The way there is T3 steps 1-2 (no behaviour change), then T5 step 3 (public acts), then T3 steps
3-4. The other direction, kernel-side tools offered to people as commands, already exists
(`/workspace run`).

## 7. The implementation concepts in detail

**Events.** The bus is a lossy announcement of entity changes with resync by re-reading; the
channel is a recorded conversation with replay. One generic log would force one guarantee on the
other. The bridge between them is ad hoc - `SAID`, `WAITING_CHANGED`, `DELEGATION_LET_GO`, each a
name, a payload and an `announce_*` on `ChannelController` -; one generic custom announcement
replaces the methods. The content of `SAID` stays (404 weighed a content-free event and rejected it
for its request count). "Events only announce; nothing changes because an event arrived" holds,
except where followers turn events into procedures, which is their documented purpose.

**Views.** One navigation with an access question per step, a node as data that was allowed to be
reached: sound. Six stored-entity nodes are one generic node; session, channel and participant are
genuinely different (run state, reached through a loop, read by `Reading`). `view/mod.rs` is
two-thirds tests; its code mixes root navigation, the kernel's directory of names, deleted listings
and the reach rule - split by concern, and move each test to the node it tests. User-only UI state
on `ChannelView` (unread, waiting, follow) could move to an extension; small gain.

**Controllers.** The single writer with `LiveDocument`/`Writing` and revision retry is a good
generic. The edges diverge without reason: ~20 one-line setters, five copies of get-or-load, two
followers of four kinds, and four ways changes made elsewhere are taken over. One rule - reload as
stored on any change about it - would serve all, at one store read per foreign change.

**Components.** Wiring by type, facets, kinds and singles are sound and general; `Plugin` is three
methods. The growth is in `KernelBuilder` (30 public methods in five coherent groups) and mostly
earned. Split the registry from the planner; one rule for registering once; `reaches` by
`Params::endpoints()`.

**Kernel and library.** The crate cut makes a library unable to name a policy, a manager or a
store - real and cheap. What it cannot make true is "trusted for nothing" for in-process code;
restating the guarantee (T9) ends a stream of issues that each close one hole. The API should hold
the boundary alone. `ActorRuntime` per work (T2).

**Procedures.** See T7: mature mechanism, imprecise definition, vocabulary above it to generalise.
They remain the one mechanism for structural conflicts.

## 8. State ownership

| State | Owner (writer) | Problem |
|---|---|---|
| entity documents | their manager (lifecycle) or controller (attributes), on the revision read | per-kind copies (T1); agents and teams without controller write through the manager with their own retry |
| a channel's history and threads (`ChannelState`) | the channel's `run` | mutated from callers' tasks too; lock held across store writes (T6) |
| who takes part in a thread | `ChannelActor::threads`, each thread moderator, the history's attendance, the document | four holders (T6) |
| the moderator's view of the conversation | `PolicyModerator::heard` | a second copy of the record, lost on restart (T6) |
| an agent's state in a channel (`AgentChannelState`) | the agent's actor, by rules in the domain | agent-side rules in the domain, a non-stored outbox field (T5) |
| a user's state in a channel (`UserChannelState`) | `UserController::mark_read` | an agent's is written by its actor, a user's by a controller: two writers in one controller |
| running sessions | `SessionManager` (register), each session owned by its task | also holds lifecycles and cross-process holds (T7) |
| cross-process holds | `SessionManager::hold`, beside the lock table | remembered at six call sites (T7) |
| attachments' content | `AttachmentManager` | sound |
| notes, memory | the plugins' writers at commit, as ledgers | sound |
| live documents | `ControllerManager`'s registries, followed by the bus | five copies of get-or-load (T1) |

## 9. Glossary

The names the reviews found used for more than one concept, or several names for one concept, with
the name proposed. Single-meaning names are left out.

| Concept | Names today | Proposed |
|---|---|---|
| a member of a channel | actor, participant, `ResolvedParticipant`, `ChannelActor`, `RunningActor`, `ChannelParticipant`, `ActorDescription`, `ParticipantRuntime` (also for the approver) | actor; participant only for users and agents listed; `ChannelParticipant` and `ActorDescription` one type |
| taking part | lists, takes part, attends, runs in | takes part (attendance for the history's ranges) |
| membership verbs | take in / let go, add_actor / remove_actor, adopt / drop_actor, join / leave, Start / Leave / End | take in / let go; start / end for tasks |
| something said | `MessageEvent::Complete`, `CompleteMessageGenerated`, `HistoryEntry::Said`, `channel::Said` | said (after T5, two of them are one) |
| given | transcript `Given`, `MessageGiven`, `GivenToRead`, `GivenSource`, `Work::given_as`, `.given/` | given (the agent's record); give to read (delegation) |
| taken back | transcript `Revoked`, history `Withdrawn` | one word |
| who sees it | `Audience`, `Recipients`, `Reader`, `Visibility` | `Recipients` (resolved), `Reader` (viewer), `Visibility` (part flag), one new name for the tier (T5) |
| where something lies | `Address`, `Within`, `Key`, `Scope`, state keys, content keys, shell scope | `Locator`; `Scope` for the name space (T8) |
| what goes with an entity | `ScopeMember::remove_behind`, `KeptBehind`, `KeepsBehind`, `purge_behind` closures | a behind-hook on `Lifecycle` (T1) |
| undo | compensation, undo, roll back, discard, take back | compensation; discard for "delete and purge what was just made" |
| follower | `ControllerManager`'s `Follower`, `SessionFollower` | distinct names |
| work | turn, work, request (external agent) | work; turn for a model run here |
| an operation | tool, command, agent command, activity | operation; tool call and command line for the two invocations (T3) |
| a waiting request | approval request, questions, waiting for user | ask (T4) |
| kind | component kind, `EntityKind`, `PersonalityKind`, `ParameterKind`, backend `type` in field `kind` | qualify each; agent kinds by registered name |
| the rest | storage, place, admission, reading, delegate, `Stored`, `Kept`, `Terminal`, command, `…Provider` | see T10 |

## 10. Migration path

Ordered so that each step is reviewable alone and later steps build on earlier ones. **S** steps
change no behaviour ("restructure, then extend"); **B** steps do.

**Phase 1 - first, no behaviour change.**

- T9.1 (the suite asserts outcomes, sets and the order property) - not cheap, a large mechanical
  rewrite of both suites, but first, since it makes every later refactoring cheaper to review.
- T10 renames and cleanups; `Backends::register` once-only; dead code.
- T7.1 (the definition), T7.2 (session steps), T7.7 (workspace attachment off the loop).
- T1.1 step A (`Record`, flattened, no data change).
- T6.4 (admission as data).

**Phase 2 - entity machinery (S).** T1.2 (generic attributes, retry, controller registry), T1.3
(complete `Lifecycle`, with T7.4 and T7.5), T1.4 (generic views and access questions), T7.6
(lifecycles context and facade), T9.2 and T9.3 (custom verbs, authored acts).

**Phase 3 - actors and operations.** T2.1 and T2.2 (S: `Turns`, per-work runtime); T3.1 and T3.2
(S: one description, the issuer); T2.3 (B: capabilities in the channel); T4 (B: asks); T3.3 (B:
operations in a turn, commands as calls); T9.4 (naming the call policy).

**Phase 4 - records (B).** T5.5 (small variants), T5.4 (`AgentRecord`, S), T5.1 (the recorded
envelope), T5.2 (one audience tier), T5.3 (utterance kind), then T3.4 if agents are to run channel
commands.

**Phase 5 - the running channel.** As revised by answers 7-9: the `ChannelStateController` taken
out of `ChannelLoop` on a generic `LiveState<S>` (S), every change of the channel's state through
it (S), delivery of what it appended and one reconcile for start and change (S), threads owning
their members (S), the moderator as the kernel's routing with `ResponderPolicy` the one facet and a
thread's own policy (B), the hold into the lock table (S); then procedures that change stored state
without starting the session (B), and the same for the session (B); delegation after its check
(B).

**Phase 6 - addressing (B).** T8 with open issue 556, together with a generic state store; then T7.3
over locators.

The answers of section 12 add to the phases: T9.8 (who may own what is made, one policy question)
in phase 2; `mark_read` onto `LiveState<UserChannelState>` with phase 5; the clearance rule as the
flow rule, one rule for owner-only parts, and partial reading by persons (after its own issue) in
phase 4; nudges by agents, mentioned users asked and threads at any thread for persons in phase 3.

Every phase deletes stored data where it changes a stored form; CODING-GUIDELINES allows that, and
each step's summary would say which.

## 11. Decisions for the maintainer

**Recorded decisions this review proposes to reopen**, with the theme:

| Issue | Decision | Theme | Proposal |
|---|---|---|---|
| 28 | commands for users, tools for agents | T3 | commands dressed as tool calls keep the approvals 28 worried about |
| 198 | the suite asserts the exact questions in order | T9.1 | assert outcomes and sets, check the order as a property |
| 223 | `Envelope::entry` and `HistoryEntry::event` round-trip | T5.1 | the recorded envelope is the entry |
| 211 | the state's rules in the model (small form) | T5.4 | the agent-side rules to `caelumora-agents`; its reason predates 370/516/417 |
| 557 T3 | the delegate as an actor kind | T6.5 | delegation followed by the channel, after a check |
| 557 T2 | plugins reach a running channel through the view | T9.6 | the writer gets the loop when bound |
| 174 | the whole moderator as the facet | T6.6 | `ResponderPolicy` the one facet, or `Moderator` public |
| 323 cut 1 | nine acts stay variants | T9.2 | kernel custom verbs |
| 323 cut 3, 71 | one named access question per kind | T1.4 | one generic question, the name in the verb |
| 594 D2 | a mentioned user is concerned by a predicate, not asked | T2 | the moderator asks whom a message addresses |
| 557 | a person branches once: a thread a user opens hangs at the line | T2 | the same rule for persons and agents, unless a reason is named |
| 593 | holds stay beside the procedures; "a change of a lifecycle" | T7 | the hold into the lock table (with 122); "a guarded structural change" |
| 65 | no generic state layer | T8 | three kinds × three backends is the second instance |
| 520 step 1 | the model's facets in the API | T10 | the plugin-and-library pattern |
| 335 | no composite channel address | T8 | ids stay opaque; the locator travels beside them |

**Questions that need the maintainer's answer before a step can be planned** - all twelve answered
on 2026-11-29, see [section 12](#12-answers-of-the-maintainer):

1. **Owners.** May agents own sessions, projects and workspaces on their owner's behalf? Several
   `OwnerNotAUser` checks block 612, 617 and 618.
2. **Commands for agents.** Is a person's invocation of an agent's operation approved by being made
   by someone who answers for the agent, or does it go through the approver like a model's call?
3. **Public acts.** Should agents be able to make calls that others hear, as a person's are (T5.3)?
4. **The user/agent differences** of section 6: nudges, handle questions, the asker's type, user
   deletion (no stated reason); mentioned users (594 D2) and threads at the line only (557)
   (recorded).
5. **Clearance and flow (133)**, **owner-only tool parts (628)**, **partial reading by persons**:
   the three security semantics of T9.
6. **Trust boundary.** Is it meant against misbehaving libraries or against mistaken ones? The
   answer decides 559 and 604.
7. **Plugin moderator.** Is one wanted (T6.6)? And is 557's "a thread has a responder policy of its
   own" still to be carried out?
8. **Stopped sessions.** Should procedures write a stopped session's document and let it reconcile,
   instead of starting it (T7.8)?
9. **Several instances (122).** On the roadmap? It decides whether the lock table becomes
   cross-process.
10. **The session's own project.** Is it worth its special cases once content keys no longer carry
    the project (conflicts with 467)?
11. **`Record` step B.** Should the entity carry its store record at all?
12. **Requirement and the caller.** Is "principal only" versus "principal or caller" a right to name
    in `Requirement` (T9.2)?

## 12. Answers of the maintainer

Gone through one by one with the maintainer on 2026-11-29. Where an answer corrects the review, the
section concerned says so.

**1. Owners.** The question rested on a wrong reading: the `OwnerNotAUser` checks read the
principal, and an agent's principal is its owner, so what an agent makes already belongs to its
owner (section 6 corrected).

- **Invariant: whoever answers for something is a person** (later an organisation, issue 340).
  An agent does not own. The difference between users and agents is made smaller through 340 -
  both act for a principal, and an organisation can be one -, not through agents owning.
- **The rule lives in one place, the `AccessPolicy`**, not in the twelve places it stands in
  today (T9.8). `OwnershipPolicy` implements the invariant as its default; another policy may
  choose otherwise, through the extension point that exists - no setting until someone needs one.
- **Who owns what is made is part of the same policy question**: the principal - not the caller
  (an agent would own), not the initiator (what is made with one's rights would pass to whoever
  asked) - where it is a person; the system for kinds of configuration (personalities, templates,
  bundles, skills); refused otherwise. Artifacts always have a maker and never belong to the
  system.

**2. A person invoking an agent's operation.** Approval is needed where someone acts with the
rights of one who did not agree. An operation invoked by a person runs the way a model's call
does - the operation's own flag and the rules of the places -, but the invocation counts as the
invoker's agreement where they answer for the agent; another participant's invocation goes to the
approver. It also meets an `ask` rule of a place. A place's `deny` holds for every invocation.
`owners_only` becomes "always needs approval". An operation of the kernel a person invokes for
themselves needs the policy alone.

**3. Public acts.** Whether a call is a public act, heard by the other agents with its result, or
work, is a property of the call, declared by the operation - by default work; public where its
effect lies in the channel (the kernel's operations offered to agents) or where an operation
declares it -, and no longer read from the chat role. A person's invocation stays public. What
reaches another agent is still decided at the door (`may_publish`), by the published form
(`ToolVisibility`, owner-only parts) and by the recipients; the receiving agent decides with its
`PerceiveInProcessor`s what of it enters its transcript. An agent making an operation public case
by case is left out until a case needs it.

**4. The differences between users and agents.**

- (a) Agents may nudge; a nudge of an agent counts a hop.
- (b) Questions stay for users: they are answered by people; an agent is asked by a mention or a
  delegation. The reason is written at the check.
- (c) No change of the asker's type: an operation a person invokes runs in the agent's turn, so the
  agent asks - and it may need the approval of another participant (answer 2). The request must
  show who caused the call (the initiator), in the request or read from its context (with T4).
- (d) No follower of user deletion: a user acts only through a frontend, which a deleted record
  shuts out; an agent acts on its own. The reason is written at `SessionFollower` and in
  CHANNELS.md.
- (e) A mentioned user is asked to respond as a mentioned agent is (reopens 594 D2): an explicit
  signal of the server for the frontends, instead of a predicate of their own.
- (f) The rule that a person opens threads only at the line exists to keep the frontends simple; it
  moves into the frontends, and the kernel lets persons and agents branch alike (reopens 557, "a
  person branches once").

**5. Security semantics.**

- (a) **A clearance is the flow rule**: whoever is cleared for X sees what may flow into X (reopens
  133). One rule, which promises only what it keeps; "only one's compartment" is configured with a
  lower general level.
- (b) **Every owner-only part goes to the readers of the agent's context**, live and in the
  history - reasoning, hidden arguments, hidden results (extends 628). One rule for one audience;
  the audience tiers of T5.2 become two.
- (c) **A release holds for every reader**: a person reads the released entries of a channel they
  may read but are not cleared for, as an agent does. Which channels are listed and with what name,
  and whether gaps in the positions reveal anything, go to an issue of their own before anything is
  built.

**6. The trust boundary.** The guarantee is option A: the kernel enforces access to its resources in
the actor's name, which protects against a mistaken library and against its model; a library is
trusted for honesty - the labels and content of what it writes, the bounds it checks - and reviewed
as kernel code is. 559 and 604 are closed as accepted under it. The mental model of the separation
is a **process boundary**: libraries - agents - are designed as if they ran in a process of their
own and reached the kernel through its API alone. It is not built, but every method of the API has
to pass the test "would this work across a process boundary?".

**7. The moderator.** The moderator becomes the kernel's routing of a thread; `ResponderPolicy` is
the one facet, given the conversation from the record and the thread's members with each call
(reopens 174). A thread may have a responder policy of its own, else the channel's applies (557,
kept).

**8. Stopped sessions.** Procedures no longer start a session in order to change it. The logic of
state changes leaves the running objects:

- A **`ChannelStateController`** is the one writer of a channel's state - history, threads,
  attendance, delegation -, held live per process like the other controllers, reachable whether the
  channel runs or not. It records, opens and closes threads, takes into and lets go from threads,
  reclassifies and follows delegation. The running `ChannelLoop` orchestrates its actors alone:
  supervision, door, routing, delivery. It delivers what the controller appended - the inboxes read
  on from their position, as they do after an overflow or a restart - and reconciles by one
  function as it starts and as its state changes.
- Underneath, a generic **`LiveState<S>`** - loading, lock, journal, storing, announcing - as
  `LiveDocument` is for documents. The users' read marks move onto it, out of `UserController`.
- **No `AgentStateController` in the kernel**: an agent's state is the agent side's (516); its one
  owner lies in `caelumora-agents`, with `AgentRecord` (T5.4).
- Consequences: the effects of a procedure on running actors become asynchronous, which is safe
  because the door admits only who takes part by the state; the rule "for state, the writer is the
  channel loop" in ARCHITECTURE.md and STORAGE.md changes; 593's "building blocks become requests
  to `run`" is replaced, recorded in 593's history once the step is decided.

**9. Several instances.** The procedure-lifetime hold moves into the lock table: who locks a
session it does not run holds it against every process sharing the store - needed by answer 8
already, since several programs share a store (554). Issue 122 is not on the roadmap, but every
decision keeps it open and thinks in its direction: a session runs in exactly one instance;
everything else stays in step through stored state and global events. What is missing for it: a
bus across instances, reaching the instance a session runs in, the agents' ledger writers across
instances, a hold that expires, and shared backends (272, 26).

**10. The session's own project.** Kept, as 467 decided; its lifecycle becomes the session's
companion through T1, as the group of its participants is.

**11. The store's record.** Step A only: one flattened `Record` field per kind. The record travels
with the document through read-modify-write, as the revision check needs; `Deleted<T>` stays as the
typed promise of a mark. STORAGE.md's "the mark is the storage's, not a field of the kind's" is
rewritten accordingly.

**12. Who counts for a right.** `Requirement` names whether the caller counts:
`Grant { grant, to: Principal | PrincipalOrCaller }`, `Explicit` one case of it. The rule: what a
participant may do in the place it takes part in, it may do as itself; what someone does as the one
who answers for an agent or a resource needs the principal's own right. `CancelChannel`,
`WakeChannel`, `OpenThread`, `RetryMessage` and `AnswerQuestion` count the caller; `ApproveToolCall`
the principal alone; `ReadAgentContext`, `ReadAgentComponents` and `StopSession` the owner;
secrets the principal alone, without the system. An agent taking part in a channel its owner may
not read may then open threads, retry, cancel and wake there.

## Appendix A. Findings by area

The reviewers' findings that are not carried in full by a theme, with their place. Confidence as the
reviewer gave it. The full reports, raw and unedited, are in
[2026-11-29-architecture-review/](2026-11-29-architecture-review/): `actors.md`, `channel.md`,
`lifecycle.md`, `records.md`, `security.md`, `components.md`, `storage.md`, and
`actors-branch-sites.txt` (the scan of every user/agent branch in the core).

**Actors.**

- `ActorId::None` as the default variant of an id; `Option<ActorId>` where an actor may be absent
  (issue 11 chose it; medium).
- Internal actors are defined two ways: `InternalActor::Approver` stored, the delegate by kind
  (`participant.rs:395-408`, `channel/mod.rs:372-375`) - with or without T6.5.
- `PersonalityKind::can_retry` and default limiting roles decided in the domain and again by the
  kind's actor (`personality.rs:20-44, 262-270`).

**Channel.**

- `ResolvedParticipant::context` and `context_in` build the same context twice
  (`resolved.rs:154-182`).
- `Participation::require_own_act`, `require_own_leave`, `require_own` - one function with an enum
  for the context asked in (`participation.rs:62-121`).
- `ChannelLoop::message` and `said_in` make the same store call (`history.rs:67-91`).
- Control by target: `cancel`/`cancel_actor`, `wakeup`/`wakeup_actor` → one function with a target
  (`control.rs:25-190`); low priority.
- `ChannelState` also answers the ownership tree for the sub-agents plugin (`state.rs:126-162`).
- `run` awaits a decision model inline (up to 5 s): could the request to respond be computed after
  the entry is recorded? (open question, issue 403).

**Lifecycle.**

- Rollback has several forms beside `Compensation`: hand-written reverse loops in `GroupManager`,
  the undo run by hand in `take_into_channel`, local cleanups (`make_from_template`,
  `WorkspaceManager::create`, `make_own`); use `all_or_nothing`.
- Personalities, templates and bundles have no manager and no controller, only the seed writes
  them (`scoped.rs:343`); a generic manager over T1's `Lifecycle` once users edit personalities
  (617).
- Running vs stored branched by hand: `Found`, `ChannelEntry`/`ChannelRun`/`Listed`,
  `lock_to_open`, `let_go_where_not_running`, `project_of` (`session/mod.rs:181-193`,
  `session/manager.rs:72`).
- `ControllerManager` also answers whether an agent exists, owner contexts, actor names
  (`controller/manager.rs:124, 274, 297`).

**Records.**

- `ContentRef` carries three per-copy transient fields (`content.rs:41-53`).
- Live predicates and page filters written twice (`is_shown_in_line`/`Filter::shown_in_line`, ...),
  each pair held by a test; `seen_by` decided in 451, the others could follow the same rule.
- Membership and turn ends copied field by field into the transcript (`transcript.rs:655-677`).

**Components.**

- Four dependency declarations on `ComponentKind` (`uses`, `needs`, `reads`, `writes`) - kept, each
  names who resolves it.
- Should the agent's model be a per-work extension rather than a component that keeps `Acting` -
  the one component given an identity (open question)?

**Storage.**

- `TranscriptStore` mixes the transcript with three near-identical getters of digest-kept values
  (`transcript.rs:66-127`): one generic read.
- `StateStore` per-state methods, re-implemented by every backend, with `get_channel_state`
  answering `NotFound` where the others answer a default (`store/lib.rs:472-525`).
- Workspace storage and content storage: one validated path type for both, one `destination`
  concept; merging the two stores rejected (an object store has no directories, moves or shell).
- Groups share their holder's UUID (`GroupId::of_session`): a bare UUID is ambiguous across kinds
  under any id-derived address.

**Security.**

- The "own" rule `owner_id == principal_id` stands in three places (`participation.rs:217-222`,
  `view/session.rs:550-553`, `view/channel.rs:1031-1033`); a one-line comparison, so no helper is
  proposed - noted for consistency only.
- Roles and compartments are reached through the confidentiality policy trait
  (`confidentiality.rs:58-63`): configuration held by `Policies`, the trait keeping decisions.
- `Views` is a service locator of 15 fields, holding `Participation` only for `candidates`.

## Appendix B. Justified as they are

What the reviewers examined and kept, so that it is not proposed again without a new argument:

- the history and the transcript as two logs (516, 387, 602 D7);
- the bus and the channel as two event concepts;
- `Chain`, `Ledger`, `Kept`, `Work`, `ModelProfile`, `Query`/`Filter`, `CheckedStore` over untyped
  `DocumentStorage`, `LiveDocument`, `Inbox`/`Behind`, `ResponderPolicy`, `Answering`;
- users and agents as two entity kinds; only persons approve; questions in person to persons only;
  only persons read an agent's context live;
- `ChannelRuntime` apart from the participant runtimes (360);
- threads as state of the channel, no loop per thread (557);
- reconciling a running object with its document as it starts (590);
- synchronous actor control past the queue;
- the approver as an internal actor;
- procedures as public types, never nested, with the shell-and-free-function split for reuse
  (593); `&Kernel` handed to procedures; revisions orthogonal to procedures;
- backends not components (324); the executors not components (127, 280); the reader/writer split
  of extensions; plugin vs library; three model clients; error judges in three crates;
- `AccessPolicy` and `ConfidentialityPolicy` apart (304); privacy apart from classification; agents
  not in access lists; `Admission` beside `check` (332); per-part labels (they are what makes the
  model useful across channels: 168, 421, 282);
- the separate entity and state stores; `HistoryStore` as a read model;
- the `WorkspaceController` deciding the use of its workspace (344);
- project and workspace as two concepts (one holds entities by name, the other files by path; 467).
