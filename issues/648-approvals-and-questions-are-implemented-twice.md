# 648 — Approvals and questions are one concept implemented twice, and a request does not say who caused the call

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Tools and approvals
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** A call that waits for people - for their approval, or for their answers to its questions - is put, answered, declined, withdrawn and decided by two parallel sets of types, events and registries, and an approval request names the agent but not who caused the call, so that whoever approves does not see on whose request the agent acts.

## The problem

- `ApprovalRequest` (`caelumora-domain/src/approval/mod.rs:110`) and `QuestionRequest`
  (`caelumora-domain/src/question.rs:95`) share six fields; about ten `ActorEvent` variants follow
  parallel lifecycles (`domain/actor/event.rs:27-75`); `UserActor` keeps two registries
  (`kernel/actor/user.rs:80, 85`; 594/603 built the approval registry after the question
  registry); `Turn` has two `pending_*` (`domain/turn.rs:243-290`); parallel arms stand in
  `Envelope::concerns`, `ActorEvent::is_waited_for` and `HistoryEntry::recipients`. The words
  disagree: `ActorState::WaitingForUser` covers both, `ToolCallStatus::WaitingUser` questions alone.
- An approval request carries `agent_id` and the call. Once a person may invoke an agent's
  operation ([646](646-a-persons-invocation-of-an-agents-operation-is-a-command-turn.md)), a call
  may wait for the approval of whoever answers for the agent on another participant's request; the
  request still comes from the agent, whose turn runs the operation, but who caused it is only the
  initiator of the envelope's context.

## Why it matters

Every change of how a call waits for people is made twice; and an approval is given without seeing
who asked for the call.

## Considerations

- One `Ask { id, place, asker, tool_call, kind }` with `kind: Approval { .. } | Questions(..)`;
  events put, answered, withdrawn or closed, decided; one registry on the user's side; one count of
  what waits.
- The deciders stay two: the approver, by its strategy over who may approve; the asking agent, by
  the first answer of those asked. Sensitivity stays a property of questions; questions stay for
  persons (answer 4b of the review).
- The request shows who caused the call - a field of the ask, or read by the frontends from its
  context (answer 4c).
- Wire and stored formats change, both frontends and the tool executor with them.

## Done when

- A call waiting for people is one concept with one lifecycle, one registry and one count; a
  request shows who caused the call.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T4), with
  the maintainer's answer to its question 4c.
- **2026-12-11** — Decided with the maintainer, in three steps: (1) one ask - `Ask` with
  `AskKind::{Approval, Questions}` and one id `AskId`, five events (`AskPut`, `AskAnswered`,
  `AskDecided`, `AskWithdrawn`, `AskClosed`; `AskDecided` and `AskWithdrawn` an approval's alone,
  since only there the approver decides between the agent and the people), the history's entries
  alike, `TurnState::pending_asks`; (2) one registry in the user's actor, one
  `UserActor::answer` with one REST route, one count in `Waiting`; (3) the ask shows who caused the
  call. The deciders stay two; the approver is not given questions: routing them through it would
  bring the users nothing a change at the agent could not.
- **2026-12-11** — Step 1 done. Beside the plan: a person's answer names the agent it goes to only
  for questions (`Answer::Responses { agent_id, .. }`, `Answer::Declined { agent_id }`), not on
  the event - the actor of a user does not always know the agent of an approval it answers, and
  the approver tells it from the ask it holds (issue 567). `AskAnswered` comes from users alone at
  the door (issue 649). An approval stops waiting for a user on the approver's closing alone, not on
  one its agent might send. An ask is an enum of its kinds, `Ask::{Approval, Questions}`, each the
  call as it is put to people (`Asked<K>`) with what it asks beside it - an approval
  `approval::Approval`, also in the call's `ToolCallStatus::WaitingApproval`, questions
  `Questions` -, so that whoever handles one kind holds it typed; there is no `AskKind`. The answers
  a call runs with are `question::GivenAnswers`, no longer `Answers`, apart from a person's answer
  to an ask (`ask::Answer`).
- **2026-12-11** — Renamed with the maintainer before step 2, in a commit of its own: an ask is an
  *inquiry* - "ask" is a verb, and read as one in `AskId` or `AskPut`. `Ask` is `Inquiry`, `AskId`
  `InquiryId`, the events `InquiryPut`, `InquiryAnswered`, `InquiryDecided`, `InquiryWithdrawn` and
  `InquiryClosed`, `pending_asks` `pending_inquiries`; `Asked<K>` keeps its name.
- **2026-12-11** — Step 2 done: the user's actor keeps one register of the inquiries shown to the
  user (`OpenInquiry`), gives those to answer (`UserActor::inquiries_to_answer`) and answers any of
  them by one method (`UserActor::answer`) with what the user replies (`InquiryReply`), which the
  REST API takes at one route (`POST …/inquiries/{iid}`). What waits for a user is one count
  (`ChannelSnapshot::waiting`, "2 waiting for you" in the web UI); `snapshot::Waiting` is gone. Put
  anew, an approval stays answered - the approver keeps the answer -, questions are open again -
  the agent that asks them anew has none.
- **2026-12-11** — Decided with the maintainer after step 2: the register of the user's actor
  becomes a part of its own (`OpenInquiries`), tested without a kernel, in a refactoring step
  before step 3; that one count of what waits may miss a change where one inquiry ends and another
  is put within one pass of the actor is accepted and documented (`CHANNELS.md`).
- **2026-12-11** — The register of the user's actor is a part of its own, without behaviour
  changes: `OpenInquiries` (`caelumora-kernel/src/actor/user/open_inquiries.rs`), tested without a
  kernel; the user's actor puts, closes and answers through it and keeps the sending.
- **2026-12-12** — Decided with the maintainer: an inquiry carries who caused its call as an id
  alone, which the frontends name from the channel's participants - no name in `EventContext`,
  which would have to reach every place that sets an initiator anew (`Answering::in_channel` from
  the `SecurityContext`, a delegation's initiator), while `Situation::initiator_name` looks names
  up already. Step 3 done: `Asked::initiator_id`, the turn's initiator, and
  `Asked::on_request_of`, which is it where another than the agent caused the call. Both
  frontends write "On request of …" with an approval and with questions - the terminal by the
  view of the channel (`ChannelView::participant`), the web UI by its participants
  (`requesterOf`) -, naming them alike: by the name the channel gives them, also one who left,
  else the system, else someone unknown. Inquiries stored in histories before this step lack
  `initiator_id` and are read no more.
- **2026-12-12** — What a call's result records of who approved or denied it is called as the
  call's own record is: `ToolCallResult::decisions`, as `ToolCallState::decisions`, no longer
  `approval` - the word for what is put to people. Results stored in histories and transcripts
  before keep their decisions under the old name, which is read no more: they show no longer who
  decided.
