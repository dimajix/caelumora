# 649 — Users and agents are treated differently in places where no technical reason asks for it

**Status:** open
**Type:** feature
**Priority:** medium
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** Only users may nudge, a mentioned agent is asked to respond while a mentioned user is not, a person opens threads only at the line while an agent opens them anywhere, and where users and agents rightly differ - questions, deletion - the reason stands nowhere at the check.

## The problem

Of about 60 places where the core tells users from agents, about 10 have no stated reason
(the architecture review, section 6, and
[actors-branch-sites.txt](../work/2026-11-29-architecture-review/actors-branch-sites.txt)):

- **Nudges** are admitted from users alone (`caelumora-kernel/src/channel/run.rs:1054-1059`). The
  technical part: a nudge counts no hop (`moderator/policy_moderator.rs:207-214`), so agents
  nudging each other would escape `max_agent_hops`.
- **A mentioned user is not asked to respond** (`policy_moderator.rs:524-531`); the frontends work
  out what concerns a user from the message (`Envelope::concerns`, `Message::addresses_a_user`).
  Decided so in issue [594](594-a-user-is-told-of-what-concerns-them-in-no-one-way.md), D2.
- **A person opens a thread only at the line** (`channel/threads.rs:294`); an agent opens one at
  any thread. Decided so in issue [557](557-a-conversation-cannot-go-on-two-ways-at-once.md) ("a
  person branches once"), to keep the frontends simple.
- **Questions by handle** are put to users alone (`channel/participants.rs:482`), and **a deleted
  user** is not followed in running channels as a deleted agent is - both with a reason that is
  written nowhere at the check.

## Why it matters

Users and agents are meant to be interchangeable unless a technical reason forbids it; a difference
without a stated reason is either a rule that should go or a reason that should be written down.

## Decided

With the maintainer on 2026-11-29 (answer 4 of the architecture review):

- (a) Agents may nudge; a nudge of an agent counts a hop.
- (b) Questions stay for users: they are answered by people, an agent is asked by a mention or a
  delegation; the reason is written at the check.
- (d) No follower of user deletions: a user acts only through a frontend, which a deleted record
  shuts out, while an agent acts on its own; the reason is written at `SessionFollower` and in
  CHANNELS.md.
- (e) A mentioned user is asked to respond as a mentioned agent is - an explicit signal of the
  server for the frontends instead of a predicate of their own. Reopens 594 D2.
- (f) The rule on threads moves into the frontends; the kernel lets persons and agents branch
  alike. Reopens 557 on that point.

## Considerations

- (e) changes the history's recipients for users and the frontends' detection of mentions; hops
  are still counted for messages of turns alone.

## Done when

- The rules above hold, with their tests; the reasons of (b) and (d) are written at their checks;
  CHANNELS.md describes asking and branching alike for users and agents.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T2 and
  section 6), with the maintainer's answer to its question 4.
