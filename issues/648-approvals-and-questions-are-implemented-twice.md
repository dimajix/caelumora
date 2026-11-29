# 648 — Approvals and questions are one concept implemented twice, and a request does not say who caused the call

**Status:** open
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
