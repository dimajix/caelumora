# Architecture review — area `actors`

Actors, participants and their runtimes; the thesis "users and agents are interchangeable"; the
actor side of "commands could be tools for agents". Read-only review of the state at `bdba2710`.

## 1. Scope read

**Paths.** `domain/`, `kernel/`, `api/`, `store/`, `security/` stand for `caelumora-<crate>/src/`.
Unprefixed: `user.rs`, `approval.rs`, `delegate.rs`, `kinds.rs`, `manager.rs` are
`kernel/actor/*`; `run.rs`, `participants.rs`, `threads.rs`, `delegation.rs`, `resolved.rs`,
`participation.rs` are `kernel/channel/*`; `envelope.rs`, `event.rs`, `state.rs` are
`domain/actor/*`; `participant.rs` is `domain/channel/participant.rs`; `entry.rs`, `recorded.rs`,
`filter.rs` are `domain/history/*`; `personality.rs`, `question.rs`, `external_agent.rs`,
`approval/mod.rs` are in `domain/`. Where a name is ambiguous it is prefixed.

**Docs, in full or the sections on the subject:** AGENTS.md; docs/ARCHITECTURE.md (Crates, The
domain, How a message travels, Agents are made of components, Agents that run elsewhere, State and
persistence); docs/CHANNELS.md 539-1484 (Acting in a channel, Participants, Acting on the channel
as a whole, Actors and envelopes, External agents, The channel and actor runtime; 1075-1136 only
as a preview); docs/COMMANDS.md 1-27 and 93-375 (28-92 only as a preview); docs/APPROVALS.md (all
but 120-190, rules of places/persons); docs/SECURITY.md 52-123,
407-467, 719-790. The maintainer's memory `users-like-agents.md`.

**Code read in full (non-test part):**
`caelumora-domain/src/actor/{mod,envelope,event,state}.rs`, `user.rs`, `agent/{mod,personality}.rs`,
`external_agent.rs`, `approval/mod.rs`, `question.rs`, `channel/participant.rs`;
`caelumora-kernel/src/actor/{mod,manager,kinds,user,approval,delegate}.rs`,
`kernel/{actor,acting,agent,channel}.rs`, `agent/{mod,spec,manager}.rs`,
`channel/resolved.rs` (1-193), `transport/memory.rs`;
`caelumora-api/src/{actor,runtime,transport}.rs`.

**Sampled:** `approval/rule.rs` (1-122, 360-462; the matcher internals 123-360 skimmed by
signature), `approval/shell.rs` (1-32 and signatures only - a bash tokenizer, no actor concern),
`user_provider/*` (mod.rs in full, manager/file/accept_any by signature), `channel/run.rs`
(admission 960-1140, 670-700, 1540-1555), `moderator/policy_moderator.rs` (250-545),
`moderator/user_driven_policy.rs`, `history/entry.rs` (600-720), `history/recorded.rs` (95-165),
`view/channel.rs`, `view/participant.rs`, `channel/threads.rs`, `channel/participants.rs`,
`command/mod.rs` (CommandContext), `caelumora-agents/src/actor/body.rs` (1-113) and the `impl Actor`
blocks of `agent.rs` / `external_agent.rs`.

**Tests:** only setup sampled: a `UserActor` test needs a `test_kernel()`, a `ChannelRuntime`, a
`ChannelLoop` and stored users (`user.rs:1151-1175`); the approver's tests a whole channel loop
(`approval.rs:507-520`). Neither actor can be tested against a narrow interface, unlike the
agent actors, which are built against `dyn ActorRuntime`.

**Issues:** Decision sections read: 516 (decisions 9, 13, step 5b.5), 557 (the delegate), 594
(D1-D4), 596; grepped for decisions only: 28, 269, 278, 437, 618; status only: 124, 340, 490, 612.

## 2. Responsibilities inventory

| Type | One sentence | Verdict |
|---|---|---|
| `ActorId` (domain/actor/mod.rs:28) | Who an envelope is from or about: user, agent, approver, delegate, system, nobody. | OK, but `None` as `#[default]` variant (l.30) is "no actor" inside the id type; 5 matches must handle it (mod.rs:50,86,95; filter.rs:242; recorded.rs:132). |
| `ActorDescription` (mod.rs:125) | What of an actor is public in its channel. | OK. |
| `ActorState` / `ProcessingStateHolder` (state.rs:207, 289) | Where an *agent* stands in its turn. | Misnamed: 8 of 9 states are turn steps; user/approver/delegate always return `Idle` (user.rs:1042, approval.rs:387, delegate.rs:343). |
| `Envelope` (envelope.rs:114) | An event with when/where/in which chain it was sent - **and also** what the history records of it (`entry`, 236-478), whom it goes to (`recipients`, 548-570), what a frontend shows where (`is_shown_in_line`, `addresses`, `concerns`, 171-217), rejection/refusal building, log text. | Needs "and also" four times; `entry` and `describe` carry `expect(too_many_lines)` for issue 490 (open). Overlaps the events reviewer. |
| `EventContext` (envelope.rs:19) | Where an event happens and in which chain. | OK. |
| `ActorEvent` (event.rs:23) | Everything any actor sends or is sent: ~50 variants. | Closed union over every actor kind's vocabulary (see §3). |
| `Participant` (participant.rs:364) | Who takes part, by reference: user or agent. | OK. |
| `InternalActor` (participant.rs:396) | An actor belonging to a channel without taking part. | One variant (`Approver`); the delegate is internal by another route (§8 F9). |
| `User` / `UserProfile` / `UserChannelState` (user.rs) | The system's record of a person / what they say of themselves / how far they read. | OK each; `UserChannelState` is the user's twin of `AgentChannelState` (domain/user.rs:355-358 says so). |
| `Agent` (agent/mod.rs:46) | A stored delegate of its owner, made of a personality. | OK. |
| `Personality` (personality.rs:203) | What an agent consists of and how it behaves. | Holds `kind` as a closed enum that a registry keys on (F10). |
| `PersonalityKind` (personality.rs:22) | Which actor runs an agent - **and also** whether it can answer again (`can_retry`, l.38) and the default of limiting roles (l.262-270). | Kind behaviour in the domain. |
| `HearsDuringTurn` & co. (personality.rs:53-190) | What an agent takes in between steps of a turn. | OK; `HearsFrom::Users` is a deliberate per-kind choice (justified, §9). |
| `RemoteState` / `OpenTask` (external_agent.rs) | What one agent kind (A2A) keeps of its remote side, inside every `AgentChannelState`. | Protocol-flavoured (contextId, task id) state of one library's kind lives in the domain (F10). |
| `Approver` / `ApprovalStrategy` (approval/mod.rs:29, 44) | The channel's approver config and how answers decide. | OK. |
| `ApprovalRequest` / `ApprovalVerdict` / `ApprovalDecision` | A call waiting for approval, the decision, one person's part. | Parallel to `QuestionRequest` / `Answers` (F2). |
| `ApprovalRule` & matchers (rule.rs) | Standing decisions on tool calls. | OK (not actor-specific). |
| `Questions` / `QuestionRequest` / `Answers` (question.rs) | What a tool asks people before it runs, and the answers. | `resolve` (l.258) hard-codes "users". |
| `Actor` trait (api/actor.rs:46) | What the channel runs of a member - **and also** agent turn control (wakeup, cancel, retry_turn, interrupt_tool_call, turn_under_way, answering_in, takes_part_in_several_threads) - **and also** agent introspection (tool_sets, components, commands). | Groups use disjoint concerns; F1. |
| `Answering` (api/actor.rs:185) | The one way an envelope's context is built. | OK, good generalisation (issue 352). |
| `ActorRuntime` trait (api/runtime.rs:54) | What an *agent's* actor asks the kernel. | Agent-only by its methods (`agent()`, `personality()`, `load_channel_state() -> AgentChannelState`, `build_components`), named generally (F6). |
| `EventSender` / `EventReceiver` (api/transport.rs) | How an actor speaks and hears. | OK. |
| `UserActor` (kernel/actor/user.rs:49) | A person's proxy in a channel: forwards what they do **and also** keeps what waits for them (open questions, open approvals), answers approvals by their rules, runs channel commands and routes agent commands, feeds their outbox. | Big but cohesive around "the person here"; the commands part is its own concern (F3). |
| `ChannelWatch` (user.rs:104) | A frontend's follow of a user's outbox. | OK. |
| `ApproverActor` (kernel/actor/approval.rs:68) | Decides approval requests by the answers of those who may approve. | OK. |
| `DelegateActor` (kernel/actor/delegate.rs:42) | Carries briefs into a thread and what came of them back. | OK. |
| `ActorManager` (kernel/actor/manager.rs:40) | Keeps each actor's outbox across runs. | Name promises more than it does (only outboxes, only used by users). |
| `AgentKinds` (kernel/actor/kinds.rs:31) | The registered kinds of agent and how their actors are built. | Keyed by a closed enum (F10). |
| `ParticipantRuntime` (kernel/kernel/actor.rs:34) | What a kernel-side actor runs with in its channel. | Used by the approver, which is no participant (F6). |
| `Acting` (kernel/kernel/acting.rs:21) | In whose name something acts; context built per call. | OK. |
| `AgentRuntime` (kernel/kernel/agent.rs:47) | The kernel's implementation of `ActorRuntime`. | OK. |
| `ChannelRuntime` (kernel/kernel/channel.rs:37) | What a channel loop runs with; source of participant runtimes. | OK. |
| `ResolvedParticipant` / `ResolvedKind` (channel/resolved.rs:25, 38) | A member as a document names it, resolved to its controllers. | Name says "participant", holds approver and delegate too. |
| `AgentManager`, `AgentSpec`, `AgentError` | Lifecycle of agents. | OK; module doc stale (agent/mod.rs:1-4 names `crate::actor::agent`, `crate::actor::external_agent`, moved by issue 370). |
| `UserProvider` / `UserManager` / `Credential` | Where users come from, and verification. | OK; justified asymmetry with `AgentManager` (§9). |
| `Rejection`, `RequestReason`, `RetryTarget`, `Pick`, `EventId`/`SpanId`, `CallPermit`, `TransportError`, `OriginEventSender`, `InMemoryEventReceiver/Sender`, `Addressee`, `Answers`, `Response`, `Shown`, `Lagged`, `Run`, `OpenApproval`, `PendingApproval`, `Carrying`, `ChannelAnswering`, `AgentFactory` | Each one small concept, read in full. | OK, no finding. |

## 3. Families and duplications

1. **"A tool call waits for a person"** - two parallel implementations:
   `ApprovalRequest` (approval/mod.rs:110-127) and `QuestionRequest` (question.rs:95-105) share
   `id, session_id, channel_id, thread_id, agent_id, tool_call`; 10 `ActorEvent` variants with a
   parallel lifecycle (event.rs:27-75: Requested / Answered / Declined-or-Denied /
   Withdrawn-or-Closed / Granted-Denied-TimedOut); two registries in `UserActor` (user.rs:80, 85;
   take/forget/answer at 228-320, 646-712, 893-935); two `pending_*` in `Turn`
   (domain/turn.rs:243-290, each opening with `let ActorId::Agent(agent) = … else`); `Waiting
   {approvals, questions}`; parallel arms in `Envelope::concerns` (envelope.rs:197-210),
   `ActorEvent::is_waited_for` (event.rs:596-607) and `HistoryEntry::recipients`
   (entry.rs:688-718). The generic concept: an *ask* - a request of a call put to people, answered,
   declined, closed or decided (F2).
2. **One operation, two front-ends (tool and command)**: `/skill`+`load_skill`,
   `/skills`+`list_skills`, `/subagent`+`start_subagent`, `/workspace run`+`run_command` (587 reuses
   the tool's `run_description`), `/compact`+the compaction activity, `/memory`, `/private-notes`
   beside their readers. Issue 596's decision cites the pattern ("as `skills` offers `/skill` beside
   `load_skill`"). Four command traits (`Command`, `ChannelCommand`, `AgentCommand`,
   `TerminalCommand`) beside `Tool` (F3, shared with the components reviewer).
3. **Agent turn control on every actor**: 10 `Actor` methods with no-op defaults
   (api/actor.rs:79-147);
   `AgentActor` overrides 9 (agents/actor/agent.rs:1054-1335), `ExternalAgentActor` 4
   (external_agent.rs:1299-1393), the three kernel actors none (F1).
4. **Per-kind channel state**: `get/put_agent_channel_state` and `get/put_user_channel_state`
   (store/lib.rs:474-511); a user's `ReadMark` per thread (domain/user.rs:358-372) and an agent's
   `Heard`
   are both "where this participant stands in the channel's history". Different meanings (read by
   eye vs. taken in); a shared `ParticipantChannelState` keyed by `ActorId` is possible but I see
   little gain - noted, not proposed.
5. **Requests to an agent from a participant**: `CommandRequested`, `NudgeRequested`,
   `RetryRequested` - three request events, each with its own admission (run.rs:986-1015,
   1121-1135), two user-only, one not (F5).
6. **Internal actors**: approver (stored in `Channel::internal_actors`, built with a
   `ParticipantRuntime`) and delegate (derived from state, built from explicit parameters,
   delegate.rs:85-105) - two ways to be internal (F9).
7. **Kind dispatch for name/record lookup**: `ControllerManager::actor_name` (controller/manager.rs:
   281-300), `Views::name_of` (view/mod.rs:886-890), `participant_state`
   (view/participant.rs:97-128),
   `procedure/participant.rs:561-562`, `workspace/reaper.rs:180-191`. Technically necessary (two
   stores), each a two-arm match - not worth a helper by the maintainer's rule on one-liners; could
   collapse only if users and agents became one entity kind, which I do not recommend (§9).

## 4. Glossary (area `actors`)

| Term | Where | Notes / suspected overlaps |
|---|---|---|
| actor | `Actor`, `ActorId`, CHANNELS | Anything that sends/receives in a channel. Docs say "participant of a channel" in api/actor.rs:40 and kernel/actor/mod.rs:1 - but approver/delegate are explicitly *no* participants (participant.rs:388). |
| participant | `Participant`, `ResolvedParticipant`, `ParticipantRuntime` | User or agent listed. `ResolvedParticipant` and `ParticipantRuntime` also cover approver/delegate → overloaded. |
| internal actor | `InternalActor`, `Channel::is_internal` | Approver; delegate by `ActorId` kind. |
| former participant | `FormerParticipant` | OK. |
| resting (agent) | AgentManager docs | Deleted agent kept in channels. No user counterpart. |
| person / user | `is_person`, `ActorId::User`, `MessageRole::User` | `MessageRole::User` is the model's role and is also used for a delegate's give-back and a user's call (delegate.rs:199, user.rs:399) - the LLM role leaking as a domain word. |
| agent, external agent | `Agent`, `PersonalityKind::External`, `ExternalAgentActor` | "kind" of agent = personality kind. |
| approver, decision, verdict, answer, rule | approval/* | `ApprovalStatus` used both for a person's answer and a verdict (approval/mod.rs:167). |
| question, answers, response, addressee, decline | question.rs | Parallel to approval terms. |
| delegate, giver, recipient, brief, delegation | delegate.rs, CHANNELS | "delegate" also means "an agent is its owner's delegate" (SECURITY 409) - **synonym clash**: `ActorId::Delegate` (thread courier) vs. the security notion (agent acting for owner). |
| runtime: channel / participant / actor / agent | kernel/kernel/*, api/runtime.rs | `ActorRuntime` (trait) is the agent's; `AgentRuntime` (struct) implements it; `ParticipantRuntime` serves non-participants (F6). |
| acting | `Acting`, `ActingKind` | In whose name. Overlaps `SecurityContext` builders `of_agent/of_approver/of_delegate`. |
| answering | `Answering`, `ChannelAnswering` | Envelope context builder. |
| outbox, watch, shown | `ActorManager`, `ChannelWatch`, `Shown` | User-only in practice. |
| inbox, heard | `EventReceiver::heard`, `Heard` | Twin of `ReadMark` (§3.4). |
| waiting | `snapshot::Waiting`, `ActorState::WaitingForUser`, `ToolCallStatus::WaitingUser` | "WaitingForUser" also covers approvals; "WaitingUser" only questions → inconsistent. |
| state | `ActorState`, `AgentChannelState`, `UserChannelState`, `TurnState`, `RemoteState` | `ActorState` is an agent's turn step. |
| turn / work / answer / activity / command turn | turn.rs, work.rs | External agent's "request" = turn (CHANNELS 1415). |
| kind | `PersonalityKind`, `AgentKinds`, `ResolvedKind`, component kinds | Three different "kind" registries/enums. |
| nudge / request to respond / mention / addressees | `NudgeRequested`, `ResponseRequested`, `Message::addressees` | Two ways a participant is "asked" (F4). |
| issuer | `CommandContext::issuer` | Typed as `&UserActor`. |
| principal / owner / caller / initiator | `SecurityContext` | The four-field context is the existing generalisation of user vs agent. |

## 5. Change-history analysis

Commits per file (`git log --follow`): `api/actor.rs` 117, `kernel/actor/user.rs` 178,
`kernel/actor/approval.rs` 135, `kernel/kernel/actor.rs` 55, `kernel/kernel/agent.rs` 27,
`api/runtime.rs` 13, `domain/actor/mod.rs` 7, `domain/channel/participant.rs` 3.

- **`Actor` trait - new agent feature needed a method (dominant).** 602 changed `cancel()` to
  `cancel(thread)` and added `takes_part_in_several_threads` (2683001d), changed
  `turn_under_way()` to `turn_under_way(thread)` (a1e62a0a); 611 made `cancel` return `bool`
  (2c4c7440); 276 added `interrupt_tool_call`; 235 `retry_turn`; 270 `components`; 377 the
  `stop`/`leave` split (issue numbers from the trait's doc comments; 54d8ca58 and b4ee2ab9
  touched the trait under an older path, not verified line by line). Each edited the trait every
  actor implements, for behaviour only
  agents have. **A separate turn-control facet (F1) would have confined all of these to agent
  actors.**
- **`UserActor` - security boundary moved (567, 516) and new user capabilities.** 567 steps 8-14
  moved checks from the actor to the channel's door; 594/603 added the "what waits" registries;
  602 added `thread` parameters to every act; 587 `send_call`; 583 commands as objects. The 594/603
  work duplicated the question registry for approvals - **F2 would have avoided the second
  registry**; the 602 sweep touched every act method because each builds its envelope separately.
- **`ApproverActor` - ownership moved and security tightened.** 567 (approver takes the answer by
  the request alone, refuses with `EventRefused`), 603 (follows participants by channel events),
  312 (`ApproveToolCall`). Mostly bug/boundary work; the design held.
- **`ParticipantRuntime` / `AgentRuntime` - ownership moved (516).** "each runtime its own"
  (51911c7a) moved agent-only methods into `AgentRuntime`; 557/602 added `threads`/`origin_of` to
  both. Necessary boundary work; the remaining asymmetry (user/approver use the struct with
  `pub(crate)` loop access, agents the trait) is what F6 addresses.
- **`ActorRuntime` - feature parameters.** 549 (`copy_attachment`, `load_attachments`), 552/553
  (`create_content`, `can_keep_content`), 518 (`commit_staged`), 607 (notes leave). Additions per
  plugin capability; the reader/writer extension mechanism (516 5b) already generalised most of it.
- **Domain actor/participant - renames/moves (526) and new kinds (557: `ActorId::Delegate`).** A new
  internal actor added a variant to `ActorId`, an arm to every `match` on it (§6), a
  `ResolvedKind` variant, a `history::filter` arm, a `Recipients::reaches` case - but not an
  `InternalActor` variant (F9).

## 6. Every user/agent branch in the core (central task)

Found by a scripted grep over non-test code of the five core crates (patterns: `Participant::`,
`ActorId::<kind>`, `ResolvedKind::`, `as_user_id`, `as_agent_id`, `is_person`, `UserActor`,
`ToUsers/ToAgents`, `user_actors/agent_actors`, `PersonalityKind::`, `is_internal`, `can_retry`,
`takes_part_in_several_threads`, …), 196 lines, plus non-match branching found by reading.
Constructors (`ActorId::User(id)` as a value) are excluded. Grouped by reason; **N** = technically
necessary, **J** = justified by a stated design decision, **U** = could be unified / no stated
reason.

### 6.1 Dispatch to the entity behind the id (N)
`participant.rs:33-43` (actor_id/of), `actor/mod.rs:50-116` (FieldValue, fixed_name, id, as_*),
`resolved.rs:64-79, 142-145`, `channel/mod.rs:804-811` (`create_actor`: UserActor / AgentKinds /
ApproverActor / DelegateActor), `controller/manager.rs:281,299-300`, `view/mod.rs:886-890`,
`view/participant.rs:98-128`, `procedure/participant.rs:561-562`, `workspace/reaper.rs:180-191`,
`kernel/event.rs:56-57`, `template.rs:455-475` (domain), `kernel/template.rs:60-66`,
`controller/channel.rs:304` (join/leave announced only for listed kinds),
`moderator/policy_moderator.rs:460-472` (`ModeratorActors::add_actor` files by kind).

### 6.2 Security: an agent is its owner's delegate, never a principal (J - SECURITY.md 409-460, issues 255, 341, 477, 491)
`security/attributes.rs:79` (owner kinds), `:87` (ACL names users only), `group.rs:301-333`
(teams/projects hold users), `group/manager.rs:67`, `project/manager.rs:65`,
`workspace/manager.rs:98` (`OwnerNotAUser`), `security/ownership.rs:170` (`Everyone` only for a
user), `view/mod.rs:637,653`, `security/privacy.rs:50` (`SameOwner` only a user owns),
`domain/privacy.rs:59` (the session's *people*), `agent/mod.rs:148` (system owns no agent),
`resolved.rs:157-179` (context per kind). Consistent and principled; this is the reason most other
differences exist. Issue 340 (teams as owners, open) is where it may change.

### 6.3 Human judgement: approve, be asked questions, read an agent's context (J, partly U)
- `approval.rs:129` approvers are users only; `:149` only a user newcomer is asked; `run.rs:1027`
  `ApprovalAnswered` only from a user; `entry.rs:690,699` routes. **J**: an agent acts with its
  owner's
  rights, so `may_approve` would be true for an owner's agents - an agent could approve its
  sibling's
  calls and approval would lose its meaning (a person in the loop). The reason is nowhere written at
  these sites.
- `participants.rs:482` `address_questions` users only; `question.rs:267` `resolve(users)`;
  `envelope.rs:563` answers delivered only if sent by a user; `entry.rs:708,711`;
  `recorded.rs:106` `Recipients::users`. **J** for `Owner`/`Initiator`/sensitive questions;
  **U** for `Addressee::Handle` - asking another agent by handle has no stated reason to be refused
  (an agent can be asked by mention anyway).
- `run.rs:691`, `view/channel.rs:497` only users read an agent's context (issues 628/630). **J**: an
  agent passes on what it reads.
- `domain/turn.rs:244, 271` `pending_approvals/questions` only for an agent's turn;
  `ApprovalRequest::agent_id`
  / `QuestionRequest::agent_id` typed `AgentId`. **U**: since 587 a person makes calls too; the
  asker
  could be an `ActorId`.

### 6.4 Who may send what at the door (mixed)
`run.rs:1044-1050` `CommandRequested` user-only (**J** by issue 28, as long as it stands);
`run.rs:1054-1059` `NudgeRequested` user-only (**J, unstated**: a nudge is routed with no hop
counted (policy_moderator.rs:207-214, `asking` keeps `agent_hops`), so an agent sending nudges
would escape `max_agent_hops` - the reason exists but is written nowhere at the check);
`RetryRequested` not restricted (run.rs:987-1023) - the third request to an agent, admitted
otherwise; `run.rs:1064-1082` `MessageGiven`, turn events agent-only (**N** - only agents have
turns); `run.rs:1032-1037` decisions approver-only (**N**); `run.rs:1061, 1116` `GivenToRead`
delegate-only (**N**); `entry.rs:684` command/retry recorded only to an
agent.

### 6.5 Delivery and attention (N in substance, U in form)
`recorded.rs:129-160` (`of_kind`, `reaches`: users see all threads, agents only theirs, approver by
flag, delegate its thread), `filter.rs:233-242` (`ToUsers`/`ToAgents`/`ToApprovers`),
`entry.rs:643` (command answers to users), `envelope.rs:560` (`CommandStarted` to users),
`history::Recipients{users, agents, approvers}`. The real distinction is *observer* (a frontend that
shows everything, sorted by thread) vs *hearer* (an agent that takes in its threads) - a property of
how the actor consumes, keyed today on the kind. `Actor::event_filter` (api/actor.rs:58) already
lets each actor declare what it takes. Could be expressed as an audience an actor declares; low
value
now, worth knowing for observer participants (issue 124, open).

### 6.6 Routing and responding (U)
`policy_moderator.rs:282` only an agent's message counts a hop (**N** - chain bound);
`policy_moderator.rs:494-501` only agents are candidates for the responder policy (**J** - a person
is
never auto-asked); `policy_moderator.rs:524-531` only a mentioned *agent* is asked to respond, a
mentioned user is not (**U**, F4); `user_driven_policy.rs:32` (**J** - a configurable policy).
`domain/message.rs:191` `addresses_a_user` and `envelope.rs:183-210` exist because of F4.

### 6.7 Threads (mixed)
`channel/threads.rs:294` a *person* opens a thread only at the line (**U** - CHANNELS.md 251 states
the rule but no reason; agents open anywhere); `threads.rs:79` origin checked only for a person
(**J** - stated race for tool calls, CHANNELS 252-255); `delegation.rs:65` recipient must be an
agent
(**J** - "what comes of a brief is the turn that answers it, which a person has not");
`participants.rs:206`, `run.rs:421` `takes_part_in_several_threads` (external agent: **N**, one
remote state).

### 6.8 Views and frontends (mostly N)
`view/channel.rs:210` (`user_follow` - only users have outboxes), `:556` (`shows_approvals`), `:633`
(`waiting` from the user's actor), `:655` (`unread` from `UserChannelState`), `:894`
(`PersonalityKind::can_retry`), `view/session.rs:310`, `view/channel.rs:302,313,322`,
`command/participant/list.rs:53-61`, `command/participant/add.rs:85`, `command/agent/usage.rs:65`,
`command/channel/leave.rs:62` (own agents only), `controller/workspace.rs:253` (an agent reads the
workspace from its place; **J** - place-bound reading), `run.rs:1546-1555` (a user reads the history
with the contexts it may read), `channel/participants.rs:85-96, 406, 420`,
`channel/spec.rs:35`, `procedure/participant.rs:1135-1148` (`Followed::Agent` - see 6.10),
`view/context.rs:75`.

### 6.9 Agent-only behaviour of a personality (N)
`personality.rs:38` (`can_retry`), `:98` (`HearsFrom::Users`), `:267` (external default roles),
`participation.rs:40` (personality readable), `participation.rs:205` (agent scope admits channel),
`context/profile.rs:406`, `history/recorded.rs:244`.

### 6.10 Lifecycle (U)
`procedure/participant.rs:1101-1148`: the session follower follows **agents'** deletion and restore
(they rest in channels and come back); a deleted **user** is "shut out" at login/renewal
(SECURITY.md 728-736), and I found no follower of user deletions in `procedure/`. No reason is
stated in CHANNELS.md; what happens to such a user's running actor I did not verify.

### 6.11 Non-match branching
- `Actor` trait defaults "none for a user, an approver" (api/actor.rs:64-147) - F1.
- `ChannelLoop::user_actor` downcasts `Arc<dyn Actor>` to `UserActor` through `Any`
  (kernel/channel/mod.rs:790-794), and to `DelegateActor` (kernel/channel/delegation.rs:252) to
  sync it; `Actor: Any` exists for these two (and a test downcast, approval.rs:562).
- Uncited scan hits of the same kinds: domain/channel/mod.rs:315-316 (`Channel::agents`),
  kernel/view/group.rs:54,64 (members by kind), kernel/channel/participants.rs:392,500 and
  kernel/channel/mod.rs:735 (`is_internal` filters). The scan output:
  [actors-branch-sites.txt](actors-branch-sites.txt).
- `CommandContext.issuer: &UserActor` (command/mod.rs:80) - F3.
- `ModeratorActors{user_actors, agent_actors, internal_actors}` (policy_moderator.rs:447-450).
- `UserChannelState` vs `AgentChannelState` and their store methods (store/lib.rs:474-511).
- `ParticipantRuntime::command_executor` doc "Only a UserActor runs them" (kernel/actor.rs:104-108).

**Tally:** of ~60 distinct branch sites, ~25 are dispatch (N), ~20 follow from the principal/delegate
security model or human judgement (J), ~10 have no stated reason and could be unified: the nudge
restriction, mention-of-a-user, line-only threads for people, question handles to agents only users,
`agent_id` typed as asker, user-deletion not followed, and the `Actor` trait / `CommandContext`
typing.

## 7. Three runtimes: one concept or three?

They are three layers of one concept - *what X runs with: a narrowed view of the kernel, acting in
X's name* - narrowing `Kernel → ChannelRuntime → ParticipantRuntime → AgentRuntime`:

- `ChannelRuntime` (kernel/channel.rs:37) is what the channel loop is built with (issue 360:
  services read once) and the only source of participant runtimes. **Justified as separate**: its
  subject is the channel, not one member.
- `ParticipantRuntime` (kernel/actor.rs:34) is a kernel-trusted member's: `acting_for`, threads,
  controllers, `channel_loop()` (pub(crate)), access policy, outbox manager, attachment manager,
  command executor.
- `ActorRuntime` (api/runtime.rs:54, served by `AgentRuntime`) is the trust boundary of issue 516:
  what an agent-side actor may ask, nothing handed out.

The split between the last two is **justified as a boundary** (516). What is not justified:
(a) the **names** - `ActorRuntime` is agent-only by its methods, `ParticipantRuntime` serves the
approver, which is no participant, and the delegate gets no runtime at all; (b) the **asymmetry of
access** - the user's actor calls ~10 `ChannelLoop` methods directly (`said_in`, `mentions`,
`taking_part_in`, `agent_commands`, `agents_named`, `runs_in`, `retryable_turn`, `classification`,
user.rs:344-544, 796-826) where an agent goes through a reader. Issue 516 decision 13 kept the name
`ActorRuntime` "as other actors of applications may come" - but no non-agent actor can implement
against it today. See F6.

## 8. Findings (ranked)

### F1 - The `Actor` trait is an agent trait with no-op defaults (high impact, confidence medium-high)
**Where:** api/actor.rs:46-173. Of 19 methods, 10 concern an agent's turns or build (wakeup 100,
cancel 106, takes_part_in_several_threads 112, interrupt_tool_call 122, turn_under_way 129,
answering_in 135, retry_turn 145, tool_sets 79, components 86, commands 94); `state()` 73 returns an
agent turn step. `UserActor`, `ApproverActor`, `DelegateActor` override none of them (and return
`Idle`); `ExternalAgentActor` overrides 4. `Actor: Any` (l.46) exists for two downcasts, to
`UserActor`
(kernel/channel/mod.rs:793) and `DelegateActor` (kernel/channel/delegation.rs:252).
**Wrong:** two concepts in one trait - *a member the channel runs* (id, name, describe,
event_filter, run, heard, stop, leave) and *a worker with turns* - so every agent feature edits
every actor (§5: 602, 611, 276, 235, 270).
**Proposal:** `Actor` keeps the membership contract; turn control moves to a facet, e.g.
`fn turns(&self) -> Option<&dyn Turns>` with `state, wakeup, cancel, retry_turn,
interrupt_tool_call, turn_under_way, answering_in`; introspection (`tool_sets, components,
commands`) to a second facet or to the views reading the agent's stored state. The channel keeps
typed handles to its user and delegate actors beside its `dyn Actor` map, so `Any` leaves the
public trait. `ActorState` becomes the facet's (rename, e.g. `TurnStep`; `TurnState` is taken).
**Replaces:** 10 default methods, the `Any` downcast, three `Idle` stubs.
**Cost:** medium - call sites in `channel/control.rs`, `run.rs`, moderator (`state()` for sleeping
candidates), views, `takes_part_in_several_threads` checks; agents crate adapts its two impls.
**Conflicts:** none recorded.

### F2 - Approvals and questions are one concept, an *ask*, implemented twice (high impact, confidence medium)
**Where:** §3.1 (approval/mod.rs:110-170, question.rs:93-170, event.rs:27-75, user.rs:80-320,
646-935, turn.rs:243-290, envelope.rs:197-210, event.rs:596-607, entry.rs:688-718,
`snapshot::Waiting`, `ActorState::WaitingForUser` vs `ToolCallStatus::WaitingUser`).
**Wrong:** "a call waits for people" is one lifecycle - put, answered, declined, closed - with two
deciders: the approver (strategy over who may approve) and the asking agent (first answer of those
asked). Every change to the lifecycle is made twice (594/603 built the approval registry after the
question registry).
**Proposal:** one `Ask { id, place, asker: ActorId, tool_call, kind: AskKind }`,
`AskKind::Approval { explicit, suggested }` | `AskKind::Questions(Questions)`; events `AskPut {
ask, to }`, `AskAnswered { id, answer }`, `AskWithdrawn/Closed`, `AskDecided` (approval verdict);
one user-side registry; one "what waits" count. The approver stays the decider of the approval
kind; sensitivity stays a property of questions. `asker: ActorId` also lets a person's call (587)
be approved by others, if ever wanted.
**Replaces:** 2 request types, ~10 event variants down to ~5, 2 registries, 2 `pending_*`,
parallel arms in 4 rule functions.
**Cost:** high - wire and stored formats (allowed), web UI, TUI, agents crate tool executor.
**Rejected half:** merging the *deciders* (questions decided by the approver) - the rules genuinely
differ (§9).

### F3 - Commands and tools: one operation, two front-ends; the issuer is not a user (high impact, confidence: medium-high for the issuer, medium for the operation)
**Where:** command/mod.rs:75-85 (`issuer: &'a UserActor`); outside comments the channel
commands use the issuer for `id()` (3×), `security_context()` (~20×), `request_response` (1×),
`send_call` (1×), and pass it on whole twice (`kernel/command`, `caelumora-notes/src/command.rs`);
pairs in §3.2; user.rs:730-869 (`execute_command`, `request_command`).
**Wrong:** what a command needs of its issuer is "an actor acting in a context, which can send in
its own name" - nothing user-specific; the user-only type is what makes "commands for agents"
impossible rather than a decision. And many capabilities exist as a tool and a command with
separately written parameters and descriptions.
**Proposal:** step 1 (small, no behaviour change): `CommandContext.issuer` becomes a narrow issuer
(`ActorId`, `SecurityContext`, a sender in its own name). Step 2: name the shared concept - an
operation with a description and typed parameters - offered to models as a tool (parameters → JSON
schema) and to people as a command (parameters → `CommandParameter`), so that a channel command
offered to an agent *is* a tool call: admitted by `CallTool`, the rules of places and approval -
which answers issue 28's concern ("would re-open every question about approvals").
**Conflicts:** issue 28 (lines 64-73: "Commands are for users, tools for agents … if an agent needs
the capability, it gets a tool") - this proposal reopens it, with the argument that dressing a
command as a tool keeps every approval rule. Issue 596's decision follows the pair pattern.
**Cost:** step 1 small; step 2 medium-high (four command traits, `ToolProvider`, `/help`,
completion). Shared with the components reviewer.

### F4 - Two ways of "you are asked": mention vs request to respond (medium impact, confidence medium)
**Where:** policy_moderator.rs:514-533 - only a mentioned *agent* is asked
(`ResponseRequested`); a mentioned user is not. A nudge asks a user (CHANNELS 1150-1151: "the only
way a user is asked"). Frontends therefore compute "concerns me" from the message
(`Envelope::addresses`/`concerns`, envelope.rs:183-210; `Message::addresses_a_user`,
message.rs:190).
**Wrong:** the same act - addressing a participant - produces a recorded request for an agent and
nothing for a person. The reason recorded (594 D2) is that a frontend needs a predicate anyway;
not a technical reason for two mechanisms.
**Proposal:** the moderator asks every mentioned participant, recorded as `ResponseRequested` to
each; a user's actor shows it as a nudge is shown; hops are still counted only for agents (§6.6);
`concerns` keeps approvals/questions and drops the message case.
**Conflicts:** issue 594, D2 (2026-11-23) decided the opposite cut explicitly: "For agents, what
concerns them is what their moderator asks them; no predicate of their own is needed", and a
message addressing a user concerns them through `Envelope::concerns`. This finding reopens D2 -
one mechanism (the moderator asks whom a message addresses) instead of two; issue 437's
`mentions_replace_policy` is unaffected.
**Cost:** medium (moderator, history recipients for users, web UI/TUI mention detection).

### F5 - Requests to an agent: user-only without a stated reason, inconsistently (medium, confidence medium)
**Where:** run.rs:1044-1050 (`CommandRequested` user-only), 1054-1059 (`NudgeRequested`
user-only), 987-1023 (`RetryRequested` any sender), entry.rs:684.
**Wrong:** three requests to an agent, three admission rules; the reasons (issue 28 for commands;
the hop bound for nudges, since `asking` counts no hop, policy_moderator.rs:207-214) are written at
none of the checks, and retry has none.
**Proposal:** write the reasons at the checks; if agents are to nudge (a coordinating agent and a
stalled peer), count a hop for an agent-sent nudge, then drop the sender check; decide retry from
agents explicitly (a retry from an agent is also unbounded by hops today).
**Cost:** small. **Conflicts:** none recorded beyond 28; the maintainer's memory (users-like-agents)
is about who may *be* nudged, not who sends.

### F6 - Runtime names and the asymmetry of what kernel actors reach (medium, confidence medium)
**Where:** api/runtime.rs:54-269 (agent-only methods under `ActorRuntime`); kernel/actor.rs:23-32,
approval.rs:71-92 (approver on `ParticipantRuntime`); delegate.rs:85-105 (no runtime);
user.rs:344-826 (direct `ChannelLoop` calls).
**Proposal:** either fulfil decision 13 of issue 516 - split `ActorRuntime` into a general part
(ids, threads, `origin_of`, `may_publish`, `secrets`, `prompts`, `channel`/`session` readers,
extensions) and `AgentRuntime: ActorRuntime` (agent, personality, channel state, transcript,
attachments, components) - so that `UserActor` and `ApproverActor` run on the same trait, read the
channel through the same `ChannelReader`, and could be built outside the kernel (a messenger bridge
of issues 614/618); or rename to what they are (`ActorRuntime` → agent's, `ParticipantRuntime` →
member's).
**Conflicts:** issue 516 decisions 9 and 13 chose these names deliberately.
**Cost:** split - medium (UserActor's loop calls need reader methods: `said_in`, `retryable_turn`,
`agent_commands`, mention directory); rename - small.

### F7 - `UserActor` and `ExternalAgentActor` are the same concept: a bridge to a party outside (framing, confidence low-medium)
**Where:** user.rs:49-86 (queue in, outbox out), external_agent.rs (remote in/out); CHANNELS
1376-1424.
**Observation:** both proxy an outside party into the channel and speak only in their own name; the
differences are the transport (frontend vs A2A) and initiative (a person speaks unasked; a remote
agent speaks when asked, and unasked for deferred tasks). Issue 618 (open) needs a third such
bridge for messengers (614).
**Proposal:** name the concept (a *bridge* actor: inbound queue, outbound outbox/connection, the
party's identity) and design 618's messenger contact as one; do not restructure `UserActor` for it
now.
**Cost:** none now; it is a decision for 618.

### F8 - `ActorState` and `ActorId::None` (low-medium, confidence medium)
**Where:** state.rs:205-235; mod.rs:27-43. `ActorState` is the agent's turn step (F1 covers its
move); `ActorId::None` is "no actor" as the `Default` of an id, used by `EventContext::default()`
and checked in ownership (ownership.rs:185, 247) and history (entry.rs:956). `Option<ActorId>` where
an actor may be absent would make "nobody" impossible to pass where an actor is required.
**Cost:** medium (serde default of contexts, history entries). Issue 11 chose `None` as the
deliberate non-system default - weigh against that.

### F9 - Internal actors are cut twice (low, confidence medium)
**Where:** participant.rs:395-408 (`InternalActor::Approver` only), channel/mod.rs:372-375
(`is_internal`: delegate by kind or listed), resolved.rs:103-122 (two constructors), approval.rs:82
vs delegate.rs:85 (runtime vs explicit fields).
**Proposal:** one notion: `InternalActor` gains a derived `Delegate(ThreadId)` (not stored) or
`is_internal` becomes "not a `Participant`" (`Participant::of(actor).is_none()`); one construction
(both from a runtime). **Conflicts:** issue 557 decided the delegate is a kernel concept and dropped
plugin-registered internal kinds - consistent with this.

### F10 - Agent kinds: a registry keyed by a closed domain enum, with kind behaviour in the domain (medium, confidence medium)
**Where:** personality.rs:20-44, 262-270; kinds.rs:31-67; external_agent.rs (A2A-flavoured
`RemoteState` in every `AgentChannelState`); view/channel.rs:894 (`can_retry`).
**Wrong:** `AgentKinds` follows the registry pattern of `ComponentRegistry`/`Backends`, but its key
is `PersonalityKind { Internal, External }`, so a library cannot add a kind without changing the
domain; whether a kind answers again is decided in the domain (`can_retry`) and again by the kind's
actor (which refuses); one kind's protocol state is a field of the domain's agent state.
**Proposal:** kind as a registered name (as component kinds are), its properties (`can_retry`,
default limiting roles) asked of the registration; `RemoteState` as the external kind's own part of
the agent's state (opaque to the domain, as plugins' state is).
**Cost:** medium; stored personalities keep `kind: internal|external` as names. Issue 370's
decision not checked - open question.

### F11 - User deletion is not followed like agent deletion (low, confidence low - behaviour unverified)
**Where:** procedure/participant.rs:1101-1148; SECURITY.md 728-736.
**Proposal:** state the reason in CHANNELS.md, or let the follower handle `user` deletions as it does
agents' (rest, come back on restore). Arises when an operator deletes a user record while a
session they take part in runs; rare.

### F12 - Small naming/doc defects (low, confidence high)
- kernel/agent/mod.rs:1-4 names `crate::actor::agent` and `crate::actor::external_agent`, which
  moved to `caelumora-agents` (issue 370).
- kernel/actor/mod.rs:1-2 and api/actor.rs:40 call approver and delegate "participants";
  participant.rs:388-394 says they are not.
- `ActorManager` (manager.rs:40) keeps outboxes only - `OutboxManager` / part of the views would
  say it.
- "delegate" means both the thread courier (`ActorId::Delegate`) and "an agent is its owner's
  delegate" (SECURITY 409) - two concepts, one word.
- `ToolCallStatus::WaitingUser` (questions) vs `ActorState::WaitingForUser` (approvals and
  questions).

## 9. Rejected ideas / justified specialisations

- **Users and agents as one entity kind.** Rejected. A user is a principal provisioned by an
  identity provider (`UserProvider`, system-owned record, roles); an agent is a stored delegate made
  by `AgentManager` with a personality. The four-field `SecurityContext` (caller/owner/principal/
  initiator) already makes them interchangeable where it matters - the channel admits both the same
  way. The dispatch matches of §6.1 are the honest price.
- **Agents may approve.** Rejected: under the delegate model an agent has its owner's rights, so it
  would satisfy `ApproveToolCall` for its siblings and approval would stop meaning "a person
  decided". Persons-only is the definition of approval. The reason should be written at
  approval.rs:129.
- **Questions for the owner/initiator to agents.** Rejected (sensitive answers, human consent).
- **Agents read an agent's context (630).** Rejected: an agent passes on what it reads.
- **A person auto-asked by the responder policy.** Rejected: nothing would answer automatically, and
  F4's mention case is enough.
- **Merging `ChannelRuntime` into the participant runtimes.** Rejected: different subjects (issue
  360).
- **Merging the approver and question deciders.** Rejected (F2 keeps two deciders): strategy over an
  eligible set vs first answer of those asked; public vs possibly sensitive.
- **Recipients by audience instead of kind (§6.5).** Not proposed now; only worth it with observer
  participants (issue 124).
- **One `ParticipantChannelState`.** Not proposed; read marks and heard marks mean different things.
- **A helper for `matches!(id, ActorId::User(_))`.** Not proposed (self-explaining one-liner).

## 10. Open questions

1. Is issue 28's "commands are for users" still the maintainer's position, given 587 (a person makes
   a tool call) and the tool/command pairs since? F3 depends on it.
2. Decision 13 of 516 expected "other actors of applications". Is a non-agent library actor (a
   messenger bridge, issue 614/618) the intended one? Then F6's split is due; otherwise the rename.
3. Why may a person open a thread only at the line (threads.rs:294)? A web-UI constraint or a rule?
4. Is a deleted user's actor meant to stay in running channels until a restart (F11)?
5. Issue 370's decision on `PersonalityKind` as the key of `AgentKinds` - closed on purpose? (F10)
6. Should `RetryRequested` be admissible from an agent (F5)?
