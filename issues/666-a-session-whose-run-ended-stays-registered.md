# 666 — A session whose run ended with a panicking channel stays registered as running, and what waits for one of its channels waits for ever

**Status:** open
**Type:** bug
**Priority:** medium
**Area:** Sessions and channels
**Summary:** A channel that panics ends `SessionLoop::run` with every channel, but the session stays registered as running until it is stopped: none of its channels runs any more, a channel created in it never starts, and a procedure that waits for `run` of one of them - taking someone in, a founder's start, a thread opened - waits for ever, holding its locks.

## The problem

- `SessionLoop::run` (`caelumora-kernel/src/session/mod.rs`) returns an error once a channel's task
  panicked, which ends every channel with it. Its doc says so: "the session stays registered as
  running, its channels listed, none of them running, until it is stopped". The task
  `SessionManager::start` spawns logs the error and holds the loop (`future::pending`), so that the
  register finds the session running.
- Nothing reads the session's `start_rx` any more: a channel created in it
  (`procedure::channel::Create`, `SessionLoop::add_channel`) is listed but never started, and its
  requests are never answered.
- The procedures wait for `run` without a bound: who is added waits for their actor's start
  (`procedure::participant::take_into_channel`), and since issue 659, step 3, a founder's start and
  a thread's opening too (`procedure::thread::open`). Such a procedure never ends, and holds the
  session, the participant and the channel meanwhile - every later procedure on them is deferred
  behind it. Letting someone go waits at most `LEAVE_GRACE` (`ChannelLoop::left`).

## Why it matters

A panic is a bug, but one panicking channel leaves the whole session in a state nobody notices:
listed and found as running, it neither runs its channels nor refuses what is asked of it, and the
procedures that reach it hang instead of failing. Only stopping the session, or ending the process,
clears it.

## Considerations

- **The session ends with its run.** Once `run` ended with an error, the session is taken out of
  the register and stopped as `Stop` stops it - its hold let go -, so that the next request opens it
  anew; what waits for one of its channels is answered with nothing (`Answer::carried_out` is
  `false`), as for a channel that stopped. Needs a way for the task to stop its own session without
  a procedure under way deadlocking against it (`stop_running` from the task, or a procedure the
  task asks for).
- **Bounded waits.** Each wait for `run` gets a bound, as `left` has `LEAVE_GRACE`. Treats the
  symptom: the session stays dead, and a slow start under load would fail spuriously.
- **A channel whose task panicked is restarted alone.** The other channels keep running; the
  panicked one is held as unavailable (`SessionLoop::hold_unavailable`) or built again. Narrower,
  but a panic leaves state of unknown consistency, which the issue 593 decision to end every channel
  was made against.

## Done when

- A session whose run ended is no longer found running, and what waits for one of its channels is
  answered; a test makes a channel panic and asserts both.

## History

- **2026-12-02** — Opened from the review of issue 659, step 3, which added the waits for a
  founder's start and a thread's opening beside the one for whoever is added.
