# Architecture review — area `records`

Events, messages, attachments and every record derived from them: what is said, how it is
wrapped, recorded, stored, replayed and given to an agent. Read-only review, 2026-11-29, on
`main` at `bdba2710`.

## Scope read

**Docs, in full:** `docs/EVENTS.md`, `docs/AGENT-TURN.md`, `docs/MEMORY.md`, `docs/ARCHITECTURE.md`.
**Docs, the relevant sections:** `docs/STORAGE.md` 498–782 (the state store, histories,
transcripts, prompt texts, one writer, work under way), `docs/CHANNELS.md` 539–760 (acting,
what a message carries, changing it) and 1281–1483 (actors and envelopes, runtime).

**Code, all production code read in full** (each file up to its `#[cfg(test)]` line):
`caelumora-domain/src/` `{event,message,content,transcript,turn,ledger,kept,chain,digest}.rs`,
`{snapshot,work,plan,text,intern}.rs`, `actor/{mod (head),envelope,event,state}.rs`,
`history/{mod,entry,filter,reader,recorded,testing}.rs`,
`agent/{channel_state,attachments,thread_state (to line 85)}.rs`,
`context/{mod,item,profile,resolver}.rs`,
`caelumora-kernel/src/{event.rs, attachment/{mod,manager}.rs, content/mod.rs, channel/history.rs}`,
`caelumora-store/src/{history,transcript,kept_chain,sessions}.rs`.
**Sampled only:** `caelumora-kernel/src/content/local.rs` (to line 30), `attachment/cache.rs`
(to line 40), `caelumora-kernel/src/channel/run.rs` 1420–1495 (`record`, `announce_said`),
`controller/channel.rs` 255–300, `caelumora-agents/src/turn/mod.rs` 400–425,
`caelumora-rest-api/src/history.rs` (counted only), `caelumora-domain/src/channel/mod.rs` 70–105.
**Tests:** only the size and the first setup of `channel_state.rs` (37 tests, ~1970 lines,
setup a few lines each — the test module is large because the type has many rules, not
because a test needs heavy wiring).

**Issues read for decisions:** 197, 211 (Decided), 223 (Plan §1), 261, 391 and its outcomes
392–398 (395 and 397 in full), 451 (History), 516 (what stays in the model), 602 (D7 and
History), summaries of 241, 345, 417, 452, 490, 122.

## Responsibilities inventory

One sentence each; **⚠** marks a type that needs an "and also", or whose methods fall into
groups over separate fields.

| Type / trait | Responsibility |
|---|---|
| `GlobalEvent`, `EntityChange` (event.rs:30, 47) | A change of an entity, addressed by kind, id and enclosing id, as the bus carries it. |
| `EventPublisher`, `Announcing` (event.rs:168, 207) | Publishing a `GlobalEvent` with the attributes (and classification) that decide who receives it. |
| `EventBus`, `EventSubscription`, `SubscriptionTopic` (kernel event.rs:313, 333, 24) | Ordered, policy-filtered, lossy delivery of entity changes to subscribers. |
| `Message` (message.rs:41) ⚠ | What an actor says **and also** its LLM role, its provenance (`turn_id`, `context_*`, `measures`), its derived record state (`modified`, `revoked`), resolved addressing (`mentions`, `addressees`), and transport fields (`notice_of`, `metadata`). `is_text_alone` (message.rs:483) has to name all 23 fields to decide one question. |
| `MessageRole` (message.rs:21) ⚠ | The chat role a model sees **and also** the marker of "a person" in the channel's record (`is_a_persons_call`, message.rs:380). |
| `CallMeasures`, `TokenUsage` (message.rs:534, 559) | What one model call reports; the running sum over calls. |
| `MessageEvent` (message.rs:616) | What a language-model stream yields. `EndOfTurn` is matched but never constructed (only `caelumora-agents/src/actor/agent.rs:792`, `caelumora-compaction/src/summary_compaction.rs:80` match it). |
| `ContentRef` (content.rs:21) ⚠ | A reference to stored bytes **and also** per-copy transient state: `number` (transcript copy), `content` (bytes on the model's copy), `left_out` (resolver's decision). |
| `ActorEvent` (actor/event.rs:23) ⚠ | Everything that passes between actors in a channel — 50 variants spanning conversation, turn lifecycle, commands, approvals, questions, threads, membership, moderation notices, rejections and the agent's private record (`MessageGiven`, `MessageWithdrawn`, `ContextCompacted`). |
| `Envelope`, `EventContext`, `EventId`, `SpanId` (envelope.rs:114, 19) ⚠ | An event in transit with its causal head **and also** the mapping to the history (`entry`, 237–478), the delivery rule (`recipients`), the frontend's view predicates (`is_shown_in_line`, `addresses`, `concerns`, 176–217), streaming coalescence (`absorb`), rejection/refusal builders and log text. Five concerns in one impl. |
| `Pick` (envelope.rs:101) | What an inbox scan does with one envelope. |
| `ActorState`, `ProcessingStateHolder` (actor/state.rs:9, 91) | Where an actor stands; an atomic cell of it. |
| `RequestReason`, `RetryTarget`, `Rejection` (actor/event.rs:478, 498, 837) | Small value types of the channel protocol. |
| `History` = `Chain<Recorded>` (history/mod.rs:45) | The channel's append-only record. |
| `HistoryEntry` (history/entry.rs:27) ⚠ | What the history records — a near-copy of `ActorEvent` with the envelope head folded into every variant (`actor`/`by`/`by_name`/`at`/`issuer`), plus `Fitted`; with 11 exhaustive classifiers (`is_item`, `is_of_thread`, `is_conversation`, `said`, `fold_into`, `changed`, `recipients`, `event`, `published`, `named_sender`, `context`): 393 `HistoryEntry::` arms in the file. |
| `Recorded`, `Recipients`, `Audience` (recorded.rs:23, 64, 47) | An entry with whose word it is, whom it went to and the head of its envelope; who may read it (`seen_by`, `as_seen_by`). |
| `Reader`, `Heard`, `Attended` (reader.rs:96, 42, 21) | Who reads a history; where a reader stands in it; where a participant took part. |
| `HistoryField`, `KeptItem`, `Filter<HistoryField>` (filter.rs:24, 293, 98) | The history's page filter as data, over an item as kept. |
| `HistoryPage`, `HistoryPageItem` (history/mod.rs:87, 109) | A page of items as a reader sees them — without sender or time, which is why entries carry them (see F1). |
| `Chain<E>`, `Node<E>`, `Position`, `chain::Stored<E>` (chain.rs:150, 96, 44, 129) | An append-only, digest-linked log held as a window, journaling what was added. Clean. |
| `Transcript`, `TranscriptEntry`, `GivenSource`, `StoredTranscript` (transcript.rs:120, 27, 87, 140) | The agent's tree of what its model is given, a head per thread. |
| `Ledger<K>`, `LedgerKind`, `Change`, `LedgerEntry`, `Item`, `Staged` (ledger.rs) | Numbered text entries as a chain of changes, for notes and memory. Clean, decided in 197. |
| `Kept<V>` (kept.rs:14) | Values kept once by digest, journaling what was added. |
| `Digest`, `Encoder`, `ContentDigest`, the scheme functions (digest.rs) | Content addressing; ~270 lines of per-variant history schemes (397–671). |
| `Work`, `TurnId` (work.rs:21, 14) | A piece of work of an agent: what it answers, its bounds, its label, its context reference. Clean. |
| `TurnState`, `AfterStep`, `GivenUpReason`, `CommandRequest`, `StagedChange(s)` (turn.rs) | The working state of one turn. |
| `AgentChannelState` (agent/channel_state.rs:44) ⚠ | An agent in a channel — see F4: six field groups (thread parts/turns; transcript; three `Kept` stores; `to_tell` outbox; `remote`; `heard`/`last_message`/`attachments`) and ~30 methods, among them the agent side's turn-recording rules. |
| `AgentThreadState` (thread_state.rs:16) | The agent's turn and usage in one thread. |
| `AttachmentIndex` (attachments.rs:18) | Per-agent numbering of attachments, journaled. |
| `ContextItem`, `ContextRef`, `FrameRef`, `PromptRef`, `PromptAt`, `PromptPart`, `Placement`, `KnowledgeRef`, `KnowledgeSource` (context/item.rs) | What a model is given, and the references by which it is recorded. |
| `ModelProfile` and its enums (context/profile.rs:64) | How a model is to be given a message — one concept, cohesive. |
| `ContextResolver`, `ResolvedContext` (resolver.rs:47, 30) | Renders an agent's record (transcript + kept texts and tool sets) into what a reader — its model, a remote agent, its owner afterwards — is given. One concept; placement discussed under (d). |
| `AttachmentManager` (kernel attachment/manager.rs:78) | The lifecycle of attachment content: kept, waiting, claimed, read, copied, purged. Three ways in (`create`, `create_content`, `copy`) over two maps (`uploads`, `kept`) of the same `Pending`. Acceptable. |
| `ContentStorage`, `keep_digested` (kernel content/mod.rs:36, 66) | Bytes under keys; keeping them with their digest. Clean. |
| `HistoryStore`, `Attendance`, `StandingItems` (store history.rs:35, 121, 227) | The read side of histories and what is derived from the chain. |
| `TranscriptStore`, `load_named_by_turns` (store transcript.rs:34, 133) | The read side of transcripts and their kept values. |
| `KeptChain`, `new_nodes`, `follow_back` (store kept_chain.rs:121, 23, 42) | How the memory store keeps a chain or a transcript. |
| `snapshot.rs` types | View models of entities for one viewer — not records; out of this area's concern except the glossary clash ("snapshot"). |
| `Plan`, `PlanStep`, `PlanState`, `PlanProgress` (plan.rs) | A plan and where its execution stands. Clean. |
| `intern` (intern.rs:19), `shortened` (text.rs:5) | Names read back as `&'static str`; a text cut by characters. Helpers, fine. |
| `SessionLocks`, `SessionHold` (store sessions.rs) | Holding a session against other processes — not a record; listed in scope by mistake. |

### Map of the representations of "something was said or happened" (task a)

| Representation | What it is | Derived from | Written by | Read by |
|---|---|---|---|---|
| `GlobalEvent` (bus event) | A change of an entity, by kind and address | the entity change a writer stored | managers, controllers, running sessions/channels (`announce`) | `EventBus` subscribers: REST `/events`, TUI, `ControllerManager`, session follower, `CommandReaper` |
| `ActorEvent` | One move in a channel's protocol | — (made by the actor or the channel) | actors (through `OriginEventSender`), the channel, the moderator | channel loop, moderator, actors' inboxes, users' outboxes |
| `Envelope` / `EventContext` | An `ActorEvent` in transit with its causal head | the request it answers (`EventContext::next`, `Answering`) | the sending actor; the channel stamps `position` | as `ActorEvent`; REST channel stream |
| `Message` | What is said, with its parts | — (the speaker's turn, a user's actor) | user actor, agent turn, external agent, delegate | everywhere below |
| `HistoryEntry` | What the channel's history records of an envelope | `Envelope::entry` (copy + head fields) | the channel loop (`append_history`) | `StandingItems`, `HistoryStore` pages, REST items, inbox replay (`HistoryEntry::event`) |
| `Recorded` | An entry + whose word + `Recipients` + envelope head | an envelope and the moderator's `Audience` | the channel loop | `HistoryStore`, `seen_by`, `Attendance`, inbox replay (`Recorded::envelope`) |
| `KeptItem` / `StandingItems` | An entry as it stands, with flags a filter names | the chain, folded (`fold_into`) | the store, as it appends or rebuilds | `HistoryStore::page`, Postgres `WHERE` |
| `TranscriptEntry` / `Transcript` | What the agent's model is given, a tree with a head per thread | what the agent perceived, said, was given; history entries it is told of (`of_announced`) | the agent side (`AgentChannelState` rules) | `ContextResolver`, compaction, retry, external agent's notice; kernel views via `TranscriptStore` |
| `ActorEvent::{MessageGiven, MessageWithdrawn, ContextCompacted}` (`to_tell`) | The agent's private record told to the channel | transcript entries | `AgentChannelState` → its actor | channel → `HistoryEntry::{Given, Withdrawn, Compacted}` → "what the agent saw" pages |
| `Ledger` | Notes/memory as a chain of changes | a turn's staged changes | plugins' writers at commit | plugins' readers, prompt parts |
| `Chain` | The append-only container of history and ledgers | — | the holders above | stores, readers |
| `Kept<V>` | Prompt texts, tool sets, frames by digest | what a turn placed/offered | `AgentChannelState::keep_*` | `ContextResolver`, `TranscriptStore` |
| `Digest` | Content address of a chain prefix, text, tool set, frame, bytes | the entry and its predecessor | `push_with` / `append` / `keep_*` | `ContextRef`, `KnowledgeRef`, `PromptAt::After`, store paths |
| `ContextRef` / `FrameRef` | What a message was produced from | the turn's `Work.context` as it stood | the turn (`said` → `produced_from_context`) | the history (`Message::context_*`), `context_of` |
| `ContextItem` | One element of what a model is given | transcript + kept texts + frame | `ContextResolver` (never stored) | language-model clients, REST context view |
| `channel::Said` (bus `SAID`) | A heard message, published, as news | a recorded entry, published | channel loop after storing | web UI unread counts, TUI |
| `snapshot.rs` | View models for one viewer | entities, states | views | REST, TUI — not a record |

**What could be one concept:** `ActorEvent`, `Envelope`, `HistoryEntry` and `Recorded` are one
thing at three moments — an addressed event, in transit, then recorded with whom it reached (F1).
`KeptItem`/`StandingItems` are a projection of that log, as they should be. **What is essential:**
the transcript is a second log, the agent's, with its own shape and digest meaning (516, 387,
602); the bus is a different contract (F9); `Ledger`, `Kept` and `Chain` are generic containers,
already one concept each. The `to_tell` route — the agent's private record copied into the
channel's history so that a page of "what the agent saw" is read from the history alone (417,
AGENT-TURN.md:500–509) — is a deliberate duplicate: the history is the kernel's record, taken at
its door, which the transcript (the agent side's) is not (516). Worth keeping, but it is a
second write path for the same facts, and `Revoked`/`Withdrawn` already name one act two ways
(F11).

## Families / duplications

1. **One happening, four representations.** `ActorEvent` variant → `Envelope::entry`
   (envelope.rs:237–478, `#[expect(too_many_lines)]`) → `HistoryEntry` variant →
   `HistoryEntry::event` (entry.rs:728–829, the inverse) → `digest::history_entry`
   (digest.rs:409–671) → `HistoryItemResponse` (58 `HistoryEntry::` arms in
   `caelumora-rest-api/src/history.rs`) → web UI types. Each new kind adds a variant to two
   enums and an arm to ~13 exhaustive matches: `is_item`, `is_of_thread`, `is_conversation`,
   `said`, `fold_into`, `changed`, `recipients`, `published`, `named_sender`, `context`,
   `event` (entry.rs), `is_waited_for`, `is_transient`, `kind`, `describe`, `entry`
   (event.rs/envelope.rs), `history_entry` (digest.rs). Hidden concept: **the recorded envelope**.
2. **Audience projections in pairs.** `published` / `published_with_reasoning` /
   `for_context_readers` on `Message` (message.rs:232, 264), `ActorEvent` (event.rs:520, 558),
   `Envelope` (envelope.rs:485, 492), `HistoryEntry` (entry.rs:833–911), and as booleans on
   `KeptItem` (filter.rs:295–297), `HistoryField::{Published, PublishedWithReasoning}`
   (filter.rs:58–61), `Reader::Participant { contexts }` (reader.rs:100). Hidden concept: **an
   audience tier** (sender/owner · context readers · everybody).
3. **Message change applied in three enums.** `MessageModified/Revoked/Reclassified`
   (ActorEvent), `Modified/Revoked/Reclassified` (HistoryEntry, plus `Fitted`),
   `Modified/Revoked/Reclassified` (TranscriptEntry), with `fold_into` (entry.rs:520) and
   `apply_to` (transcript.rs:815), `changed()` twice (entry.rs:572, transcript.rs:799).
   Rejected as a `MessageChange` type in 395 (see F6).
4. **Membership and turn ends copied field by field.** `ParticipantJoined/Left` in three enums,
   `TranscriptEntry::of_announced` (transcript.rs:655–677) copying five fields;
   `TurnFinished/TurnGivenUp` in three enums with three digest schemes.
5. **Message variants that encode a field.** `PartialMessageGenerated`,
   `CompleteMessageGenerated`, `IntermediatePartialGenerated`, `IntermediateMessageGenerated` —
   "intermediate" is exactly `Message::internal` (`caelumora-agents/src/turn/mod.rs:416–421`,
   entry.rs:730). `ApprovalGranted/Denied/TimedOut(ApprovalVerdict)` vs
   `HistoryEntry::ApprovalDecided { status }` (envelope.rs:437–454, entry.rs:811–819).
6. **Live predicate and page filter written twice.** `Envelope::is_shown_in_line` /
   `Filter::shown_in_line`, `is_shown_in_thread` / `Filter::in_thread`, `Message::is_heard` /
   `Filter::heard`, `is_a_persons_call` / `Filter::called_by_a_person`, `says_something` /
   `Filter::saying`, `Recorded::seen_by` / `Filter::seen_by` — each pair held together by a test.
   The last pair is decided (451).
7. **Hand-rolled journaling.** `Chain` (changes/mark_stored/apply/keep_from), `Transcript`
   (changes/mark_stored/keep_window/loaded), `Kept` (changes/mark_stored/keep_only/stored),
   `AttachmentIndex` (changes/mark_stored/apply) each implement the contract of
   `store::Journaled` (store/mod.rs:117) without the trait; `AgentChannelState`'s `Journaled`
   leaves four parts out, "marked stored by the store that wrote them" (channel_state.rs:916–920).
8. **"The turn's context follows the transcript head"** written six times in
   `AgentChannelState` (channel_state.rs:230–234, 293–296, 326–335, 490–493, 506–509,
   577);
   `record_change` (260) is an append that does not move it. 397 declined a one-place method
   when it was four.
9. **Bus/channel bridges.** `channel::SAID`, `WAITING_CHANGED`, `DELEGATION_LET_GO`,
   `JOINED`/`LEFT` (channel/mod.rs:70–96) each a custom name, a payload, an `announce_*` on
   `ChannelController` (controller/channel.rs:271–300) and frontend parsing — for "something
   recorded in a channel concerns those outside it".

## Glossary

Concept names of this area; **≈** suspected synonym/overlap, **≠** one word for several things.

- **Event** — `GlobalEvent` (entity change on the bus) ≠ `ActorEvent` (channel protocol) ≠
  "event" of `EventContext`/`EventId` ≠ `MessageEvent` (LLM stream) ≠ `EventSubscription`.
- **Envelope**, `EventContext`, `EventId`, `SpanId`, `correlation_id`, `span_depth`,
  `agent_hops`, `initiator_id`, `position` — the head of an event in transit.
- **Message**, `MessageId`, `MessageRole`, `CallMeasures`, `TokenUsage`, `notice_of` (notice),
  `turn_id`, `produced_from` (`context_transcript` + `context_frame`).
- **Said / heard / given / shown / published / answer** — verbs of a message's life: said
  (`Turn::say`, `HistoryEntry::Said`, `channel::Said`), heard (`as_heard`), shown (partial),
  published (`published`), answer (`is_answer`, `TurnState::answer`).
- **Given ≠**: `TranscriptEntry::Given`, `ActorEvent::MessageGiven`, `HistoryEntry::Given`,
  `ActorEvent/HistoryEntry::GivenToRead`, `GivenSource`, `given_to_read`, `Work::given_as`,
  `ContextResolver::given_messages`, `AgentChannelState::given`, the `.given/` directory (398
  narrowed this, did not resolve it).
- **Kept ≠**: `Kept<V>` (by digest), `KeptItem` (history item as judged), `KeptChain` (memory
  store), `KeptBehind` (plugin data behind an entity), `AttachmentManager::kept` (tool files
  remembered), `keep_window`/`keep_from`/`keep_only`/`keep_prompt`/`keep_frame`.
- **Stored ≠**: `chain::Stored<E>` (struct, stored form) vs `store::Stored` (trait of entity
  kinds).
- **Context ≠**: model context (`ContextRef`, `ContextItem`, `ContextResolver`) vs operation
  contexts (`EventContext`, `SecurityContext`) vs `Recorded.context` (an `EventContext`) vs
  `HistoryEntry::context()` (the produced-from digests, test-only caller,
  `history/testing.rs:52`). MEMORY.md:258–264 acknowledges this.
- **Snapshot ≠**: view snapshots (`SessionSnapshot`…), JSON store snapshot + journal, a stream's
  fresh snapshot.
- **Record / history / transcript / chain / ledger / tree / branch / head / window / position /
  digest / frame / prompt part / tool set / knowledge** — essential vocabulary, used
  consistently.
- **Revoked ≈ Withdrawn**: one act — a part taken back — is `TranscriptEntry::Revoked` in the
  transcript and `MessageWithdrawn`/`HistoryEntry::Withdrawn` in the history
  (channel_state.rs:476–481).
- **Turn ≈ work**: `TurnId` names any `Work` (an external agent's exchange too, work.rs:22).
- **Recipients ≈ Audience ≈ Reader ≈ Visibility**: four types around "who sees it" —
  `Audience` (moderator's choice), `Recipients` (resolved), `Reader` (who reads), `Visibility`
  (part flag). See F2.
- **Notice** (external agent's `notice_of`) ≠ "channel's notice" (participant joined/left
  wording) ≠ moderator notices (`ChainCutOff`, `ResponderUndecided`, `NotDrawnIn`).
- **Attachment ≈ content ≈ files ≈ shown**: `Message::attachments`, `ToolCallResult::files`,
  `shown`, `Message::carried` — one `ContentRef`, three slots; consistent.

## Change-history analysis

`git log` per file (commits) since the files' current paths (526, 2026-10-16 onward):
`actor/event.rs` 27, `history/entry.rs` 24, `message.rs` 32, `transcript.rs` 21,
`agent/channel_state.rs` 38, `actor/envelope.rs` 34, `history/recorded.rs` 31,
`context/resolver.rs` 28. With `--follow` across the moves: `message.rs` 118 commits,
`channel_state.rs` **235** commits since 2026-04-24, spread over ~150 issues — the hottest file of
the area. The `--follow` logs reach the ownership and boundary changes: 370 (agents a plugin),
379/380 (history and transcript stored apart), 417 (agents keep no history), 223 (envelope head
recorded), 516 ("the context leaves the application", "the kernel is named"). The shares below are
of the short window.

| Cause | Examples | Share (rough) |
|---|---|---|
| New feature needs a new event kind or entry kind | 557 (threads, 5 steps), 567 (rejected/refused, approval answers), 603, 621, 591, 537, 560, 263, 269 | ~40% of event/entry/envelope commits |
| New feature needs a message field | 514 (measures), 587 (person's call), 586 (tool call presentation), 465 (images), 594/602 (addressees), 626 (append), 619 | most of `message.rs` |
| Security / confidentiality tightened | 628, 630 (owner's reasoning to context readers), 567 | few commits, widest spread |
| Concept added (essential) | 602 (threads → transcript tree, per-thread turns: 8 commits on channel_state.rs) | |
| Ownership moved | 518/607 (memory, notes to plugins), 417 (agent keeps no history) | |
| Rename / layout | 526 (module dirs), 624 (rustfmt), 592 (id types) | |

Measured cost of one new kind: **ffebf009** (issue 621, `ThreadDelegated`) touched 26 files
(373 insertions); in event.rs, entry.rs and digest.rs alone 21 changed lines name the variant,
plus envelope.rs, REST and both frontends. **ee738a02** (630, one new audience tier) touched 27
files, among them every level of family 2.

Which past changes a better generalisation would have avoided or shrunk:
- every "new event kind" commit — by half, had the history recorded the event itself (F1);
- 628/630 — to one place, had the audience been a tier passed to one projection (F2);
- 594/595 (`concerns`, `is_shown_in_line`) — the live twin of the page filter (family 6);
- 587 (a person's call) — would have been "calls as public acts" rather than a role test (F3).
Not avoidable: 602 (a new concept), 282 (attachments), 417 (a security decision).

## Findings (ranked)

### F1 — The history records a copy of the event, not the event (high value, medium-high confidence)

**Where.** `HistoryEntry` (history/entry.rs:27–302) mirrors `ActorEvent`
(actor/event.rs:23–471);
`Envelope::entry` (envelope.rs:237–478) and `HistoryEntry::event` (entry.rs:728–829) are a
round-trip pair; `Recorded` (recorded.rs:23–33) stores the envelope head *again* beside the
entry: `sender`, `context` (sender id, sender name, initiator) and `timestamp`. The fields every
entry variant adds — `actor`, `by`, `by_name`, `at`, `issuer` — are, for every variant I traced,
`context.sender_id`, `context.sender_name`, `envelope.timestamp` and `context.initiator_id`
(envelope.rs:238–239, 277, 350). The exceptions are real but small: `HistoryShared.by` (the
granter, not the system sender), `EventRefused.to`, and `Fitted` (no event).
Why entries carry them: `HistoryPageItem` (history/mod.rs:109–117) drops the `Recorded` head, so
the REST item reads sender and time off the entry.

**Proposal.** Make the recorded envelope the history's entry:
`History = Chain<Recorded>`, `Recorded { event: ActorEvent, context: EventContext, timestamp,
sender, recipients }` — i.e. `Envelope` + whose word + `Recipients`. `HistoryEntry` goes;
`Fitted` becomes an `ActorEvent` the channel announces (as it announces `ThreadOpened`);
`HistoryPageItem` carries `sender`, `sender_name`, `timestamp` beside `seq`/`thread`/`event`.
The classifiers move to `ActorEvent` (where `recipients`, `published`, `is_transient` already
live), so one exhaustive match per question remains instead of two. Two things the mapping
does today stay, as one small function `ActorEvent::as_recorded(&self) -> Option<ActorEvent>`
in place of `Envelope::entry` / `HistoryEntry::event`: (1) the guard — the transient events and
the answers to questions (`QuestionAnswered`/`Declined`, issue 165) are never recorded, which
`entry()` returning `None` expresses today; (2) the strip — `TurnFinished` is recorded without
its `messages` and refilled from `HistoryStore::answer` as it is delivered again
(entry.rs:744–746, issue 223), since 261 keeps the copy in the live event and storing it would
keep the answer twice. `Recorded::envelope` is then the recorded event plus the refill it does
already. Digests: one generic scheme over the event's canonical JSON with time fields excluded
(see F10).

**Replaces.** `HistoryEntry` (37 variants, ~1000 lines with its classifiers), the two mapping
functions (~350 lines), `named_sender`, half of the exhaustive matches, ~270 lines of digest
schemes.
**Costs.** Large: stored histories deleted (allowed); `HistoryField` paths, `KeptItem`, the
Postgres item table and the JSON segments change; REST maps `ActorEvent` instead of
`HistoryEntry` (same number of arms there). `ApprovalDecided` folding (F7) first.
**Conflicts.** 223 chose the inverse pair deliberately (Plan §1: "`HistoryEntry::event` builds the
`ActorEvent` back… with a test that the two round-trip"); 393 weighed and declined
`HistoryEntry::of_event` as "small gain" — that was a constructor, not the removal. "Records are
not recomputed" holds: stored digests stay; only new entries get the new scheme.
**Not proposed:** recording the transcript the same way — it is the agent's record (516) and its
digests name what the model saw.

### F2 — Who may see what is a set of parallel booleans, not a tier (high value, medium-high confidence)

**Where.** Family 2. Each audience is a method pair at five levels plus two booleans in the store
form and a set on the reader. 630 added the second tier by touching 27 files.

**Proposal.** One concept, `Audience` tier (rename today's moderator `Audience`, e.g. to
`Addressed`): `Sender` (and owner) ⊃ `ContextReaders` ⊃ `Everybody`, with one projection
`Message::seen_as(tier) -> Option<Message>`, and the events/records delegating to it generically
(after F1 there is one record type). `KeptItem` keeps `shown_from: Tier` (the widest tier that
sees anything) and the filter compares it — one field instead of `published` +
`published_with_reasoning`. `Reader::Participant { contexts }` resolves to a tier per sender.
**Replaces.** 8 methods, 2 kept booleans, 2 `HistoryField`s.
**Costs.** Medium; store format of items; `Visibility` (Channel/Owner) stays the per-part flag the
tier is computed from.
**Conflicts.** 628 and 630 (both done) decided *who* gets the owner's reasoning and *where*
(streaming, complete, history, inbox); neither weighed the form. F2 changes the form only.

### F3 — A person is told from the LLM role; the record carries the model's view (medium-high value, medium confidence) — task (e)

**Where.** A user's and an agent's message are one struct, but "person" is inferred from
`role == User` (message.rs:380 `is_a_persons_call`; `Filter::called_by_a_person`, filter.rs:147),
"answer" from `role == Assistant` (message.rs:356), and hearing rewrites the role
(`as_heard`, message.rs:369). So the channel's record — the kernel's — stores the chat role
of the sender's model, and the difference "a person's calls are heard, an agent's are not"
(587) hangs on it. The sender kind is already in `sender_id` (`ActorId::User` / `Agent`).
`Message` serves six stages at once (said, heard, transcript copy, stored with provenance,
streaming piece, notice; `is_text_alone`, message.rs:483–521); `ContentRef` carries three
per-copy transient fields (content.rs:41–53).

**Proposal.** In the record, say *what kind of utterance* it is instead of a chat role: words,
**public acts** (calls made in the channel, heard with their results — today a person's), **work**
(an agent's internal calls and results, today `Assistant`+calls / `Tool` / `internal`), given to
read, notice. The chat role is the resolver's projection (`ContextResolver` already rewrites roles
via `place_system_messages`). This makes "an agent runs a command in the channel as a public act"
and "a person's tool call" the same thing — the interchangeability the maintainer wants, and the
path for commands offered to agents. Optionally group provenance (`turn_id`, `context_*`,
`measures`) into one `Option<Production>`.
**Replaces.** Role tests in ~6 predicates and filters; `as_heard`'s role rewrite.
**Costs.** Medium-large: `Message` stored form, digest scheme of new messages, filters, REST,
both UIs, the agents' turn code (48 `MessageRole::` uses in `caelumora-agents/src/turn/*.rs`).
**Justified part:** an agent's *work* not being heard by others is right — but it is a property
of the utterance, not of the actor kind.
**Conflicts.** 587 chose to carry a person's call "in a user message", heard "by the existing
rule" — the role test is that decision's implementation; 224 decided what agents hear of others
(`as_heard`). F3 keeps both rules and moves what they are decided by, from the role to the kind
of utterance.

### F4 — `AgentChannelState` holds the agent side's turn rules in the domain (medium-high value, medium confidence) — task (c)

**What is in it** (channel_state.rs, 935 lines of code, ~1970 of tests): (1) thread parts and
turns — `thread*`, `turn*`, `used`, `prepare_resume`, `has_work_under_way`; (2) transcript
recording rules — `perceive`, `modify`, `record_change`, `note_announced`, `said`, `given`,
`given_brief`, `give_parts`, `give_as`, `compact`, `retried`, `answers_again_after`,
`finish_turn`, `give_up_turn`, `last_known`, `stands_given`; (3) three `Kept` stores with
`keep_prompt/offer/frame`, `keep_window`; (4) `to_tell`, an unsaved outbox of `ActorEvent`s
(94); (5) `remote`, `classifications_given`; (6) `heard`, `last_message`, `attachments`;
(7) `Journaled`. Groups 2, 3 and 6 share the transcript; groups 1, 4, 5 do not.

**Verified** (searched: caelumora-kernel, caelumora-store*, caelumora-rest-server, caelumora-api;
not the plugin crates): every production caller of the mutators in group 2 is on the agent
side; the kernel/store hits are tests (`kernel/builder.rs:1260` after its `cfg(test)` at 777,
`view/context.rs:344` after 289, `procedure/session.rs:2755` after 1277,
`store-json/src/states.rs:490` after 367, `store/src/suite.rs`). The kernel reads
`pending_approvals`, `used`, `has_work_under_way`, `turns`, `keep_window` and the transcript and
kept stores (views, snapshots, the work-under-way index, the store).

**Proposal.** (a) Name the part both sides read: **`AgentRecord`** = transcript + prompts +
tool sets + frames + attachment index — "what the agent saw", which the store writes apart
already and the resolver reads; `ContextResolver::of` takes `&AgentRecord`, which removes the
state↔resolver import cycle (channel_state.rs:10 imports `ContextResolver`, resolver.rs:8 imports
`AgentChannelState`; `compact` calls the resolver at 590). (b) Move the recording rules of
group 2 to `caelumora-agents` (a type or extension trait over the state), leaving the domain
type data plus the kernel's reads. (c) Make `to_tell` a return value of the recording methods,
not a field of stored state.
**Replaces.** A 2900-line file in the domain; a cycle; a non-stored field on a stored type.
**Costs.** Medium-large: inherent methods cannot live outside the crate, so (b) needs a wrapper
or trait; tests move.
**Conflicts.** 211 (2026-10-03) decided "the state's rules move to the model, in the small form"
— "what keeps transcript and history consistent". That predates 370 (agents crate), 516 (library
boundary) and 417 (the agent keeps no history): its reason no longer holds. 516 lists
`AgentChannelState` among what "stays in the model" — as a type; (a) keeps it there.

### F5 — The turn's context reference duplicates the branch head (medium value, medium confidence)

**Where.** Family 8: six copies of "set `turn.work.context.transcript` to the head";
`record_change` (channel_state.rs:260) appends without moving it — consistent today only because
a turn under way that is not in a step receives no change — a rule of the protocol
(AGENT-TURN.md:138–148: a change of a message waits for the turn's end), not of the code.
**Replaces** six copies; **costs** little.
**Proposal.** For a turn run here, read the transcript part of the context from the branch head
when a message is produced (`Transcript::push` already returns the digest before, which `said`
needs); keep `Work.context.transcript` only for the external agent, where it means "what the
remote agent was given". Or, smaller: one private `append(thread, entry)` that moves it.
**Conflicts.** 397 declined the one-place method (narrowed to `compact`) when there were four
copies; there are six now (537, 619, 602 added them) — the decline is costing.

### F6 — Message changes, membership and turn ends in three enums (medium value, low-medium confidence)

Family 3–4. 395 rejected a `MessageChange` type: "what stands twice is a dispatch of three lines".
With F1 two of the three enums become one, which is the better fix; for `TranscriptEntry` a shared
payload struct for `ParticipantJoined/Left` (`Membership { participant, name, by, by_name }`)
would remove `of_announced` (transcript.rs:655–677) and the twin `taking_part` schemes. Only worth
it after F1; say so against 395. **Replaces** `of_announced` and two digest schemes; **costs**
the transcript's stored form for those two variants.

### F7 — Variants that encode a field, a dead variant, a wrong doc (low cost, high confidence)

- `Intermediate{Partial,Message}Generated` = `message.internal`
  (`caelumora-agents/src/turn/mod.rs:416–421`, entry.rs:730): four variants → two
  (`Partial(Message)`, `Said(Message)`). Their doc (event.rs:117–124) says "carries tool calls
  (or proposes a plan)" — it is any internal step.
- `ApprovalGranted/Denied/TimedOut(ApprovalVerdict)` → one `ApprovalDecided { verdict, status }`,
  as the history records it already (envelope.rs:437–454).
- `MessageEvent::EndOfTurn` (message.rs:622) is never constructed — delete ("nothing without a
  user").

**Replaces** three variants of `ActorEvent` and one of `MessageEvent`; **costs** small edits in
the agents' turn (`event_for`), the channel loop and both frontends; the history's stored form is
untouched (it records `Said` and `ApprovalDecided` already).

### F8 — Journaling is one contract implemented four times by hand (low-medium value, medium confidence)

Family 7. Implement `Journaled` for `Chain`, `Transcript`, `Kept`, `AttachmentIndex` (each
`Change` = its stored form), and let `AgentChannelState`'s journal compose them, instead of
"marked stored by the store that wrote them". A second small trait for the window
(`keep_window`/`keep_from`/`keep_only`). `Chain` and `Transcript` stay two types (602 D7).
**Replaces** four hand-rolled copies of one contract and the special case in
`AgentChannelState::mark_stored`; **costs** small, but touches every store backend's put.

### F9 — The bus and the channel are two concepts; their bridge is ad hoc (medium value, low-medium confidence) — task (b)

**Essential difference (keep):** the bus announces *entity changes*, lossy, readers resync by
re-reading state, filtered by the entity's attributes and classification, ordered process-wide
and meant to cross instances (122); the channel delivers *conversation* recorded first, replayed
from the history, filtered by `Recipients`/attendance/thread, one session in one instance.
One generic log would force one of the two guarantees on the other.
**Ad hoc part:** family 9. `SAID` puts the published message onto the bus
(`caelumora-kernel/src/channel/run.rs:1456–1462`, `controller/channel.rs:271–277`), filtered by
channel attributes + classification — a second audience model for the same message beside
`Recorded::seen_by`. **Proposal:** one projection rule — "an entry recorded in a channel that
reaches users is announced as one custom change naming its position and thread" (no content;
clients read the item through the history view, by the one rule) — replacing `SAID`'s payload;
`WAITING_CHANGED`/`DELEGATION_LET_GO` stay named, but announced by one `announce_custom` on the
controller.
**Conflicts.** 404 weighed exactly this: option (b), "a change without numbers, after which the UI
fetches", was rejected for one request per message per user and channel, and its History records
that `said` carries the message, classified as the channel, "so it reaches exactly who would read
the message in the history". For what `SAID` covers — heard messages of the line, or addressing a
user — the two audiences do coincide. So the content part of this proposal is **withdrawn**; what
remains is the mechanism: one generic `announce_custom` on `ChannelController` instead of an
`announce_*` per name (controller/channel.rs:255–300). **Replaces** four near-identical methods;
**costs** little. Low confidence that it is worth a step of its own.

### F10 — The history digest has 37 hand-written schemes for a digest nothing checks (low value, medium confidence)

digest.rs:397–671, one scheme per `HistoryEntry` variant. The digest is read in production as
"up to where the history was read": `read_history` records `page.digest` as
`KnowledgeSource::History { digest }` (`caelumora-agents/src/components/channel_history.rs:131`),
which the REST context view shows (`caelumora-rest-server/src/routes/channels.rs:898`); nothing
recomputes or verifies it. A generic scheme — canonical JSON of the entry without its time
fields, tagged by kind — gives the same naming guarantee. **Replaces** ~270 lines; **costs** a
small change of `digest.rs` (old digests stay as stored). Transcript schemes stay hand-defined:
they say what the model saw (AGENT-TURN.md:394–396). Folds into F1.

### F11 — Names and stale documents (low cost, high confidence)

- Clashes: `chain::Stored` vs `store::Stored`; "kept", "given", "context", "snapshot" (glossary);
  `Revoked` vs `Withdrawn` for one act (channel_state.rs:476–481); moderator's `Audience` vs the
  tier of F2.
- Stale: history/mod.rs:1 "The history of a channel as an agent keeps it" (since 417 the agent
  keeps none); entry.rs:107–109 `Compacted` "Kept in the agent's history alone";
  message.rs:75–76 "the transcript and both histories"; STORAGE.md:529 links
  `AGENT-TURN.md#the-transcript-as-a-chain` (the section is *as a tree*); event.rs:117–124 (F7).

**Replaces** nothing structural; **costs** renames across the repository (issues left alone, as
AGENTS.md says).

### (d) — `ContextResolver`: on the right object, with one cut wrong

It renders an agent's record for a reader (its model, a remote agent, the owner afterwards); its
five operations (`resolve`, `conversation_until`, `token_positions`, `given_messages`,
`calls_in_words`) are one concept. It must be shared by the kernel's views (`context_of`) and the
agent side ("one implementation… cannot diverge", AGENT-TURN.md:1066), and neither the API nor
the store is the right home, so the domain is justified — including the prompt catalogue it words
notices with. The wrong cut is its input: it takes the whole `AgentChannelState` and is called back
from it — F4 (a).

## Rejected ideas / justified specialisations

- **One generic log for history and transcript.** Rejected: different owners (kernel at its door
  vs agent side, 516/417), different shapes (chain vs tree with a head per thread, 602 D7),
  different digest meanings (record vs what the model saw, 387). Keep both.
- **One event type for bus and channel.** Rejected (F9): different guarantees and audiences.
- **Merging `Chain` and `Transcript`.** Decided in 602 D7; F8 shares only the journaling.
- **One change type for ledgers and messages.** Decided in 197 ("a message has no `Remove`…").
- **Collapsing `Recorded::seen_by` and `Filter::seen_by`.** Decided in 451 (a filter per item
  would serialise every item); keep, held by a test. The other twins of family 6 could judge the
  `Filter` on the live envelope the way the memory store does — not proposed, since it costs a
  serialisation per delivered envelope for a small gain.
- **`TurnFinished` without its answer.** Rejected in 261; no new argument found.
- **One `fold` for both chains.** Considered in 391: the rules differ deliberately.
- **`Recorded.sender` ≠ envelope sender** (a request to respond recorded in the system's name with
  the request's context, 223) — essential; F1 keeps `sender`.
- **`AttachmentManager`'s two maps.** Uploads wait for a message, tool files do not (512) —
  justified.
- **`Kept<V>`, `Ledger<K>`, `Work`, `ModelProfile`, `Chain`** — sound and general; no change.

## Open questions

1. F1: is the REST/web-UI item shape allowed to follow `ActorEvent` names (e.g.
   `CompleteMessageGenerated` → `said`)? The wire is a separate mapping either way.
2. F3: should an agent be able to make **public acts** (calls heard by others, as a person's are)
   — e.g. a session command offered to it as a tool? If yes, F3 is the precondition; if no, the
   role test is a cheaper stand-in.
3. F4: does the maintainer still want "the state's rules in the model" (211) now that the history
   is no longer the agent's (417) and the agents are a library (516)?
4. F9: is content on the bus (`SAID`) wanted for the multi-instance case (122), where clients may
   be connected to an instance that does not run the session? If yes, the bus needs the channel's
   audience rule as well, which argues for F9's "position only" event.
5. `MessageEvent::Complete` vs `ActorEvent::CompleteMessageGenerated` vs `HistoryEntry::Said` vs
   `channel::Said` — four names for "a complete message said"; which one is the concept's name?
