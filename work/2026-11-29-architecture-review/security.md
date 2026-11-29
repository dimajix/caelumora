# Architecture review - area `security`

Who may do what, what may flow where, and reading through views. Read-only review, 2026-11-29,
on `main` at `bdba2710`.

## Scope read

**Read in full (production code):**

- `docs/SECURITY.md`, `docs/PERMISSION-CHECKS.md`, `docs/CONFIDENTIALITY.md`; `AGENTS.md`;
  `docs/ARCHITECTURE.md` lines 1-200 and section *Principles*.
- `caelumora-security/src/`: `lib.rs`, `policies.rs`, `memberships.rs`, `context.rs`, `action.rs`,
  `access.rs`, `admission.rs`, `ownership.rs` (to line 328, tests skimmed), `confidentiality.rs` (to
  line 427), `privacy.rs`, `secret.rs` (to line 289), `testing.rs` (head).
- `caelumora-domain/src/security/{mod,refused,attributes}.rs`,
  `confidentiality/{mod,classification,clearance,label,reading,visibility}.rs` (production part),
  `privacy.rs`, `role.rs`, `secret.rs`.
- `caelumora-kernel/src/view/`: `mod.rs` lines 1-1035 (the code; lines 1035-3068 are tests,
  skimmed by test names), `session.rs`, `channel.rs`, `participant.rs`, `reader.rs`, `agent.rs`,
  `workspace.rs`, `group.rs`, `project.rs`, `context.rs` (to its tests).
- `caelumora-kernel/src/secret/{mod,env,file}.rs`, `kernel/places.rs`;
  `caelumora-kernel/src/channel/participation.rs` (production part).
- `caelumora-store/src/{access,memberships,places}.rs` (production part).
- `caelumora-api/src/{guard,reader,places,staging}.rs`.

**Sampled:** `kernel/agent.rs` (the `ActorRuntime` implementation: `acting_for`, `place_rule`,
`admit_tool_call`), `caelumora-api/src/runtime.rs` (signatures), `kernel/testing/mod.rs`
(`Recorder`), `template.rs:85-115`, the two security suites (structure, one test read),
`caelumora-domain/src/message.rs:220-300` (`published`), `history/recorded.rs:270-300`
(`as_seen_by`), `history/reader.rs`, `caelumora-memory/src/access.rs`, the plugins' view
signatures, issues 71, 133, 323, 516, 559, 577 and `issues/INDEX.md` (*Identity and access
management*).

Note: `caelumora-api/src/guard.rs` (`EndOnDrop`) and `staging.rs` (`Committing`, `CommitError`)
are not security: `guard.rs` ends work started outside the process when a call is dropped. The
file name *guard* suggests an access guard - see F15.

## Responsibilities inventory

One sentence each; **(!)** marks one that needs an "and also" or whose methods fall into groups.

| Type / trait | Responsibility |
|---|---|
| `SecurityContext` (security/context.rs) | Who acts, who answers, with whose rights, for whom - **(!)** *and also* where (`session_id`, `channel_id`), which no decision reads (F13). |
| `ActionType` (action.rs) | What a policy is asked: a verb on an entity of a kind, a listing, or one of 20 kernel acts. **(!)** 9 of the 20 are verbs on one stored entity in all but name (F2). |
| `Verb`, `CustomVerb`, `Requirement` | The verbs on stored entities; a kind's own verb is mapped onto a right the policy knows. Clean. |
| `Reclassified` | What a reclassification targets - **(!)** carries `Note`, a plugin's concept (F3). |
| `AccessPolicy` | Decides an action for a context (`check`, `check_each`, `admission`). Clean. |
| `AccessQuestions` | 19 named one-line translations of a question into an `ActionType`. **(!)** A family differing only in kind (F6). |
| `Enforcement` | Asks one action and turns a refusal into the caller's error, logged alike. Clean. |
| `Admission` | The policy's rule for one verb as a predicate over attributes, for one entity and for a list. Clean. |
| `OwnershipPolicy` | The access policy by owner, access list and principal. Clean, but its `check` matches 22 variants in 13 arms (F2). |
| `Memberships`, `NoMemberships`, `StoreMemberships` | What a policy learns of one group. Clean. |
| `Policies` | The access and confidentiality policy of a process as one pair. Clean. |
| `ConfidentialityPolicy` | Flow (`may_publish`), copying (`copyable`), clearance (`cleared`) - **(!)** *and also* the registry of the configured compartments and roles (`compartments()`, `roles()`, F14). |
| `ConfidentialityQuestions` | `may_*`/`require_*` over `ConfidentialityPolicy`, logged alike. Clean. |
| `ConfidentialityRules` | The configured rules. Clean. |
| `may_reach`, `may_reach_each` (fns) | Reach = read + cleared, for the store's lists and the bus. Clean. |
| `PrivacyPolicy` (+ `Private`, `SameOwner`, `SharedAudience`) | Whom a session lets read it from beyond. Clean. |
| `SecretManager`, `Vault`, `SecretsFor`, `SecretProvider` | Secrets by vault, each read asked of the policy in a bound name, and where they may be sent. Clean; `origins` is a second rule beside `UseSecret`, justified (send-to is not an access right). |
| `SecurityAttributes`, `AclEntry`, `Subject`, `Grant` | Owner and allow-only access list. **(!)** `use_up_invitation`/`give_back_invitation` are channel-join logic on a generic value - acceptable, small. |
| `Secured`, `SecuredMut` | An entity with attributes; lends its lists. Clean. |
| `Refused` | A refusal as an error source. Clean. |
| `Classification`, `Confidentiality`, `Compartment(s)` | Level + audience, the configured read relation, the one flow rule, join, fit. Clean. |
| `Clearance`, `Clearances` | What someone may see, judged by a rule of its own (F5). |
| `LabelCauses` | What set a message's label. Clean. |
| `Place`, `Reading` | One side of a copy; how far a reader reads a place. Clean, but *place* is overloaded (F15). |
| `Visibility` | Owner-only or published - **(!)** sits in `confidentiality` but is access (F4). |
| `Roles`, `RoleId` | The configured roles and their clearances. Module doc stale (F14). |
| `PrivacyConfig`, `SessionPrivacy` | A session as privacy sees it. Clean. |
| `Secrets` (domain trait), `SecretError` | The secrets bound to one name; how reading fails. Clean. |
| `Access<'a>` (store/access.rs) | Every store's checks, once for every kind. Clean and well cut. |
| `StorePlaces` / `StorePlacesReader` / `WorkPlaces` | Where a file backend keeps a scope / what the work is told of it. Clean, misnamed (F15). |
| `EnvSecretProvider`, `FileSecretProvider` (kernel/secret) | The kernel's two backends of a vault. Clean. |
| `EndOnDrop` (api/guard.rs) | Ends work started outside the process when its call is dropped. Clean; not security, misnamed file (F15). |
| `Committing`, `CommitError` (api/staging.rs) | A writer handed a turn's staged changes; how committing fails. Clean. |
| `Views` (view/mod.rs) | The root of navigation - **(!)** *and also* a service locator of 15 fields, the kernel's name directory (`name_of`, `access_snapshots`, `group_name`, `scope_snapshot`), the listing of what was deleted, the privacy lookup, and `subjects()` (F7, F8). |
| `Viewer` | Who navigates, and from which place. Clean. |
| `ReadingBasis`, `channel_reading` | The one rule how a channel is read. Clean; the basis is the user/agent split (F17). |
| `Reached<T>` | There / gone / never. Clean. |
| `SessionView` | A session reached - **(!)** *and also* `candidates` (a search and a preview of `Participation`), and `session_loop()` handing out the running loop (F8). |
| `ChannelView` | A channel reached, its history as the viewer reads it - **(!)** *and also* the user's unread counts, waiting, following, approvals pending (UI state of a user, 5 `ActorId::User` branches). |
| `ParticipantView`, `ParticipantState` (+ `UserParticipant`, `GoneParticipant`, `AgentParticipantState`, `AgentParticipant`) | A participant as the viewer may see it; what differs by kind is the state. Clean; flags are a family (F6). |
| `AgentView`, `WorkspaceView`, `GroupView`, `ProjectView` | One stored entity reached, `may_change`, `snapshot`. Four near-identical types (F7). |
| `AgentContextView`, `AgentContextError` | What an agent saw, for a context reader. Clean. |
| `SessionReader`, `ChannelReader`, `ParticipantReader`, `ViewError` | What the agent side reads of its session. **(!)** `ViewError` has 5 per-kind `*NotFound` (F7). |
| `Participation` (channel/participation.rs) | Decisions on participants: runnable, own act, own leave, cleared, scope. Clean; its "own" rule is repeated in two views (F11). |

## Families and duplications

1. **Kernel acts that are verbs on one entity** - `CancelChannel`, `WakeChannel`, `OpenThread`,
   `RetryMessage`, `AnswerQuestion` (read of the channel); `StopSession`, `ReadAgentContext`,
   `ReadAgentComponents` (owner of the session/agent); `ApproveToolCall` (read of the agent):
   `security/action.rs:57-106`, decided in `ownership.rs:206-249` by `granted(Read)` or `owns`.
   Hidden concept: a kernel `CustomVerb` of the channel/session/agent kind (F2).
2. **Authorship** - `ModifyMessage`, `RevokeMessage`, `Reclassify(Message)`, `Reclassify(Note)`,
   all `author == caller` (`ownership.rs:236-249`), plus `ReclassifyMemory` as a custom verb in a
   plugin. Hidden concept: an act on an authored part of an entity (F3).
3. **`AccessQuestions`** - `may_read_{session,channel,workspace}`,
   `may_change_{session,channel,workspace,project,agent,group}`, `may_write_workspace`,
   `may_delete_agent`, `may_restore`, `may_purge`, `may_retry_message`, `may_cancel_channel`,
   `may_read_agent_{context,tools,components}`, `may_approve` (`access.rs:77-225`, 19 methods) and
   the plugins' `SkillAccess` (2), `ArtifactAccess` (3), `MemoryAccess` (1): 25 one-line wrappers
   over `check`;
   the per-kind ones differ only in kind (F6).
4. **Stored-entity views** - `Views::{agent, agents_of}`, `{workspace, workspaces}`,
   `{project, projects}`, `{group, groups}`, the plugins' `skill/skills`, `artifact/artifacts`;
   `deleted_{agents,groups,workspaces,projects,sessions}` over the generic `deleted_of`; types
   `AgentView`, `WorkspaceView`, `GroupView`, `ProjectView` (`of`, `id`, `may_change`, `snapshot`
   with `scope_snapshot` and `access_snapshots` for whoever may change);
   `ViewError::{SessionNotFound, WorkspaceNotFound, ProjectNotFound, GroupNotFound,
   AgentNotFound}` (`api/reader.rs:155-166`) beside the one generic `StoreError::NotFound { entity,
   id }`. Hidden concept: one generic node over a `Stored` kind (F7).
5. **"Own" rule** - `owner_id == principal_id` in `Participation::own_context`
   (`participation.rs:217-222`), `SessionView::snapshot` `can_leave` (`session.rs:553`),
   `ParticipantView::may_leave` (`channel.rs:1031-1033`) (F11).
6. **The (initiator, classification) of a work** - passed to `commit_staged`, `create_content`,
   `can_keep_content`, `copy_attachment`, `session`, `channel`, `admit_tool_call`, `may_publish`,
   `address_questions`, `reader_of`, `writer_of` of `ActorRuntime` (`api/runtime.rs:114-263`, 28
   mentions of `initiator`), while `secrets(initiator)` binds once (F9).
7. **Owner-only parts given to context readers** - `Message::published` and
   `published_with_reasoning`, `HistoryEntry::published_with_reasoning`,
   `Envelope::for_context_readers`, `ActorEvent::for_context_readers`, `Reader::Participant {
   contexts }`, `ChannelView::contexts_read`, `ChannelLoop::context_readers_of`,
   `contexts_read_by` - all for reasoning alone (F4).
8. **Query subjects vs. admission** - `Views::subjects` (`view/mod.rs:627-643`) restates who an
   entry names the viewer by, beside `OwnershipPolicy::granting` (`ownership.rs:156-168`); a
   deliberately narrower listing filter (see *Rejected ideas*).
9. **Names read in the kernel's name** - `Views::name_of`, `name_and_owner_of`,
   `deleted_agent_name`, `agent_removal`, `agent_of`, `group_name`, `access_snapshots`,
   `GroupView::snapshot` (its own copy of the user/agent name lookup, `group.rs:51-75`),
   `ProjectView::snapshot`. One concept - the kernel's directory of names - spread over three files.

## Glossary

Concept names of the area. `~` marks suspected synonyms/overlaps; `!` an overloaded word.

- **SecurityContext**; caller, owner, principal, initiator; roles, limiting roles (limit);
  `system()`, `is_system`; `of_agent`, `of_approver`, `of_delegate`. Context notations in docs: U,
  T, A, E, V, C, M, S.
- **Actors** as seen by security: `ActorId::{User, Agent, System, Approver, Delegate, None}`.
  Approver and Delegate are kernel-made actors answered for by the channel's owner. `~` *actor*
  overlaps the channels area's actor (the running loop).
- **ActionType**, `Verb`, `CustomVerb`, `Requirement` (`Grant`, `Explicit`, `Owner`), `JOIN`,
  `WRITE`, `USE` (skill), `USE` (secret), `RECLASSIFY` (memory). `!` two constants named `USE`.
- **AccessPolicy**, `OwnershipPolicy`, `AllowAllPolicy`, `Admission`, `Memberships`;
  `AccessQuestions` (`may_*`), `Enforcement` (`require`); "answers for" (`answers_for`) `~`
  `owners_only` `~` "owners" - `owners_only` admits anyone with Read on the agent, not only owners.
- **SecurityAttributes**, `AclEntry`, `Subject` (`Actor`, `Role`, `Group`, `Everyone`), `Grant`
  (`Read`, `Write`, `Join`), invitation; `Secured`, `SecuredMut`; `Refused`.
- **Group**: team, participants' group, project members' group.
- **ConfidentialityPolicy**, `ConfidentialityRules`, `ConfidentialityQuestions`;
  `Classification` (level, compartments, audience, general), `Confidentiality` (level),
  `Compartment(s)` (read relation), flow rule (`flows_to`), `join`, `join_within`,
  `surely_flows_to`, `fitted_into` (release), label (`Work::label`), `LabelCauses`;
  `Clearance(s)` (cleared, `cleared_for`, `require_cleared`) `~` the flow rule (F5).
- **Privacy**: `PrivacyConfig`, `SessionPrivacy`, `PrivacyPolicy`.
- **Reach** (concept 4), `may_reach`, `Reached<T>`, `require_reached` (store) `~` `channel_reading`
  `~` `usable_in` (workspace).
- `!` **Reading** (`confidentiality::Reading`: whole/released/nothing) vs **Reader**
  (`history::Reader`: participant/outsider/channel) vs **readers** (`SessionReader` etc., the agent
  side's facade of the views) vs `ReadingBasis`. Three concepts, one word root.
- `!` **Place**: `confidentiality::Place` (channel + classification + privacy); `StorePlaces`,
  `StorePlacesReader`, `WorkPlaces` (directories on the host); "rules of a place" (approval rules
  of system/session/channel, `place_rule`); `personality_named(name, place: &Scope)`. Four meanings.
- `!` **Admission**: `security::Admission` (predicate of a verb); `ChannelLoop::admission` (what
  enters a channel); `admit_tool_call` / `ToolExecutor::admit`; `Participation::require_admitted`.
  Four meanings.
- `!` **Visibility** (`confidentiality::Visibility`, owner/channel), `ToolVisibility`
  (call/arguments/result), `reasoning_visibility`; vs `visible_from` (history attendance) vs
  `CommandExecutor::visible`.
- **Viewer**, `Views`, view/node, edge, snapshot, `Detail`, flags (`can_*`); `~` *reader* (above).
- **Secrets**: vault, `SecretRef`, `SecretProvider`, origins, fallback, `Secrets`, `SecretsFor`.
- **Participation**: runnable, own act, own leave, admissible, in scope, cleared.
- **Owner-only**: `Visibility::Owner` `~` "readers of the agent's context"
  (`ReadAgentContext`) - since issues 628/630 the two are the same audience for reasoning (F4).
- **Approval rules** (`ApprovalRule`, `RuleDecision::{Allow, Ask, Deny}`), the policy of tool
  calls that `CallTool` (always true) defers to (F16).

## Change-history analysis

Numbers with `--follow` cross the renames of 2026-11-01 (issues 516/517/522); without it they start
there. Both are given; `--follow` may attribute some history of a moved predecessor.

| File | commits (follow / since rename) | why the interface changed |
|---|---|---|
| `kernel/tests/security_suite.rs` (6,626 lines; + agents' suite 4,726) | 293 since 2026-10-02 / 87 | 323 (19), 593 (14), 560 (7), 467 (6), 304 (6), 516 (5), 602 (4), 598 (4). 38 of the 86 commits since the rename change transcript lines (literal questions, `kernel/testing/mod.rs:122-178`); the rest change how the suite calls the operations (593: `world.projects.delete` became `procedures.run(project::Delete::new(..))`, efadcbb0) or comments naming internal functions (46ac0f1e). The trust boundary 516/517 accounts for 5. See F1. |
| `kernel/src/view/mod.rs` (1,035 code + 2,033 tests) | 252 since 2026-10-01 / 48 | Of the 48: **29 touch only the test module** (hunks below line 1035); code changes are moves (516/517/522/523/528, 9), features (555, 558, 560, 561, 573, 590, 593, 605). With follow: 323 (15), 516 (12), 417 (5). The file's churn is test churn: its tests drive channels, threads, approvals and history - the whole kernel. See F7. |
| `kernel/src/view/channel.rs` | 133 / 32 | 417 (6, history attendance), 516 (5), 602 (4, threads), 607 (3, notes out), 557 (3), 293, 282, 264. Features of the channel reaching the view: every new UI datum (unread 404/595, waiting 594/603, threads 595, usage 573) is a method here. |
| `security/ownership.rs` | 123 / 12 | New actions or rules (557 OpenThread, 562 LeaveChannel, 590 LeaveSession, 583 commands, 310 secrets, 605 limit, 518 memory) - **a new conversational act needs a new variant, a new match arm, a describe/refused arm, a recorder label** (F2); restructurings 304/312/323/332/341; tightening 477/491. |
| `security/action.rs` | 20 / 9 | New variants: 557 `OpenThread`, 562 `LeaveChannel`, 590 `LeaveSession`, 583 command shape, 586 `CallTool`, 310 `Explicit`. Ownership move 516/517/522, rename 459. |
| `security/context.rs` | 11 / 6 | 557 ×2 (`of_delegate`, giving to read), 597 `covers_limit`, 605 limit semantics. Each new kind of kernel actor added a constructor. |
| `store/access.rs` | 68 / 4 | 323 (7, kinds generic), 293, 459 (`Presence`), 492 (purge begun), 322 (clearance in the store), 448, 505. **Converging**: the generalisations of 323/322/332 made it stable - a model of what F2/F6/F7 propose elsewhere. |
| `api/reader.rs` | 18 / 11 | Created by 516 (8); features 547, 549, 555, 573, 575, 607. |
| `api/runtime.rs` | 12 since rename | 518 commit, 549 ×2, 552, 553, 557, 602 ×3, 607: each capability an agent needs became a method with `initiator` (F9). |

Classification over the area: features adding a parameter/variant/method (largest share:
`ActionType`, `ActorRuntime`, `ChannelView`); ownership moved (516/517/522: ~15 commits); security
tightened (477, 491, 549, 597, 605); renames (459, 409, 573); test-only churn (most of
`view/mod.rs`, much of the suite). Avoidable by generalisation: the new `ActionType` variants
(F2), the per-kind questions and view methods (F6, F7), the suite's literal transcripts rewritten by
behaviour-preserving refactorings (F1), the reasoning-only special path of 628/630/631 - the three
most recent commits on `main` (F4), and the per-call `initiator` (F9).

Share of all commits since 2026-09-01: ~215 of 2,324 reference an IAM issue (~9 %), ~57 a
confidentiality issue (~2.5 %). `caelumora-api` as a whole: 58 commits since it was made
(2026-11-01), led by 602 (5), 587 (4), 583 (4), 520 (3) - features of threads, commands and models,
not follow-ups of 516/517 (549 ×2).

## Central questions

### (a) How many mechanisms decide?

Three decision functions, with about a dozen side rules that are not expressed through them:

1. `AccessPolicy::check` over `ActionType` - verbs on entities via `Admission` (also its list
   form), listings, plus 20 hand-written acts. One mechanism, two forms. **Inputs**: context,
   attributes, memberships.
2. `ConfidentialityPolicy` - three rules: `flows_to` (publish, store ceilings, tool-set
   destinations, workspace both ways), `Clearances::admits` (participants, user reads, store
   reach), `PrivacyPolicy::permits` (copy across sessions, inside `copyable`).
3. History attendance - `Reader` + `Attended` ranges + `Audience` decide which entries a reader
   sees at all (`Recorded::seen_by`, `visible_from`, issue 417). Not mentioned among the four
   concepts of PERMISSION-CHECKS.

Side rules decided outside both policies:

- owner-only parts (`Visibility`, `ToolVisibility`, `reasoning_visibility`) + `Message::published`
  + `Reader::Participant.contexts` (F4);
- approval rules of a place (`ApprovalRule::decide`, `kernel/agent.rs:128-135`) and the owner's own
  rules (`answer_by_rule`) - the actual decision on tool calls, since `CallTool` is always true
  (F16);
- `CommandDescription::owners_only` (inside the policy, a flag on the action);
- `Participation`: `own_context` (owner == principal), `require_in_scope` (`Scope::admits`),
  `require_runnable`;
- scope holders and `*OutOfScope` checks (`ScopeHolders::require`);
- secret `origins` (`Vault::require_sent_to`);
- `pending_questions` shown only to whom they ask (`channel.rs:1183-1187`);
- `shows_approvals`, `contexts_read`, `unread`, `waiting`, `user_follow` - `ActorId::User`
  branches in `ChannelView`;
- `can_leave` computed by `owner == principal` in two views (F11);
- sub-agent bounds (`covers_limit`, `max_depth`, `max_open`);
- invitations used up (`use_up_invitation`);
- key-space rules for attachments (`AttachmentManager::lies_in`, `claim`).

So: one access mechanism with several inputs, one flow mechanism with three rules, and one
visibility mechanism (attendance) the docs do not list as a concept - plus owner-only redaction,
which is a fourth concept in practice.

**Check sites** (approximate - regex over `require`, `require_*`, `may_*`, `check_each`,
`may_reach`, `channel_reading`; doc comments and test modules cut): ~110 in kernel production code
in 35 files (most: `view/channel.rs` 18, `channel/run.rs` 13, `view/mod.rs` 8, `procedure/
session.rs` 6), the store's one `Access` (7 operations, every kind), ~15 in the plugins, and 4
asked for the agent side through `ActorRuntime`. PERMISSION-CHECKS has ~190 table rows. The six
files sampled against it (`template.rs`, `scoped.rs`, `event.rs`, `channel/delegation.rs`,
`channel/settings.rs`, `session/channels.rs`) each map to a row; `template.rs:105` (an
`UpdateSession` per agent of a template) is covered only by reference to *Take someone in*. The map
is in sync in what I sampled; it is the size of the map - ~190 rows of prose - that measures the
cost.

### (b) Questioning recorded decisions

**Confidentiality model.** Symbol counts (non-comment): `ToolVisibility` 128 sites in 34 files,
`lowered` 93 in 19, `Visibility::Owner` 28 in 12, `copyable/may_copy*` 27 in 6, `as_seen_by` 24 in
8, `published_with_reasoning` 14 in 5, `for_context_readers` 12 in 3, `LabelCauses` 11 in 4,
`join_within` 10 in 4, `names_only` 8 in 3. The core (`flows_to` + compartments + levels) is small
and sound; the cost lies in (1) per-part labels below the channel's level, (2) lowering a channel
(ending turns, external tasks, `names_only`), and (3) the owner-only axis. Per-part labels are
stated by the agent side, which the kernel does not check (SECURITY.md 601-604, open issue 559).
Option "classify places only" - every message, note and memory entry labelled as its channel:
removes `join_within`, `LabelCauses`, most of `Work::see`, and with it the need for issue 559; it
loses issue 168 (memory of a turn that saw only internal things recallable in internal channels),
issue 421's per-entry reading of released entries, and issue 282's attachment labels. I would keep
labels (they are the reason the model is useful across channels) but simplify around them: F4, F5,
F17.

**Trust boundary (516/517).** What it costs: the reader facade (`api/reader.rs` 206 lines,
`view/reader.rs` 153 lines of pure delegation), the per-call `initiator` (F9), and a stream of
issues that each close one in-process hole: 549 (done), 559 (open), 604 (open). What it buys: a
library cannot name a policy, a manager or a store - the compiler refuses it
(`scripts/library-deps.sh`) - which is real and cheap dependency discipline. What it cannot
buy: in-process Rust code can read the environment, the file system and memory; the docs admit
this (ARCHITECTURE *Principles*: "What the kernel cannot enforce it does not pretend to"), yet
"trusted for nothing" invites the next 559. Suite churn is **not** caused by it (5 of 87). See
F10.

### (c) `view/mod.rs` and the shape of the views

The views are two kinds: **stored-entity nodes** (agent, workspace, project, group, and the
plugins' skill and artifact) that are one generic navigation written by hand six times (F7), and
**live nodes** (session, channel, participant) that are genuinely different - reached through a
running loop or the store, read by `Reading`, holding run state. `view/mod.rs` is two-thirds tests;
its code part mixes root navigation, a name directory, deleted listings, `subjects()`, the reach
rule and the privacy lookup (F7, F8).

### (d) Users and agents

They read through the same views and the same policy; the difference is chosen by `Viewer::place`
(`ReadingBasis::of`, `view/mod.rs:960`), not by kind, which is right. The divergences:

- a user reads a channel whole or not at all (`mod.rs:1001-1004`); an agent also entry by entry -
  a user may not read the released entries of a channel they may read but are not cleared for as a
  whole (F17);
- owner-only reasoning goes to users alone (`channel.rs:497`), questions in person to users alone
  (`channel.rs:1182-1187`), approvals to users alone (`channel.rs:550-558`) - human-in-the-loop
  rules, justified;
- unread, waiting, following (`channel.rs:209, 632, 655`) - UI state of a user, justified, but on
  the node, not on a user-facing extension;
- an access list names users only, an agent counts by its owner (`attributes.rs:85-92`;
  `ownership.rs:162` `everyone` only where an actor is a user) - the delegate model, justified;
- an agent reads `Get` and `Grant` verbs also as the caller (`granting_as_caller`), a user as
  principal = caller anyway - one rule, no divergence.

## Findings (ranked)

### F1 - The suite asserts literal question transcripts; refactorings rewrite it

- **Where:** `caelumora-kernel/tests/security_suite.rs` (6,626 lines, 151 literal `checks(&[...])`
  lists), `caelumora-agents/tests/security_suite.rs` (4,726 lines, 36), `kernel/testing/mod.rs:
  122-178` (`Recorder`).
- **Wrong:** Each test asserts the exact ordered questions per actor. 38 of the 86 commits since
  2026-11-01 change transcript lines. Issue 593 - a refactoring of how lifecycles are guarded -
  changed the transcripts in 7 of its 14 commits, mostly by *adding* reach questions every allowed
  actor passes (72f9c98b: "alice: GetSession(alice's) yes", "alice: GetChannel(alice's) yes",
  "alice: Cleared(alice) yes" before an unchanged "alice as helper: LeaveChannel(alice's) yes");
  outcomes did not change. The other 7 changed only how the suite calls operations (efadcbb0:
  `world.projects.delete` → `procedures.run(project::Delete::new(..))`): the suite is coupled to the
  operation API as well. SECURITY.md 632-636 makes every transcript change "a change of the
  permissions an action needs, reviewed as one" - so every refactoring is reviewed as a
  permission change.
- **Proposal:** Assert separately (1) the **outcome** per role (owner/participant/stranger:
  allowed, not found, forbidden) and the **set** of actions that must be asked and answered yes -
  the permission record; (2) the **order rule** (reach, own request, own permission, others) as a
  property checked over the transcript by one function. Literal transcripts only where order is
  the point (probing). Drive operations through one small facade of the suite, so that moving an
  operation (manager → procedure) changes one place.
- **Replaces:** most of the 187 literal lists; most suite edits on refactorings.
- **Cost:** a large, mechanical rewrite of both suites.
- **Conflicts with:** issue 198 (the suite "asserts the questions asked in a user's name, in
  order - the record") and SECURITY.md 632-636.
- **Confidence:** high in the cost observed, medium in the remedy (198 chose the transcript on
  purpose, to catch looking at others before one's own permission - the property in (2) keeps that).

### F2 - Nine "kernel acts" are verbs on one stored entity; each new act grows five places

- **Where:** `security/action.rs:57-106, 214-271`, `ownership.rs:206-249`, `testing/mod.rs:144`.
- **Wrong:** `CancelChannel`, `WakeChannel`, `OpenThread`, `RetryMessage`, `AnswerQuestion` (read
  of the channel), `StopSession`, `ReadAgentContext`, `ReadAgentComponents` (owner), and
  `ApproveToolCall` (read of the agent) carry one entity's attributes and are decided by a right.
  Issue 323 cut 1 kept them as variants calling them "no act on one stored entity" - which they
  are. Each new act (557, 562, 590) added a variant, a `describe` arm, a `refused` arm, a policy arm
  and often an `AccessQuestions` method. The memory plugin already does the same kind of thing
  the other way: `RECLASSIFY` is a `CustomVerb` with `Requirement::Owner`
  (`caelumora-memory/src/access.rs:15`).
- **Proposal:** Kernel `CustomVerb` constants of the channel, session and agent kinds (`CANCEL`,
  `WAKE`, `OPEN_THREAD`, `RETRY`, `ANSWER`, `STOP`, `READ_CONTEXT`, `READ_COMPONENTS`, `APPROVE`),
  as `JOIN` and `WRITE` are. The three owner acts (`StopSession`, `ReadAgentContext`,
  `ReadAgentComponents`) fold into `Requirement::Owner` unchanged. **Caveat for the six read-granted
  ones:** they are decided today by `granted()` - principal only - while `Requirement::Grant`
  admits the caller too (`granting_as_caller`, `ownership.rs:150`): an agent taking part would gain
  them as itself. `Requirement` then needs to say whether the caller counts (e.g. `Grant { grant,
  by: Principal | PrincipalOrCaller }`, `Explicit` becoming a case of it). Keep as variants what
  is not one entity's: `List`, the authored acts (F3), `ReadAgentTools` (two objects), the four
  command actions (flag `owners_only`), `Leave*` (always yes, asked in another's context),
  `CallTool`.
- **Replaces:** 9 of 20 variants, their arms in `describe`, `refused`, `check` and the recorder;
  future acts become one constant.
- **Cost:** medium; suite labels stay (`describe` gives the same names); a policy loses
  exhaustiveness over those 9 - the trade-off 323 weighed for plugins' verbs and accepted.
- **Conflicts with:** issue 323 cut 1 (the list of variants kept).
- **Confidence:** medium-high.

### F3 - Authored parts are asked three ways; `Reclassified::Note` is a plugin's concept in the core

- **Where:** `action.rs:107-126, 355-369`; `ownership.rs:236-249`; `caelumora-notes/src/
  view.rs:285`; `caelumora-memory/src/access.rs:15`.
- **Wrong:** Modify/Revoke a message, reclassify a message or a note: all "the author is the
  caller", some "or the holder's owner". The notes moved into a plugin (607) but their action
  stayed in the core's `Reclassified`, while memory reclassification is a plugin `CustomVerb`.
- **Proposal:** One action on an authored part: `ActionType::Authored { verb: AuthoredVerb
  (Modify | Revoke | Reclassify), author, holder: (EntityKind, &SecurityAttributes) }`, decided
  "author is the caller, or - for `Reclassify` - the holder's owner where the holder is a channel".
  Or, smaller: the notes plugin uses a `CustomVerb` as memory does, and `Reclassified` loses
  `Note` - not equivalent as it stands: `Requirement::Owner` is decided by the principal, a note by
  `author == caller_id`; it needs the authored rule as a `Requirement` too.
- **Replaces:** `ModifyMessage`, `RevokeMessage`, `Reclassify(Message|Note)`; one of two plugin
  routes.
- **Cost:** small-medium. **Confidence:** medium.

### F4 - Owner-only parts are access, applied by one special case for reasoning

- **Where:** `domain/confidentiality/visibility.rs`; `message.rs:232-271`
  (`published`, `published_with_reasoning`, `has_owners_reasoning`); `history/recorded.rs:279-300`;
  `history/reader.rs:96-108`; `view/channel.rs:480-509`; `Envelope::for_context_readers`.
- **Wrong:** `Visibility::Owner` is documented as "ownership, not sensitivity"
  (CONFIDENTIALITY.md 327-328) but lives in `confidentiality`. Since 628/630/631, owner-only
  *reasoning* goes to whoever may read the agent's context, live and in the history; owner-only
  *tool arguments and results* do not, though the same readers see them in the context panel. One
  audience, two rules, and a parallel `published_with_reasoning` path through message, entry,
  envelope and event.
- **Proposal:** Name the audience: an owner-only part is for **the readers of the agent's context**
  (`ReadAgentContext`). One redaction, `published_for(reads_context: bool)`, applied to every
  owner-only part; `Reader::Participant.contexts` keeps deciding it. Move `Visibility` out of
  `confidentiality`.
- **Replaces:** `published_with_reasoning` (×2), `for_context_readers` (×2), `has_owners_reasoning`
  as a special case.
- **Cost:** small-medium; a behaviour change: context readers see owner-only tool parts in the
  stream - nothing they cannot read already.
- **Decided before:** issue 628 (2026-11-28) chose option 3 for reasoning alone, to be built
  keeping issue 61's principle that what is visible in a channel depends on the channel alone; tool
  arguments and results were not weighed there. The proposal extends that decision rather than
  reversing it, and puts 61's principle in question for all owner-only parts alike.
- **Confidence:** medium.

### F5 - The clearance rule differs from the flow rule only where the flow rule defeats it

- **Where:** `domain/confidentiality/clearance.rs:20-56`; `classification.rs:186-197`.
- **Wrong:** A clearance with a compartment does not see general information
  (`Clearance::sees`: `None => compartments().is_empty()`, `Some(own) => any read`), while general
  information flows into any compartmented destination (`flows_to`). Example: Alice is cleared
  `confidential {hr}` only. A general `confidential` message may be published into a
  `confidential {hr}` channel (`may_publish` → `flows_to`), where Alice reads it; she may not read a
  general `confidential` channel. Likewise an agent in the `{hr}` channel that may read
  (`GetChannel`) a general `confidential` channel of the session copies from it as a whole. The
  distinction "a person belongs, a channel is published" protects nothing the flow rule lets
  through.
- **Proposal:** A clearance is a classification a person may receive: `cleared(X)` iff X is public
  or X `flows_to` one of the clearances read as classifications. `Clearance` keeps its form
  (level + at most one compartment); `sees` becomes `flows_to`.
- **Replaces:** one of the three confidentiality rules; makes "cleared for a channel" and "what
  flows into it" one answer.
- **Cost:** small in code; a semantic change for configurations that give compartment-only
  clearances: they then see general information of their level.
- **Conflicts with:** issue 133 (history 2026-09-30, decided "this is not the flow rule").
- **Confidence:** medium (the example is from the code; whether the asymmetry is wanted for
  another reason is the maintainer's to say).

### F6 - `AccessQuestions` and the plugins' access traits: 25 wrappers, a family by kind

- **Where:** `security/access.rs:77-379`; `caelumora-skills/src/access.rs:22-48`,
  `caelumora-artifacts/src/access.rs:14-65`, `caelumora-memory/src/access.rs:18-37`.
- **Wrong:** Each per-kind method is `check(get|update|delete|custom(KIND, attrs))`; a new kind or
  verb means a new method, and a plugin brings a trait of its own for its kind (323 cut 3). The
  AGENTS.md sign "many similar methods differing only in the kind they handle".
- **Proposal:** One generic question over the kind: `may::<T: Stored>(context, verb, &attrs)` (kind
  from `T::KIND`), or `may_entity(context, kind, verb, &attrs)`; named methods remain for what is
  no verb on an entity (after F2: `ReadAgentTools`, commands, authored acts).
- **Replaces:** ~20 methods and three plugin traits.
- **Cost:** small-medium, many call sites. **Conflicts with:** issue 71 (one named question per
  place) and 323 cut 3 (`SkillAccess`). The name stays - in the verb - so 71's aim (one place,
  one name) holds. **Confidence:** medium.

### F7 - Stored-entity views: one generic node written six times; `view/mod.rs` mostly tests

- **Where:** `view/mod.rs:455-489, 555-616, 729-812`; `view/{agent,workspace,group,project}.rs`;
  `caelumora-skills/src/view.rs:30-70`; `caelumora-artifacts/src/view.rs:47-100`;
  `api/reader.rs:155-166`.
- **Wrong:** list / get / deleted per kind, each mapping store errors to a per-kind `NotFound`;
  four node types with `of`, `id`, `may_change`, `snapshot` and the same `access_snapshots`-if-owner
  pattern. `view/mod.rs` (3,068 lines) is 1,035 lines of code and 2,033 of tests that drive whole
  sessions; 29 of its 48 commits since 2026-11-01 touched only the tests.
- **Proposal:** (1) A trait `EntityView { type Entity: Stored; fn of(Views, Self::Entity) -> Self }`
  and `Views::get::<V>(id)`, `Views::list::<V>(query)`, `Views::deleted::<T>(query)` (the latter
  exists as `deleted_of`); `ViewError::NotFound { kind, id }` as `StoreError::NotFound` is. Session,
  channel and participant stay hand-written (justified). (2) Split `view/mod.rs` by concern:
  `root.rs` (navigation), `names.rs` (the kernel's name directory, family 9), `reach.rs`
  (`channel_reading`, `ReadingBasis`, `Reached`, `gone_*`), and move each test to the node it tests.
- **Replaces:** ~14 methods, 4 node types' boilerplate, 5 error variants; most churn of mod.rs.
- **Cost:** medium (the plugins' extension traits change too). **Confidence:** high for the split,
  medium for the generic node.

### F8 - `Views` is a service locator and hands out the running loop

- **Where:** `view/mod.rs:149-195` (15 fields: `Participation`, `ActorManager`,
  `ControllerManager`, `AttachmentManager`, `WorkspaceManager`, `ComponentRegistry`, ...);
  `view/session.rs:83-89` (`session_loop()`), `view/channel.rs:183-188` (`running()`).
- **Wrong:** SECURITY.md 701-704: "a view ... offers nothing that changes something or acts in
  someone's name". `session_loop()` is public so that a plugin's writer can act on a running channel
  (issue 557 T2; used by `caelumora-subagents/src/writer.rs:83`). The view is the route to the
  thing that acts.
- **Proposal:** Writers are bound by the kernel (`extend_writers`); give the writer what it acts on
  at binding (the `SessionLoop` in the kernel's binding code), not through a view. Then `Views`
  needs neither `Participation` (used only by `candidates`) nor the loops publicly.
- **Cost:** small-medium. **Conflicts with:** the 557 T2 decision. **Confidence:** medium.

### F9 - The work's `(initiator, classification)` travels with every runtime call

- **Where:** `caelumora-api/src/runtime.rs:114-263`; `kernel/agent.rs:68-90, 275-377`.
- **Wrong:** "A piece of work has one context" (SECURITY.md 424) but the API has no type for the
  work: 11 methods take `initiator` (most also `classification`), while `secrets(initiator)` returns
  a bound `Secrets`. Two styles for one concept; every new capability adds the pair again (549, 553,
  557, 602).
- **Proposal:** `ActorRuntime::work(initiator, classification) -> Box<dyn WorkRuntime>` (or a
  `WorkRef` value) bound once per piece of work, which carries `session`, `channel`,
  `admit_tool_call`, `may_publish`, `secrets`, the content methods, `reader_of`, `writer_of`,
  `commit_staged`. The kernel still builds the context at every call (516 holds).
- **Replaces:** the pair on 11 signatures; one of two binding styles.
- **Cost:** medium, across `caelumora-agents`. **Confidence:** medium (overlaps the api area).

### F10 - "Trusted for nothing" promises more than an in-process boundary holds

- **Where:** `docs/ARCHITECTURE.md` *Principles*; SECURITY.md 586-604; issues 549, 559 (open), 604
  (open).
- **Wrong:** The kernel checks every call in the actor's name - good - but labels, the answer text,
  the sub-agents' personality list and the transcript are the agent side's word, and the library can
  use `std` directly. Each finding of this kind opens an issue whose fix is either impossible
  in-process or moves agent-side logic into the kernel.
- **Proposal (architecture question):** keep the crate cut (it is cheap and keeps the API honest),
  and restate the guarantee as two levels: the kernel *enforces* access to its resources in the
  actor's name; a library is *trusted for honesty* - the labels and content of what it writes and
  the bounds it checks on its side - and is reviewed as kernel code is. Close 559 and 604 as
  accepted under that statement, or move only what is cheap (604's list to the writer).
- **Cost:** documents; no code. **Confidence:** medium.

### F11 - The "own" rule is written three times

- **Where:** `channel/participation.rs:217-222`, `view/session.rs:550-553`,
  `view/channel.rs:1031-1033`.
- **Proposal:** One predicate (e.g. `SecurityContext::answers_for_actor(owner)` or on
  `ResolvedParticipant`) used by all three. **Cost:** small. **Confidence:** high.

*(F12 withdrawn after checking its caller - see* Rejected ideas*, `Views::subjects`.)*

### F13 - `SecurityContext` carries a place no decision reads

- **Where:** `security/context.rs:43-44`; PERMISSION-CHECKS *Decided to stay*: "The place in a REST
  context. No decision reads it".
- **Wrong:** `session_id`/`channel_id` are set by every constructor and read only by
  `caelumora-subagents/src/writer.rs:86, 114, 184, 211` to find the work's channel - which the
  `Viewer::place` holds. Identity and location in one type.
- **Proposal:** Remove them; the writer takes the channel from the work's place. The constructors
  lose two parameters. **Cost:** small-medium (many `SecurityContext::new` call sites).
  **Conflicts with:** PERMISSION-CHECKS *Decided to stay*, "The place in a REST context" (which
  keeps the place but says no decision reads it). **Confidence:** medium (a widened grep finds
  readers only in `caelumora-subagents/src/writer.rs`, 6 sites).

### F14 - The registry of roles and compartments is reached through a policy trait

- **Where:** `confidentiality.rs:58-63` (`compartments()`, `roles()`); `view/mod.rs:665-672`;
  `domain/role.rs:1-7` ("the `AccessPolicy` translates both ways" - stale: it is the
  `ConfidentialityPolicy`).
- **Proposal:** Roles and compartments as configuration held by `Policies` (or a `Classifications`
  value), the policy trait keeping decisions alone; fix the module doc. **Cost:** small.
  **Confidence:** low-medium.

### F15 - Overloaded names

- *place* (4 meanings), *admission* (4), *reader/reading* (3), *visibility/visible* (3) - see the
  glossary. `owners_only` / `answers_for` admit anyone the agent's list lets read it.
  `caelumora-api/src/guard.rs` holds `EndOnDrop`, no guard. Two constants named `USE`.
- **Proposal:** `StorePlaces` → `StoreDirectories`; `security::Admission` → `Admitted` or
  `VerbPredicate`; `history::Reader` → `HistoryAudience`/`ReadAs`; `owners_only` → `for_answerers`;
  `guard.rs` → `end_on_drop.rs`. **Cost:** renames. **Confidence:** medium.

### F16 - Tool calls are decided by a third policy that has no name

- **Where:** `ownership.rs:254-256` (`CallTool` always true); `kernel/agent.rs:128-135, 336-347`
  (`place_rule`, `ApprovalRule::decide`).
- **Wrong:** The decision on a call is `RuleDecision::{Allow, Ask, Deny}` from the system's, the
  session's and the channel's rules and the owner's own rules; the `AccessPolicy` hook decides
  nothing. PERMISSION-CHECKS counts it under "rules of particular actions".
- **Proposal:** Name it as the policy of tool calls beside the two (or let `CallTool` be decided by
  the rules as the policy's input). Commands (humans) and tools (machines) would then have
  comparable policies - relevant to the review's question of offering commands to agents.
  **Cost:** documents, small code. **Conflicts with:** PERMISSION-CHECKS *Decided to stay*:
  "`CallTool` stays a hook for another `AccessPolicy`". **Confidence:** low-medium.

### F17 - A user reads a channel whole or not at all

- **Where:** `view/mod.rs:1001-1004`; `ReadingBasis`.
- **Wrong:** An agent reads released entries of a channel it may not read as a whole; a user who
  may read the channel (`GetChannel`) but is not cleared for its classification reads nothing,
  not even entries released to a level they are cleared for.
- **Proposal:** Every reader has a bound: an agent its place's classification (flow), a person
  their clearances (with F5: the same rule). `Reading::Released` then serves both, and
  `ReadingBasis` reduces to choosing the bound. **Cost:** medium (REST/web UI need to show a
  partially readable channel). **Conflicts with:** CONFIDENTIALITY.md 245-246 ("a channel they are
  not cleared for is not found, and not listed - even for its owner"). **Confidence:** low-medium; a
  product decision.

## Rejected ideas / justified specialisations

- **Merging `AccessPolicy` and `ConfidentialityPolicy`.** Orthogonal by design (issue 304,
  reversing 138): rights depend on attributes and memberships, flow on classifications alone.
  Justified.
- **Dropping privacy into classification.** Consent of a session's people is not sensitivity
  (CONFIDENTIALITY.md 304-317). Justified; the three policies are small and transitive.
- **One generic node for session, channel, participant.** They hold run state, are reached
  through a loop, read by `Reading`, and their participant state differs by kind. Justified.
- **Agents in access lists.** An entry for an agent would let it exceed its owner. Justified.
- **The store's own checks plus the operation's pair (rule 2).** One `Access` for all kinds is
  the best-cut part of the area; the pair is decided and cheap.
- **`Admission` beside `check`.** One rule in two forms so that lists and decisions agree (332).
  Justified.
- **Removing per-part labels** ("classify places only"). Presented as an option in (b); rejected
  as a recommendation because it loses 168/421/282, which are the model's point.
- **`Views::subjects` derived from `Admission`.** Considered as a duplicate of the policy's
  admission (`view/mod.rs:618-643` vs `ownership.rs:156-168`); rejected: its one caller,
  `ArtifactViews::artifacts` (`caelumora-artifacts/src/view.rs:74`), deliberately lists what is
  shared with the viewer by name and leaves out what reaches them only as a channel's participant
  (SECURITY.md 675-677, issue 308); the store's admission still decides each item. A listing
  choice, not a second rule.
- **Removing the 516/517 crate cut.** Its dependency discipline is worth more than it costs; only
  the wording of the guarantee is in question (F10).
- **Folding `ReadAgentTools`, the command actions, `Leave*` into custom verbs.** Two objects, a
  flag, or another's context - they are not one entity's verb. Kept as variants in F2.
- **User-only UI state on `ChannelView`** (unread, waiting, follow). It could move to an
  extension, but it is read where the node is; the gain is small.
- **Session dir told to agents (577).** For one person owning everything, decided; bounded by that
  premise.

## Open questions

1. Is the difference between "principal only" (`granted`) and "principal or caller"
   (`granting_as_caller`) a right of its own, to be named in `Requirement`, or an accident of
   where each arm was written? F2 depends on it.
2. Is the clearance asymmetry for general information (F5) wanted for a reason the code does not
   show, given the flow rule lets general information into compartmented channels?
3. Is the trust boundary meant against misbehaving libraries or against mistaken ones? The answer
   decides 559 and 604 (F10).
4. Should the suite record *which* permissions an action needs (a set) or *in which order* it asks
   (a sequence)? Issue 198 says the former; the code asserts the latter (F1).
5. Should context readers receive all owner-only parts in the stream, as they do reasoning (F4)?
6. Should a user see released entries of a channel they may read but are not cleared for (F17)?
