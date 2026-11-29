# Architecture review - area `channel`

The running channel: `ChannelLoop` and its run loop, participants and threads in it, delegation,
moderators and policies, mentions, inboxes. Read-only review; nothing was changed.

## Scope read

**In full (production code):**

- `caelumora-kernel/src/channel/`: `mod.rs` (814), `run.rs` lines 1-1582 (the production part;
  lines 1583-4539, about 2950 lines, are its tests), `participants.rs` 1-513, `control.rs` 1-248,
  `delegation.rs`, `history.rs`, `threads.rs`, `thread.rs`, `inbox.rs` 1-410, `participation.rs`
  1-223, `resolved.rs`, `settings.rs` 1-73, `spec.rs`.
- `caelumora-kernel/src/moderator/`: `mod.rs`, `policy_moderator.rs` 1-568, `broadcast_policy.rs`,
  `round_robin_policy.rs`, `user_driven_policy.rs`, `mentions_only_policy.rs`, `random_policy.rs`.
- `caelumora-domain/src/channel/`: `mod.rs`, `thread.rs`, `state.rs` 1-212, `participant.rs`;
  `caelumora-domain/src/agent/thread_state.rs`; `caelumora-domain/src/mention.rs` (production code;
  its doc comments skimmed).
- `caelumora-kernel/src/kernel/channel.rs` (`ChannelRuntime`).
- Docs: `docs/CHANNELS.md` in full, `docs/ARCHITECTURE.md` in full, `docs/EVENTS.md` skimmed.

**Sampled (interfaces, or the parts the channel touches):** `caelumora-api/src/actor.rs` 40-180
(the `Actor` trait); `caelumora-kernel/src/actor/delegate.rs` (struct, `Carrying`, `take_in`,
method list); `caelumora-domain/src/history/recorded.rs` 60-175 (`Recipients`);
`caelumora-domain/src/actor/envelope.rs` 530-575 (`Envelope::recipients`);
`caelumora-domain/src/session.rs` (fields, `take_in`, `undo_take_in`, `let_go`);
`caelumora-domain/src/channel/history_access.rs` (signatures);
`caelumora-kernel/src/controller/channel.rs` (method list); `channel/testing.rs` (imports and
function list); test counts of `run.rs` (43 tests) and `participants.rs` (18).

**Issues read for recorded decisions:** 557 (*Decision*, *Threads in the running channel*,
*Decided on 2026-11-17*, *The pattern: threads are state of the channel*, step 2 T1-T6), 558
(grep), 602 (*What is decided already*, *To decide*), 598 (*Decision*), 593 (section list), 174,
418, 403 (*Latency and failures*), 490.

**A correction to the brief's figures:** `run.rs` is 4539 lines, but 1582 of them are production
code and the rest its tests; `participants.rs` is 513 production lines and 1117 of tests. The
hotspot is real all the same: `ChannelLoop` has 19 production fields (and one for tests) and about
130 functions in its `impl` blocks across eight files, 31 of them in `mod.rs`. Its error type,
`ChannelError`, has 25 variants. Its tests need a whole `Kernel` (`channel/testing.rs` imports
procedures, executors and controllers).

## Responsibilities inventory

One sentence per public or crate-visible type. **AND** marks a type whose sentence needs an "and
also", or whose methods fall into groups that use fields of their own.

| Type | Responsibility | Verdict |
|---|---|---|
| `ChannelLoop` (`channel/mod.rs:375`) | The running channel. | **AND**, many times over. It supervises the actors' tasks, is the door, records the history, routes, holds the roster of who takes part and where, the mention directory, opens and closes threads, carries out delegation, cancels, wakes and interrupts, reclassifies, reconciles, replays the history to inboxes (`Behind`) and caches who may read an agent's context. The field matrix (below) shows separate groups. |
| `ChannelActor` (`mod.rs:232`) | An actor of the channel with what it was resolved from, the threads it takes part in, and its task tracker. | **AND**: membership (`threads`), rights (`participant`) and task (`task`) in one record. |
| `RunningActor` (`run.rs:43`) | The run loop's handle on an actor's task: its abort handle, inbox, how it leaves, and who waits for its end. | OK. It is owned by `run`, but `task` duplicates `ChannelActor::task`. |
| `ActorChange` (`mod.rs:304`) | The changes `run` carries out. | **Misnamed**: three of its eight variants are not about actors (`Open`, `Close`, `Delegate`). It is the run loop's command set. |
| `Request` / `Answer` / `Ending` | A change with its answer; an awaited answer; stop or leave. | OK. |
| `Thread` (`thread.rs:20`) | A thread of the running channel: its moderator, opening and quiet flag. | **Thin**: who takes part in it is kept elsewhere (finding 3). |
| `ThreadSpec` | What a caller chooses of a new thread. | OK (a spec). |
| `Participation` | The decisions on participants: run, take part, act by one's own act. | OK. It has three near-identical "own" checks (family F11). |
| `ResolvedParticipant` / `ResolvedKind` | A participant resolved to its controllers, and the place it takes part in. | Minor **AND**: it also derives the security context, in two near-identical ways (`context`, `context_in`, `resolved.rs:154-182`). |
| `Inbox` / `InboxReceiver` / `Behind` | An actor's bounded queue of live envelopes, with the history behind it. | **Well cut**: one concept, three cases (overflow, restart, join) made one. |
| `Moderator` (`moderator/mod.rs:34`) | Decides the routing of the events of one thread. | Its `add_actor` and `remove_actor` only mirror membership. It is `pub(crate)` and has one production implementation. |
| `Routing` | What a moderator decided of an event. | Its `audience` field is set to a non-default only by test moderators. |
| `Notice` | What a moderator may tell of its own. | OK. |
| `ResponderPolicy` | Whom to ask when nobody was mentioned. | **The best-cut abstraction in the area**: general, small, and used by a plugin (`caelumora-decision`). |
| `PolicyModerator` | Decides whom to ask, by mentions, the policy, hops and depth. | **AND**: it also keeps the conversation (`heard`, `apply_change`) and a roster of actors by kind (`ModeratorActors`). |
| `Channel` (domain) | A channel's document. | OK, but it repeats `Session`'s membership and description code (family F2). |
| `ChannelState` | What a channel holds while it runs: its history and its threads. | **AND**: it also follows the delegation protocol (five `follow_*` methods, `state.rs:45-116`) and answers the ownership tree (`ownership_depth`, `owned_in_tree`). |
| `ThreadState`, `Opening`, `Circle`, `ThreadOrigin` | How a thread was opened, whether it is closed, and its delegation. | OK. |
| `Delegation`, `Brief`, `BriefStage`, `Word`, `Delegated` | The state machine of a delegation. | OK as values. Its followers are spread out (finding 4). |
| `Participant`, `FormerParticipant`, `InternalActor` | Who a document lists, who left, and what belongs to the channel. | `InternalActor` has one variant (`Approver`), while `Channel::is_internal` special-cases `ActorId::Delegate` (`domain/channel/mod.rs:372-375`). |
| `MentionDirectory` | Handles mapped to ids, resolving a text. | OK. |
| `AgentThreadState` | An agent's turn and token use in one thread. | OK. |
| `ChannelRuntime` | What a channel is built with, and the source of participant runtimes. | OK. Its forwarders are settled (issue 360). |
| `DelegateActor` (`actor/delegate.rs:42`) | Carries out a thread's delegation as an actor. | A **mirror**: it keeps a second state machine (`Carrying`) in step with `Delegation` (finding 4). |
| `ChannelError` (`mod.rs:90-202`) | What may not be done in a channel. | 25 variants: participants (8), threads (9), delegation (3), and five for access, messages, tool calls, questions and classification: the error of a type with several responsibilities (finding 1). |
| `ChannelParticipant` (`mod.rs:78`) | A participant with its handle. | Overlaps `ActorDescription` (F9). |
| `HistoryAccess` / `HistoryStart` | How much history a newcomer is granted, and where their view begins. | OK. |
| `Said`, `ChannelUpdateEvent`, `ChannelStateChange` | What the bus is told of a message said; a document change; a state change for the journal. | OK. |
| `Undecided`; `BroadcastPolicy`, `RoundRobinPolicy`, `RandomPolicy`, `MentionsOnlyPolicy`, `UserDrivenPolicy` | A policy could not choose; the built-in policies. | OK: each a few lines. |
| `ChannelController` (outside the area) | A channel's document, live. | Minor **AND**: it also announces runtime facts (`announce_said`, `announce_waiting_changed`, `announce_delegation_let_go`, `announce_resting`). |

**Field-by-method matrix of `ChannelLoop`** (uses of `self.<field>` in production code per file).
It shows groups that a cut can separate:

```
                 mod run participants control delegation threads history settings
policies           0  12      1          0       0         1       0       2   <- door
attachments        0   1      0          0       0         0       0       0   <- door
state              1  11      0          0       7         3       0       1   <- record, delegation
history_store      0   3      0          0       0         1       6       0   <- record, replay
state_store        0   1      0          0       0         0       0       0   <- record
actors             5   5      9          3       1         2       0       1   <- roster
threads            2   1      0          1       0         3       0       0   <- roster
mentions           0   1      3          0       0         0       0       0   <- roster
building_mentions  0   0      1          0       0         0       0       0   <- roster
context_readers    0   2      0          0       0         0       0       0   <- routing
participation      0   0      1          0       0         0       0       1
controllers        1   3      2          0       0         0       0       0
agent_kinds        1   0      0          0       0         0       0       0   <- building actors
requests_tx/rx     3   1      0          0       0         0       0       0   <- supervisor
```

There is also a missing object: 19 functions (17 in `run.rs`, 2 in `delegation.rs`) take
`running: &HashMap<ActorId, RunningActor>`. Most of them pass it on only to reach `deliver`
(`run.rs:109`) or `reject` (`run.rs:1191`). AGENTS.md names this smell: "parameters passed on only
to be passed on".

## Families and duplications

- **F1 - Following the delegation protocol, three times.**
  - `ChannelState::follow_given`, `follow_deferred`, `follow_refused`, `follow_read` and
    `follow_giver` (`domain/channel/state.rs:45-116`). Each matches one `HistoryEntry` kind and
    calls into `Delegation::follow`, `follow_deferred`, `follow_read`, `follow_turn_end`,
    `follow_leave` or `refused` (`domain/channel/thread.rs:210-290`).
  - `ChannelLoop::record` wires them (`run.rs:1470-1482`), and so does `follow_refused`
    (`run.rs:1500`).
  - `DelegateActor`'s `Carrying` (`delegate.rs:65-79`, `take_in` at 223-275) follows the same
    entries a second time from its inbox.
  - Hidden concept: one state machine that follows a recorded entry and yields effects.
- **F2 - Membership and description, in `Session` and in `Channel`.**
  - `Session::take_in`, `undo_take_in`, `let_go` and `takes_part` (`session.rs:255-296`) match
    `Channel::take_in`, `undo_take_in`, `let_go` and `lists` (`domain/channel/mod.rs:304-422`)
    almost line for line; `Channel` adds `former`.
  - Both also have `summary`, `briefing` and `describe`, `language` and `approval_rules`.
  - Hidden concept: a membership value (participants and former participants) and a description
    value.
- **F3 - Control by scope.**
  - `cancel(thread: Option)`, `cancel_actor` and `interrupt_tool_call`; `wakeup(thread: Option)`
    and `wakeup_actor` (`control.rs:25-190`); internally `cancel_actors`, `wake`, `end_quiet`.
  - Each asks the same permission and differs only in its target: channel, thread, actor, or a
    tool call.
- **F4 - Five ways to change attendance.**
  - `ActorChange::Start`, `Leave`, `Thread(Joins|Leaves)` and `DrawIn` (`mod.rs:304-350`).
  - Each has its own announcing code: `apply_change` Start (`run.rs:241-265`), `change_thread`
    (367-393), `draw_in` (401-429), `announce_removal` (498-518).
  - Each builds `ParticipantJoined` or `ParticipantLeft` with `into_channel` or `out_of_channel`
    derived by `joined_in` (`mod.rs:221`).
- **F5 - Who takes part in a thread, kept four times.**
  - `ChannelActor::threads`, shared as `Arc<ArcSwap<BTreeSet>>` with `ParticipantRuntime` and
    `ActorRuntime::threads`.
  - The moderator's `ModeratorActors` per thread (`policy_moderator.rs:443-540`), fed by
    `Thread::add_actor` and `remove_actor`.
  - The history's `Attendance` ranges.
  - The channel document's `participants`, at channel level.
  - Keeping them in step costs `adopt` (`mod.rs:609-619`), `take_part` (`participants.rs:255-289`),
    `drop_actor` (311-327), `take_leave` (`run.rs:343-345`), `reconcile`, `attending` and
    `taking_part`.
- **F6 - Security context of a participant, five functions.** `ResolvedParticipant::context` and
  `context_in` (`resolved.rs:154-182`); `ChannelLoop::security_context_of`, `context_of` and
  `admitted_in` (`run.rs:807-828`).
- **F7 - Policy checks in `admission`.**
  - Seven near-identical blocks of
    `self.policies.access_policy().require(context, ActionType::X{.., channel}, forbidden).await?`
    (`run.rs:944-1021`).
  - Eight "sender must be of kind K" checks (`as_user_id`, `as_agent_id`, `Approver`, `Delegate`).
  - Hidden concept: a table from event kind to its sender rule, its action and its state
    precondition.
- **F8 - What one viewer may see of an event, two mechanisms.**
  - Live: `Envelope::published` and `for_context_readers`, the `context_readers` cache, three
    branches in `route_event` (`run.rs:1243-1296`) and a `readers` parameter through
    `route_event_impl` and `deliveries`.
  - Replay and views: `Reader::Participant { contexts }` (`run.rs:1545-1556`,
    `contexts_read_by` 708-729).
- **F9 - "Someone in a channel", ten shapes.** `Participant`, `FormerParticipant`,
  `InternalActor`, `ResolvedParticipant`, `ChannelActor`, `RunningActor`, `ChannelParticipant`
  (id, name, handle), `ActorDescription` (id, name, introduction), the entries of
  `ModeratorActors`, `ParticipantRuntime`. `ChannelParticipant` and `ActorDescription` overlap; the
  handle derives from the name.
- **F10 - Message lookups.** `ChannelLoop::message` and `said_in` (`history.rs:67-91`) make the
  same store call; one also returns the thread.
- **F11 - "Own" checks.** `Participation::require_own_act`, `require_own_leave` and `require_own`
  (`participation.rs:62-121`) differ by whether the system may act and in which context the action
  is asked.
- **F12 - Four ways the channel speaks itself.**
  - `announce` (`run.rs:534`, in someone's name).
  - `reject` (1183, in the system's name, to the sender alone).
  - The moderator's notices (`deliveries`, 1403-1411).
  - Requests to respond (1416-1426).
  - Each builds, records and stamps an envelope in its own way.

## Glossary

Names in this area. **≈** marks a suspected synonym or overlap.

- **Session, Channel, Thread, Line** (`ThreadId::line`). The line is "the thread without an origin"
  (557).
- **Participant** (domain reference) ≈ **ChannelParticipant** ≈ **ActorDescription** ≈
  **ResolvedParticipant** ≈ **ChannelActor** ≈ **RunningActor**. See F9.
- **FormerParticipant**; **resting** (a deleted agent still listed); **attending** /
  **Attendance** / **Attended** (ranges in the history); **taking part** (`takes_part_in`,
  `taking_part_in`, `threads_taken_part_in`, `taking_part`). There are four names for membership:
  *lists*, *takes part*, *attends*, *runs in* (`runs_in`).
- **Internal actor** (approver, delegate); `Channel::is_internal`. `InternalActor` lacks the
  delegate.
- **Founder**, **opener** (`Opening::by`), **owned** agents (`Opening::owned`), **ownership
  depth**, **tree** (`owned_in_tree`).
- **Circle** (open or closed), **draw in** (`draw_in`, `draw_in_author`, `NotDrawnIn`).
- **Quiet** (`Thread::is_quiet`), **wake**, **wakeup**, **end quiet**, **cancel**, **interrupt**,
  **nudge**, **retry** (answer again).
- **Verbs of membership** ≈: *take in* / *let go* (procedures, documents), *add_actor* /
  *remove_actor* (loop), *adopt* / *drop_actor*, *join* / *leave* (events, `Actor::leave`),
  *take_into_thread* / *let_go_from_thread*, *Start* / *Leave* / *End* (`ActorChange`), *stop* /
  *leave* (`Actor`). `leave` means "end the task for good" on `Actor` and "go out of a channel" in
  `LeaveChannel`.
- **Delegation**, **giver**, **recipient**, **brief**, **BriefStage**, **Word**
  (`NotDue`, `Due`, `LetGo`), **delegate** (actor) ≈ **sub-agent** (the plugin's use of it).
  **Given** / **GivenToRead** (the delegate's event) ≈ **MessageGiven** (the agent's record) ≈
  `/skill` "given".
- **Moderator**, **Routing**, **Notice**, **ResponderPolicy**, **candidates**, **mentioned**,
  **asked**, **RequestReason** (`Mentioned`, `Nudged`, `Given`, `Chosen`, `Undecided`), **hops**
  (`agent_hops`), **span depth**.
- **Door** / **admission** / **Rejection** / **EventRejected** (the channel) ≈ **EventRefused** (an
  actor).
- **Recipients** (`users`, `agents`, `approvers`, `named`), **Audience** (`Everybody`, `Only`),
  **goes_to** / **reaches**. "Users" and "agents" here are really *watchers* and *hearers* (finding
  6).
- **Record**, **history**, **entry**, **Recorded**, **position**, **seq**, **Heard**,
  **window**.
- **Context readers** (whoever may read an agent's context) ≈ **Reader::Participant { contexts }**.
- **Reconcile** (document versus history).
- **Mention**, **handle**, **group handle** (`@all`, `@channel`), **addressees**, **mentions**,
  **MentionDirectory**.
- **Inbox**, **behind**, **transient**.
- **ChannelRuntime**, **ParticipantRuntime**, **ActorRuntime**, **ChannelHandle**.

## Change-history analysis

Commits per issue, from the commit subjects:

- `run.rs` (68 commits since September): 602 ×9, 593 ×8, 567 ×8, 557 ×8, 516 ×3, then 630, 624,
  603, 601, 598, 594 and 591 ×2 each, and 628 ×1.
- `participants.rs` (61): 593 ×15, 602 ×7, 590 ×4, 562 ×4, 557 ×4, 568 ×3, 516 ×3.
- `mod.rs` (47): 593 ×12, 602 ×7, 557 ×6, 567 ×4, 516 ×3.
- `policy_moderator.rs` 22; domain `channel/thread.rs` 11; `state.rs` 12; `delegation.rs` 16;
  `threads.rs` 19.

What drove the changes:

| Driver | Issues | What changed |
|---|---|---|
| **A new feature needed a parameter or method** | 557 (threads), 594 (`@all` per thread), 595, 598 (giver's word), 621, 591 (deferred answer), 626 (absorbing partials), 628 and 630 (the owner's reasoning) | A `thread` parameter was threaded into `cancel`, `wakeup`, `runs_in`, `turn_under_way`, `retryable_turn` and `taking_part_in`. A `readers` parameter went through `route_event`, `route_event_impl` and `deliveries`. New `follow_*` methods appeared. |
| **Staged, then generalised** | 602 right after 557 | 602 calls itself 557's deferred step 3, so it was planned, not a mistake. Still, 557 steps 1-2b built "an actor takes part in one thread". 602 steps 2b-3d turned it into a set (`ChannelActor::threads` became `Arc<ArcSwap<BTreeSet>>`, `joined_in`, `into_channel`, `LastThread`, `InOneThreadAlone`, `take_part`). The history's `Attended { thread, range }` had been a list per participant all along, as 602 itself notes (*One way of taking part*). The runtime did not follow the record's model. |
| **Ownership moved** | 593 (procedures), 567 (door), 601 | 593 alone accounts for 35 file-touches on these three files. Its "R" steps rework what earlier steps did: "R1 no proof of admission in the objects", "R2 Participation only decides", "R3 the lifecycle of channels is its procedures'", "R4 participants and threads by their procedures". 567 moved checks from the actors into `admission`. |
| **Security boundary** | 516, 517 | The context is built by the channel; the API crate. A modest share. |
| **Rename or style** | 624, 528, 522 | Mechanical. |

Which past changes a better generalisation would have avoided:

1. **Membership as sets of threads from the start**, held by the thread (finding 3), would have made
   602 mostly a change of policy. It would not have restructured `ChannelActor`, the moderator
   roster, `adopt`, `drop_actor` and `run`.
2. **One per-recipient view function** (finding 8) would have made 630 a change in one place. Today
   it touched `record_and_route`, `route_event`, `deliveries`, `Behind`, `Reader` and the filter
   within days of 628.
3. **One executor of the delegation protocol** (finding 4): each of 557 step 3, 598 steps 1-2, 591
   and 621 touched the domain's `Delegation`, `ChannelState::follow_*`, `delegation.rs`,
   `delegate.rs`, `run.rs::record` and `admission`. Each would have been a change to one state
   machine.
4. **Table-driven admission** (finding 11): 557, 567, 594 and 602 each grew the 185-line match.

## Findings (ranked)

### 1. `ChannelLoop` is a god object; cut it along its field groups

- **Where.** `channel/mod.rs:375-426` (19 fields and one for tests); about 130 functions across
  `mod.rs`, `run.rs`,
  `participants.rs`, `control.rs`, `delegation.rs`, `threads.rs`, `history.rs` and `settings.rs`.
  The matrix above shows the groups, and 19 functions take `running` only to pass it on.
- **What is wrong.** It cannot be described in one sentence. Its responsibilities, which answer
  part (a) of the brief:
  - **Supervision** of the actors' tasks: `run`, `apply_change`, `spawn_actor`, `take_leave`,
    `task_ended`, `wait_for_end`, `abort_unless_stopped`; `run.rs:144-518`.
  - **The roster**: who takes part where, and handles (`actors`, `threads`, `mentions`,
    `adopt`, `drop_actor`, `take_part`, `participants`, `agents_named`).
  - **The door**: `admission`, `admit_given`, `admit_command`, `require_parts`, `reject`,
    `security_context_of`; `run.rs:800-1205`.
  - **The record**: `record_and_route`, `append_history`, `record`, `store_state`; 1430-1522.
  - **Routing and delivery**: `route_event`, `route_event_impl`, `deliveries`, `stamp`,
    `context_readers_of`; 1236-1428.
  - **Replay** to inboxes: `Behind`, 1533-1581.
  - **Thread lifecycle**: `threads.rs`, `close`, `change_thread`, `draw_in`.
  - **Delegation**: `delegation.rs`.
  - **Control**: `control.rs`.
  - **Reclassification**: `settings.rs`.
  - **Reconciling**: `history.rs`.
  - **Participant queries**: `agent_commands`, `commands_of`, `address_questions`.

  Its tests need a full `Kernel`, so the door and the routing cannot be tested alone.
- **Proposed cut.** These are types, not only files.
  - `ChannelLoop` stays the facade: the public API of frontends and procedures, the request queue,
    and published snapshots.
  - `Roster`: an immutable snapshot of actors, membership per thread and the mention directory,
    replaced only by `run` (findings 2 and 3).
  - `Door`: a function of (roster snapshot, `Channel` document, the parts of the state it asks,
    `Policies`, `AttachmentManager`) that returns `Admitted` or a `Rejection`. It is table-driven
    (finding 11).
  - `Record`: history and state, the stores, the delegation follower (finding 4), and what is
    announced on the bus after storing.
  - `Router`: the routing of each thread (finding 5), the deliveries, and the per-recipient view
    (finding 8).
  - `Supervisor`: owned by `run`; holds `running`, the `JoinSet`, the input sender and the inboxes,
    and starts, ends and delivers. It replaces the 19-function `running` parameter.
  - `Replay`: the `Behind` implementation, built on `Record` and the view function.
- **What it replaces.** One type of about 130 functions, and an error enum of 25 variants, becomes
  six types of about 10-20 methods
  each. The `running` parameter goes from 19 signatures.
- **Cost.** Large but mechanical, and a step of its own without behaviour changes ("restructure,
  then extend"). The tests keep driving through the facade. The door and the router become unit
  testable without a kernel.
- **Confidence.** High on the problem; medium on the exact boundaries.

### 2. Two concurrency models side by side: run as the one writer, and mutation from callers' tasks

- **Where.** These mutate what `run` also mutates, from the caller's task, then queue to `run`:
  - `adopt` writes `actors` and the threads' moderators (`mod.rs:609-629`).
  - `open_thread` inserts into `threads` (`threads.rs:152-158`).
  - `drop_actor` writes `actors`, the moderators and the mentions (`participants.rs:311-327`); it
    is called from callers through `leave_actor` and `follow_agents`.
  - `reclassify` changes `state.history` and stores it (`settings.rs:65-68`).
  - `rebuild_mentions` runs from any task.
- **What exists only to compensate.**
  - `still_taken_in` (`run.rs:221-225`).
  - `Close` checks again that nobody takes part (`run.rs:311`), and `close_thread` turns a closing
    left open into `ThreadNotEmpty` (`threads.rs:210`).
  - The `building_mentions` mutex (`mod.rs:409`, `participants.rs:371`).
  - The warning about a thread the channel does not have in `adopt` (`mod.rs:612`).
  - `has_run` (`mod.rs:633`).
- **The primitives in one loop.** `ArcSwap` five times, plus one per actor; a tokio `Mutex` on the
  state, held across `store_state().await` (`run.rs:1465-1483`, store I/O under the lock that
  `delegation()`, `owned_by()`, `given_up_last()` and `admission` also take); `std::sync::Mutex`
  three times (the request receiver, `building_mentions`, and inside the moderator twice);
  `AtomicBool`; `Notify`; oneshot answers; `TaskTracker`; detached tasks that abort
  (`abort_unless_stopped`).
- **What is wrong.** The rule ("`run` carries out the changes one after the other") holds for half
  of the changes. Every race a procedure has to think about comes from the other half.
- **Proposal.** Every mutation of the roster, the threads and the state goes through `run` as a
  command. `ActorChange` becomes the full command set, renamed (finding 9). Readers read snapshots
  that `run` publishes.
  - **Justified exception**: the synchronous controls `cancel`, `stop`, `leave`, `wakeup` and
    `retry_turn` act on actors directly, past the queue. That must stay (CHANNELS.md, *Ending an
    actor*), and the quiet flag can be set with them.
  - **Related**: `run` awaits slow things inline. The moderator's route waits for a decision model
    up to 5 s (issue 403 bounded the wait rather than removing it). There are also `name_of` (a
    store read per announcement) and the store write under the lock. Every actor of the channel
    waits meanwhile. The record's total order needs one serialiser, but a request to respond could
    be computed after the entry is recorded (open question).
- **What it replaces.** The compensations above and the `building_mentions` mutex. `state` no
  longer needs a lock that callers share.
- **Recorded decisions.** It carries out 593's decision of 2026-11-18 further: "A channel keeps its
  `run` for the ordinary flow; its building blocks for running actors become requests to `run`
  that answer." The building blocks named above still change state before they request. No
  conflict.
- **Cost.** Medium. Callers that today return a value synchronously (`open_thread`) await an
  answer instead. Issue 593's locking stays as it is; this is within the channel.
- **Confidence.** Medium-high.

### 3. Thread membership is kept in four places; make the runtime `Thread` the conversation that owns its members

- **Where.** Family F5. `ChannelActor::threads` (`mod.rs:239`), shared out to the runtimes; the
  moderator's `ModeratorActors` per thread (`policy_moderator.rs:443-540`) through
  `Moderator::add_actor` and `remove_actor` (`moderator/mod.rs:41-42`); the history's
  `Attendance`; the document's `participants`.
- **What is wrong.** "Who takes part in thread T" is answered by `ChannelActor::threads`, mirrored
  into T's moderator. Four sites keep the mirror in step (`adopt`, `take_part`, `drop_actor`,
  `take_leave`). The moderator keeps its own roster by kind, used for candidates, mentions and the
  users to tell.
- **Proposal.** The runtime `Thread` holds its members: the set of actor ids, with the opening, the
  quiet flag, its routing and the runtime part of its delegation. `run` alone changes it, as part
  of the roster. An actor's set of threads (what `ActorRuntime::threads` hands out) becomes a
  projection the roster publishes. The moderator, or the router (finding 5), is given the members
  in each call (`route(event, context, members)`); `add_actor`, `remove_actor` and
  `ModeratorActors` go.
- **Recorded decisions.** This keeps 557's: threads stay state of the channel, with no loop and no
  stored kind of their own. I checked 557's four reasons against today's code:
  1. One writer: holds.
  2. No attributes of its own to keep in step with the channel's: still holds. `Opening { by,
     circle, owned }`, `Delegation`, membership and quiet are a thread's own, but none of them
     duplicates an attribute of the channel.
  3. Purged with the channel's state: holds.
  4. No level for 556: holds.

  So the decision stands, and what is missing is its runtime counterpart. It also keeps 602's "one
  way of taking part, for users and agents".
- **What it replaces.** `Moderator::add_actor` and `remove_actor`, `ModeratorActors`, the four
  mirror sites, and the `Arc<ArcSwap<BTreeSet>>` mutated from two sides.
- **Cost.** Medium. It touches `ParticipantRuntime` and `ActorRuntime::threads`, though their
  interface stays.
- **Confidence.** High.

### 4. The delegation protocol runs in two state machines with an actor's round trip between them

- **Where.** The pieces of it:
  - The domain's `Delegation` (`domain/channel/thread.rs:121-291`).
  - Five `ChannelState::follow_*` (`state.rs:45-116`), wired by `record` (`run.rs:1470-1482`) and
    `follow_refused` (1500).
  - `admit_given` (1107-1144).
  - `delegation.rs` in full (`hand_to_delegate`, `sync_delegate`, `start_delegates`,
    `build_delegate`, `delegate_of` with a downcast at 249-253, `let_delegate_go`).
  - `DelegateActor` with its own `Carrying` state machine (`delegate.rs:65-79`, `take_in`
    223-275).
  - `ResolvedKind::Delegate`, `ActorId::Delegate`, `SecurityContext::of_delegate`
    (`caelumora-security/src/context.rs:91`), the delegate rule in `Recipients::reaches`
    (`recorded.rs:150-157`), the special case in `Channel::is_internal`, and the delegate's
    exception in `runs_anyone_in` (`threads.rs:260-266`).
- **What is wrong.** One protocol is followed in two places. The channel follows the recorded
  entries in `Delegation`, then `sync`s the delegate. The delegate follows the same entries from its
  inbox in `Carrying` and sends `GivenToRead`. The door checks that it matches `Delegation`
  (`gives_brief`, `gives_back`). `record` then follows it again (`follow_given`). After a restart
  the delegate replays from the position where the brief was given, which exists only because it
  is an actor with an inbox.
- **Proposal.** The channel carries delegation as its own word, as it already announces
  `ThreadDelegated` (`delegation.rs:175-180`). Following a recorded entry yields effects
  (`Delegation::follow(&Recorded) -> Vec<Effect>`: give the open brief, give back the answer,
  "the answer follows", "not asked", "left"), and `run` announces each as `GivenToRead` in the
  delegating chain's name.
  - It needs the last message of the recipient's turn, as published. `HistoryStore::answer`
    (`caelumora-store/src/history.rs:86`) gives a turn's messages as a reader may see them; the
    channel would read with one that sees the published form. The doc of `Carrying::said`
    (`delegate.rs:74-76`) and CHANNELS.md:1239 say the history does not keep them *for a delegate
    reading on*, which is a matter of the delegate's reader, not of the store. This has to be
    checked before relying on it.
  - `MAX_ANSWER` and `Message::is_answer` move with it.
  - Live, the channel follows as it records. A stop between recording a turn's end and recording
    what is given back loses the effect, so the channel has to derive it again as it starts, from
    the delegation's state and the history after the open brief. That is a cost, not a saving.
- **What it replaces.** `DelegateActor` (717 lines including its tests), `Carrying`,
  `admit_given`, `follow_refused`, `sync_delegate`, `start_delegates`, `build_delegate`,
  `delegate_of`, `let_delegate_go`, `ResolvedKind::Delegate`, `ActorId::Delegate`,
  `SecurityContext::of_delegate`, the delegate case in `Recipients` and `is_internal`, and five
  `follow_*` methods merged into one.
- **Recorded decisions.**
  - **Conflicts with 557 T3** ("`ActorId::Delegate` as a new kind of actor", recommended and
    taken).
  - **Supported by 598 D2** ("The channel decides, not the agent ... it follows both in the
    delegation as it follows what the delegate gives") and by 557 T4 (the delegate's state is the
    channel's).
  - 598 rejected "starting the procedure from the channel itself". That is not touched here: the
    follower still closes the thread.
- **Cost.** Medium. Stored histories name `ActorId::Delegate` as the sender of `GivenToRead`; the
  format may break.
- **Confidence.** Medium. The deferred-answer case of 591 needs care.

### 5. The `Moderator` facet has no second user; `PolicyModerator` duplicates the history and the roster

- **Where.**
  - `trait Moderator` is `pub(crate)` (`moderator/mod.rs:34`); its only production implementation
    is `PolicyModerator`. The other three implementations are test doubles (`run.rs:1716`,
    `run.rs:4057`, `channel/tests/mod.rs:142`).
  - `Routing::audience` (`moderator/mod.rs:52`) is set to anything but `Everybody` only by those
    test doubles.
  - Nudges and briefs are fixed rules (`policy_moderator.rs:414-421`).
  - `PolicyModerator::heard` and `apply_change` (`policy_moderator.rs:140, 200-242`) keep the last
    messages "as they stand after every change". That is a second copy of what the history's
    `Message::modify`, `revoke` and `reclassify` already give, and it is lost on a restart
    (CHANNELS.md: "After a restart it starts empty").
  - `ModeratorActors` duplicates the roster (finding 3).
- **What is wrong.** "Nothing without a user": since 418 took delivery away from the moderator,
  what varies is `ResponderPolicy`, and it is the facet that is actually extended
  (`caelumora-decision`). CHANNELS.md and the module docs still speak of "a moderator of a plugin",
  which the visibility rules out.
- **Proposal.** Demote `Moderator` to the kernel's own routing of a thread: mentions, nudges,
  briefs, hops, span depth and `on_undecided`, with `ResponderPolicy` the one facet. Drop
  `Routing::audience`. Take the conversation for the policy from the record: the last *n* messages
  heard in the thread, as they stand, from the window in memory or a filtered page of the history.
  Then it also survives a restart.
- **What it replaces.** The facet `Moderator`, its registration as a single facet, `audience`,
  `heard` and `apply_change`, and `ModeratorActors`.
- **Recorded decisions.** **Conflicts with 174**: the maintainer chose (b), the whole moderator as
  the facet, over the recommendation (a). The freedom that bought is unreachable today: the trait
  became `pub(crate)` with issue 147 ("only the channel controls its actors", commit `fd9c9587`),
  and 418 narrowed it further. The alternative is to make `Moderator` public, with the
  members passed in (finding 3), if a plugin moderator is really wanted.
- **Cost.** Small to medium. Stored channels name `policy_moderator` in their `components`, which
  would be ignored or migrated.
- **Confidence.** Medium.

### 6. User and agent differ inside the channel by `ActorId` kind, where a capability is meant

This answers part (e) of the brief. Each place where the channel decides by kind:

| Place | Rule | Class |
|---|---|---|
| `run.rs:1073-1082` | Turn events (`TurnFinished`, `PlanStepStarted`, …) only from an agent | **Technical**: only something with turns has them. Key it by "has turns", not by `as_agent_id`. |
| `run.rs:1064-1065` | `MessageGiven` only from an agent | Technical (has a transcript). |
| `run.rs:1044-1046` | `CommandRequested` only from a user | **Policy**. It blocks "commands offered to agents" directly. |
| `run.rs:1054-1059` | `NudgeRequested` only from a user | Policy. An agent can mention instead; nothing technical. |
| `run.rs:1025-1029` | `ApprovalAnswered` only from a user | Policy, defensible: approval is a human's act. |
| `threads.rs:79, 294` | A person opens a thread only at the line; the origin is checked only for a person | Policy, recorded (557, 2026-11-17). |
| `delegation.rs:65` | The recipient must be an agent | Technical (an answer is a turn). |
| `policy_moderator.rs:281-284` | A hop is counted when the sender is an agent | **A documented rule keyed by kind**: CHANNELS.md:1646-1656 counts hops "since the last message of a user". Whether a message is of a turn (`turn_id.is_some()`) gives the same today without a kind, and would also hold for an agent that speaks outside a turn. |
| `user_driven_policy.rs:31` | Answers a user, not an agent | A documented rule keyed by kind (the policy table in CHANNELS.md), meant as "answer people". The same capability question as above. |
| `policy_moderator.rs:462-470, 494-501, 537` | Candidates are the agents; notices go to the users | Capability: those who answer when asked, and those who watch. |
| `recorded.rs:64-78, 125-163` (`Recipients { users, agents }`), stored in every history entry | Agents hear only their threads and only what is said; users get everything of the channel, the process too | **Recorded as deliberate** (557 D5, "the one deliberate difference ... paid for by every call"). The behaviour is right; the key is the kind. |
| `run.rs:681, 691`; `run.rs:1545-1556` | Only users are context readers, and only users read the history with contexts | **Recorded** in 628's decision ("to every user taking part who may read the agent's context"). It is a policy choice, but an agent that may read another's context (a supervisor) is not given the reasoning live. |

- **Proposal.** Two capabilities that the actor declares (on `Actor`, or on `ResolvedKind`), in
  place of the kind checks:
  - *answers*: it has turns. It is a policy candidate, may send turn events, and its messages count
    hops.
  - *watches*: it is a person's frontend. It is given the whole channel and the process, and is
    told notices.

  `Recipients { users, agents }` becomes `{ watchers, hearers }`. D5 is kept as behaviour.
  `CommandRequested` and `NudgeRequested` from an actor that answers become a policy choice, not a
  type rule. That is the hook for commands dressed as tools.
- **What it replaces.** About a dozen `as_user_id`, `as_agent_id` and `matches!(…, ActorId::User)`
  decisions in the area, and the kind-filed maps of `ModeratorActors`.
- **Cost.** Medium. `Recipients` is stored in every history entry, so the format breaks (allowed).
- **Confidence.** Medium. Some of the rules are deliberately human-only (approval); the point is
  where the rule lives, not to remove it.

### 7. `Session` and `Channel` duplicate membership and description; one recursive "conversation" would be wrong

This answers part (b) of the brief.

- **Where.** Family F2: `session.rs:255-296` and `domain/channel/mod.rs:304-439`.
- **What is wrong.** The same code twice: taking in, letting go and undoing, the invitation used up
  and given back, `describe`. A thread is a third membership (attendance) with its own vocabulary.
- **Is it one recursive concept?** No. The three differ in what matters:
  - A **session** is the working group and the unit that runs (one instance, held by procedures,
    `SessionManager::hold`). It holds the workspace, the project, privacy and the time zone, and
    has no record of its own.
  - A **channel** is the boundary of security and record: its classification, its access list,
    one history, its approver.
  - A **thread** is a conversation without a boundary of its own (557's decision): it shares the
    channel's history, classification, notes and approver.

  A recursive `Conversation` would force the session to have a history it does not have, or a
  thread to have a classification it deliberately lacks. What is shared is a *membership* and a
  *description*, not the whole concept.
- **Proposal.** A domain value `Membership` holding participants and former participants, with
  `take_in`, `let_go`, `undo_take_in` and `lists` (the invitation handling as a parameter or kept
  outside). `Session` and `Channel` each hold one. A `Description` value holds summary and
  briefing. The thread's membership stays attendance in the history; finding 3 gives it its
  runtime owner. Whether a session should keep former participants too (`Channel` does,
  `Session` does not) becomes visible as a difference to decide, instead of an accident.
- **What it replaces.** Two copies each of four methods and `describe`.
- **Cost.** Small. The stored format can stay if the fields are flattened.
- **Confidence.** Medium-high for the deduplication; high that a recursive entity is wrong.

### 8. What one viewer may see of an event: one function for live delivery and for reading the history

- **Where.** Family F8: `route_event`'s three branches (`run.rs:1243-1296`); the `readers`
  parameter of `route_event_impl` and `deliveries` (1300-1428); the `context_readers` cache
  (`mod.rs:401-406`, `run.rs:673-702`); `contexts_read_by` and `Behind` (708-729, 1545-1556);
  `Reader::Participant { contexts }`.
- **What is wrong.** The rule "a user who may read the sender's context gets the owner's reasoning"
  is applied twice, by two mechanisms. 628 and 630 each had to touch both. 628's decision
  (2026-11-28) asked for exactly one: "The live delivery and every read of the history follow one
  rule, `Recorded::as_seen_by`". The kernel's live path does not call `as_seen_by`; it uses
  `Envelope::for_context_readers` and a cache of readers of its own. 630's Considerations record
  the third path ("published to nobody": recorded to the users by the rule, without the
  moderator). The decided routing
  (`decided`) and the readers' piece (`piece`) form a two-dimensional case split.
- **Proposal.** Carry out 628's decision in the live path as well.
  `Envelope::as_seen_by(&Viewer) -> Option<Envelope>`, where a `Viewer` is the actor
  and the contexts it may read, asked once per turn as today. `deliveries` maps each recipient to
  its view, and `Recorded::seen_by` uses the same function. The redaction concept is
  confidentiality's (CONFIDENTIALITY.md, *Redaction*); the channel only asks it.
- **What it replaces.** The three branches, the `readers` parameter, the `published` and
  `for_context_readers` pair at the routing, and the user-only special case in `Behind`.
- **Cost.** Medium.
- **Confidence.** Medium.

### 9. `ActorChange` and the vocabulary of membership

- **Where.** `mod.rs:304-358`; `joined_in` (`mod.rs:221`); `ParticipantJoined::into_channel` and
  `ParticipantLeft::out_of_channel`; `LastThread`; the verb families in the glossary.
- **What is wrong.** Five variants change attendance (F4), each with its own announcing code. The
  type is named after actors, yet carries threads and delegation. "Joining the channel" is derived
  from threads by a rule that `joined_in`'s doc admits nothing keeps ("which thread an actor joined
  in first, nothing keeps but its attendance"). The verbs *leave* and *join* mean different things
  on `Actor` and in events.
- **Proposal.**
  - Membership commands per thread: `Attend { actor, threads, Joins | Leaves, by }`.
  - Task commands apart: `Start`, `End`.
  - Thread commands: `Open`, `Close`.
  - `Delegate`.
  - One announcing function for attendance, which sets `into_channel` in one place.
  - Name the enum for what it is: `RunCommand`.
  - Settle one verb pair for membership (*take in* and *let go*, as the documents and procedures
    use) and one for tasks (*start* and *end*). `Actor::leave` becomes something like
    `end_for_good`.
- **What it replaces.** Four announcing sites, and the overloaded verbs.
- **Cost.** Small to medium. Renames touch the API crate (`Actor::leave`).
- **Confidence.** Medium.

### 10. The `Actor` trait (`caelumora-api/src/actor.rs:46-173`) carries a turn interface that most actors leave at its defaults

- **What is wrong.** `cancel`, `interrupt_tool_call`, `turn_under_way`, `answering_in`,
  `retry_turn`, `takes_part_in_several_threads`, `tool_sets`, `components` and `commands` are
  agent concerns. Users, the approver and the delegate keep the defaults; the channel calls them
  on everyone. Two downcasts of `Arc<dyn Actor>` (`user_actor`, `mod.rs:790`; `delegate_of`,
  `delegation.rs:249`) show the table holds things of different interfaces.
- **Proposal.** `Actor` keeps identity, `run`, `heard`, `state`, `wakeup`, `stop` and `leave`.
  Add `fn turns(&self) -> Option<&dyn Turns>` for the rest. This fits finding 6's *answers*
  capability.
- **What it replaces.** Nine defaulted methods that users, the approver and the delegate do not
  use, and the channel's calls of them on every actor. `takes_part_in_several_threads` becomes a
  property of `Turns`.
- **Cost.** Medium; it is public API (issue 370).
- **Confidence.** Medium. This overlaps the actor area's review.

### 11. `admission` as data: who may send what, with which action and precondition

- **Where.** `run.rs:912-1097`, 185 lines, with `#[expect(clippy::too_many_lines)]` (issue 490
  lists it).
- **What is wrong.** One match mixes five concerns: the sender's kind, the policy action, the state
  precondition, the flow of the parts, and claiming attachments. Every new event kind grows it
  (567, 557, 594, 602).
- **Proposal.** The sender rule is the event's, in the domain, as `is_announcement` already is:
  `ActorEvent::sent_by() -> SenderRule`. The action is a table (`ActorEvent::action(&channel) ->
  Option<ActionType>`). The precondition stays a small match. `require_parts` and the claim are as
  they are. Combine it with findings 1 and 6.
- **What it replaces.** Seven duplicated `require` blocks and eight kind checks.
- **Cost.** Small.
- **Confidence.** Medium-high.

### 12. Smaller ones

- `ResolvedParticipant::context` and `context_in` (`resolved.rs:154-182`) build the same context
  twice. `context()` could be `context_in` minus the internal actors.
- `Participation::require_own_act`, `require_own_leave` and `require_own`
  (`participation.rs:62-121`) could be one function with an enum for whose context it asks in.
- `ChannelLoop::message` and `said_in` (`history.rs:67-91`): one function.
- `ChannelParticipant` and `ActorDescription`: one type. The handle derives from the name.
- `InternalActor` lacks `Delegate`, while `Channel::is_internal` special-cases it
  (`domain/channel/mod.rs:372-375`). Finding 4 removes the case; otherwise list it.
- `ChannelController` announces the running channel's facts (`announce_said`,
  `announce_waiting_changed`, `announce_delegation_let_go`, `announce_resting`), an "and also" on
  the document's controller. It holds the attributes the bus needs. An announcer type, or `Record`
  of finding 1, would own it.
- Control by target (F3): `cancel(context, Target)` and `wakeup(context, Target)` with
  `Target::{Channel, Thread(t), Actor(a)}` replace `cancel`, `cancel_actor`, `wakeup` and
  `wakeup_actor`. `interrupt_tool_call` stays, being finer than a turn. Low priority.
- `ChannelState` answers the ownership tree (`ownership_depth`, `owned_in_tree`, `state.rs:126-162`)
  for the sub-agents plugin. That is fine where it is, but it is a second responsibility of the
  state type.

## Rejected ideas and justified specialisations

- **A thread as a stored entity, or as a channel with an origin.** Rejected by 557's decision of
  2026-11-16. Its four reasons still hold (finding 3). Agreed.
- **A loop per thread.** Rejected by 557 ("no loop of its own"). Agreed: the one total order of a
  channel's history needs one serialiser.
- **A recursive Session ⊃ Channel ⊃ Thread entity.** Rejected (finding 7). They differ in record,
  boundary and unit of running.
- **`Inbox`, `InboxReceiver` and `Behind`.** A well-made generalisation: overflow, restart and join
  are one case. Keep it.
- **Synchronous actor control past the queue** (`cancel`, `stop`, `leave`, `wakeup`,
  `retry_turn`). Justified: it must reach a running model call at once.
- **`ResponderPolicy` and its family** (broadcast, round robin, random, mentions only, user driven,
  decision). The right abstraction: small, async, it gets descriptions and the conversation, and a
  plugin uses it. `mentions_only_policy` returns nothing, and could be a parameter, but as a policy
  it is consistent. `user_driven_policy` should decide by "a message of a turn", not by kind
  (finding 6).
- **Agents hear their threads, users the whole channel (D5).** Justified by cost. Only its key is
  questioned (finding 6).
- **The approver as an internal actor.** Justified: it holds requests across the channel's actors
  and has no record.
- **Reconciling the document with the history.** Two sources of "who takes part", but by design
  (ARCHITECTURE.md *Reconciled as it starts*, issue 590). Keep it.
- **`ChannelRuntime`'s forwarders to the kernel.** Settled by issue 360.
- **`Participation` as a type of its own.** Justified: the procedures and the loop ask it alike,
  under their own locks (issue 356).
- **Splitting `run.rs` only into files.** Not enough on its own. The methods would still be
  `impl ChannelLoop` sharing 19 fields; the cut has to be types (finding 1).

## Open questions

1. Is a plugin moderator wanted? If yes, make `Moderator` public with the members passed in. If
   no, demote it (finding 5, against 174).
2. 557 decided on 2026-11-17 that "a thread has a responder policy of its own"; step 2 departed
   from it, and every thread's moderator is built from the channel's components (`mod.rs:547-564`).
   Is that decision closed, or still to be carried out? It decides whether `Thread` holds a policy.
3. May the request to respond be computed after an entry is recorded, so that a slow
   `decision_policy` does not hold the whole channel's input (finding 2, issue 403)? It would
   change the order of `ResponseRequested` against what follows.
4. Is "a user is given every thread" the channel's rule or a frontend's choice? If the frontend's,
   a user's membership of a thread could govern delivery as an agent's does, and `Recipients` loses
   a kind (finding 6).
5. Should `CommandRequested` and `NudgeRequested` be admitted from agents, as the way to "commands
   offered to agents" (finding 6)?
6. Is the reopening of 557 T3 (the delegate as an actor) acceptable, given 598 D2 already puts the
   protocol with the channel (finding 4)?
