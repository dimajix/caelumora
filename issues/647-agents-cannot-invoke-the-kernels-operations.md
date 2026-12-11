# 647 — An agent cannot invoke the operations of the kernel that a person runs as channel commands

**Status:** rejected
**Type:** feature
**Priority:** low
**Area:** Tools and approvals
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** What a person does through the session's channel commands - make a channel, take someone in, let them go, run a command in the workspace - an agent cannot do, since channel commands are kernel code admitted from users alone and no tool offers them, so that agents cannot start or shape work on their own.

## The problem

Channel commands are thin text front-ends over the kernel's procedures, as the REST handlers are.
`CommandRequested` is admitted from users alone (`caelumora-kernel/src/channel/run.rs:1044-1046`),
and an agent's tools run on the library side, which cannot call kernel code. Epics and issues that
need agents acting on their own, [612](612-an-agent-cannot-keep-an-appointment.md),
[617](617-epic-a-company-that-works-on-its-own.md) and
[618](618-nothing-outside-a-channel-starts-an-agent-s-work.md), find no operation by which an agent
makes a session or a channel. Ownership is no obstacle: what an agent makes belongs to its owner
([641](641-who-may-own-what-is-made-is-decided-in-twelve-places.md)).

## Why it matters

Users and agents are meant to be interchangeable where no technical reason forbids it.

## Decided

With the maintainer on 2026-11-29 (answers 2 and 3 of the architecture review): an agent's call
of such an operation goes through the approval rules like any call; it acts with its owner's
rights; an operation whose effect lies in the channel is a public act, heard by the others with
its result.

## Considerations

- The kernel offers the session's channel commands to an agent as an operation set through one
  extension bound per work, as the workspace's writer is, so that the kernel keeps running them.
- A command's text reads the channel and session and has to be classified before it reaches a
  model: the result model of
  [646](646-a-persons-invocation-of-an-agents-operation-is-a-command-turn.md).
- Builds on [645](645-tools-and-commands-are-described-twice.md) and 646. Conflicts with issue
  [28](28-user-commands.md), as 646 does.

## Done when

- An agent can invoke the session's channel commands as calls, approved and published by the rules
  of calls; the security suite holds the approval of such a call.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T3.4).
- **2026-12-11** — Closed as an issue of its own at the maintainer's request: merged into
  [645](645-tools-and-commands-are-described-twice.md), as its step 3, with its problem,
  decisions and considerations; the work goes on there.
