# 652 — Whether a call is a person's public act is told by the chat role of a model

**Status:** done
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
- **2026-12-15** — Planned with the maintainer. Whether a call is a public act is said by the word
  the record has for it already: whether it is heard (`Message::is_heard`, `Recipients::hearers`).
  The operation declares it (`OperationDescription::heard`, work unless declared), and the call
  carries it as it carries its visibility and presentation (`ToolCall::heard`, taken over by its
  result), stamped where those are: a model's call by the tool it was offered, a person's call of an
  agent's operation (issue 645) by that operation - heard only where it declares it, as today -,
  and a person's own call (`/workspace run`, issue 587) by its operation, which declares it. The
  record's rules decide by it instead of the role: `Message::is_heard`, `as_heard`, `is_answer`,
  `carries_heard` in place of `is_a_persons_call`; the store keeps whether an item is heard
  (`KeptItem::heard`, `HistoryField::Heard`), by which `Filter::heard` decides, and
  `Filter::called_by_a_person` goes; the frontends alike. `modify` and `append` compare the role as
  what identifies a message, deciding nothing of its kind. Steps: (1) the declaration, the stamp
  and the record's rules, behaviour unchanged; (2) the `ContextResolver` derives the chat role -
  `as_heard` rewrites none, a heard call is told in words by being heard, not by the role -, and an
  agent's declared call is heard by the other agents with its result. Grouping a message's
  provenance and an utterance kind in place of the role are left out.
- **2026-12-15** — Step 1 done: an operation declares whether its calls are heard
  (`OperationDescription::heard`, work unless declared), and each call carries it as it carries
  its visibility (`ToolCall::heard`, taken over by its result, written only where it is heard, so
  that what is stored of earlier calls reads and digests as before), stamped by the tool a model
  was offered (`label`), by the operation a person invokes of an agent (`ToolExecutor::invoked`)
  and by `/workspace run`, whose description declares it, as it now declares its presentation -
  each by one method, `OperationDescription::stamp`, with the visibility and the presentation,
  which `/workspace run` stamped apart before, its visibility not at all.
  `Message::is_heard`, `as_heard` and `is_answer` decide by it and no longer by the role;
  `carries_heard` takes the place of `is_a_persons_call`. Unlike the plan, the store keeps no flag
  of its own: `Filter::heard` mirrors the rule over the calls and results as kept, by a field of
  each (`HistoryField::Heard`, `ToolResults`, `Filter::carrying_heard`), as
  `with_a_heard_call_containing` reads a heard call's description - for the tool that reads
  another channel wants what says something, a step of a plan included, or carries a heard call,
  which a flag of what is heard could not say. `Filter::called_by_a_person`, `HistoryField::Role`
  and the role as a value of a query are gone. Behaviour kept: no channel holds a tool or a system
  message with words, nor a person's call but `/workspace run`'s; tests that built such messages
  now build them as they are sent. The terminal shows the user their own calls as every message of
  theirs that carries calls, whether heard or not. The resolver still tells a person's calls by
  the role (`calls_in_words`), and `as_heard` still gives a `user` message - step 2. **The stored
  channel states are to be deleted**: a person's call stored before is no longer heard.
- **2026-12-15** — Step 2 done: the `ContextResolver` derives the chat role. `Message::as_heard`
  keeps the role a message was said in, and the transcript keeps it so; a model is given what
  another participant said as a `user` message (`ModelProfile::as_said`), marked with its sender
  whatever role it was said in (`marked`). `calls_in_words` tells the calls in words that are
  another participant's and heard, and those the agent's own turn carried out on a person's word -
  by the stamp, the invoker and the sender, no longer by the role -; another's calls are worded as
  theirs (`kernel.calls_made`), now also a result alone, which an agent's tool message carries
  apart from its call; `read_history` reads every heard call of another channel in words, its
  reader's own among them, as no participant of it (`ActorId::None`), as the decision policy
  does. An agent's call that its operation declares heard is so heard by the other agents with
  its result (`an_agent_hears_another_agents_heard_call_with_its_result`). A heard call an agent
  makes in a step of a plan stays unheard with the step, which is work until the plan answers, as
  the maintainer agreed. The web UI's `threadOrigins` and `readUpTo` keep their test
  of the role: it tells the UI's own notices, all `System`, and the tool messages whose results
  the chat shows with their calls, from the messages it shows - no rule of the record; the read
  mark reaches the newest message a shown one holds, so that an agent's tool message carrying a
  heard result, which the server counts as new, is read with its call. **The stored agent channel
  states are to be deleted**: what an agent heard before is kept as a `user` message, which a
  change of it, heard in its own role now, no longer applies to (`Message::modify`).
- **2026-12-15** — Done. Whether a call is heard by the other agents follows from what its
  operation declares (`OperationDescription::heard`, stamped by `OperationDescription::stamp`); no
  rule of the record tests the chat role, which the `ContextResolver` derives for a model. A call
  a person invokes of an agent's operation that is declared heard reaches the others in the
  agent's words, without saying on whose word it was made, as before - left until an operation
  needs it.
