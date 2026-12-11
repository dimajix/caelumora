# 646 — A person's invocation of an agent's operation is a turn of its own, beside the tool call, and asks no one

**Status:** rejected
**Type:** feature
**Priority:** medium
**Area:** Tools and approvals
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Tools, agent commands and activities all carry out an operation in an agent's turn and differ only in who triggers it, but a command runs as a turn of its own with events of its own, its answer is not classified or withheld as a tool's result is, and any participant may make an agent act with its owner's rights without anyone who answers for the agent agreeing.

## The problem

- `Tool::execute(params, answers, &mut Turn)`, `AgentCommand::execute(args, &mut Turn)` and
  `ActivityProvider::carry_out(&mut Turn)` (`caelumora-agents`) are one concept triggered by the
  model, a person, or the agent when due. The command turn has its own kind
  (`begin_command_turn`), events (`CommandStarted`/`Executed`/`Failed`) and admission
  (`ShowAgentCommand`/`ExecuteAgentCommand` at the door).
- A command's answer is "not withheld as a tool's result is" (COMMANDS.md); the safety of
  `/memory` or `/private-notes` rests on each command reading only through readers.
- `ExecuteAgentCommand` is granted to whoever may read the channel unless the command is
  `owners_only` (`caelumora-security/src/ownership.rs:220`). A participant who does not answer for
  the agent makes it act with its owner's rights, asked of no one; harmless for `/compact`, not
  once every operation of an agent can be invoked.
- `CallTool` is always yes under `OwnershipPolicy`; the decision on a call is the approval rules
  of the places, a policy without a name.

## Why it matters

Two mechanisms for one concept, and a gap in who agrees to an agent acting with its owner's rights.

## Decided

With the maintainer on 2026-11-29 (answer 2 of the architecture review): **approval is needed
where someone acts with the rights of one who did not agree.** An operation invoked by a person
runs the way a model's call does - the operation's own flag and the rules of the places -, but the
invocation counts as the invoker's agreement where they answer for the agent, and meets an `ask`
rule of a place; another participant's invocation goes to the approver. A place's `deny` holds for
every invocation. `owners_only` becomes "always needs approval". An operation of the kernel a
person invokes for themselves needs the policy alone. Decided with it (answer 3): whether a call is
a public act is declared by the operation (with [652](652-a-person-is-told-by-the-chat-role.md)).

## Considerations

- One trait for operations in a turn; a person's request is a call in the request's context, whose
  initiator is the issuer, run by the `ToolExecutor` with the classification and withholding of its
  result; an activity is a trigger that invokes one of its component's operations. The command turn
  and its three events go.
- The invocation action carries the invoker; folding `ExecuteAgentCommand` into `CallTool` as it
  stands would lose the `owners_only` check, since `CallTool` is always yes.
- The approval rules are named as the policy of calls (T9.4 of the review).
- Conflicts with issue [28](28-user-commands.md): "Commands are for users, tools for agents.
  Letting the model invoke commands would re-open every question about approvals that tools already
  answer." Its other reason, no `TurnContext`, ended with 269. A command dressed as a call answers
  28's concern. Builds on [645](645-tools-and-commands-are-described-twice.md); the request shows
  who caused the call ([648](648-approvals-and-questions-are-implemented-twice.md)).
- Stored `CommandExecuted` entries of agent commands become calls (stored data may break).

## Done when

- Tools, agent commands and activities are one kind of operation; a person's invocation is a call,
  admitted and approved by the rule above, its result classified and withheld as a tool's; the
  approval rules are named as a policy; COMMANDS.md, TOOLS.md and APPROVALS.md describe it.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T3.3,
  T9.4), with the maintainer's answers to its questions 2 and 3.
- **2026-12-06** — An open question from
  [642](642-kernel-acts-are-variants-instead-of-verbs.md), step 2, to decide here: does its rule -
  what a participant may do in the place it takes part in, it may do as itself - hold for the
  commands open to every participant (`ShowCommand`, `ExecuteCommand`, `ShowAgentCommand`,
  `ExecuteAgentCommand` but `owners_only`) and for reading an agent's tools (`ReadAgentTools`)?
  They are decided by the principal alone (`OwnershipPolicy::check`); no agent sends a command
  today, so nothing differs yet.
- **2026-12-11** — Closed as an issue of its own at the maintainer's request: merged into
  [645](645-tools-and-commands-are-described-twice.md), as its step 2, with its problem,
  decisions and considerations; the work goes on there. The question recorded on 2026-12-06 is
  taken there, to be decided in that step.
