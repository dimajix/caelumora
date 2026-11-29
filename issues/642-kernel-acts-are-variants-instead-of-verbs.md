# 642 — Nine kernel acts are variants of `ActionType` instead of verbs, and nothing says whether the caller counts

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Nine acts of the kernel carry one entity's attributes and are decided by its rights, yet are variants of `ActionType`, so that each new act grows five places; whether the acting agent counts beside its principal is decided by which helper an arm happens to call, so that an agent taking part in a channel may read it but not open a thread there.

## The problem

- `CancelChannel`, `WakeChannel`, `OpenThread`, `RetryMessage`, `AnswerQuestion` (read of the
  channel), `StopSession`, `ReadAgentContext`, `ReadAgentComponents` (owner) and `ApproveToolCall`
  (read of the agent) (`caelumora-security/src/action.rs:57-106`, decided in
  `ownership.rs:206-251`). Each new act (557, 562, 590) added a variant and arms in `describe`,
  `refused`, `check` and the suite's recorder. The memory plugin does the same kind of thing as a
  `CustomVerb` (`RECLASSIFY`).
- Three forms of granting: `granting_as_caller` (principal or caller; `Get`, custom verbs with
  `Requirement::Grant`), `Requirement::Explicit` (principal alone, not the system's; secrets) and
  `granted` (principal alone; the five channel acts, `ApproveToolCall`, commands). For a person the
  caller is the principal; for an agent taking part in a channel its owner may not read, it means
  that the agent may read the channel, write its workspace and use skills, but not open a thread,
  retry, cancel or wake there - with no reason recorded for the five.
- Modifying, revoking and reclassifying a message or a note are asked three ways
  (`ModifyMessage`, `RevokeMessage`, `Reclassify(Message|Note)`), and `Reclassified::Note` is a
  plugin's concept left in the core since 607.

## Why it matters

Every new act of the kernel costs five places; and the difference between "the caller counts" and
"the principal alone" is a right that is not named.

## Decided

With the maintainer on 2026-11-29 (answer 12 of the architecture review): `Requirement` names who
counts - `Grant { grant, to: Principal | PrincipalOrCaller }`, `Explicit` a case of it -, by the
rule: **what a participant may do in the place it takes part in, it may do as itself; what someone
does as the one who answers for an agent or a resource needs the principal's own right.**

| Act | Who counts |
|---|---|
| `CancelChannel`, `WakeChannel`, `OpenThread`, `RetryMessage`, `AnswerQuestion` | principal or caller |
| `ApproveToolCall` | principal alone |
| `ReadAgentContext`, `ReadAgentComponents`, `StopSession` | the owner |
| secrets | principal alone, not the system's |

An agent taking part in a channel its owner may not read may then open threads, retry, cancel and
wake there; which sub-agents it starts stays bounded by 597 and 604.

## Considerations

- The nine acts become kernel `CustomVerb`s, as `JOIN` and `WRITE` are; `describe` keeps the
  suite's labels. A policy loses exhaustiveness over them - the trade-off 323 weighed and accepted
  for plugins' verbs. Conflicts with issue [323](323-kinds-enumerated-in-the-core.md), cut 1, which
  kept them as "no act on one stored entity".
- Authored acts as one action (`Authored { verb, author, holder }`), decided "the author is the
  caller, or for a reclassification the holder's owner"; the notes plugin drops
  `Reclassified::Note`.
- Kept as variants: `List`, `ReadAgentTools` (two objects), the command actions until
  [646](646-a-persons-invocation-of-an-agents-operation-is-a-command-turn.md), `Leave*`, `CallTool`.

## Done when

- The nine acts are custom verbs with their requirement stated; `Requirement` says who counts;
  authored acts are one action; the core names no plugin's kind; PERMISSION-CHECKS.md and the
  security suite follow.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T9.2,
  T9.3), with the maintainer's answer to its question 12.
