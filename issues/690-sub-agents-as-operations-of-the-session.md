# 690 — Whether sub-agents become operations of the session, given by persons directly

**Status:** in progress
**Type:** feature
**Priority:** medium
**Area:** Sessions and channels
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The agent's tools `start_subagent`, `ask_subagent` and `end_subagent` only wrap work the kernel does through `SubAgentWriter`; with the session's operations one interface for persons and agents ([645](645-tools-and-commands-are-described-twice.md)), they could become operations of the session, which a person gives directly and an agent through `session_operations` - but that reverses [596](596-a-user-cannot-start-a-sub-agent-by-command.md)'s "no command of the channel", and asks where a person's thread hangs, how the turn guard of `ask` survives and where the list of personalities lives.

## The problem

Issue 645 made the session's operations one interface (`SessionOperationsReader`,
`SessionOperationsWriter`), which a person's line goes through and which an agent's model reaches
through the component `session_operations`. Its step 5 was to move the tools that only wrap the
kernel's work to operations of the kernel, so that no operation is written twice. The sub-agents
were to be first: their tools read the arguments and call `SubAgentWriter`
(`caelumora-subagents/src/component/tool.rs`), which the plugin binds to an agent's work and which
does the work in the kernel (`caelumora-subagents/src/writer.rs`).

Planning it showed questions that need a decision of their own, so the maintainer moved the subject
out of 645 on 2026-12-16.

## Why it matters

Today a person has an agent start a sub-agent (`/subagent @agent <personality> <brief>`, a person's
call of the agent's tool): the person borrows the operation from an agent, which 645 set out to end
for every operation. As an operation of the session, a sub-agent would be started by whoever gives
it, person or agent, by one implementation.

## Considerations

Found while planning, on the branch of 645 as it stood on 2026-12-16:

- **It reverses 596.** 596 decided on 2026-11-23: no command of the channel - a person asks an
  agent, which stays the giver. Its reasons: a sub-agent keeps its giver's context small, and a
  person has none; the answer would be seen twice; the closed circle keeps the person from asking
  again; the gain stands in for a view of threads. Since then `ask_subagent` exists and 595 is
  done; the first two reasons would be accepted for a person's own background job.
- **What already holds for a person as giver.** Nothing checks the giver's kind: a person is at
  depth 0, has a tree of their own bounded by `max_open`, passes the cleared-wider check (no limit),
  opens the thread and may close it, and is given the answer as `GivenToRead`. What a person's
  sub-agent answers no agent hears.
- **Where a person's thread hangs.** An agent's hangs at the message calling the tool; a person's
  line is no message. A proposal: the command records the person's call as their message, as
  `/workspace run` does, and the thread hangs at it - which moves `require_origin` from the
  building block `thread::open` to the frontends' procedure.
- **The turn guard of `ask`** (616: no ask in the turn that briefed): with the agent's tool gone,
  the operation would have to know the turn - `invoke` carrying the call (`InvokedIn { thread,
  call: Option<ModelCall { message, turn }> }`) and the command keeping the turn of the last brief,
  in memory or in the delegation's state.
- **The list of personalities** is a parameter of each personality's `subagents` component today
  (604 closed on that ground). An operation of the session is built once per session, so the list
  would become the session's (a parameter of the kernel's component), or be dropped.
- **Names.** Keeping `start subagent`, `ask subagent`, `end subagent` (and the alias `subagent`)
  keeps the tool names, places' rules on them and the texts measured for 616.
- **A person's word** (598): an agent's sub-agent is let go once the giver has read and ended a
  turn without a word; a person ends no turn, so theirs would stay until ended or until they leave.
- **Breaks:** personalities configuring `kind: subagents` (the terminal's `assistant.yaml` among
  them), variants of the sub-agents' texts; texts in the default variant only.

## Decided

With the maintainer on 2026-12-17:

- **A person gives sub-agents directly.** Starting, asking and ending a sub-agent become operations
  of the session, one implementation for whoever gives them: a person invokes them as commands, an
  agent's model through `session_operations`. The agent's tools and `SubAgentWriter` go. This
  reverses 596: a person who has a sub-agent work keeps their thread's context small, as an agent
  keeps its own; the answer is seen once, by the giver; the closed circle stays on purpose (below);
  the view of threads 596's gain stood in for exists since 595. Above all, a person no longer
  borrows the operation from an agent, which 645 ended for every operation.
- **The mechanics of delegation stay as they are.** The sub-agent's thread is a closed circle:
  nobody says anything in it, its giver neither - that sets a sub-agent apart from an agent taking
  part. What answers a brief is the last message of the turn that answers it (619), given back to
  the giver where the thread was opened (`GivenToRead`): of the agents, the giver alone hears it;
  every person sees it in the line, as today. Whether the others are to know it, the giver decides,
  by saying it themselves.
- **A person's sub-agent waits.** Once it answered, it waits for a further brief or for its end:
  the person decides whether the work is done, may pass the answer on, and either ends the
  sub-agent or gives it another brief, whose answer is again the last message of its turn.
- **A brief is a task, not a line of a conversation**, and the web UI shows it so: in the thread
  where it was given, the brief with its state and the answer as its result - with the actions to
  pass the result on, to give a further brief and to end the sub-agent -; in the sub-agent's
  thread, the work done for each brief, without a field to type into.
- **Queuing.** The kernel keeps the queue of briefs a delegation is, for every giver: an agent
  needs it - asking after it was told that the answer follows (591), or from a later turn before
  the answer came. The web UI offers a further brief only at a result, so that no brief waits
  there unseen: a brief waiting behind another is recorded in the delegation alone - only the
  first is announced (`ThreadDelegated`) -, and shown nowhere until it is given.
- **What was left to decide**, on 2026-12-17 as well:
  1. **Every brief is recorded where it was given, and anchors what comes of it.** A person's
     start and ask are recorded as their message carrying the call, as `/workspace run` records
     it (`UserActor::send_call`), not heard by the agents (`heard: false`), seen by every person;
     an agent's is its message carrying the call, as today. The sub-agent's thread hangs at the
     start's, and the web UI's task hangs at each. `require_origin` moves from `thread::open` to
     the procedure of the frontends.
  2. **An invocation carries where it was made** - the thread, the message that carries the call
     and, for a model's call, its turn -, so that the operation of the kernel knows what the
     agent's tool knew. The delegation keeps the turn of its last brief and refuses an ask from
     that turn (616); a person's ask has no turn and waits behind the brief. The queue of briefs
     stays.
  3. **A person's sub-agent stays** until the person ends it or leaves the thread it was opened
     at; `max_open` bounds how many are open.
  4. **The personalities a sub-agent may be of are the session's**: a parameter of the kernel's
     component, one list for everyone in the session, persons included, in place of each
     personality's list of its component `subagents`.
  5. **A sub-agent is named by its name or its thread**, by persons and models alike: its name
     (`curious-researcher`) is unique in its channel, since no name the channel had is given
     again; its thread is what the start answers.
  6. **A sub-agent is asked and ended only from the thread it was started in**, decided while its
     first step was reviewed: what it answers is given back there, and its giver runs one turn at a
     time there, so that keeping the turn of the last brief keeps the guard of 616 whole - a turn
     of the giver in another thread could brief it while the turn that started it waits.

## Steps

1. **The sub-agents as operations of the session**, their interface first: start, ask and end,
   their names and the alias kept, provided by the library of `caelumora-subagents`, an
   invocation carrying where it was made. Breaks personalities configuring `kind: subagents` (the
   terminal's `assistant.yaml` among them), which name the operations in `session_operations`
   instead, their lists of personalities becoming the session's. In three commits:
   1. a command knows the id of the message that carries its call, and records a person's call
      under it (`CommandContext::record_call`), which `/workspace run` uses - no change of
      behaviour;
   2. an invocation carries where it was made (`InvokedIn`: the thread and, for a model's call, its
      message and turn), and the delegation refuses a brief from the turn that gave its last
      (`Delegation::briefed_in`, 616), and one from another thread than it was opened at;
   3. the sub-agents as commands of a kernel component `subagents`, its parameter `personalities`
      required; the agent's component, its tools, `SubAgentWriter` and the library gone; the check
      that a person opens a thread at a message said there (`require_origin`) moved from
      `thread::Open` to the REST API's route.
2. **The web UI shows a brief as a task**, in the thread where it was given: the brief, its state,
   its result - or that it ended without one, was given up, or the sub-agent left - and the actions
   on it. Whether the REST API tells a brief from what is given back, or the web UI derives it, is
   settled with step 1's interface.
3. **The web UI shows the sub-agent's thread by its briefs**, without a field to type into.

## Done when

- The maintainer decided whether a person gives sub-agents directly; if so, the sub-agents are
  operations of the session, the agent's tools and `SubAgentWriter` are gone, and the documents
  say so; if not, the decision is recorded here and in 645.

## History

- **2026-12-16** — Opened from step 5 of [645](645-tools-and-commands-are-described-twice.md), with
  the maintainer, as an open question: the plan for moving the sub-agents to operations of the
  session raised the reversal of 596 and the questions above.
- **2026-12-17** — Decided with the maintainer, after comparing Claude Code, where a person never
  gives a sub-agent a brief directly - the main model writes it and is given the answer -: a person
  gives sub-agents directly, by the mechanics of delegation as they are. Considered and dropped:
  letting the giver talk in the sub-agent's thread, which would need the answer reported by an
  explicit act of the sub-agent instead of its turn's end, and letting every participant of the
  thread where it was opened hear the answer. Recorded under *Decided*, with the questions left to
  decide and the steps; type `question` became `feature`. The questions left were decided the same
  day: each brief recorded as a message where it was given, an invocation carrying where it was
  made, the list of personalities the session's, a sub-agent named by its name or its thread.
- **2026-12-17** — While the first step's second commit was reviewed, decided with the maintainer
  (point 6 of *Decided*): a sub-agent is asked and ended only from the thread it was started in.
  It closes a gap the guard of 616 left once it moved into the delegation, which keeps only the turn
  of the last brief: a turn of the giver in another thread could brief the sub-agent while the turn
  that started it waited for a person, and that turn, going on, could then brief it again. The
  delegation refuses a brief from elsewhere (`Opening::require_given_from`), ending it from
  elsewhere is the sub-agents' own rule. Renamed with it: `ModelCall` became `TurnCall`, and
  `InvokedIn::call` became `InvokedIn::turn_call`, since `ModelCall` is the agents' model call
  and `call` a `ToolCall` elsewhere.
