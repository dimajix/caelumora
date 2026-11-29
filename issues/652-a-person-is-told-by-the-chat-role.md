# 652 — Whether a call is a person's public act is told by the chat role of a model

**Status:** open
**Type:** feature
**Priority:** medium
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The channel's record decides that a call is a person's public act, heard by the other agents with its result, by `role == User`, and that an agent's calls are its work by `role == Assistant`, so that the kernel's record carries a model's view, and an agent cannot act in public as a person does.

## The problem

- `Message::is_a_persons_call` is `self.role == MessageRole::User && !self.tool_calls.is_empty()`
  (`caelumora-domain/src/message.rs:380`); `Filter::called_by_a_person` alike; `as_heard` rewrites
  the role (`message.rs:369`) and drops an agent's calls and results, "the work its answer tells
  of" (AGENT-TURN.md), while a person's calls since issue
  [587](587-a-person-cannot-run-a-command-in-the-workspace.md) are heard with their results.
- `Message` serves six stages - said, heard, a transcript's copy, stored with its provenance, a
  streaming piece, a notice - with 23 fields.

## Why it matters

Public act or work is a property of what is done, not of who does it; an agent running a channel's
command for the group, or a kernel operation (with
[647](647-agents-cannot-invoke-the-kernels-operations.md)), acts in the channel as a person does.

## Decided

With the maintainer on 2026-11-29 (answer 3 of the architecture review): whether a call is a public
act or work is **a property of the call, declared by the operation** - by default work; public
where its effect lies in the channel or the operation declares it -, no longer read from the role.
A person's invocation stays public. What reaches another agent is still decided at the door
(`may_publish`), by the published form and by the recipients; the receiving agent decides by its
`PerceiveInProcessor`s what enters its transcript. An agent making an operation public case by case
is left out until a case needs it.

## Considerations

- The record says what kind of utterance a message is - words, public act, work, given to read,
  notice -, and the `ContextResolver` derives the chat role, as it already writes a person's calls
  in their words.
- Provenance (`turn_id`, `context_*`, `measures`) may be grouped into one optional part.
- `Message`'s stored form, the digest scheme of new messages, the filters, REST, both frontends and
  48 `MessageRole::` uses in the agents' turn code change. 587's and 224's rules are kept; what
  they are decided by changes.

## Done when

- Whether a call is heard by the other agents follows from the declared kind of the utterance; no
  rule of the record tests the chat role; an operation can declare its calls public acts.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T5.3),
  with the maintainer's answer to its question 3.
