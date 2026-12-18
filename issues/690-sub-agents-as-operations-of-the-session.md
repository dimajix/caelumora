# 690 — Whether sub-agents become operations of the session, given by persons directly

**Status:** done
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
  7. **A message declines the questions it names**, decided while step 4 and then step 5 were
     reviewed, in place of 165's decline by the writer's actor before the message: the writer's
     actor names the questions shown to them and open in its thread as it sends it, and the agent
     that asked declines those of them still open and put to the writer as it hears it - only a
     message the channel let in, said in their thread after they were put.

## Steps

1. **The sub-agents as operations of the session**, their interface first: start, ask and end,
   their names and the alias kept, provided by `caelumora-subagents`, a plugin whole, an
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
      that a person opens a thread at a message said there (`require_origin`) moved from the
      building block `thread::open` to the procedure frontends open threads by, `thread::Open`.
2. **The web UI shows a brief as a task**, in the thread where it was given: the brief, its state,
   its result - or that it ended without one, was given up, or the sub-agent left - and the actions
   on it. It builds on the presentation `subagent` of the three operations' calls, which the web UI
   shows as a sentence of their result since step 1. In two commits:
   1. what is given back names its brief and what came of it, so that the web UI need not derive
      it: a brief knows the message carrying the call that gave it (`Brief::calling_message`),
      `ChannelLoop::delegate` is given that place (`from: ThreadOrigin`), and the delegate gives
      back with `GivenToRead::back` (`GivenBack { calling_message, outcome }`, `Outcome`), which
      the door checks against the open brief and the REST API's history carries; `ask subagent`'s
      `text` becomes `brief`; a command that records its call answers by that call alone - its
      issuer is told nothing beside it. Stored channel states whose delegation holds a brief are
      to be deleted;
   2. the web UI's task, from the conversation it has, no state of its own: the result shown where
      it comes, as the task's result, headed by its brief and its state; for its giver the
      actions: passing the result on, which appends it to what they are writing, a further brief,
      by a dialog, offered at a result, and ending the sub-agent, offered also while it works;
      could not be asked (`not_asked`) a state of its own; the commands issued as lines, in the
      thread the task stands in.
3. **The web UI shows the sub-agent's thread by its briefs**, without a field to type into: each
   brief a heading over the work it led to, folded as a plan's steps are; where the brief stands
   is told only at its task, in the thread it was given from.
4. **The terminal tells, following a sub-agent's thread, that it is only read there**, whose circle
   is closed, as the web UI's pane offers no field. In five commits:
   1. a person's message is asked ahead whether they may say anything in its thread
      (`ChannelLoop::require_may_say`, as a person's call is, answering in `ChannelError`), so
      that one into a thread not open, or into a closed circle by one outside it, fails as it is
      sent - before it declines the questions waiting for them or wakes anyone; the REST API
      answers it `404 thread_not_found` or `409 closed_circle`, the terminal prints it as
      rejected;
   2. the terminal, following a thread whose circle is closed, tells that only those it was
      opened with speak there, and who gives its sub-agent a further brief; it offers its field
      all the same, for commands, and a line typed there is answered by the refusal of 1;
   3. two refactorings, no behaviour changed: one check that a thread is open in the channel
      (`ChannelLoop::require_thread_open`), in place of the cancel's and the wakeup's, the
      delegation's lookup and `require_may_say`'s own; and the channel's tests opening a thread
      aside by one fixture (`aside`);
   4. a person's command runs only in a thread open in the channel, asked ahead by their actor
      (`ChannelLoop::require_thread_open`), so that one in a thread closed or not the channel's
      fails as a message there does - `404 thread_not_found` - rather than as `command_failed`.
5. **A message declines the questions it names, as the agent that asked hears it**, not as the
   writer's actor sends it: the message names the questions shown to its writer and open in its
   thread, as their actor knew them (`Message::declines`) - not sensitive ones, and none where
   the writer may not answer questions (`AnswerChannel`, which the door asks of such a message
   too); the turn that waits for their answers peeks at it without taking it (`Pick::Peek`,
   `EventReceiver::recv_picked` in place of `recv_matching`, both giving what they did,
   `Picked`), declines those of them still open and put to the writer (`ToolStep::declined_by`,
   `spoken`) and goes on, and the message is heard as anything said where a turn waits. What the
   channel rejects reaches no agent and declines nothing; a message said before the questions
   were put, or in another thread, names none of them. A first version
   declined whatever its asked writer said in the thread; its review found that it declined
   questions with a message said before they were put - one waiting in the agent's inbox as its
   call asked them, one said while the call waited for its approval, one not heard yet as the
   agent ran again -, against 165's "written while the question is open": the message names what
   it declines instead. In commits: the in-memory receiver's fault of taking ahead what it took in
   order, fixed; the receiver's search by a pick; the channel tests' gated model and approval
   shared; the rule.
6. **A person's command is said in its thread, as a message is**: their actor asks ahead whether
   they may say something there (`ChannelLoop::require_may_say`) before the command is looked
   for, so that in a closed circle they are outside of it is answered `409 closed_circle`, as a
   message there, not `403 command_refused` (left open by step 4). A command that only reads, as
   `/help`, runs there no more either; the terminal's own commands still do, and its Esc and
   Ctrl-C end the turns as the web UI's stop does, an act on the channel rather than a command.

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
- **2026-12-17** — The third commit of the first step: the sub-agents are commands of the
  session's component `subagents`, its parameter `personalities` required, of the plugin
  `caelumora-subagents`, which is a plugin whole now; the agent's component with its tools,
  `SubAgentWriter` and the library are gone, and an agent's model reaches the operations through
  `session_operations`. A person's start and ask are recorded as their call, at which a start's
  thread hangs; the check that a person opens a thread at a message said there moved from the
  building block `thread::open` to the procedure `thread::Open`, which frontends open threads by,
  asked once the opener may open a thread there. A sub-agent is found by its name through the
  thread that owns it (`ChannelLoop::owning_thread`). The component's parameter
  `requires_approval` went with the tool, as nothing configured it; the test that a start failing
  after its agent was made leaves no agent is held by the one of an external sub-agent refused as
  its thread takes it in. Breaks: personalities configuring `kind: subagents` - the terminal's
  `assistant.yaml` written on a first start before -, which name the operations in
  `session_operations` instead, their list of personalities moved to the session's template.
- **2026-12-17** — Of the third commit: the check that a person opens a thread at a message said
  there went to the procedure `thread::Open` rather than to the REST API's route, as planned,
  since the REST server only maps HTTP to the kernel and decides nothing of its own; it is asked
  there once the opener reached the channel and may open a thread in it, so that a refusal keeps
  its order.
- **2026-12-17** — Decided with the maintainer on the review of the third commit, and built in it:
  a person's call is recorded before what it does, as a model's turn records its calls - the
  message carrying it sent as the command begins, its result a message of its own once known
  (`CommandContext::record_call`, `CallRecord`), where nobody records it else, a named rule of the
  context's (`records_its_call`); a command dropped before its result leaves its call answered as
  interrupted. `/workspace run` records so too: its call appears as it starts, its output as it
  ends. The context builds the call's result; the call itself the command makes of its operation
  (`OperationDescription::call`), since `/workspace run` records a call of `run_command`, the
  workspace's tool, not of its own operation's name. Starting a sub-agent needs no approval, an
  exception COMMANDS.md states: it is bounded by the session's list of personalities and the
  limits. The three operations answer a person and a model alike with one JSON object and are
  presented `subagent`; the web UI and the terminal tell a person a sentence built of it, with the
  way to its thread, and so the reply of the command, found by its operation's presentation. The
  section *Sub-agents* moved from TOOLS.md to COMMANDS.md.
- **2026-12-17** — The third review of the third commit, with the maintainer: a person's call is
  recorded before what its command does, held so by two rules the kernel keeps anyway, not by a
  wait for admission. The door's rule whether a participant may say something in a thread is a
  named check (`ChannelLoop::require_may_say`), which `CommandContext::record_call` asks ahead, so
  that a command whose call the channel would not take - a person's `/subagent` in a sub-agent's
  closed thread - fails before it does anything; and the command goes on only once the person's
  actor forwarded the call into the channel's inbox (`UserActor::until_forwarded`), shown to them
  first as all they send, so that the channel, which takes what it is sent before the changes it
  is asked for, records the call before the thread the command opens. What the asking ahead cannot
  foresee leaves a thread hung at a message never recorded, which every reader of where a thread
  hangs tolerates. A call the channel took and the command then failed stays recorded with how it
  failed, as a model's refused call does. A dropped call is answered as interrupted by a task of
  its own; one result per call (`CallRecord::ended`), one mapping of a command's failure to a
  result (`CommandError::ended`), one type for what the operations on sub-agents tell
  (`SubAgentTold`). The crate's names are spelt `SubAgent` throughout (`SubAgentsPlugin`,
  `SubAgentsConfig`); the operations', the tools', the kind's, the configuration's and the
  catalogue's names stay.
- **2026-12-17** — Step 2 planned with the maintainer: the web UI cannot tell from what it receives
  which brief a given-back answers - briefs queue, a deferred answer comes back twice, the loaded
  history may not reach the start - nor what came of it but by reading the catalogue's words. So
  what is given back names its brief by the message carrying its call and says what came of it
  (`GivenBack`), as a field of `GivenToRead` rather than an event of its own, which would double
  every match on it; `ChannelLoop::delegate` takes where the brief is given (`ThreadOrigin`) rather
  than one more parameter. Also decided: `ask subagent`'s parameter `text` becomes `brief`, one
  name for one concept; the web UI issues the operations as lines, no second way through the REST
  API; a command that records its call answers by that call alone, `/workspace run` included, so
  that a person is not told twice. The result is shown where it comes, not moved up to its call,
  so that the conversation stays in order; ending is offered also while the sub-agent works;
  passing a result on appends it to a draft. Step 2 split in two commits accordingly.
- **2026-12-17** — Step 2.1 built: what a thread's delegate gives back names its brief and says
  what came of it (`GivenToRead::back`, `GivenBack { calling_message, outcome }`, `Outcome`), the
  brief keeping the message carrying the call that gave it (`Brief::calling_message`), which
  `ChannelLoop::delegate` is given (`from: ThreadOrigin`); the door admits a given-back only naming
  the open brief and telling what may be told of it then - that its answer follows only while it
  is deferred and its giver not told so, nothing else then (`Delegation::gives_back`,
  `Brief::may_tell`) -, a brief only telling of none, and the delegation follows what it tells
  (`Outcome::Deferred`); the REST API's history carries it. `ask subagent`'s `text` became
  `brief`. A command that records its call answers by that call alone, how it failed included
  (`CommandVisibility::Call`, `CallRecord::ended`): the issuer is answered nothing beside it, no
  error either - `/workspace run` and the operations on sub-agents. Stored data: a channel state
  whose delegation holds a brief no longer reads - a brief needs the message carrying its call, no
  compatibility kept -, and is to be deleted; one whose delegation holds no brief reads. A
  channel's history needs nothing deleted: what is given back reads without `back` from an earlier
  history, and nothing takes it for a brief - a brief is told by its sender and its thread
  (`Envelope::is_brief`), not by `back`, by the agents as by the door -, and nothing follows a
  delegation from the history again: the channel's state follows what is given as it is recorded.
  Such a given-back stays unpaired with its brief in the web UI.
- **2026-12-17** — A race suspected after step 2.1 - an answer given back before the delegate saw
  that it was deferred, refused by `Brief::may_tell` and lost - examined and found unreachable: the
  channel brings a delegate in step with each change an event makes of its delegation before it
  delivers that event, and the delegate carries what its brief waits for - the notice that the
  answer follows - before it takes in the next; so also after a restart. CHANNELS.md states the
  guarantee, and the test of 591 holds it, asserting what came of each given-back. No rule added.
- **2026-12-17** — Step 2.2: the web UI shows a brief as a task (`tasks.ts`), derived from the
  conversation alone - the call that gave it, what its delegate gave back naming it, its thread's
  closing -: at the call, the brief and where it stands; what is given back stands where it came,
  headed by its task, the last with what its giver may do (`GivenNotice`): pass the answer on into
  the field to write in, a further brief in a dialog (`BriefDialog`) once something came of the
  newest, and the end, also while at work and asked once more - each by its line, in the
  conversation where the brief was given, offered only where its operation is among the channel's
  commands. A brief queued behind one still under way waits. That a sub-agent's thread closed is
  read from its notice: the threads listed are not given to a reader of part of the channel. A brief
  given in a sub-agent's thread is no longer headed as given back; what was given back before step
  2.1 stays unpaired. Not checked in a browser.
- **2026-12-18** — Step 3, as decided with the maintainer on its review: the web UI groups a
  sub-agent's thread by its briefs (`briefGroups`), each brief heading the work it led to, folded
  as a plan's steps are, by one fold both share (`Fold`). The thread's pane shows no state of a
  brief and marks no message as its answer: which message of a turn answers a brief is the
  kernel's rule (619), which the web UI would have to repeat; where a brief stands is told at its
  task, in the thread it was given from, by the kernel's `GivenBack::outcome`. Weighed and not
  taken now: the kernel recording what came of each brief in the sub-agent's thread too, which
  would let its pane tell it. Step 4 added: the terminal, following a sub-agent's thread, offers
  no field to type into, as the web UI does not. Not checked in a browser.
- **2026-12-18** — Step 4.1. Weighing what a line typed in a sub-agent's thread should do showed
  a fault: a person's message declined every question waiting for them - in any thread - before
  the door refused it. So a person's message is asked ahead, as their call is
  (`ChannelLoop::require_may_say` in `UserActor::send_message`, which now answers in
  `ChannelError`): one into a thread not open, or into a closed circle, fails as it is sent and
  declines nothing. The REST API answers it `404 thread_not_found` or `409 closed_circle`; the
  terminal prints it as rejected rather than end on the error. The review showed what the asking
  ahead cannot foresee - the thread closed before the door, the door's refusal of a classification
  or of an attachment's claim -, which still declines the questions: step 5 added. Left open on
  the command path, where `record_call` asks the same ahead: a closed circle answers a person's
  command `403 command_refused` where a message gets `409 closed_circle`, and a thread closed or
  not the channel's `500 command_failed`. `record_call`'s reason is now the `ChannelError`'s
  text, naming the thread and the channel by their ids, and no longer telling a thread closed
  from one the channel does not have.
- **2026-12-18** — Step 4.2. The plan for the terminal changed: it keeps its field in a sub-agent's
  thread, since commands are typed in it, and tells instead, as the user follows the thread or
  comes back to its channel, that only those it was opened with speak there; a line typed there is
  answered by the kernel's refusal of 4.1, and the terminal does not check the circle itself.
- **2026-12-18** — Step 4.3: one check that a thread is open in the channel
  (`ChannelLoop::require_thread_open`), synchronous, in place of the cancel's and the wakeup's
  (`require_open`), the delegation's lookup and the half of `require_may_say` that asked it; the
  same `ChannelError::ThreadNotOpen` as before everywhere.
- **2026-12-18** — Step 4.4: a person's command in a thread closed or not the channel's failed as
  `500 command_failed`, since no `CommandError` says not found. Weighed with the maintainer: A,
  asking the thread ahead for every command of a person, as a message is asked; B, answering
  `InvalidArguments` (400) - but the thread is where a command is issued, no argument of it; C, a
  new `CommandError::NotFound` - a concept for one case; D, leaving the 500 and documenting it.
  Chosen A, a rule of its own that reuses the check of 4.3 and answers as a message does: a
  person's command runs only in a thread open in the channel, asked by their actor before the
  command is looked for, so that one there fails with `ChannelError::ThreadNotOpen`, `404
  thread_not_found`, having done nothing. `record_call`'s not-found half is left to the race
  between the two asks, still answered `Failed`. The closed-circle half - `403 command_refused`
  for a command, `409 closed_circle` for a message - stays open, as recorded above.
- **2026-12-18** — Step 5, decided with the maintainer on its review as option (b): a message
  declines the questions it names (`Message::declines`), those shown to its writer and open in its
  thread as their actor knew them (`OpenInquiries::shown_in`); the agent that asked declines those
  of them still open and put to the writer as it hears the message (`ToolStep::spoken`). A first
  version declined whatever an asked writer said in the thread, which the review found to decline
  questions with a message said before they were put - waiting unheard in the agent's inbox as its
  call asked them, said while the call awaited its approval, or not heard yet as the agent ran
  again -, against 165's "written while the question is open". This changes 165's decision: the
  writer's actor no longer declines every question put to them, in every thread, before the
  message (`OpenInquiries::decline_questions` is gone). An agent's inbox can now peek at an
  envelope without taking it (`Pick::Peek`), and both of its picking methods give what they did
  (`Picked`). The in-memory receiver's fault of taking ahead what it took in order was fixed on
  the way. The web UI's question card says where a message declines them. Step 6 added: a person's
  command in a closed circle answered as a message there is. Decided with the maintainer on the
  second review:
  1. A message never declines sensitive questions (`OpenInquiries::shown_in` leaves them out):
     only declining them by hand does - what is asked in confidence is not set aside by what is
     said in the open.
  2. Declining is answering: the door asks `AnswerChannel` of a message that names questions it
     declines, as of an answer, and the writer's actor names them only where they may answer,
     asked ahead by the same check (`ChannelLoop::may_answer_questions`) - otherwise a message
     would decline what its writer may not answer.
  3. One rule, no type of its own: `ToolStep::declined_by` - the questions of the step named, open
     and put to the writer -, which `spoken` declines exactly and the waiting turns ask
     (`Waiting`, holding the step each waits at, `Waiting::is_declined_by`), in place of a list of
     open questions the rule was spelled out again against.
  4. `Pick::Look` and `Picked::Looked` are named `Peek` and `Peeked`: a copy given without taking
     is peeked at, while what a pick inspects is looked at.
  Not checked in a browser or a terminal.
- **2026-12-18** — Step 6, as decided with the maintainer: a person's command is said in its
  thread, as a message is - `UserActor::execute_command` asks `ChannelLoop::require_may_say` in
  place of `require_thread_open`, so that one rule answers what a person says, by word or by
  command: `404 thread_not_found` for a thread closed or not the channel's, `409 closed_circle` for
  a closed circle they are outside of. Weighed and not taken: a variant of `CommandError` for the
  conflict - `caelumora-api` cannot carry the kernel's `ChannelError`, and it would still answer
  otherwise than a message -, and documenting the difference. The cost: no command of the channel
  runs from outside a closed circle in its thread any more - also one that only reads, as `/help`,
  `/participant list` or `/channel list`, and `/agent cancel` and `/agent wakeup` typed there; the
  terminal prints the refusal and, of `/help`, its own commands after it, which still work there.
  On its review, two more decisions. (a) The terminal's Esc and Ctrl-C no longer issue
  `/agent cancel` as a command: they end the turns as the web UI's stop does
  (`ChannelLoop::cancel`, through `Followed::cancel_turns`) - cancelling is an act on the
  channel, asking `CancelChannel`, not speech in the thread -, so that they still end a
  sub-agent's turn while its thread is followed, and are announced as no command, as the web UI's
  are not; what they tell is worded as `/agent cancel` words it (`ended_told`), and the name by
  which a frontend issued the command for its key is no longer exported. (b) The ask
  `CommandContext::record_call` made again before it sent the person's call is dropped: the pair
  is the actor's ask ahead and the door's ask again (*Ask ahead, ask again*); a third ask in
  between only narrowed the race the door answers anyway. All steps done. Not checked in a browser
  or a terminal.
