# Approvals and Questions

A call of a tool - made by an agent's model, or on a person's word as their command
([COMMANDS.md](COMMANDS.md#operations-of-an-agent)) - may wait for a person: for their approval
before it runs, or for their answers to questions its tool asks. Either way the agent's turn waits,
nothing blocks, and what it waits for is recorded with the turn. This document describes both. How
tool calls are run is in [TOOLS.md](TOOLS.md).

Both are one concept, an *inquiry* (`Inquiry`, issue 648): a call that waits for people, put to them
(`InquiryPut`) and answered by them (`InquiryAnswered`), under one id from the agent's request to
its end. What it waits for is its kind - `Inquiry::Approval` or `Inquiry::Questions`, each the call
as it is put to people (`Asked`) with what it asks beside it (`Approval`, `Questions`) -, and so who
decides it and ends it: an approval the channel's approver, by its strategy over who may approve -
by its decision (`InquiryDecided`), or, its agent no longer waiting (`InquiryWithdrawn`), by closing
it (`InquiryClosed`) -; questions the agent that asked, by the first answer that counts, closing
them as they are answered or declined (`InquiryClosed`). Only for an approval someone decides
between the agent and the people. The turn is the record of every inquiry
(`TurnState::pending_inquiries`). An inquiry names who caused its call (`Asked::initiator_id`), the
initiator of the turn that made it: where another than its agent did (`Asked::on_request_of`), both
frontends show on whose request the call was made, so that whoever approves sees on whose request
the agent acts.

## Approvals

Some tool calls need a person's approval before they run; the agent suspends its turn while it
waits, setting it aside, and answers in its other threads meanwhile (issue 602, see
[AGENT-TURN.md](AGENT-TURN.md)).

1.  **Interruption.** The agent registers the calls that require approval, runs those before the
    first that waits - in the order the model made them, so that none runs before an earlier one
    has ended (see [AGENT-TURN.md](AGENT-TURN.md#in-a-turn)) -, and moves to `WaitingForUser`. Its
    state, the waiting calls included, is stored.
2.  **Ask.** The agent puts its inquiry (`InquiryPut`), with the call as it was admitted - its
    arguments whole and what its tool says it does (`ToolCall::description`, see
    [TOOLS.md](TOOLS.md)). The moderator routes it to the channel's `ApproverActor` only, which
    passes it on to the users - to everybody, so that all see what the agent waits for; only who
    may approve is asked. An inquiry nobody taking part may approve is decided at once as
    `Unapprovable`, by nobody, and the model is told that nobody here can approve it, as for a
    call in a channel without an approver, which is never put, but refused as it is admitted (see
    [The policy of calls](#the-policy-of-calls)).
3.  **Answers.** A user approves or denies through their `UserActor` (`UserActor::answer`, as they
    answer questions), naming the inquiry alone (`InquiryAnswered`, issue 567), in the thread the
    inquiry was put in (issue 602), whose context it is of, which their actor keeps with the inquiry
    it was given (issue 603); the moderator routes the answer to the approver only, which holds the
    inquiry: it tells which agent asked, and whether the user may approve its calls. A rule of the
    user's may answer for them (see [Rules of a person](#rules-of-a-person)).
4.  **Decision.** The approver decides by its `ApprovalStrategy` (`Any`, `Majority`, `All`),
    counting only those who may approve, and decides again when users join or leave. A user who
    joins the channel - not a thread of it - is asked every approval still pending that they have
    not answered, they alone (`InquiryPut::to`, issue 603): the channel delivers their join to the
    approver as well, recording it before their actor runs, so that what the approver answers, which
    enters after it, reaches them. An approval nobody decides times out after ten minutes. The
    approver's decision is the only way a decision reaches an agent, and an approval is over only
    once the approver says so, not when one user answered (`InquiryDecided`). The approver speaks in
    its own name, answered for by the owner of its channel, with whoever began the call as
    initiator.
5.  **Resumption.** The agent runs the granted calls, and those that waited behind them, in order,
    and continues its turn.

A denial or a timeout finishes the call at once, with `denied` or `timed_out`.

### What is recorded of an approval

Who decided is recorded at the call, for the readers of its message (issue 419). Every answer says
whose it is: a person's answer their own part alone (`Answer::Approval::decision`) - who, named as
then, the rule of theirs that answered if one did, and when (`ApprovalDecision`) -, set by their
actor; the channel lets in no answer of a person that says anything else. The approver keeps each
part with the answer, and its decision says whose answers made it: every counted answer that agrees
with it - the first who approved under `Any`, the majority under `Majority`, all who approved under
`All` or the first who denied -, in the order they were given; none where it timed out or nobody may
approve (`Unapprovable`). The agent keeps that with the call from the decision on, whatever the call
waits for next, and takes it into the call's result as it ends (`ToolCallResult::decisions`): so the
tool message in the transcript and the channel's history says by whom the call was approved or
denied - whether it was, its status says. It is published with the call even where its result is
withheld, since every user was told the decision, and never given to the model. The chat shows it at
the call ("Approved by …", "Denied by …"). The act itself, for an audit across channels, is
[140](../issues/140-audit-log.md)'s. Approvals are no items of the history (issue 417): the history
records the inquiries, decisions and withdrawals only to deliver them again to an actor whose inbox
fell behind (issue 223), and no page shows them.

A turn that ends while it waits - cancelled, given up - withdraws its inquiries
(`InquiryWithdrawn`). The approver takes a withdrawal only from the agent that asked, forgets the
inquiry without deciding it, and closes it for the users (`InquiryClosed`), so that nobody is asked
any longer. A stopped agent withdraws nothing; the approver answers its pending asks as it leaves
(see [CHANNELS.md](CHANNELS.md)). It learns of a join and a leave from the channel alone, as it is
delivered what the channel records (`ParticipantJoined`, `ParticipantLeft`, issue 603): those into
or out of the channel, not of a single thread, decide again what is pending by who may approve now.
What its inbox misses it reads from the history, so nothing of it is lost.

The agent's turn is the record of what it waits for: the approver holds its inquiries only in memory
and starts empty after a restart. An agent that resumes a turn with calls still pending asks again,
with the same ids. The approver takes an unknown ask up as new; one it still holds it only
announces again, keeping the answers given so far. Answers given before a restart are lost: the
users are asked again.

Messages that arrive in the thread of the waiting turn are queued and processed in order once it
ends, so that its context stays consistent; those of the agent's other threads it takes in and
answers meanwhile (issue 602). Asks are not redacted by confidentiality: the approvers
see the arguments of the call they are asked to decide.

### What needs approval

What the model believes about who said what is no ground for a consequence: a participant can write
another's sender marker into their own message, and models believe it. A call runs under the agent's
permissions (`CallTool`), never under those of whom the model takes for the speaker, so a faked
marker gains the agent nothing it could not do anyway - but it can make the agent do it. What needs
approval follows from that:

*   **A tool that acts outside** needs it. `mcp_server` requires approval for every tool of its
    server unless configured otherwise: `false` for none, which fits a server that only reads, or
    `"unless_read_only"` for all but the tools the server marks read-only. A tool without that mark
    counts as one that changes something. The mark is the server's word: trusted only where the
    configuration says so, and relaxing nothing beyond that. Read-only does not mean that nothing
    leaves the system: the arguments of a search reach the server all the same. `openapi_server`
    does the same with its operations, `"unless_read_only"` trusting `GET` and `HEAD` to only read,
    as HTTP defines them; and as its operations are chosen one by one, each may say for itself
    whether it asks, `true` or `false`, over what the component says
    ([TOOLS.md](TOOLS.md#openapi-servers)).
*   **Changing the session** by its operations needs it (issue 645): an agent's call of
    `channel_create`, `delete`, `join`, `leave`, `rename`, `summary`, `briefing`, `participant_add`,
    `remove`, `agent_create` or `delete` - each declares it, which only a model's call reads; a
    person's own command of the session is the policy's alone. Reading the session - `channel_list`,
    `describe`, `participant_list`, `agent_list`, `agent_usage` - asks nobody
    ([COMMANDS.md](COMMANDS.md#the-sessions-operations-for-agents)). The approval is obtained on the
    agent's side, by its `ToolExecutor` as for every tool, before the operation is invoked: the
    kernel carries out what it is asked to (`SessionOperationsWriter::invoke`) and does not check
    that the call was approved - the agent side is trusted for its honesty (issue 516), and an
    external agent invokes no operation of the session.
*   **Releasing** a note, a private note or something remembered to a wider circle needs it.
*   **Writing into the workspace** an attachment heard needs it: `copy_attachment` is always asked,
    as a write there is. Showing an attachment again, reading one or attaching it to the answer
    stays in the conversation (issue 282).
*   **What stays in the conversation** needs none: reading within what the agent may read and its
    channel may take in, the tools without an effect, and ending the turn - an agent put to sleep on
    someone's word is woken with `/wakeup`. A plan is one of them: it says what the agent intends,
    and every step with an effect is approved on its own. Whoever wants to see plans before they run
    sets a rule of a place that asks for `create_plan`.
*   **Notes and memory** need none either, although what the agent writes there may rest on a faked
    word and from then on stands in the agent's name. That is accepted: an approval for every note
    would leave notes unused, a note is shown to every participant, and every entry records where it
    was made (see [MEMORY.md](MEMORY.md)).

Whoever approves decides on what the call does, not on the agent's account of why; what was said,
and by whom, the context panel shows.

### Rules of a place

Beside what a tool says of itself, the places an agent works in restrict its calls: the system
(`AppConfig::approvals`, see [CONFIGURATION.md](CONFIGURATION.md)), its session and its channel
(their `approval_rules`, set by whoever may change them). A rule (`ApprovalRule`) names the tool as
the model calls it, `*` for every tool, and optionally per argument how its value is compared
(`ArgumentMatcher`): a regular expression its whole value must match, for a bash command line the
words its commands begin with ([Rules on command lines](#rules-on-command-lines)), or the whole
value as it is, bounded in length; it may expire. It decides one of two things:

*   **`deny`** - the call never runs. It is answered `forbidden` before anyone is asked, and again
    if the rule was set while the call waited for its approval.
*   **`ask`** - a person decides this very call, whatever the tool says: the inquiry is *explicit*,
    and rules a person sets for themselves do not answer it.

A place cannot allow: there is nobody at a place who would stand for an approval. Of the rules of
all three places that apply to a call, the one that decides the strongest of it decides - `deny`
before `ask` (`ApprovalRule::decide`). The `ToolExecutor` reads them as they stand at every call;
the approver is not involved. Patterns are matched without backtracking and bounded in size; a rule
whose pattern cannot be matched restricts and never allows. A pattern is reliable for arguments
with a structure of their own, not for one that is a language, such as a shell command.

### The policy of calls

What the kernel decides of a call an agent's work makes is one policy (issue 645, `CallPolicy` in
the kernel): whether the access policy lets it be called (`CallTool`), what the rules of the places
decide of it, whether its invoker agreed, and else whether a person is asked - by a rule, its
invoker or its tool's own flag - and anyone could decide it; a call refused by the first two is
refused whoever agreed. Who invoked a call the call says (`ToolCall::invoker`): the agent's
model, or a person - which the kernel does not take the agent side's word for: a call said to be a
person's answers the request of theirs the channel's door admitted, of its operation and with the
arguments the operation's parameters read of their line (`ChannelLoop::take_invocation`), once, or
is forbidden; which request a work answers is the agent side's word. That is asked first, then
their agreement, their own question, before anything is asked of the agent on their word
(SECURITY.md, *The order*); then the access policy and the rules.

*   **A place's `deny`** holds for every invoker.
*   **A person who answers for the agent** - who may approve its calls, `ApproveAgent`, asked as
    the channel admits what they send - agrees by invoking, where the channel's approver decides by
    `Any`, and in a channel without an approver: the call runs without asking anyone, also where
    its tool or a rule of a place would ask, and its record names them as who approved it. Where it
    decides by `Majority` or `All` - also where they are the only one who may approve -, the call
    is put to it as any other person's is, and they answer it there as everyone does.
*   **Any other person's** invocation is put to whoever answers for the agent, as a call whose tool
    requires approval is - explicitly where a rule of a place asks: otherwise they would have the
    agent act with its owner's rights, asked of no one.
*   **The model's call** is decided by the rules of the places and its tool's own flag.
*   **Nobody to ask.** A call that would be put to a person - another person's invocation, a call
    a rule of a place asks for, the model's call whose tool requires approval - is refused at once
    in a channel without an approver (`CallPermit::Unapprovable`): nobody could decide it, and its
    agent's thread would wait for it for ever (issue 610). It ends `denied`, without anyone's
    decision, and the model is told that nobody here can approve it. A channel's approver is
    configured as the channel is made (issue 420), so whether it has one never changes while a
    call waits. The tool's flag is the agent side's word, as it is for a call it puts: telling
    the kernel that a call needs no approval gains it nothing it could not do by not asking.

### Rules of a person

A person can give their answer in advance: "for my part, `ls` is always fine". Such a rule has the
same shape as a rule of a place, but it allows or denies - asking is what happens without one - and
reaches everywhere, one session or one channel. The rules are the person's, kept in their
`UserProfile`, which nobody else reads.

A rule is evaluated not by the approver, which has no right to approve anything of its own, but by
the person's `UserActor` when an approval reaches it: if a rule of theirs applies, and they may
approve the agent's calls in the channel (asked first), the actor answers as their click would and
shows it to them. To the approver it is an answer of theirs like any other, marked with the rule for
the record. The `ApprovalStrategy` decides between people with opposite rules as between people who
clicked.

*   **Explicit asks** are answered by no rule.
*   **Another person's invocation** is answered by no rule either: a person's rules answer the
    model's calls and what they invoke themselves, never what someone else chose to invoke - else
    an `allow` of everything would hand anyone in the channel what the agent may read, the memory
    of its owner say, decided by nobody.
*   **Answers come at once.** Under `Any`, a person's `allow` decides before anyone read the
    ask: a rule weighs as much as the button.
*   **The brave mode** is a rule like any other: every tool, allowed in one session, for a while.
*   **A rule is derived from a call**: the approval card offers "and from now on", with the matcher
    the call's tool suggests - by default derived from its parameters (`ToolMatcher::proposed`):
    every argument exactly, a command line of one command by its first two words, as far as they
    do not expand. Exactly is an escaped pattern, which the person can widen, or for a value too
    long for one the value as it is. A rule that could not be kept is not offered, nor one for a
    person's invocation: the card is the same for every approver, and only the invoker's own rule
    could answer it - a rare case, not offered. The person answers the call first; the rule is
    added after. A rule names its tool as the model calls it (`ToolMatcher::tool`,
    `load_skill`), the name it compares, where the card names the call by its operation's words;
    the web UI and the terminal show it as such, quoted. The terminal offers the matcher as it is
    suggested, in the call's channel or its session, without an end and only to approve (issue
    [571](../issues/571-approvals-and-questions-in-the-terminal.md)): what more there is, the web
    UI offers.
*   Rules are changed through the user's controller, which stores them first, announces the profile
    and drops those expired. A rule is bound to no agent: whether the person may approve bounds it.

### Rules on command lines

An argument that is a bash command line - `command` of `run_command` - is compared by what it runs
rather than by a pattern: the rule names the words its commands begin with
(`{ "shell": ["git", "status"] }`), for a named tool. The model reads the line into its simple
commands (`approval/shell.rs`): split at `;`, `&&`, `||`, `|` and line breaks, each a list of
words with quoting and escapes removed. A word that expands - a glob, a `~` - equals no word named.

*   **A chain is judged by its parts.** A rule that allows applies if every command begins with its
    words, one that asks or denies if any does: a rule for `git` allows `git status && git diff`,
    one that denies `rm` denies `ls && rm x`. Of several arguments a rule names, each must match.
*   **What cannot be read is not judged.** A line is unjudgeable where bash would run other words
    than those written, or do more than run them: substitution and expansion (`$`, a backtick),
    redirection, a background job, subshells and groups, a leading assignment, a command beginning
    with a reserved word (`while`, `do`, `if`, ...) or with a word that expands, an unclosed quote,
    a line too long. No rule allows such a line; a rule that asks asks, and one that denies asks
    too, rather than refuse every line with a `$` in it. A person's rule that thus only asks
    answers nothing: the person decides.
*   **Not a boundary.** Words are compared as written. A program reached by another path
    (`/bin/rm`) or through another (`env rm`, `sh -c "rm"`, `find -exec rm`) is not seen: a rule
    that denies a program is a hint. A rule that allows is safe against all of them - the words
    must begin with what it names - but wider than it reads: programs take options after their
    operands, so one for `rm x` allows `rm x -rf /`. The boundary is where the command runs, the
    workspace's storage ([WORKSPACE.md](WORKSPACE.md)).
*   **A pattern stays a pattern.** Nothing but the rule says that an argument is a command line; a
    pattern on one is compared as text, and `ls.*` matches `ls; rm x`. What a tool declares of its
    parameters serves the rule it proposes, not the judging.

### Who may approve

Who may approve a call is the `AccessPolicy`'s to decide, and the approver enforces it as it counts
an answer (issues 312, 567): `ApproveAgent` carries the attributes of the agent that asked, as
the ask the approver holds names it, loaded, never taken from the answer. The ownership policy
grants it the agent's owner and whom the agent's access list lets read it, who are responsible for
it also in someone else's channel. No agent is the system's (issue
[477](../issues/477-only-the-system-acts-as-the-system.md)), nor nobody's (issue
[491](../issues/491-every-entity-has-an-owner.md)).

*   An answer enters the channel from its user, with their own part alone; the approver counts it
    only if the inquiry is one it holds and the user may approve the calls of the agent that asked,
    asked in the context the channel admits what they send in (`ChannelLoop::require_approver`).
    Any other answer it refuses and tells its sender (`EventRefused`, as an actor tells whom an
    event went to that it does not take): `Invalid` for an inquiry it does not hold - never asked,
    decided or withdrawn - or of an agent it cannot read, `Forbidden` for one who may not approve,
    and, behind the channel's rule that an answer enters it only from a user, for one who is no
    person. A decision - granted, denied, timed out, unapprovable - enters the channel only from
    an approver.
*   The strategies count only those taking part who may approve, now. An answer of someone who left
    or may no longer approve does not count, either way. With nobody left who may approve, the
    approval is `Unapprovable`, as one whose agent left before anyone decided.
*   The views offer it with `ParticipantView::may_approve`, which the web UI shows the buttons by.

### Checked before anyone is asked

Before a call is registered, the `ToolExecutor` decides how it is admitted (`ToolExecutor::admit`):
answered at once, put to a user, or run as it is. The actor only records what the executor decided.
What of it is the kernel's - its [policy of calls](#the-policy-of-calls), whether a user is asked
included - the executor asks of the kernel (`WorkRuntime::admit_tool_call`, issue 516), and decides
the rest itself.

*   **Policy.** A call the `AccessPolicy` does not permit is refused before any approval is
    requested, so users are not asked about calls that would be refused anyway. It is the one place
    the policy is asked about the call.
*   **Validity.** A call that cannot run - arguments its tool rejects, a tool that does not exist -
    is answered at once instead of being put up for approval.
*   **Nobody to ask.** A call that would be put to a user in a channel without an approver is
    denied at once (see [The policy of calls](#the-policy-of-calls)).

## Questions

A tool may ask a person before its call runs (`Tool::questions`), and the answers are handed to its
`execute`, with the call's arguments (`Invocation`). They are no messages, and the model learns of
them only what the tool puts into its result. The turn waits for them as for an approval. The
built-in `ask_user` is the simplest such tool: the model writes the questions and names whom to ask
by their handles, and the result is the answers. Its calls are presented as `questions`: frontends
show the questions and, once answered, the record of the answers, nothing raw.

1.  **Admission.** The executor asks the tool for the call's questions after `describe`, checks them
    (`Questions::check`) and puts them to the users of the channel: by handle, the agent's owner
    (`Addressee::Owner`), or whoever caused the call (`Addressee::Initiator`, the initiator of the
    turn - the customer a bank's agent serves, not the bank). A tool that asks for something
    sensitive names the owner or the initiator itself, never a handle the model chose. A handle that
    names no user of the channel, or an owner or initiator who does not take part as a user, makes
    the call invalid. A call that needs approval is approved first, then asks. Whoever approves sees
    the arguments, never the answers. Questions are put to users alone: they are answered by
    people, and an agent is asked by a mention or a delegation.
2.  **Ask.** The agent puts its inquiry (`InquiryPut`) under an id of its own - not the model's call
    id, which some backends repeat. The moderator sends it to the users of the channel - to those
    asked alone if the questions are sensitive - never to the approver or other agents. Only those
    asked answer.
3.  **Answers.** The user's actor refuses what cannot count - questions not open or not put to them,
    responses not as the questions ask - before anything is sent, and answers in the thread they
    were asked in (issue 602), whose context they are of; whether the user may answer in the channel
    at all (`AnswerChannel`) the channel decides as it admits the answer. Which questions are still
    the user's to answer - open, put to them, and not answered or declined by them yet - is the
    actor's to tell (`UserActor::inquiries_to_answer`): it marks those answered as the answer is
    sent, so that they are not offered again until they close or are put anew; with the approvals
    asked of the users, they are what waits for the user there (issue 594, see
    [CHANNELS.md](CHANNELS.md#what-waits-for-a-user)). An answer the channel rejects does not bring
    them back: it is rejected for a standing reason, the user's right to answer there, and asking
    again would only be rejected again (issue 580). A frontend in the kernel's process, as the
    terminal is, offers those to be answered, rather than keeping a list beside it; a client of the
    REST API learns them from the channel's snapshot and stream. The answer goes to the asking agent
    alone, which takes it only if its sender was asked and the questions are still open, and checks
    the responses again; who answered it takes from the envelope, never from what was said. The
    first answer that counts settles the call.
4.  **Declining.** A user may decline, and a message of theirs written while questions put to them
    are open declines them: it names the questions shown to them and open in its thread, as their
    actor knows them when they send it (`Message::declines`) - so that a message typed before they
    appeared and sent after declines them, which is accepted: what counts is when it is sent -,
    and the agent that asked declines those of them still open and put to them as it hears the
    message (`ToolStep::spoken`, issue 690). Declining is answering: the message names any only
    where its writer may answer questions in the channel (`AnswerChannel`), asked ahead by their
    actor and again by the channel as it admits the message. A message never declines sensitive
    questions (below). So a message said before the questions were put - waiting in the agent's
    inbox as its call asks them, or said while the call waited for its approval - declines none of
    them, nor does one said in another thread; and since an agent hears only what the channel let
    in, a message the channel rejects - the thread closed meanwhile, the classification the user
    chose, a claim of an attachment, the right to answer withdrawn between the asking ahead and the
    channel's door, which rejects the whole message (`Forbidden`) rather than let it in without
    what it names - declines nothing. The waiting turn peeks at the message
    without taking it (`Pick::Peek`): settled by it, the turn goes on, and the message is heard as
    anything said where a turn waits - as the turn goes on, where the agent hears during a turn
    (`HearsDuringTurn`), else after it. A message the user may say nothing of in its thread fails
    at once, asked ahead (issue 690). A declined call is answered `declined` without running; the
    user's actor offers the questions until the agent closes them (`InquiryClosed`).
5.  **Leaving.** One asked who leaves is no longer asked, and has neither answered nor declined -
    as their leave reaches the waiting turn: announced in its thread (issue 602). While others asked
    are left, the questions stay open for them; once nobody asked is left, they go unanswered: the
    call is answered as not executed, without running and without a record of answers - also a
    call still waiting for its approval, whose inquiry is withdrawn.
6.  **Closing.** Once questions are no longer open, the agent tells those they were shown to
    (`InquiryClosed`), and every frontend closes its form. A cancel or a stop ends the waiting as
    for an approval.

The turn is the record of what it waits for: a turn resumed after a restart asks again, with the
same ids. While a call waits to run, and while it runs, its answers are not stored: a call ready to
run when its turn is resumed is answered as not executed, so nothing is lost; one that was running
is answered as interrupted, without the record of its answers.

Once the call has finished, its result keeps the record of who answered or declined, and what. The
record goes with the result into the transcript and the history and is published as the result is,
but is never given to a model.

### Sensitive questions

A tool may ask for what the model must not see - a one-time code, an account to pay to - and marks
such questions `sensitive`. Then:

*   they are shown to those asked alone: the inquiry, its closing and the snapshot entry reach
    nobody else;
*   their answers are not stored and not logged: the result keeps no record of them, not even who
    declined, and a user's own actor does not echo them to their other frontends;
*   whom they are put to is the tool's to say, not the model's, so that the model cannot choose who
    is asked for a password;
*   the frontend masks the input and says that the answer goes to the tool alone - a mark the tool
    sets, which a model cannot set on the questions of `ask_user`;
*   the tool does not repeat the answers in its result - its own responsibility;
*   a transport that keeps envelopes must not keep them;
*   a message of whom they are put to never declines them (issue 690): only declining them by hand
    does, so that what is asked in confidence is not set aside by what is said in the open.
