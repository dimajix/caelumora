# 642 — Nine kernel acts are variants of `ActionType` instead of verbs, and nothing says whether the caller counts

**Status:** done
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

- The nine acts are custom verbs with their entitlement stated; `Entitlement` says who counts
  (*Plan*); authored acts are one action; the core names no plugin's kind; PERMISSION-CHECKS.md and
  the security suite follow.

## Plan

Decided with the maintainer on 2026-12-06. The positions, checked then: the nine variants at
`caelumora-security/src/action.rs:54-106`, decided in `ownership.rs:205-264`; the named questions
of five of them in `AccessQuestions` (`access.rs:105-163`).

### Interfaces

What a custom verb requires is its `Entitlement` - not a `Requirement`, which could be taken for a
precondition of content -, which says who counts:

```rust
pub struct CustomVerb {
    pub name: &'static str,
    pub requires: Entitlement,
}

/// What entitles one to do a `CustomVerb`: a right a policy knows, which the verb is mapped onto,
/// never one it invents.
pub enum Entitlement {
    /// What an access list grants, to whom `to` names: by an entry, by owning the entity, and -
    /// for `PrincipalOrCaller` - by what the system owns to everyone.
    Granted { grant: Grant, to: Grantee },
    /// Owning the entity.
    Ownership,
}

/// Whose right counts for a granted verb: what a participant may do in the place it takes part
/// in, it may do as itself; what someone does as the one who answers for an agent or a resource
/// needs the principal's own right.
pub enum Grantee {
    /// The principal or the caller itself - an agent in what it takes part in.
    PrincipalOrCaller,
    /// The principal's own right, never implied by the system owning it.
    Principal,
}
```

`Requirement::Explicit(grant)` is `Granted { grant, to: Principal }`. `JOIN`, `WRITE` and the
skills' `USE` are granted to `PrincipalOrCaller`, the secrets' `USE` to `Principal`.

The kernel's verbs, beside `JOIN` and `WRITE` in `action.rs`, named plainly - the log's label is
the verb's and the kind's name (`CancelChannel`, `OpenThreadChannel`, `ReadContextAgent`):

| Verb | Kind | In place of | Entitlement |
|---|---|---|---|
| `CANCEL`, `WAKE`, `OPEN_THREAD`, `RETRY`, `ANSWER` | channel | `CancelChannel` … `AnswerQuestion` | `Read`, `PrincipalOrCaller` |
| `APPROVE` | agent | `ApproveToolCall` | `Read`, `Principal` |
| `READ_CONTEXT`, `READ_COMPONENTS` | agent | `ReadAgentContext`, `ReadAgentComponents` | `Ownership` |
| `STOP` | session | `StopSession` | `Ownership` |
| `RECLASSIFY` | channel, an agent's memory | `Reclassified::Channel`, the memory's `RECLASSIFY` | `Ownership` |

`RECLASSIFY` is the kernel's and the memory plugin's alike, as `WRITE` is the workspaces' and the
artifacts'. The five named questions of these acts leave `AccessQuestions`, which keeps `may` and
`may_read_agent_tools`. A refusal is named by the kind, as every entity's: what an agent saw is
refused as `agent_forbidden`, no longer `context_forbidden`, and the web UI's panels follow.

An act on what someone wrote, in place of `ModifyMessage`, `RevokeMessage` and `Reclassify`:

```rust
/// Doing `verb` with the `what` - a message, a note - `author` wrote, held in what has `holder`
/// attributes: the author's, who said it, not whom they acted for; for a reclassification the
/// holder's owner's besides.
Authored { what: &'static str, verb: Verb, author: ActorId, holder: &'a SecurityAttributes },
```

`what` names what was written, for the log and the refusal: a message is no `EntityKind`, which
names what the entity stores keep. Modifying is `Update`, taking back `Delete`, reclassifying
`RECLASSIFY`; the notes plugin asks `Authored { what: "note", … }`, and `Reclassified` goes.
Variants stay: `List`, `ReadAgentTools`, the commands, `LeaveChannel`, `LeaveSession`, `CallTool`.

### The steps

1. **`Entitlement` says who counts.** `Requirement` becomes `Entitlement` with `Grantee`;
   `Explicit` is one case of it. No change of behaviour.
2. **The five acts in a channel count the caller.** `CancelChannel`, `WakeChannel`, `OpenThread`,
   `RetryMessage`, `AnswerQuestion` decided as reading by the principal or the caller. Changed: an
   agent taking part in a channel its owner may not read cancels, wakes, opens threads, retries and
   answers there; held by the security suite.
3. **The nine acts are verbs**, and reclassifying a channel `RECLASSIFY`. No decision changes:
   `APPROVE` granted to the principal alone admits nothing the system owns, and no agent is the
   system's (`Agent::validate`). Changed: the log's labels, and the REST codes of the refusals by
   the kind - `agent_forbidden` for what an agent saw.
4. **One action for what someone wrote** (`Authored`). Changed: a note is reclassified by the
   channel's owner too, as a message is; held by a test.

Each step names the documents it changes: SECURITY (*The security model*, *The ownership policy*),
PERMISSION-CHECKS, PLUGINS, MEMORY, REST-SERVER (*Errors*).

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T9.2,
  T9.3), with the maintainer's answer to its question 12.
- **2026-12-06** — Plan decided with the maintainer (*Plan*): what a verb requires is its
  `Entitlement`, `Granted { grant, to: Grantee }` or `Ownership`; the verbs are named plainly; the
  refusals named by the kind, the web UI following; `Authored` names what was written (`what`);
  the five acts in a channel count the caller in a step of their own, before they become verbs.
- **2026-12-06** — Step 1 done: what a custom verb requires is its `Entitlement` - `Granted
  { grant, to: Grantee }` or `Ownership` -, and `Grantee` says who counts: the principal or the
  caller (`JOIN`, `WRITE`, the skills' `USE`) or the principal's own right alone (the secrets'
  `USE`, which was `Requirement::Explicit`). No change of behaviour.
- **2026-12-06** — Step 2 done: `CancelChannel`, `WakeChannel`, `OpenThread`, `RetryMessage` and
  `AnswerQuestion` are decided as reading the channel by the principal or the caller. Changed: an
  agent taking part in a channel its owner may not read cancels, wakes, opens threads, asks for
  another answer and answers questions there - and so starts a sub-agent there, whose thread it
  opens; held by the security suite (cancelling and waking), the sub-agents' tests (starting one)
  and the policy's tests (all five). SECURITY.md, CHANNELS.md and the doc of `OwnershipPolicy` say
  what an agent does as itself, no longer that it does everything but reading as its owner;
  PERMISSION-CHECKS.md has a row for joining.
- **2026-12-06** — Step 3 done: the nine acts are the kernel's verbs - `CANCEL`, `WAKE`,
  `OPEN_THREAD`, `RETRY`, `ANSWER` of a channel, `APPROVE`, `READ_CONTEXT`, `READ_COMPONENTS` of an
  agent, `STOP` of a session -, and reclassifying a channel is `RECLASSIFY`, the kernel's and the
  memory plugin's alike (`caelumora-memory/src/access.rs` goes); `Reclassified::Channel` goes, as do
  the five named questions of these acts in `AccessQuestions`. No decision changes. Changed: the
  log's labels - `OpenThreadChannel`, `RetryChannel`, `AnswerChannel`, `ApproveAgent`,
  `ReadContextAgent`, `ReadComponentsAgent`, `ReclassifyChannel` - and the REST codes of the
  refusals, named by the kind: `agent_forbidden` for `context_forbidden`, which the web UI's
  context, history and private notes panels read, and `channel_forbidden` for `cancel_forbidden`,
  `thread_forbidden` and `classification_forbidden`, which no client reads. `ChannelLoop::require`
  takes the verb, and `OwnershipPolicy::answers_for` - the owners' commands of an agent - asks what
  `APPROVE` admits, so that who answers for an agent is decided in one place.
- **2026-12-06** — Step 4 done: what someone wrote is asked as one action, `ActionType::Authored
  { what, verb, author, holder }`, decided "the author is the caller, or for a reclassification the
  holder's owner"; `ModifyMessage`, `RevokeMessage`, `Reclassify` and `Reclassified` go, and the
  notes plugin asks `Authored { what: "note", … }`. Changed: a note is reclassified by the
  channel's owner too, as a message is, held by the policy's test - in the policy alone, since only
  the author's turn reclassifies a note -, and the log's labels - `UpdateMessage`,
  `DeleteMessage`, `ReclassifyMessage`, `ReclassifyNote`; the refusal of a reclassification is
  named by what was written, `message` or `note`, no longer `classification`. `EntityKind::title`
  goes: `ActionType::describe` writes a kind's name and what was written by one function of its
  own.
- **2026-12-06** — Done. Left open: whether the rule of step 2 holds for the commands and
  `ReadAgentTools` too, recorded in
  [646](646-a-persons-invocation-of-an-agents-operation-is-a-command-turn.md); what step 3
  changes for [672](672-reclassifying-asks-a-verb-of-its-own-for-some-kinds-only.md), recorded
  there.
- **2026-12-16** — Noted in [645](645-tools-and-commands-are-described-twice.md), step 4: the
  rule decided here holds for the session's commands, which an agent invokes as the caller now;
  reading an agent's tools (`ReadAgentTools`) is still decided by the principal alone.
