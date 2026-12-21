# 673 — The REST routes act on running loops

**Status:** open
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** A REST route reaches a channel by opening its session and holding its running loops (`ensure_session`, `open_channel`), and then changes what the channel is at its controller, acts through the loop and reaches the session's workspace through it, so that the server, which is to map HTTP to the kernel only, starts sessions to change them, passes by the procedures and their holds, and is handed what no permission was asked for.

## The problem

- `caelumora-rest-server/src/routes/mod.rs` (`ensure_session`, `open_channel`): the one way a
  handler reaches a channel opens its session - starting it where it does not run - and hands the
  handler the `SessionLoop` and the `ChannelLoop`. Some twenty routes take that way, most of them
  in `routes/channels.rs`.
- What a channel is - its language, its rules of approval, its description, whether it uses the
  session's workspace - is changed at the running channel's controller (`ChannelLoop::controller`,
  then `update_*`), not by a procedure: the session is started to change it, and nothing holds
  the channel for the change against the other processes. Issue
  [659](659-procedures-start-a-session-to-change-it.md) moved the attributes of a session to a
  procedure (`procedure::session::Update`) that starts nothing; a channel's are left.
- What a participant does - saying something, cancelling, interrupting a tool call, answering an
  approval, running a command - goes through the loop handed out, as any public method of it
  would.
- `kill_process` reaches the session's workspace through `SessionLoop::workspace()`, which hands
  out the shared `WorkspaceController` without the question that issue 659 (step 9l) puts to every
  other hand-out of it (`ControllerManager::workspace_controller`).

## Why it matters

The REST server is to map HTTP to the kernel (ARCHITECTURE.md): what it may change and read the
kernel offers it as operations and views, each asking what it must. Holding the running objects,
it can call whatever of them is public, and every such method is one more way past the procedures,
their holds and the views.

## Considerations

- What a channel is changed by a procedure within its session, as `procedure::session::Update`
  changes what a session is - the channel held, and a session that does not run not started.
- What a participant does in a running channel is an act of theirs in it, which needs it running;
  the route asks the kernel for it - a procedure, or an operation of the kernel that reaches the
  channel in the participant's name - rather than being handed the loop.
- `SessionLoop::workspace()` becomes the kernel's; a route reaches the workspace through the
  channel's view (`ChannelView::workspace`, `usable_in`), as it reads it.
- Related: issue [664](664-views-hand-out-running-loops.md), whose views hand the running loops to
  a plugin's writer.

## Done when

- No REST route holds a `SessionLoop` or a `ChannelLoop`: what it changes it changes by a
  procedure or an operation of the kernel, what it shows it reads through the views; a route
  starts no session but by opening it, and `SessionLoop::workspace` and `ChannelLoop::controller`
  are the kernel's.

## History

- **2026-12-04** — Opened from issue 659, step 9l, whose review found the workspace handed out by
  `SessionLoop::workspace()` to `kill_process`; the maintainer questioned that a route reaches a
  loop at all.
- **2026-12-18** — Step 6 of epic [692](692-epic-a-service-architecture.md) (section 7 of its
  design): the sessions service's client API replaces the running loops, for the REST server and the
  terminal alike; the frontends declare what they use, which measures what the API has to offer and
  is refused past it, and with it the person's actor goes into `caelumora-persons` and *Layers*
  changes the row of the frontends.
- **2026-12-19** — Its epic is [692](692-epic-a-service-architecture.md) now, of which it is step
  6, beside the issues of its other steps; it was 632's.
- **2026-12-21** — The maintainer decided, with the plan of issue
  [707](707-the-locks-into-a-service-of-their-own.md), that a frontend is handed one API per subject
  (`Sessions`, `Projects`, …, in the module `api` of the subject's crate): whether an act is an
  operation of the subject's service or a procedure across services is the implementation's. A
  subject whose acts cross services has its API provided by `caelumora-procedures`, which forwards
  what is the service's own and carries the rest out as procedures; one whose acts are its own
  provides it itself. The sessions service's client API of this issue is so the API `Sessions`, and
  `Procedures` is no interface for frontends (the design, section 7).
