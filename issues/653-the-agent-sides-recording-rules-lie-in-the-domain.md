# 653 — The agent side's rules of recording a turn lie in the domain, in a type the kernel reads

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Context and knowledge
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `AgentChannelState` holds both what the kernel reads of an agent - its transcript, the texts and tools it was given - and the agent side's rules of recording a turn, whose production callers are all on the agent side, imports `ContextResolver`, which imports it, and keeps an unsaved outbox as a field of stored state.

## The problem

`caelumora-domain/src/agent/channel_state.rs` (935 lines of code, about 1,970 of tests) holds six
groups: thread parts and turns; the transcript's recording rules (`perceive`, `modify`, `said`,
`given`, `give_parts`, `compact`, `retried`, `finish_turn`, `give_up_turn`, ...); three `Kept`
stores; `to_tell`, an outbox of `ActorEvent`s that is not stored; `remote` and the classifications
given; `heard`, `last_message`, `attachments`. Every production caller of the recording rules is on
the agent side; the kernel reads the transcript and kept stores, `pending_approvals`, `used`,
`has_work_under_way` and `turns`. `channel_state.rs:10` imports `ContextResolver`, `resolver.rs:8`
imports `AgentChannelState`. The structure review of 2026-09-28 found the mix of what lasts and the
turn's rules already.

## Why it matters

The agent's record is the agent side's (issue
[516](516-the-runtime-trusts-the-agents-linked-into-it.md)); with libraries designed as if they ran
in a process of their own (answer 6 of the architecture review), the kernel reads that record and
the library owns how it is written.

## Decided

With the maintainer on 2026-11-29 (answer 8 of the architecture review): no state controller of an
agent in the kernel; the one owner of an agent's state lies in `caelumora-agents`.

## Considerations

- `AgentRecord` - transcript, kept prompt texts, tool sets, frames, attachment index - is the part
  kernel and agent side both read; `ContextResolver` takes it, which breaks the cycle.
- The recording rules move to `caelumora-agents` (a type or an extension over the state); `to_tell`
  becomes a return value of the recording methods.
- The turn's context reference is moved to the branch head by hand in six places
  (`channel_state.rs:230-577`); one private append, or reading it from the head, does it once.
- `Chain`, `Transcript`, `Kept` and `AttachmentIndex` implement `Journaled` by hand without the
  trait; implementing it lets the agent's journal compose them.
- Conflicts with issue [211](211-turn-and-agent-work-structure.md) ("the state's rules move to the
  model, in the small form", 2026-10-03), decided before 370, 516 and 417; its reason - transcript
  and history kept consistent in one place - ended when the history became the channel's alone.

## Done when

- The domain holds the agent's record and what the kernel reads of its state; the rules of
  recording a turn are `caelumora-agents`'; the import cycle and the unsaved field are gone.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T5.4),
  with the maintainer's answer to its question 8.
- **2026-12-15** — Planned with the maintainer. The kernel reads little of an agent's state: what
  it used, the inquiries it waits on, the window it keeps, the parts the store holds and the
  transcript; every production caller of the recording rules and of a turn's lifecycle is on the
  agent side. Decided:
  - **`AgentChannelRecord`** - not `AgentRecord`, since it is bound to a channel - is the part of
    `AgentChannelState` kernel and agent side both read: the transcript, a branch per thread, the
    prompt texts, tool sets and frames kept by digest, and the attachment index.
    `ContextResolver::of` takes it, which breaks the import cycle.
  - **`AgentChannel`** in `caelumora-agents` is the one owner of an agent's state in a channel
    (answer 8): it holds the stored document and the rules by which it is kept - its threads,
    its turns, how what it hears, says and is given is recorded -, and what it recorded to tell
    the channel, unsaved, as a field of its own rather than a return value: the intake records
    between two moves, whose events go out with the next. Measured, the rules (about 620 lines of
    code, 39 tests against the state alone) would only grow `TurnUnderWay` (about 1,460 lines)
    and `AgentMachine` (1,431) further; as a part of their own both agents' machines, the turn
    and the intake use them, and they are tested alone. `AgentBody`, the machines and
    `TurnUnderWay` hold it in place of the document.
  - What serves the rules alone moves with them (`known::alike`, `Known::of`, `parts_as_given`);
    what is a rule of the domain's type itself becomes public (`Batch::let_go`,
    `AttachmentIndex::number`, `ToolStep::after_step`, `Branch::new`).
  - `Journaled` for `Chain`, `Transcript` and `Kept` is left out: they are composed as parts
    already (`ChainPart`, `KeptPart`).
  - **Steps:** (1) `AgentChannelRecord` in the domain, `ContextResolver::of` over it, and the
    six writes of a turn's context reference to its branch's head as one private append; (2) the
    rules move into `AgentChannel` with their tests, and 211's "small form" is recorded as
    reopened in its History; (3) what `TurnUnderWay` and `AgentMachine` do with the state alone
    becomes `AgentChannel`'s: a turn finished or given up taken out of its thread by the rule,
    sleeping and waking - a turn begun wakes the agent, leaving clears the batch -, the thread of
    a turn by its id, a prompt kept and put on the frame of a work, a message stamped with the
    context it was produced from (`said` and the external agent's exchange alike), the renamed
    forwarders of `TurnUnderWay` gone; and the external agent's notice of a change
    (`give_notice`) is recorded by a rule rather than pushed onto the transcript by hand.
- **2026-12-15** — Step 1 done: `AgentChannelRecord` (`caelumora-domain/src/agent/record.rs`) is
  the part of `AgentChannelState` both sides read - the transcript, the numbers of its attachments,
  and the prompt texts, tool sets and frames kept by digest, with `keep_prompt`, `keep_offer`,
  `keep_frame` and `tool_sets`, and its share of what the state keeps of it: of `keep_window`,
  and of the parts a store keeps apart (`AgentChannelRecord::parts`), which `State::parts` takes
  whole. What a context names of the kept stores its reference says (`ContextRef::prompt_texts`,
  `tool_offer`), for the record and the store's `TranscriptStore::named_by` alike. The kept stores
  are read within the domain alone - the resolver -, by tests through what the domain's `testing`
  offers. Where a turn's context places what goes before its input stays the agent side's
  (`before_the_input`). The state holds the record as `record`, flattened into its document, so
  that **the stored form is unchanged**: the numbers of the attachments stand where they stood,
  the rest is kept apart as before (`its_document_keeps_its_form_with_the_record_a_part_of_it`).
  `ContextResolver::of` takes the record, and the resolver no longer imports `AgentChannelState`
  but in its tests: the import cycle is gone. The six places that moved a turn's context reference
  to its branch's head by hand are one, `move_to_head`, called where a rule recorded on the
  branch; a turn begun still starts at the head.
- **2026-12-15** — Step 2 done: the rules by which an agent's state in a channel is kept are
  `caelumora-agents`', in `AgentChannel` (`agent_channel`), the one owner of that state for both
  kinds of agent: it holds the stored `AgentChannelState` and what it recorded to tell the channel
  (`to_tell`, no longer a field of the stored document), and offers the rules with the signatures
  they had - its threads (`thread_mut`, `join_thread`, `renew_memberships`, `leave_thread`,
  `stale_threads`), its turns (`begin_turn`, `begin_call_turn`, `finish_turn`, `give_up_turn`,
  `prepare_resume`, `resumes_in`, `goes_on_in`, `branch`), how what it hears, says and is given is
  recorded (`perceive`, `modify`, `record_change`, `note_announced`, `said`, `given`,
  `given_brief`, `write_after_step`, `give_parts`, `compact`, `offer_tools`, `known`,
  `given_already`, `classifications_given`, `take_told`) and answering again (`retried`,
  `answers_again_after`). `Known` moved with them. The domain keeps the stored document, its
  record, its journal and what the kernel reads (`thread`, `turn`, `turns`, `threads_with_a_turn`,
  `used`, `keep_window`, `pending_inquiries`); `RetryRefused` stays, as `ActorEvent::RetryRefused`
  carries it. What the rules need of the domain's types became public: `Batch::let_go`,
  `AttachmentIndex::number`, `Branch::new`, `as_seen_whole`, `knowledge_of`, `parts_as_given`, and
  what a tool step put aside, read and added by methods (`ToolStep::after_step`, `put_aside`).
  `AgentBody`, both machines, the intake and `TurnUnderWay` hold the `AgentChannel`, named
  `agent_channel` wherever they do; the document goes to the store and to the context providers,
  which read it (`AgentChannel::state`). What no rule changes - where the agent stands in its
  history, the last message it took in, whether it sleeps, what it was asked, the remote side -,
  and storing, reach the document within `caelumora-agents` alone (`state_mut`), as, until step
  3, the record's writes that step makes rules; what no other crate calls of `AgentChannel` is
  the crate's own. The tests of the rules moved with them; those of what stays - the journal, the
  stored form, what the kernel reads, how a context is resolved - build their state from its
  data, as do the tests of the stores and the kernel. 211's "small form" is recorded as reopened
  in its History. Nothing stored changes. Decided with the maintainer, step 3 takes in besides:
  an external agent's call begins its branch anew (`Transcript::start_anew` in its exchange) by a
  rule, which `AgentChannel::classifications_given` relies on; what no rule changes is changed by
  narrow methods of `AgentChannel` rather than through `state_mut` - where the agent stands in its
  history, what it was asked (`Batch::hold`, `take`), the remote side -; the last message heard is
  recorded by `perceive`, given it, rather than by the intake before its processors; and
  `RetryRefused` moves beside `ActorEvent`, which carries it.
- **2026-12-15** — Step 3 done, and with it the issue: what the turn, the machines, the intake and
  the external agent's exchange did with the agent's state by hand is `AgentChannel`'s. A turn
  finished or given up is taken out of its thread by the rule that records its end
  (`finish_turn`, `give_up_turn`, each returning the turn), and the thread of a turn is found by
  its id (`thread_of`). A turn begun has the agent awake (`begin_turn`), a person's call turn
  excepted (`begin_call_turn`); falling asleep, waking and leaving the channel are rules (`sleep`,
  `wake`, `left`). What no rule of a turn changes is changed through narrow methods: where the
  agent stands in its channel's history (`catch_up_to`), what it was asked (`hold_asked`,
  `take_asked`), the remote side of an external agent (`remote_mut`, whose `RemoteState` keeps
  rules of its own), and storing it (`store`); `state_mut` is gone. The last message heard is
  recorded by `perceive`, given it, rather than by the intake. A message is stamped with the
  context it was produced from by one rule (`produced_from`), for what a turn says and what came
  of an external agent's call alike; a prompt text is kept through it (`keep_prompt`); an
  external agent's call begins its branch anew by a rule (`start_anew`), as leaving a thread does;
  and its notice of a change is recorded by a rule (`give_notice`), which changes a notice of the
  same message not given yet, its wording staying the external agent's. `RetryRefused` lies
  beside `ActorEvent`, which carries it. Agreed deviations from the plan: there is no
  `keep_prompt_in(work, …)` - a turn's work lies in the `AgentChannel` itself, which a method
  given it could not borrow beside, and the exchange's work is its own, onto whose frame it puts
  the reference -, so one `keep_prompt` serves both; and `TurnUnderWay`'s forwarders are renamed
  as the rules (`said`, `given`), not removed: the turn adds its own thread. Of `AgentChannel`
  only `new` and `state` are public; tests of other crates use names of `testing` of their own
  (`record_heard`, `record_said`, `record_turn_begun`, `record_turn_finished`). Tests build their
  state from its data, or record it by the rules; what no rule records - an end of a turn alone, a
  stored window, what its calls used - they set up as if the state had been loaded so
  (`AgentChannel::reload_with`). Nothing visible changes, nor anything stored.
