# 644 — `ActorRuntime` is told the piece of work at every call

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Twelve of the 28 methods of `ActorRuntime` take the initiator of the work, nine also its classification, which `Situation` and `Turn` curry back together, while `secrets` binds the work once - two styles for one concept, and every capability an agent needs adds the pair again.

## The problem

`ActorRuntime` (`caelumora-api/src/runtime.rs:54-296`) has 28 methods in seven groups: who and
where, the stored state, attachments and content, reading (session, channel, readers, writers),
deciding (`admit_tool_call`, `rule_denying`, `may_publish`, `secrets`, `address_questions`),
building (components, prompts) and committing. Twelve take `initiator: ActorId`, nine of them
`classification` too - the piece of work, "which has one context" (SECURITY.md), and which
`caelumora_domain::work::Work` already names. 549, 553, 557 and 602 each added the pair again.
Several methods have one caller (`can_keep_content`, `copy_attachment`, `transcript_message`).

## Why it matters

The trait is the boundary between kernel and library, which is designed as if libraries ran in a
process of their own (answer 6 of the architecture review): a work bound once and asked across
that boundary is the shape such a boundary has.

## Considerations

- `ActorRuntime` keeps identity, threads, the actor's state, `build_components` and `prompts`;
  `fn work(&self, work: &Work) -> Arc<dyn WorkRuntime>` returns the per-work interface: readers and
  writers, content, the kernel's decisions, `commit_staged`. `Situation` and `Turn` hold it.
- The kernel still builds the context at every call, so issue
  [516](516-the-runtime-trusts-the-agents-linked-into-it.md) holds; its grouping of what
  `ActorRuntime` keeps is followed.
- Whether the user's and approver's actors should run on the general part of the trait is left to
  the first bridge actor that is not built in the kernel.

## Done when

- No method of the actor's runtime takes the initiator or classification of the work; a work is
  bound once; the security suites hold what they held.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T2.2).
- **2026-12-11** — Decided with the maintainer, as recommended: the work is bound from its `Work`
  (`ActorRuntime::work`); what the agent asks with no work in hand - whether what an external agent
  brings may enter its channel at all, and following a task stored without its work - goes through
  work in its own name (`ActorRuntime::own_work`); `Situation` borrows the bound work and stays
  `Copy`; one step. Counted against the code first: of the nine methods that took a
  classification, six took the work's - the place it reads from (`session`, `channel`,
  `reader_of`, `writer_of`, `copy_attachment`, `commit_staged`) -, three that of a content or a flow
  (`create_content`, `can_keep_content`, `may_publish`), which stay their parameters.
- **2026-12-11** — Done: `WorkRuntime` (`caelumora-api`) holds the thirteen methods of a piece of
  work - the twelve that took the initiator and `rule_denying`, which goes with `admit_tool_call` -,
  served by the kernel's `AgentWork`, which keeps the initiator and the classification and builds
  the context at every call. `ActorRuntime` has 18 methods, of 29: 16 kept, `work` and `own_work`.
  `TurnUnderWay`, `Turn` and the external agent's `Exchange` bind their work once and hand it to
  their `Situation`, which reads by it and asks nothing that acts (`Situation::may_publish` alone);
  `StagedCommit` holds it instead of the pair; the `ToolExecutor` holds no runtime any more and
  asks through the turn's view (`Turn::work_runtime`); the external agent's effects carry the bound
  work instead of the initiator.
