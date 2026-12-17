# 645 — Tools and commands are two models of one operation, each open to one kind of invoker

**Status:** done
**Type:** feature
**Priority:** medium
**Area:** Tools and approvals
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** An operation an actor may invoke is described by two parallel models and carried out by three mechanisms in an agent's turn, the same capability is written as a tool and as a command, a person makes an agent act with its owner's rights without anyone who answers for the agent agreeing, and an agent cannot invoke the kernel's operations at all, since a command's issuer is a user's actor and channel commands are admitted from users alone.

## The problem

This issue holds since 2026-12-11 what
[646](646-a-persons-invocation-of-an-agents-operation-is-a-command-turn.md) and
[647](647-agents-cannot-invoke-the-kernels-operations.md) held besides (see History); their
problems are taken over as they were written, 647's opened by its summary.

### Described twice

- Born the same day (issues [583](583-a-command-has-no-object-of-its-own.md),
  [584](584-a-tool-has-no-object-of-its-own.md)): `ToolDescription`/`CommandDescription`,
  `ToolParameters`/`CommandParameter` and `ParameterKind`, `ToolVisibility`/`CommandVisibility`,
  `ToolOutput`/`CommandOutput`, `ToolError`/`CommandError`/`ActivityError`,
  `ToolProviders`/`CommandSet`, `ToolExecutor`/`CommandExecutor`; and `ShowCommand`,
  `ExecuteCommand`, `ShowAgentCommand`, `ExecuteAgentCommand`, `CallTool`.
- One capability written twice: `/skill` and `load_skill`, `/skills` and `list_skills`,
  `/subagent` and `start_subagent`, `/compact` and the compaction activity, `/workspace run` and
  `run_command`.
- `CommandContext::issuer: &'a UserActor` (`caelumora-kernel/src/command/mod.rs:80`); the 23
  channel commands use of it the security context (~20), the id (3) and sending in its own name
  (2), all of which an agent's actor has. This typing, more than a decision, is what makes
  commands for agents impossible.

### Carried out three ways in an agent's turn (646)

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

### The kernel's operations closed to agents (647)

What a person does through the session's channel commands - make a channel, take someone in, let
them go, run a command in the workspace - an agent cannot do. Channel commands are thin text
front-ends over the kernel's procedures, as the REST handlers are. `CommandRequested` is admitted
from users alone (`caelumora-kernel/src/channel/run.rs:1044-1046`), and an agent's tools run on
the library side, which cannot call kernel code. Epics and issues that need agents acting on their
own, [612](612-an-agent-cannot-keep-an-appointment.md),
[617](617-epic-a-company-that-works-on-its-own.md) and
[618](618-nothing-outside-a-channel-starts-an-agent-s-work.md), find no operation by which an agent
makes a session or a channel. Ownership is no obstacle: what an agent makes belongs to its owner
([641](641-who-may-own-what-is-made-is-decided-in-twelve-places.md)).

## Why it matters

Every change of how an operation is described, refused or shown is made twice, and one concept is
carried out by three mechanisms. A participant who does not answer for an agent makes it act with
its owner's rights, asked of no one. And users and agents are meant to be interchangeable where no
technical reason forbids it: here they are not, by the issuer's type and by what is admitted from
whom.

## Decided

- **2026-11-29**, with the maintainer (answers 2 and 3 of the architecture review), recorded in 646
  and 647:
  - **Approval is needed where someone acts with the rights of one who did not agree.** An
    operation invoked by a person runs the way a model's call does - the operation's own flag and
    the rules of the places -, but the invocation counts as the invoker's agreement where they
    answer for the agent, and meets an `ask` rule of a place; another participant's invocation goes
    to the approver. A place's `deny` holds for every invocation. `owners_only` becomes "always
    needs approval". An operation of the kernel a person invokes for themselves needs the policy
    alone.
  - Whether a call is a public act is declared by the operation (with
    [652](652-a-person-is-told-by-the-chat-role.md)).
  - An agent's call of an operation of the kernel goes through the approval rules like any call;
    it acts with its owner's rights; an operation whose effect lies in the channel is a public act,
    heard by the others with its result.
- **2026-12-11**, with the maintainer: tools are invoked by agents, commands by persons, and both
  may act at every place - the platform, an agent, the workspace, the world outside -; so they get
  at least a common core. Whether they become one entry point to an effect altogether - one
  interface over the different mechanisms that carry operations out, so that every operation is
  interchangeable between users and agents - is what the considerations below examine.

## Considerations

### Where an operation runs

Proposed on 2026-12-11, not decided yet: the cut by hosts and the steps 2 and 3 as worded below.

- What decides how an operation is carried out is not where it has its effect, but who alone
  writes the state it changes - its host: the kernel (sessions, channels, participants: the
  procedures), an agent's actor (its transcript, its turn; also an external agent's), or a client
  (the terminal: which channel and thread it follows). The workspace and the world outside are no
  hosts: either host reaches them through an interface - `WorkspaceController::shell_in` serves
  `/workspace run` in the kernel, `run_command` in an agent's turn and the REST server alike.
- The form is that of 583 - `Command`, the description, with a trait per kind that carries it
  out -, extended: what is common is the description and the invocation; what differs by host is
  only how it is carried out, given its host's context. `Tool` and `AgentCommand` have one host
  and one context, `Turn`, and become one kind; the kernel's kind is the channel commands'; the
  client's is the terminal's. One context for every host would be a god object, and an external
  agent cannot run kernel code anyway.

### The invocation

- One chain for every invoker: described, found, admitted (one action that carries the invoker),
  approved (the rule above), brought to its host, carried out, its result classified and withheld,
  recorded. A model's call, a person's line, an activity when due and an appointment
  ([612](612-an-agent-cannot-keep-an-appointment.md)) are invocations; REST is a further surface
  of persons over the same procedures, not unified here.
- Interchangeable by default; bound to one invoker by its nature, and said so at the operation:
  the client's operations (an agent has no client); the model's own course - the turn's end
  (`stop`, `bye`, `silence`), `create_plan`, `sleep` - (a person ending an agent's turn is
  `/agent cancel`, another operation); a person's decisions - approvals and questions
  ([649](649-users-and-agents-differ-without-a-reason.md) (b)).
- Conflicts with issue [28](28-user-commands.md) ("Commands are for users, tools for agents.
  Letting the model invoke commands would re-open every question about approvals that tools
  already answer"), as 646 and 647 did; an invocation that goes through the approvals as every
  call does answers its concern. Recorded in 28's History as the step that changes it is decided
  ([632](632-epic-architecture-of-the-core.md)).

### One description

- One description of an operation: name, short forms, description, typed parameters (the
  `ToolParameters` tree with a kind hint and each parameter's order and keyword for the line
  form), policy flags. A generic parser turns a command line into the argument object; `/help`,
  completion and the model's tool list are written from the same data; one set finds by name and
  refuses collisions.
- Of the pairs above, not all are one concept. The parameters are. `ToolVisibility` redacts the
  record of a call - the call, its arguments, its result -, `CommandVisibility` says to whom an
  answer goes: both stay, as two properties. Output and error follow the operation (step 2): an
  error translated twice is so because the operation is written twice. The executors stay per
  host. Of the sets, the rule against collisions is one already (`ToolProviders::new` names it the
  commands' rule); finding differs - a tool by its exact name, asked of its provider at every call
  and offered by situation, a command by the beginning of a line in a set made once.
- Of the commands - the channel's, the agents', the terminal's - only two take more than one
  parameter, `/agent create <personality> [as <name>]` and `/subagent <personality> <brief>`; the
  generic parser earns its keep with step 2, where a person's line becomes the arguments of a
  call, and with step 4, where a model gives them as JSON. It conflicts with 28 ("handing the
  provider the raw remainder of the line ... is simpler and more general than a shared argument
  grammar") and keeps 583 ("where a command parses its arguments - finding whom they name - stays
  the command's") as long as it splits a line and resolves no names.
- Since the review: `Tool::execute` and `AgentCommand::execute` take `&Turn<'_>`, and `TurnChanges`
  is shared by `ToolOutput` and `AgentCommandOutput` already.

### The issuer

- `CommandContext::issuer` becomes the acting participant: its id, its security context, a sender
  in its own name. Its uses, counted on 2026-12-11: `security_context` 20, `id` 3, `send_call` 1,
  `request_response` 1. `send_call` sends a person's call; an agent calls in its turn - "a sender
  in its own name" exists for neither as it is. The change has its user in step 4, and is made
  there.

### A person's invocation of an agent's operation (646)

- One trait for operations in a turn; a person's request is a call in the request's context, whose
  initiator is the issuer, run by the `ToolExecutor` with the classification and withholding of its
  result; an activity is a trigger that invokes one of its component's operations. The command turn
  and its three events go.
- The invocation action carries the invoker; folding `ExecuteAgentCommand` into `CallTool` as it
  stands would lose the `owners_only` check, since `CallTool` is always yes.
- The approval rules are named as the policy of calls (T9.4 of the review).
- `/skill` gives a skill in the issuer's name, `load_skill` in the agent's; the one answers a
  person in words, the other the model with a value. The call knows who invoked it, and the result
  is told to each as it is read.
- The request shows who caused the call
  ([648](648-approvals-and-questions-are-implemented-twice.md)).
- Stored `CommandExecuted` entries of agent commands become calls (stored data may break).

### The kernel's operations for agents (647)

- The kernel offers the session's channel commands to an agent as an operation set through one
  extension bound per work, as the workspace's writer is, so that the kernel keeps running them.
- A command's text reads the channel and session and has to be classified before it reaches a
  model: the result model of step 2.

### To decide before step 1

1. **The result.** A model is given a value and its classification, a person a text: does an
   operation give one result that each surface tells, or both?
2. **The name.** Is the concept an `Operation`, and do "tool" and "command" stay the names of its
   two surfaces - how a model is offered it, how a person types it? `Procedure` is taken: the
   kernel's building blocks, on which its operations stand.
3. **One name per operation.** Is the name a model is offered derived from the command's
   (`channel create` → `channel_create`), the exact rule of the one standing for the rule of
   beginnings of the other?
4. **The description texts**, written today for a model or for a person: one for both, or two?
5. **Bound to one invoker:** does an operation declare who may invoke it, or does it follow from
   its host?

### To decide in step 2

An open question from [642](642-kernel-acts-are-variants-instead-of-verbs.md), step 2, recorded in
646 on 2026-12-06: does its rule - what a participant may do in the place it takes part in, it may
do as itself - hold for the commands open to every participant (`ShowCommand`, `ExecuteCommand`,
`ShowAgentCommand`, `ExecuteAgentCommand` but `owners_only`) and for reading an agent's tools
(`ReadAgentTools`)? They are decided by the principal alone (`OwnershipPolicy::check`); no agent
sends a command today, so nothing differs yet.

## Steps

1. **One description.** Tools and commands share one description model, its interface decided
   first (the questions above); the command line is parsed by the typed parameters; `/help`,
   completion and the model's tool list are written from it. Changes what the REST API gives the
   web UI of a command, and how `/agent create` splits its line.
2. **One operation in an agent's turn, invoked by a person too** (was 646). After
   [648](648-approvals-and-questions-are-implemented-twice.md), so that a request shows who caused
   the call.
3. **Operations without a host.** What needs neither an agent's turn nor the kernel is a
   `Function`, given by a component through `FunctionProvider`, which each host takes by one
   bridge of its own: an agent's model calls it as a tool, a person gives it as a command. The
   functions lie in `caelumora-functions`, which links neither the agents nor the kernel.
4. **The kernel's operations for agents** (was 647). Through one generic proxy on the agent side
   over an extension of the kernel, configured per personality by the operations it names; a call
   carries where it was made, its thread and its message; the issuer becomes the acting
   participant (`CommandContext` with the viewer it reads by and, for a person, their actor).
   After [652](652-a-person-is-told-by-the-chat-role.md), which says how a public act is heard.
5. **Each operation is bound to its invoker.** Where an agent's tool and a person's own route reach
   one effect of the kernel, they share its procedure and each is bound to its invoker - the tool is
   its model's (the workspace's, `read_notes`, `read_history`, the attachments', which name an
   attachment by the agent's transcript); a person invokes an agent's operation where it acts on
   what the agent alone keeps or knows (its memory, notes, skills, context; the sub-agents are
   [690](690-sub-agents-as-operations-of-the-session.md)'s), and where no route of their own reaches
   it yet: the tools that reach outside, until they become functions with a context,
   `publish_artifact`, and `create_skill` and `update_skill`, no twins of the REST server's skills.

## Done when

- Tools and commands share one description model and one set; the command line is parsed by the
  typed parameters.
- Tools, agent commands and activities are one kind of operation; a person's invocation is a call,
  admitted and approved by the rule above, its result classified and withheld as a tool's; the
  approval rules are named as a policy.
- An agent can invoke the session's channel commands as calls, approved and published by the rules
  of calls; no command names a user's actor as its issuer; the security suite holds the approval
  of such a call.
- An operation that needs no host is written once, a model's tool and a person's command alike.
- Where a tool and a person's own route reach one effect of the kernel, they share its procedure,
  and the tool is its model's alone: the workspace's, `read_notes`, `read_history`, the
  attachments'.
- COMMANDS.md, TOOLS.md and APPROVALS.md describe one model of operations.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T3.1,
  T3.2).
- **2026-12-11** — Merged with
  [646](646-a-persons-invocation-of-an-agents-operation-is-a-command-turn.md) (T3.3, T9.4) and
  [647](647-agents-cannot-invoke-the-kernels-operations.md) (T3.4) at the maintainer's request,
  after weighing the goal: the description alone removes none of the capabilities written twice,
  which go only as an operation is one; and the issuer has its user only where agents invoke the
  kernel's operations. Taken over: their problems, decisions and considerations, the question 646
  held for its step; 646 is step 2, 647 step 3. Decided with it that tools and commands may
  both act at every place, with at least a common core (Decided). The title, the summary and the
  type (`feature`, as 646 and 647 were) changed; the priority stays `medium`, 647's `low` with it.
  Its "no behaviour changes" no longer holds: step 1 changes what the web UI is given of a
  command.
- **2026-12-12** — Decided with the maintainer before step 1, as proposed: the cut by hosts
  (Considerations) holds. The line parser comes with step 1: the commands of every kind take the
  argument object a line gives (`execute(args: &Value, …)`), as a tool takes its call's, and read
  it as a tool does; a request names its command and keeps the raw line, which its host parses
  (changes 28, see there). The questions: (1) an operation gives one result - a value with its
  classification, as `ToolOutput` -, which each surface tells; a person is told it by the call's
  presentation (step 2). (2) The concept is an `Operation`; "tool" and "command" stay the names
  of its two surfaces. (3) An operation has one name, its words (`OperationName`, was
  `CommandName`); a model is offered them joined by `_`, so the built-in tools keep their names,
  and a discovered tool's remote name is normalised into words. (4) Two texts: a `summary` for a
  person, `instructions` for a model from the prompt catalogue, either optional. (5) Who may
  invoke an operation is declared at it, anyone by default; the field comes with step 2, its
  first reader. Step 1 is three commits: one type of parameters, the line parser, one
  description (`OperationDescription`, the trait `Operation`). The maintainer reviews the work as
  a whole before the merge; questions that arise meanwhile are decided by the recommendations
  and collected for that review.
- **2026-12-12** — Step 1, commit 1 done: one type of parameters. `Parameters`, in the new module
  `caelumora_domain::operation`, is what an operation takes in the order a line gives it, each
  `Parameter` with its name, whether it is required, its keyword, its kind (`ParameterKind`, moved
  there) and its value (`ToolParameters`, which keeps describing values alone); a tool's
  parameters and a command's are both `Parameters` - `CommandParameter`, `ToolParameters::none`
  and `ToolParameters::language_of` are gone. A model is offered them as one object
  (`Parameters::schema`), so what it is told does not change - but a name an MCP tool's schema
  lists as required without a property of its, now left out; a JSON Schema's object - an MCP
  tool's input - gives its properties in the order of their names (`Parameters::from_json_schema`),
  a schema of anything but an object none; an OpenAPI operation's arguments keep the order of its
  parameters, its body last. The web UI's `CommandParameter` is `Parameter`, which carries its
  `value`, and a tool's parameters are a list of them, which its list of an agent's tools shows
  unfolded in place of the schema a model is offered - writing the schema there would repeat
  `Parameters::schema` (WEB-UI.md: only rules of what is typed are mirrored). Stored data that
  breaks: the tool sets kept in agents' channel states (`offered_tools`), whose parameters were one
  object. For the review: `ToolParameters` now describes one value; renamed `ValueSchema` and moved
  to `operation` with `ArgumentLanguage` and the reading of a JSON Schema in commit 3, which ends
  `tool` and `operation` importing each other.
- **2026-12-12** — Step 1, commit 2 done: a command's line is read by its parameters. One rule
  for every command (`Parameters::read_line`): the parameters in their order, one a keyword
  introduces after the keyword, the one before it up to the keyword's last place as a word between
  two others - whitespace of any kind around it -, another followed by a parameter one word, the
  last the rest of the line; a value typed as its parameter takes it; one not given left out.
  Whoever runs a command reads its arguments so (`caelumora_api::command::read_arguments`, which
  replaces `check_arguments`) and refuses what does not fit (`LineError`); every kind's `execute`
  takes the argument object (`&Value`), which every command reads as a tool reads its call's
  (`caelumora_api::command::arguments`) - the terminal's too, which answer a `CommandResult` now
  for that alone, printed as a line refused; the methods of the terminal they call take a name not
  given as `None`. The terminal's `/help` reads what it is asked about by the parameters of the
  channel's (`HelpArguments`), so that no command splits its line. A request for an agent's command
  keeps its line, which the agent reads as it begins and as it carries it out. The two
  `arguments` - a tool's in `caelumora-agents`, a command's in `caelumora-api` - differ in their
  errors, in owned and borrowed values and in reading no arguments as none; step 2 makes them
  one, with the operation's error. `Name::strip_from`, which `/subagent` alone used, is gone.
  Behaviour that changes: `/subagent` takes its personality as its first word, no longer the
  longest listed personality its line begins with, so that a personality whose name holds a space
  is started by the tool alone, and of a line that begins with a listed personality that begins
  another's name - `researcher` before `researcher assistant` -, the first word's is started, the
  rest of the name read as the brief; its refusals read "name one of …", naming the personalities
  a line can give, and, without a brief, "it takes <personality> <brief>". `/agent create` keeps
  the last `as` as the separator. For the review: the parameters named with a space - `group or
  command` of `/help`, `new name` of `/channel rename` - are keys of the argument object as they
  are, read by a `serde(rename)`; whether they get names without spaces before step 3 offers the
  commands to a model is open; and whether a line may quote a word, so that `/subagent` names a
  personality of several words.
- **2026-12-12** — The schema of a value is a `ValueSchema` (was `ToolParameters`, which since
  the first commit of step 1 described one value alone, also of a command), in
  `caelumora_domain::operation` with the language a string is written in (`ArgumentLanguage`) and
  the reading of a JSON Schema (`operation/value.rs`); `tool` no longer holds them, and
  `operation` no longer imports `tool`. A rename: no behaviour changes, no stored data breaks - the
  serialized form is the same.
- **2026-12-12** — Renames towards one description, without behaviour changes: a command's name
  is an `OperationName` (was `CommandName`, `value::operation_name`), the trait every command
  implements is `Operation` (was `Command`), in a module of its own, `caelumora_api::operation`,
  while `caelumora_api::command` keeps what is the commands' alone - the facet, the set, reading
  a line, the error. The private `Operation` of `caelumora-tool-openapi`, an operation of an
  OpenAPI document, is `ApiOperation`. And the two parameters named with a space get names a model
  can be offered: `/help [topic]` (was `[group or command]`), `/channel rename <name>` (was
  `<new name>`), which `/help` and the completions now write so. No stored data breaks: a request
  keeps its raw line, and the names of the parameters are no part of what is stored.
- **2026-12-12** — Step 1 done: tools and commands share one description, `OperationDescription`
  (`caelumora_domain::operation`, was `ToolDescription` and `CommandDescription`), which every
  operation gives as an `Operation` - `Tool` is one now, its own `description` gone. It holds one
  name, its words (`OperationName`), which a model is offered joined by `_`
  (`OperationDescription::tool_name`); a tool named in code is read into words by its tool name
  (`OperationName::of_tool_name`), so that every built-in tool keeps the name its model is offered;
  a word begins too where the case changes (`createIssue` is `create issue`). One method tells
  whether a call names a tool (`OperationDescription::is_tool_named`).
  Two texts: a command's `summary` for a person (was its `description`), a tool's `instructions`
  for a model (was its `description`), each told the other surface where its own is missing
  (`told_a_person`, `told_a_model`); tools get summaries in step 2. A description is made from
  `OperationDescription::new(name)` with what differs. The REST API gives the web UI one
  `OperationDescription` for a command and a tool; the web UI shows a tool by its name's words, not
  by the name its model is offered and its calls show - left for the maintainer's review. The
  flags of a call (`ToolVisibility`, `ToolPresentation`, `Accesses`) stay in `tool`, as the record
  of a call holds them, so `operation` and `tool` import each other again - also left for the
  review. "Operation" is the concept in the documents: where they used the word otherwise -
  an act asked in someone's name, a method of a manager or a store -, they say so ("Acts that check
  themselves" in SECURITY.md). Behaviour that changes: a tool a remote side names - an MCP
  server's, an OpenAPI server's - is named by its component's id, read into one word, and its
  remote name read into words (`OperationName::of_remote_tool`), so that its model is offered
  `tracker_create_issue` where it was offered `tracker__createIssue`, and `tracker-api_get` for
  `get` of `tracker_api`, apart from `tracker`'s `api_get`; of two tools of one server read into
  one name the second is left out as it is discovered (`named_apart`), with one warning per
  discovery. One named as a built-in tool - a component `read` offering `file` - is not offered
  where the provider configured first has that name, as before. Stored data that breaks: the
  tool sets kept in agents' channel states (`offered_tools`, a tool's `description` is its
  `instructions` now, its name words); approval rules on a tool of an MCP or OpenAPI server
  (`ToolMatcher::tool`, which names it as the model was offered it), which no longer match; calls
  of such tools in histories and transcripts keep the old name.
- **2026-12-12** — Step 2 planned
  ([work/2026-12-12-645-step2-plan.md](../work/2026-12-12-645-step2-plan.md)) and, the maintainer
  being away, decided by its recommendations, to be reviewed with the whole work: `Tool` stays the
  name of the agent host's kind of operation, and takes `AgentCommand` and what an activity
  carries out; a call is given one `Invocation` (its arguments, answers and `Invoker`: the model,
  a person, the agent itself); `invokers` declared at the operation; the twins become one
  operation each (`load skill` with the short form `/skill`, …); a person's request begins a turn
  of its own holding one call, run by the `ToolExecutor` as a model's call is, recorded by the
  agent, its result classified and withheld; the command turn and the agents' command events go;
  `InvokeOperation` replaces `ShowAgentCommand` and `ExecuteAgentCommand`; the approval rules
  with the invoker's agreement become the policy of calls (`CallPolicy`), `owners_only` goes;
  external agents follow in a commit of their own. 642's open question (To decide in step 2):
  yes, invoking is decided by taking part in the channel, asked as the acting participant.
- **2026-12-12** — Step 2, commit 1, a refactoring: a call is given one `Invocation` - its
  arguments, the answers to its questions, who invoked it (`Invoker`: the model, a person, the
  agent itself; `caelumora_domain::operation`) -, `Tool::execute(&Invocation, &Turn)`, and the
  call keeps who invoked it (`ToolCall::invoker`, its model unless named, which every call still
  is). The two ways of reading arguments are one, `caelumora_api::operation::arguments(operation,
  args)`, which fails with an `ArgumentsError` naming the operation, told as a tool's
  (`ToolError::InvalidParameter`) or a command's (`CommandError::InvalidArguments`); the shared
  arguments of tools (`id_argument`, `classification_argument`, `text_argument`) take the tool's
  description as every reading does. No behaviour changes, no stored data breaks: the new field is
  left out where it is the model.
- **2026-12-12** — Step 2, commit 2: an activity carries out an operation of its component. The
  `ActivityProvider` says what it does, when it is due and which operation it invokes
  (`operation`, a `Tool` - held as the object, not named, so that nothing looks it up by name);
  the actor invokes it as the agent (`Invoker::Agent`), without arguments, past the tool executor
  (`activity::carry_out`), on the view of its turn with the branch it works on (`Turn::branch`,
  `Turn::on_branch`). Compaction's activity invokes its operation `compact`, which no model is
  offered and no person issues yet - `/compact` stays a command until the twins are merged.
  `ActivityProvider::carry_out`, `ActivityOutput` and `ActivityError` are gone: what an activity
  brings is a `ToolOutput`, its value the words it is told by; how it replaces the start of the
  branch is part of `TurnChanges` (`ToolOutput::replace`, also `AgentCommandOutput`'s), which
  `TurnUnderWay::take_changes` writes first, all or nothing - the one path every compaction
  takes, whoever invokes it. Changed beside: a compaction that fails gives the turn up with its
  operation's failure, told as a tool's ("tool execution failed: … could not compact its context:
  …"). The plan's `turn://transcript` access is left to the commit that makes `compact` a call.
  No stored data breaks.
- **2026-12-12** — What the review of step 2's first commit found, fixed without behaviour
  changes: the doc texts of `Invoker` and `ToolCall::invoker` say what holds, not until when; the
  module docs of `operation` name the invoker in their first sentence; `Invoker::is_model` is the
  crate's; the one reader reads no arguments at all as `Value::Object` of nothing; tests hold
  that a model's call is written without its invoker and read back as the model's, and that the
  reader passes over what a struct does not name. The argument object is `arguments` in the other
  methods of `Tool` (`questions`, `matcher`, `accesses`, `describe`) and in the readers tools
  share, where the reader is called by its module (`operation::arguments`). Left for the review
  of the whole work: a tool hands its description to the reader at every read (the plan's
  choice), and `/workspace run` records its call as the person's (`Invoker::Person`) only with
  the call turn (commit 5).
- **2026-12-12** — What the review of step 2's activity found, fixed without behaviour change: an
  activity is itself the operation it carries out (`ActivityProvider: Tool`, no second handle to
  the same object), and its failure is told by its reason (`ActivityFailed`) - a failed compaction
  gives the turn up as before, not as a tool's failure; the calls of a tool step are all taken over
  and recorded, the first failure given after them, so that a turn given up keeps the results of
  the calls that ran; when compaction is due is its component's (`CompactionComponent::is_due`);
  `TurnUnderWay::take_changes` is held by a test of its own, and the tests' `record_compacted`
  takes it. A failure to take over a call's changes is not reachable yet: a compaction while the
  calls of a step run trips the transcript's assertion, which commit 5 has to mind once `compact`
  is a call. Left for commit 5: whether `Turn::branch` stays an `Option` once `compact` is a
  person's call (the `turn://transcript` access decides).
- **2026-12-12** — Step 2, commit 3: who may invoke an operation is declared at it
  (`OperationDescription::invokers`, `Invokers`: anyone by default, the model alone, a person
  alone - an enum rather than the plan's pair of flags, so that an operation no one may invoke
  cannot be written). The model's alone: `stop`, `bye`, `silence`, `create_plan`, `sleep`,
  `ask_user`; a person's alone: compaction's `compact`, which the agent itself invokes as it is
  due. A model is offered only what it may invoke (`ToolProviders::tool_sets`), and the executor
  answers a call of a tool its invoker may not invoke as one of an unknown tool, as it is admitted
  and again when it runs (`ToolExecutor::tool_of`). Every built-in tool has a `summary`, written
  in code; a remote side's tool has none. The web UI's type carries `invokers`; it reads it
  nowhere yet. `/memory` and `/private-notes` become operations a person alone invokes with
  commit 5, where they become tools. Nothing a model is told changes; the digest of every tool set
  holding a built-in tool changes once, since each such tool's description now holds its summary
  (and some their invokers), and so do the records of what a model was offered (read as before:
  an older record's tools are anyone's).
- **2026-12-12** — Step 2, commit 4: one action invokes an agent's operation,
  `ActionType::InvokeOperation` - in place of `ShowAgentCommand` and `ExecuteAgentCommand`, which
  the ownership policy decided alike -, asked in the invoker's context as they are offered the
  operation and again at the channel's door, granted to whoever takes part in the channel, asked as
  the participant who invokes it (642's rule), or to whoever answers for the agent for an
  operation of its owners alone (`owners_only`, which stays until commit 5 removes the agent's
  commands). One that may not be invoked is unknown at the door too: `Forbidden` no longer comes of
  a request. The kernel's policy of calls is a type of its own, `CallPolicy`: `CallTool`, the
  rules of the places and the invoker's agreement, decided in `WorkRuntime::admit_tool_call` into
  a `CallPermit` - `Agreed` with the record of who approved for a person who answers for the agent
  (no inquiry, also where a rule asks), `Ask { explicit }` for any other person's call or where a
  rule asks, `Denied` for every invoker. A model's call is decided as before; no person's call is
  made yet (commit 5). No stored data breaks: no policy or rule names the actions.
- **2026-12-12** — What the review of step 2's commit 3 found, fixed: whether a call's tool is
  offered to its invoker is one check, made first as it is admitted and as it is run, before the
  kernel is asked anything (`ToolExecutor::offered`: a model's call by its turn's offer, any
  other's by the tool's `invokers`), so that a person's call of a tool for persons alone, which
  the model is not offered, is not refused as unknown; `tool_of` only finds the tool. The shared
  builders of the workspace's, the attachments', the sub-agents', the skills' and the notes' tools
  take an `OperationDescription`, as `described` does, instead of a name and a summary. The
  compaction operation and TOOLS.md say it is declared a person's for when `/compact` becomes it;
  TOOLS.md no longer lists the model's own tools by name. Two summaries reworded.
- **2026-12-12** — What the review of the call policy found, fixed: `InvokeOperation` is asked as
  642's acts are, of the principal or the participant who invokes itself (`granting_as_caller`);
  the `CallPolicy` owns the whole decision and asks in order - `CallTool`, the places' rules, and
  only then a person's agreement -, and is made once per piece of work, reading the rules as their
  controllers hold them; one question of who may approve, `ChannelLoop::may_approve`, which the
  approver, a person's rule and the policy ask alike; `Invoker::Person` names a user, so that no
  agent is taken for an agreeing person; a person's call reaches only a tool its channel may flow
  to, as a model's does. Decided by recommendation, for the end review: a person's invocation
  decides the call only where the channel's approver decides by `Any`; under `Majority` or `All`
  the call is put to the approver, where they answer as everyone does - the alternative, counting
  the invocation as their part of the inquiry, was not taken. Left to commit 5: the kernel checks
  a person's call against the request they were admitted with; until then, who invoked a call is
  the agent side's word (SECURITY.md).
- **2026-12-12** — Step 2, commit 5a: a person's request of an operation of the agent's tools is a
  call. An operation a person may invoke (`Invokers`) is one of the agent's commands
  (`ToolExecutor::for_persons`) - one a line could not tell from another is left out, and one the
  session's commands hide is no longer a reason to refuse the agent but left out of what the
  channel offers (`ChannelLoop::commands_held`). Its request begins a call turn
  (`AgentChannelState::begin_call_turn`, `Course::Call`): its first step makes the call of the
  person's line, marked as theirs (`Invoker::Person`), and admits it (`Step::Invoke`,
  `ToolExecutor::invoked`); the agent says the call, the step runs as a model's tool step does,
  and the turn ends with it. A sleeping agent carries it out asleep; what came before it in its
  thread waits with it while it waits for a person (`Batch::take`). The kernel checks a person's
  call against the request its door admitted of them, which the work answers
  (`ChannelLoop::take_invocation`, `CallPolicy`), once; a call said to be a person's that answers
  none is forbidden. `/workspace run` marks its call as the person's, a result keeps who invoked its
  call (`ToolCallResult::invoker`), and a model is given a call it did not make in words
  (`calls_in_words`, `kernel.calls_invoked` for what its own call turn carried out). The agent's
  commands of its components are carried out in command turns still, until commit 5b. Behaviour
  changes: every tool a person may invoke is listed and completed as a command of its agent and
  answered as a call; an agent whose command the session hides starts. No stored data breaks.
- **2026-12-12** — Step 2, commit 5b, first part: the twins are one operation each. `/skill` and
  `/skills` are the short forms of `load_skill` and `list_skills`, `/subagent` that of
  `start_subagent`, `/compact` the operation `compact` - now also a tool of its component, for
  persons alone -; the agent commands of `skills`, `subagents` and `compaction` are gone. A
  person's call is carried out as 5a made it: `load_skill` gives the skill in the name of who
  invoked it, `start_subagent` hangs the thread at the message carrying the call. A call that
  writes the agent's transcript (`TRANSCRIPT`, `turn://transcript`) is given the branch of its
  turn (`Step::RunCall` carries a copy of the state for it): `Turn::branch` stays an `Option`,
  given to such a call and to an activity alone. A call whose changes cannot be taken over - a
  replacement that does not apply - is recorded as failed, saying why, and its turn goes on
  (`take_over_calls`); the compaction's assertion admits a step of its one call. A provider whose
  every tool is another invoker's offers that invoker no set. Behaviour changes: a person's
  `/skill`, `/skills`, `/subagent`, `/compact` is a call, its result shown in the channel as the
  model's is (`/skills` was private); one who does not answer for the agent has it put to whoever
  does (was refused for `/subagent` and `/compact`); `/compact` with nothing to compact succeeds
  saying so (was refused); `/subagent` gives the agent no message of its own, the call stands for
  it. No stored data breaks: an agent command turn is never stored under way.
- **2026-12-12** — What the review of the call policy found. A call reaches the tool of the set it
  was offered in (`ToolExecutor::offered`, `ToolProviders::find` by set and name), looked up once
  and checked as that tool: a person's call checked as one provider's tool could reach another's
  of the same name, which a provider gained after the agent was built; a model's call likewise
  reached the provider configured first, not the one whose set it was offered in. A name stands
  for one tool, whoever invokes it: a tool of the name of one offered before is withheld before
  the invokers are told apart (`ToolProviders::tool_sets`, `for_persons`). What a person's call
  asks in their own name comes first (SECURITY.md, *The order*): whether it answers their request,
  then their agreement (`ApproveAgent`), then `CallTool` and the rules - so a person's call a rule
  denies asks their `ApproveAgent` too. The approver asks whom to count on its own, on the
  system's word (`ChannelLoop::may_approve` takes the initiator), and refuses an answer through
  `ChannelLoop::require_approver`. `CallPolicy::new` takes the participant alone. A command of the
  session is decided as an agent's operation is (`granting_as_caller`). Behaviour changes: a call
  of a tool gone since it was offered is answered as unknown before the kernel is asked; a
  person's line no longer names a tool whose name another provider's took. No stored data breaks.
- **2026-12-12** — What the review of 5a found. A call turn stands at `ExecutingTools` before
  its tool step, never at `Planning`; one whose first step was cut off - by a stop or a restart -
  before it brought the call is given up as it is found so (`Course::is_call_cut_off`), also
  asleep: before, it asked the model as it resumed and the person's call was lost. A call course
  adopts no plan. The rests of batches a command or a call ended are held each apart (`Batch`): a
  command taken while a rest waits with a call no longer drops the request and the retries before
  it. The door keeps a person's request with the arguments the operation's parameters read of
  their line, and a call is taken as the request's only with those arguments (`take_invocation`,
  now in `channel::invocations`); one entry per request, so a request admitted again as it is read
  back replaces the first; a line the parameters cannot read is kept as nothing. Entries of
  requests that become no call - an agent command still carried out in a command turn, a request
  of an external agent - are still kept until pushed out; they go with those paths (5b, 6). What a
  person ran in the workspace is marked as theirs in its result too (`send_call`). Whether a turn
  goes on asleep is one rule (`AgentChannelState::goes_on_in`); operations of sides that cannot
  see one another are told apart by one function (`told_apart`: an agent's tools, its commands
  and its tools, an agent's and the session's), `CommandSet::colliding` gone. Behaviour changes:
  a person's call cut off before it was made is given up, saying so; a person's call with other
  arguments than their line gives is forbidden. No stored data breaks: a call turn stored before
  its tool step reads as before and is given up.
- **2026-12-12** — What the review of the second fix of the call policy found, first part: a
  person's tool is looked up once. Which provider has a name is one rule
  (`ToolProviders::owners`): of the tools of one name, that of the provider configured first,
  whatever is offered where - so a tool another provider discovered later of the name of one the
  first has and does not offer in a situation (a workspace's tool that writes where it may only be
  read) is withheld there too, and by which `tool_sets` offers, `for_persons` lists and `find`
  finds a tool. A person's call turn is offered what the person may invoke there and keeps it as a
  model's turn keeps its tools (`StepEnd::Invoked`); `ToolExecutor::invoked` finds the operation
  in that offer and admits the very tool found in its set, and the call finds the tool of that set
  again as it runs, as a model's call does (`ToolExecutor::offered`, for every invoker alike).
  Before, the person's line was read by one lookup and the call admitted and run by another, which
  could reach another provider's tool of the name. Behaviour changes: a tool of a name its first
  provider has and does not offer is offered nowhere else, nor found; a person's call turn records
  what it was offered. No stored data breaks.
- **2026-12-12** — What the review of the second fix of the call policy found, second part. The
  call policy borrows the rules of the system from the participant's runtime
  (`ParticipantRuntime::approval_rules`) rather than walking through the kernel; its doc says a
  call the access policy or a rule refuses is refused whatever a person agreed.
  `ChannelLoop::context_of` is the channel's own; `require_approver` takes a person
  (`UserId`), and the approver refuses an answer to an approval of a sender who is no person
  (`Forbidden`). The ownership policy decides an agent's operation and a command of the session
  by one rule (`reads_as_caller`). The suite records the approver's own `ApproveAgent` questions
  of each user, on the system's word, as it counts whom to wait for. In a channel without an
  approver a person who answers for the agent agrees by invoking (`Channel::build`, APPROVALS);
  anyone else's call waits there, as a model's call that requires approval does (issue 610) - a
  test holds both. Behaviour change: an answer to an approval from a sender who is no person is
  refused. No stored data breaks.
- **2026-12-13** — What the review of the fix of 5a found. A person's call is a course of its own
  (`Course::Call { step }`, `CallStep::{Making, Tools, Made}`): it runs no loop, so that no model
  step can be taken for it (`Course::running_loop` is `None` for it), and a call still being made
  as its turn goes on is exactly one cut off (`is_call_cut_off`) - one collected is made. Where a
  turn stands is each step's own (`Loop`, `CallStep`, `ToolStep::standing`). Asleep, the agent
  takes up a person's call that goes on also where a model's turn that goes on stands in a thread
  before it (`take_up_waiting` asks `goes_on_in` first); before, that call waited until the agent
  was woken. A rest of a batch whose request to respond is in another thread than that of what
  follows it is no longer folded into it, which dropped one of the two requests: it is taken in
  next, apart (`Batch::take`). A cut-off call is logged as it is given up. A command of an agent
  that a session command hides is no longer warned of as the actor is built: `told_apart` is the
  one place, logging as it leaves an operation out. The replay of the history admits again only
  the requests asked of the agent it is read for. The suite holds that a person's call with other
  arguments than their line gives is forbidden; AGENT-STATES describes call turns (`T43` to
  `T45`). Behaviour changes: as above. Stored data that breaks: the state of an agent holding a
  person's call turn stored before its tool step (stored as `call_model`) no longer loads; one
  stored in its tool step loads as before.
- **2026-12-13** — What the review of step 2, commit 5b, first part, found. Corrections to that
  entry: `/skill` and `/subagent` answered their issuer privately too, not `/skills` alone; a
  `/skill` or `/skills` of someone who does not answer for the agent used to run unasked and is now
  put to whoever does; the digests of the tool sets of `skills` and `subagents` changed with the
  aliases and the personality's kind of parameter (the records stored stay readable). As a person
  is told again only the personalities a line can give (step 1, commit 2): `start_subagent` tells a
  person who names none of them those, a model all (`invocation.invoker`). A call whose changes
  cannot be taken over records nothing it read either, its failure made as every failed call's
  (`ToolExecutor::failed`, the classification the channel's). The person a skill is given in the
  name of is looked up by their id (`Situation::participant_name`), not as the work's initiator. A
  sub-agent's error is told by its kind directly (`ErrorClass` goes). The tests: a provider of a
  person's tools alone offers a model no set, `Accesses::writes`, the reason of a failed take-over,
  the waits for what a watch is shown share one helper (`shown_where`). The documents no longer
  describe `/skill`, `/compact` and `/subagent` as commands an agent carries out itself
  (PERMISSION-CHECKS, COMMANDS, AGENT-TURN, CHANNELS, ARCHITECTURE, AGENT-STATES), and TOOLS says
  what writing `turn://transcript` means. Behaviour changes: a person who names no personality the
  component lists is told only those a line can give. No stored data breaks.
- **2026-12-13** — What the review of "a person's tool is looked up once" and of the second fix of
  the call policy found. Who has which name is asked once every provider said what it offers
  (`ToolProviders::tool_sets`): asked before, a remote side's tools - discovered as they are first
  offered - were withheld on the turn they were discovered, every one with a warning of a clash
  there was none of; the warning now names both components. Who has a name does not depend on who
  invokes: a tool of another provider of a name whose tool only a person may invoke is not offered
  to a model either (a test holds both directions, and one tools discovered as they are offered).
  A provider that offers tools and none of them to an invoker offers it no set, also where its
  tools were withheld for their names. A call's tool is found by one lookup
  (`ToolExecutor::offering`), a model's and a person's alike; the machine takes a person's call as
  `invoked`. The approver's refusal of an answer of no person is a guard behind the channel's rule
  that an answer enters it only from a user - no behaviour changes by it, contrary to the entry
  before; a test holds it. AGENT-TURN and TOOLS say what a person's call turn is offered, and that
  a frame records what its turn was offered. Corrections to the entry of "a person's tool is
  looked up once": a person's call is checked as it runs against what its call turn was offered,
  as a model's call is, no longer against what the providers offer then; and a person's call turn
  stored on this branch before that commit has no offer - resumed, its call is answered as one of
  an unknown tool. Behaviour changes: as above. No stored data breaks.
- **2026-12-13** — What the review of "a person's call is a course of its own" and of the fix of
  5b, first part, found. What is held of batches a command or a person's call ended is taken in
  oldest first and before anything newer (`Batch::take`): a rest whose request is in another
  thread than what follows it is taken in alone and what follows held behind it - before, the
  newest went first, rests held apart were answered in reverse order and could wait as long as
  every move found a request of another thread. `told_apart` reports what it leaves out instead of
  logging it; the kernel warns once, as it builds an agent's actor, of a command of the agent that
  a command of the session hides, naming both - before, that was only a debug line at every
  listing. `Parameters::line_gives` says whether a line can give a value as a parameter, the rule
  of `read_line`, by which `start_subagent` tells a person the personalities they can name. The
  course's steps are visible only within the course, and `CallStep` has no default. `Course::adopt`
  keeps an arm for a person's call that is never reached - its course adopts no plan, and the
  match must name it. Tests: several rests of several threads answered oldest first, the
  personalities a model and a person are told, the name a skill is given in, a line's values. The
  remaining waits for an approval use the shared helpers. AGENT-STATES draws a person's call in
  its course and as it is taken up again. Corrections to the entry of "a person's call is a course
  of its own": that the replay admits only the requests asked of the agent it is read for changed
  no behaviour - the request of another agent was never admitted before either; and the state of
  an agent also no longer loads where it holds a call turn whose call step was collected but whose
  end was not yet carried out (stored as `call_model` too). Behaviour changes: as above. Stored data
  that breaks: none beyond what that entry and this correction name.
- **2026-12-13** — What the review of "the one lookup" found. A tool its provider offered and no
  longer has once every provider was asked is withheld silently: the warning of a clash names both
  components always, never an empty one. A person's line naming no words of an operation is
  answered at once as one of an unknown tool, never looked up as typed. A tool discovered after a
  start becomes an operation a person may invoke only once it was discovered - by a model's turn
  or the web UI's listing -, since what a person's line names is listed without discovering
  (`ToolProviders::for_persons`); TOOLS says so, and whether that listing should discover is left
  to the maintainer. Tests: a provider whose tools are all withheld for their names offers no set;
  a remote side configured first has the names it discovers from its first turn on. Correction to
  the entry before last: that who has a name does not depend on who invokes changed no behaviour -
  the code before withheld by the name whatever the invoker; what changed is that the warning is
  given for every invoker and names the owner, and that a provider whose offered tools are all
  withheld offers no set rather than an empty one (the first held by a test only). Behaviour
  changes: as above. No stored data breaks.
- **2026-12-13** — Step 2, commit 5b, second part: `/memory` and `/private-notes` are operations a
  person invokes (`Invokers::Person`), described once, of the tools of `agent_memory` and
  `private_notes`; their agent commands are gone, and with them `owners_only`, which nothing set
  any more. Who invokes a call sees it whole (plan Q4): a person's call and its result reach the
  person who invoked it - arguments and result -, though its visibility withholds them from
  everybody else (`Message::published_to_invoker`). Built as reasoning reaches whoever may read an
  agent's context: the channel gives that person their piece in place of the message as published
  (`Envelope::apart`), and a read of the history gives them the same by the person a kept item
  names (`KeptItem::invoked_by`, `HistoryField::InvokedBy`, `Recorded::as_seen_by`), the filter
  holding to `seen_by` in its test. Both operations are `HIDDEN`: their results reach whoever
  invoked them alone, nobody else, also not the agent's owner unless they invoked it. Behaviour
  changes: before, only whoever answers for the agent could use `/memory` and `/private-notes`;
  now whoever takes part in the channel may ask for them (`InvokeOperation`, as every agent's
  operation), and the call of one who does not answer for the agent is put to one who does
  (`CallPolicy`) - their agreement lets the invoker see the agent's memory or private notes, as
  approving a call lets its result reach the channel. Their answer is a call's result, recorded
  as the agent's message carrying the call, no longer a `CommandExecuted` to the issuer; a refusal
  of their arguments is a failed call, no longer a `CommandFailed`. A command of the session is
  decided by who reads the channel alone (`ShowCommand`, `ExecuteCommand`), as no command of the
  session was for owners alone. SECURITY, PERMISSION-CHECKS, CONFIDENTIALITY, CHANNELS, STORAGE,
  COMMANDS, MEMORY, COMPONENTS, TOOLS and ARCHITECTURE say so. Stored data: an item a database
  kept before carries no invoker, so a person's call recorded on this branch before this commit
  is given its invoker by a page of such a store as published - nothing of it where it is hidden;
  nothing fails to load. The web UI's
  type still names `owners_only`, which no longer comes; it goes with the frontends.
- **2026-12-13** — What the review of the batch order (b8d2ed9b) found, rebuilt test-first: the
  three patches of `Batch` before each fixed one trace and broke another rule. Its rules are now
  its doc, and every trace a review gave is a test of the whole sequence it hands out
  (`intake.rs`, `Trace`): a command is handed out at once, as the batch it ended is taken in, and
  what is held never carries one (issue 269); the oldest request held that may be answered is
  answered first, with every later one of its branch that may be - past one of another branch -,
  so that one turn answers a branch, for its last request (issue 567); what happened in the thread
  of a person's call that waits waits with it; nothing is lost or handed out twice while the agent
  runs, and nothing empty is held. `take` folds by one rule in place of the three cases before.
  `Parameters::line_gives` and `read_line` share how much of a line a parameter takes
  (`Parameters::takes`), and a line gives only a value its parameter takes, not empty; `told_apart`
  names what it leaves out by `LeftOut { name, hidden_by }`. Behaviour changes: a command taken in
  while an older rest is held is carried out at once, no longer after that rest's turn on a
  conversation that holds what followed it; a branch asked again while a batch of another branch
  is held is answered once, for its last request, no longer twice; no empty batch is held.
  Operations of an agent left out because a line could not tell them from its commands or
  from one another stay unlogged, as COMMANDS says; a warning as the agent's actor is built is to
  come once `AgentCommand` goes. Not fixed, for the maintainer: what is held lives as long as the
  machine - a run that ends, stopped or told to leave, while a rest is held during a turn or waits
  with a person's call ends without answering it, and where the agent stands in its history is
  past it (the `Batch` doc, AGENT-STATES and the machine say so now, no longer that nothing is
  lost). No stored data breaks.
- **2026-12-13** — What the security review of `/memory` and `/private-notes` (05209fbe) found:
  a person's rule answered another person's invocation. An `allow` of everything - the brave mode,
  or a rule derived from one `/memory` call - approved every later participant's `/memory` and
  `/private-notes` unseen, so the agent's memory and its owner's private notes went to anyone in
  the channel decided by nobody. Now a person's rules answer the model's calls and what they invoke
  themselves, never another's invocation (`UserActor::answer_by_rule`): such a call waits for a
  click, of every operation - `/skill`, `/compact`, `/subagent` as well. A test holds it for
  `/memory` and fails without it. APPROVALS (*Rules of a person*), MEMORY, CONFIDENTIALITY and the
  policy of calls say so. That a message the agent side says carries a person's call is given that
  person whole is the library's word, as the visibility that withholds it from everybody else is
  (SECURITY, PERMISSION-CHECKS): a library that would hand a call to someone could as well publish
  it to all, and a kernel check by the call's id would not survive a restart while the call waits.
  Behaviour change: a person's rule no longer answers another person's invocation. No stored data
  breaks.
- **2026-12-13** — The rest of what the review of `/memory` and `/private-notes` (05209fbe) found.
  Their results are classified as what they show and record it as the prompt part does - the join
  of the entries shown, from the channels they come from -, no longer as the call turn's label,
  which could be below an entry shown (`ToolOutput::of_knowledge`; the knowledge made by one
  function each, shared with the prompt part). What an event gives some readers apart is decided
  once, with whom it is for (`Envelope::apart` gives an `Apart`: the invoker, or whoever may read
  the sender's context), and the messages an event says are made apart by one mapping
  (`ActorEvent::said_apart`) for everybody, the invoker and the context readers alike: a person's
  piece now covers a message streaming as well, and never carries the owner's reasoning.
  `Recorded::is_invoked_by`; the invoker's forms of a message, an entry and an event are the
  domain's own (`pub(crate)`). `InvokeOperation` keeps the agent's attributes, as every action
  carries what it acts on, which a policy may decide by; the ownership policy decides by the
  channel. Tests: the invoker of a `/memory` or `/private-notes` result is its own, the owner who
  did not invoke it is given nothing of it live, a declined call shows nothing, an event is given
  apart to its invoker - also the answer of a turn that finished - without the owner's reasoning,
  and a person's name of no operation's words is answered as unknown. Stored data: since
  `owners_only` is no longer written, the digest of every tool set changed once with 05209fbe;
  records stay readable, nothing checks a digest as it loads. Behaviour changes: the results of
  `/memory` and `/private-notes` are classified as what they show.
- **2026-12-13** — What the review of the batch's rules (681a96fb) found. A batch is of one branch:
  `Intake::take_in` ends it at a request to answer again of another thread as it did at a request
  to respond, so that a retry of thread b is no longer accepted for a turn that answers thread a,
  which left b unanswered (before 645 already). What a batch asked is a type of its own
  (`ToAnswer`: the last request and the retries, of one branch), which `Batch` holds and hands
  out - what is held never carries a command by its type -, and it folds by one rule: the oldest
  that may be answered with everything else held of its branch (`answers_apart_from` is gone). A
  rest of retries alone is no longer folded into another branch's turn past what its own branch was
  asked before it. The agent's own leave of a thread comes with the batch (`TakenIn::left`), and
  `Batch` drops what was asked there - held as well, which was answered after the leave before.
  `Parameters::line_gives` refuses a value with whitespace around it, which a line cannot give.
  Tests: the trace harness asks to answer again too and shows what a whole answers; the retry of
  the 5a trace is back, and the traces of the review are tests - a retry answered with its branch
  and a retry of another branch ending the batch fail without the change; the retries of a branch
  answered in order, a rest of retries alone held and waiting, and what was asked in a thread left
  dropped where held hold the rest. The entry before said every trace a review gave is a test:
  those with retries were not. Behaviour changes: a retry of another thread ends a batch; a rest of
  retries alone is answered with its branch; what was asked in a thread the agent left is dropped
  also where held. No stored data breaks.
- **2026-12-13** — Step 2, commit 5b, third part: the agent's commands go. An agent's tools are the
  only operations a person invokes of it, so `AgentCommand`, `AgentCommandOutput`,
  `CommandProvider<dyn AgentCommand>` and the agent's `CommandSet` are gone, and with them the
  command turn (`TurnKind::Command`, `CommandRequest`, `begin_command_turn`), the step that carried
  a command out (`Step::Command`, `StepEnd::CommandDone`, `Doing::Command` of both machines,
  `TurnUnderWay::take_command_output`), the state `ActorState::CarryingOutCommand` and the event
  `CommandStarted`, which nobody sends any more. `CommandExecuted` of an agent's turn and
  `CommandFailed` stay as records of old: read back from a history and shown, sent by no actor - the
  door refuses them from anyone (`SentBy::Channel`). An agent's operations a person may invoke are
  those of its tools (`ToolProviders::for_persons`, now `ToldApart`); one a line could not tell
  from one before it is warned of once, as the agent is built, for the tools it has then. An
  external agent asks its components for no commands and hears no `CommandRequested`: a person's
  line naming an operation of it is answered as naming none of its commands - until commit 6 makes
  it carry a person's call out. The terminal shows a person's call on their word ("calls mark on
  alice's word"), and no longer a command begun or carried out by an agent but as records of old.
  Tests: the tests of commands carried out go with them - the machines', the doing's, the turn's,
  the domain's; the security suite's agent with `/mark` has it as a tool, and bob's request of it
  asks `InvokeOperation` as before - his `/mark` answered privately and run on his word were the
  command's, and a person's call holds both (the memory's and the notes' invoker tests, the suite's
  order of a person's call); the notes' operation that stages and fails is a tool alice invokes;
  an external agent refuses a person's line. Behaviour changes: an external agent carries out
  nothing a person asks of it (until commit 6); no agent tells `CommandStarted` or stands at
  `CarryingOutCommand`; an operation a line cannot tell from another of the agent's is warned of
  once at its build. Stored data: an agent's old `CommandExecuted` and `CommandFailed` entries stay
  readable; a command turn was never stored under way, so no stored state breaks.
- **2026-12-13** — Step 2, commit 5b, the web UI's part: it no longer knows `CommandStarted` nor
  the state `CarryingOutCommand` - with its orange dot and the notice of a command under way -, nor
  `owners_only` of an operation, and reads the usage of an agent again at a turn's end alone, which
  a person's `/compact` ends as well. A call carries who invoked it (`ToolCall.invoker`), and a
  person's call is shown on their word: its tool's name followed by "on alice's word", named as
  they take part in the channel. An agent's `CommandExecuted` and `CommandFailed` of old are still
  shown from the history, as notices. Checked: `tsc -b`, `eslint`, `vitest` (46 tests); not in a
  browser. No stored data breaks.
- **2026-12-13** — What the review of the rules on another's invocation and of `apart` found. What
  a call read is labelled by one rule (`Work::label_having_read`, shared by `record_knowledge` and
  `ToolOutput::of_knowledge`): what is not classified counts as the channel, as it is recorded -
  `/memory` and `/private-notes` no longer count an entry of no common compartment as nothing
  read. Whether a rule of a person may answer an approval is one predicate of the domain
  (`Asked::may_be_answered_by_a_rule_of`), which `UserActor::answer_by_rule` asks; and a person's
  invocation is offered no rule to derive (`Approval::suggested` is `None`), since no rule of
  whoever decides it would answer it - the terminal and the web UI offer none, as they offer none
  where none is suggested. `CallPolicy::invoked_by` is `takes_invocation`, named as what it does.
  CHANNELS says which exception an event is where it could be both - one carrying a person's call
  goes to them, and the readers of the context are given it as published; no event carries both,
  a person's call turn asking no model. SECURITY and the module docs of the call policy say that
  the kernel does not take the library's word for admitting a person's call, and does for whom it
  gives it whole. Tests: the label of what is read, the domain's predicate, a stranger's call
  offered no rule, `/memory`'s result classified as its entries above what its turn saw, a person's
  call as it streams given them whole without the owner's reasoning, and in the security suite: an
  allow of everything does not answer bob's `/mark`, and alice's own rule answers her `/mark` under
  `Majority` and `All`. Behaviour changes: a result made of what was read that is not classified is
  labelled as the channel; the approval of a person's invocation offers no rule (also to its
  invoker where it is put to them, under `Majority` or `All`); and, of the commit before, not named
  then: a person's call as it streams goes to them without the owner's reasoning, and no longer to
  the readers of the agent's context with it. No stored data breaks.
- **2026-12-13** — What the review of the batch of one branch found. What `take_in` takes in is a
  type of either kind (`TakenIn::Settled`, taken alone, or `TakenIn::Batch` of a `BatchTaken`), so
  that `Batch::take` takes a batch alone and no machine is handed a settling field it ignores; the
  external machine, of which nothing waits for a person, advances on one. A leave holds for the
  whole batch it is taken in with: what was asked in the thread after a join again in that batch
  is dropped too - rare, the join having to follow the leave as the agent reads it -, written in
  `Batch`'s rules and held by a test. AGENT-TURN says a request to answer again of another branch
  ends a batch as a request to respond does. Tests: a leave in a batch a command ends, a leave of a
  thread whose turn waits, a held rest dropped by a leave taken in through `take_in`, a join in the
  batch of the leave. Of the commit before, not named then: a request of another thread after the
  agent's own leave of a thread asked in the same batch ends that batch, where before it joined it:
  the batch answers nothing, the request is taken in next. No behaviour change beyond; no stored
  data breaks.
- **2026-12-13** — What the review of the agent's commands going found. A turn has its course
  always (`TurnState::course`, `TurnUnderWay::course` and their `_mut`, total now), so nothing asks
  whether it answers (`Doing::waiting`) and `register_calls` cannot fail; `TurnKind` keeps its one
  kind as the stored shape (`"kind": "answer"`), so stored turns read as before. A record of old -
  an agent's `CommandExecuted` of a turn or to one alone, and `CommandFailed` - is sent by nobody
  (`SentBy::Nobody`, admitted from no actor and, unlike the channel's own word, not echoed back to
  its sender), and the commit before named it `SentBy::Channel`; what a command of the session said
  to everyone (`CommandExecuted` of no turn, to no one alone) comes from a person (`SentBy::User`),
  where any actor could send one before - an agent, the approver or a delegate, to one person
  alone too. A call is shown "on alice's word" only where she is not its sender - not her own
  `/workspace run` - in the terminal and the web UI alike (`on_word_of`, `onWordOf`).
  `CommandSet::named` goes, of no use since commands are found by a line alone. Leftover names and
  doc comments of the command turn are reworded (the batch, the external machine, the recipients
  of an envelope, the participants' operations, the web UI's notices of old), CHANNELS no longer
  speaks of an external agent carrying out a command, and COMPONENTS lists its
  `ModelProfileProvider`. Of the commit before, not so: bob's `/mark` run on his word was held by
  no end-to-end test then - the order test builds his work by hand, the memory's and the notes'
  tests assert who invoked - and now the security suite holds it from his line on: alice approves,
  the call is made "alice as helper, asked by bob" (`CallTool`), its hidden result reaches him and
  is on his page alone, not on hers. Tests besides: who may send a command's record, an agent's
  turn-less `CommandExecuted` refused at the door, the word a call is shown on, and a stop breaking
  off nothing between a turn's steps - the half of a removed test that still holds. Behaviour
  changes: no actor but a person sends a `CommandExecuted`, and no actor at all a record of old; a
  person's own call is not shown on their word. No stored data breaks.
- **2026-12-13** — What the review of the rules on another's invocation and of the batch of one
  branch found. Why the approval of a person's invocation offers no rule is said as it is, in the
  executor, APPROVALS and here, correcting the entry before: the card is the same for every
  approver, and only the invoker's own rule could answer it, a rare case not offered.
  `answer_by_rule` names the domain's predicate instead of repeating it; `label_having_read` is the
  crate's own; WEB-UI says brave mode does not answer what a place's rule asks of a person either;
  SECURITY's paragraph on the library's word keeps its wrapping. The test named after a join in the
  batch of a leave held no join and is dropped, correcting the entry before: what holds that case
  is the batch's rule that a leave drops what was asked in its thread, held by the test of the
  agent's own leave. No behaviour change; no stored data breaks.
- **2026-12-13** — What the review of the agent's commands going found, and an external agent's
  refusal (decided as option c of commit 6). The door now holds that an agent is refused the
  record of a command of the session, the one shape whose rule changed - the entry before claimed
  it for the shape to one person alone only -, and a test of the channel's replay holds what
  `SentBy::Nobody` is for: a record of old is read back by whom it was for and not by its sender.
  Doc comments reworded: the turn's kind as the shape it is stored in, who a call is shown on the
  word of (terminal, web UI), when a move holds its storing back, and what comes of a command sent
  to agents; CHANNELS names nobody among the senders, AGENT-STATES drops "answering" of the turns a
  signal reaches; the web UI asks `isOwn` and the shared fixture. An external agent carries out no
  operation a person invokes: it has no turns of a call and no tools here, and cutting the call
  turn's steps out of the `AgentMachine` into a part both machines hold, to give it some, waits
  until an external personality needs a person's operation. A line that names an agent carrying
  out none the person may invoke - an external agent always - is refused saying so
  (`InvalidArguments`), where it was answered as an unknown command; a line that names no agent,
  or one that carries the command out, is answered as before. Behaviour change: that refusal. No
  stored data breaks.
- **2026-12-13** — Step 2 done. COMMANDS, TOOLS and APPROVALS describe one model of operations:
  a command is how a person invokes an operation, a tool how a model is offered one, each pointing
  to the others for what they hold - the description and the calls (TOOLS), the operations of an
  agent a person invokes (COMMANDS), the approval of a call whoever invoked it (APPROVALS) -; a
  tool is no longer "an operation a model invokes", the invoker of a call sees it whole whatever
  its visibility withholds, the session's `CommandSet` is no longer said to hold an agent's
  operations, and APPROVALS' rules on bash command lines are named so ("Rules on command lines"),
  apart from the commands a person types. Commit 6 of the plan, an external agent carrying out a
  person's call, was decided as option c: it carries out none - it has no turns of a call and no
  tools here -, and a line naming it is refused saying so; cutting the call turn's steps out of the
  `AgentMachine` into a part both machines hold waits until an external personality needs a
  person's operation. Step 3 waits for
  [652](652-a-person-is-told-by-the-chat-role.md), which is open. No behaviour change; no stored
  data breaks.
- **2026-12-13** — What the review of the end of step 2 found. A line is refused as naming an agent
  that carries out nothing for its issuer only where it could be an agent's operation: not where it
  is the session's - begun by one of its commands, found or hidden, or by one of its groups
  (`CommandExecutor::begins`) -, and whom it names is the word after the operation, as `addressed`
  reads it, the operation taken to be the words before the first handle as long as they may be an
  operation's name. Before, any later handle was taken, so that a mistyped or hidden session
  command naming such an agent (`/agent wakup @hermes`) was refused as the agent's, where it is
  unknown again now; the entry before said only lines naming no agent or one that carries the
  command out were answered as before. The agents a handle names in a thread are found by one
  method (`ChannelLoop::agents_named_in`). The test of the channel's replay now holds what
  `SentBy::Nobody` is for - the entry before claimed so of a record addressed to one person, which
  its sender is never given anyway -: a record to the channel is read back by every reader but its
  sender, and would be given to it as well as the channel's own word. Tests: an agent run here
  whose operations its issuer may not invoke is refused saying so, a group handle names no one
  agent. COMMANDS (an agent's operations group as their names do; a channel-wide answer is kept in
  the history; a line with `/` is a command of the system or of an agent; who reads `addressed`;
  the door asks `InvokeOperation`), TOOLS (only an agent's executor runs a call), PLUGINS,
  COMPONENTS, the crate docs of `caelumora-agents` and of the usage route corrected. Correction to
  the entries since "a person's tool is looked up once" that say no stored data breaks: what
  breaks there are call turns stored on this branch only; relative to `main` nothing breaks.
  Behaviour change: a line that is the session's is unknown, never refused as an agent's. No
  stored data breaks.
- **2026-12-13** — What the review of the last entry found. Correction to it: a line begun by a
  session command its issuer may not see was not answered as one no command begins - `/secret
  @hermes` was unknown, `/xyzzy @hermes` refused as the agent's -, so that a hidden command could
  be found by trying names, against COMMANDS ("A command the user may not see is answered exactly
  like an unknown one"). `CommandExecutor::begins` now asks only of the commands the issuer may
  see (`visible`), and their groups: a line begun by a hidden one is answered as any other no
  command begins. That a line of the session's is never an agent's operation was claimed too:
  `told_apart` keeps an agent's operation beside a session command of the same first word; what
  holds is that such a line is not refused as an agent's. A handle in a line is matched as a
  handle (`agents_named_in` given it with its `@`), as `/agent wakeup @dr-who` matches it, not as
  a name: `@dr-who` names both Dr. Who and Dr-Who, where it named Dr-Who alone. Tests through the
  channel: a hidden command naming such an agent is answered as a missing one, a mistyped session
  command is unknown, a handle naming several agents and one before the operation name none;
  `Mark @hermes` and `@hermes mark` are unknown, `mark once @hermes` refused. COMMANDS states the
  narrowed rule; the docs of the usage route (an activity of its own, compacting, reads it as
  well) and of `caelumora-domain`'s `command` corrected; `ChannelLoop::agents_named` private.
  Behaviour changes: a line begun by a hidden command is answered as a missing one; a handle
  naming several agents by their handles names none. No stored data breaks.
- **2026-12-13** — What the review of the last entry found. A line's handle is now found among
  the agents that carry its operation out (`request_command`, by `named` among them), as COMMANDS
  and its doc said: of Dr. Who and Dr-Who, whose handle `@dr-who` is, `/mark @dr-who` names Dr.
  Who where Dr. Who alone carries `mark` out - the last entry had it refused as naming several -,
  and is refused as naming several only where both do. Correction to the last entry: a handle
  naming several agents names none in what `carried_out_by_none` answers (unknown), while
  `request_command` refuses it, naming them. `ChannelLoop::agents_named` folded into
  `agents_named_in`; the handle kept with its `@` in `carried_out_by_none`. A test in the channel
  of two agents sharing a handle, both and one of them carrying the operation out; a hidden
  command by its short form (`wakeup @sassy`) answered as a missing one. COMMANDS (a handle naming
  several), PERMISSION-CHECKS (`begins` asks `ShowCommand`). Behaviour change: a handle that names
  several agents in the channel names the one of them that carries the operation out. No stored
  data breaks.
- **2026-12-13** — What the review of the handle's resolution found. The previous entry's behaviour
  change, said exactly: a handle that names several agents in the thread names the one of them
  that carries the operation out, where only one of them does. The refusal of a handle naming
  several that do is worded as `command::named_one` words it ("'@dr-who' names several agents
  here: Dr-Who and Dr. Who"); COMMANDS scopes the refusal of a line naming an agent that carries
  out none to a line no agent here carries out; `request_command` names that refusal among its
  errors; CODING-GUIDELINES gives `agents_named_in` as its example. The tests read the channel's
  id by `id()`, and `channel_of_alice_and` takes the agents. No stored data breaks.
- **2026-12-13** — A command's own `Unknown` is no longer taken for a hidden command (question 39
  of `work/2026-12-13-645-questions.md`, a fault on `main` already): `execute_command` sent every
  `Unknown` from `CommandExecutor::execute` on to the agents, `/help nonsense` ending as "Unknown
  command /help.". Whether the issuer may see a command is now asked as it is found
  (`CommandExecutor::find`, `ShowCommand`), a hidden one not found, and `execute` asks only
  `ExecuteCommand`; what the command answers is its answer. The test of `/help` holds that
  `/help nonsense` names `nonsense`, and that a hidden command - by its name, its short form, as
  `/help`'s topic, as a group, given arguments it takes none of - is answered word for word as
  one that does not exist. PERMISSION-CHECKS files `find` with the filters, which leave out what
  may not be seen. Behaviour change: `/help` with a topic it does not know names the topic. No
  stored data breaks.
- **2026-12-13** — What the batches an agent took in asked before a person's request ended them is
  no longer lost when its run ends (questions 21 and 27 of `work/2026-12-13-645-questions.md`):
  where the agent stands in its channel's history (`heard`) was stored past it, while the `Batch`
  lived in the machine alone. First, without behaviour change, the `Batch` - with `ToAnswer`,
  `BatchTaken` and `Taking`, and the traces that test it - moved to `caelumora-domain`
  (`agent::batch`), since the state that keeps it is the domain's. Then it became part of
  `AgentChannelState` (`batch`), journaled whole (`AgentChannelStateChange::Batch`), so that every
  put stores it with `heard`; both machines work on the state's. What was held in a thread the
  agent is let go from is let go by the state as it takes the leave in (`leave_thread`,
  `Batch::let_go`), no longer by `Batch::take`, which only leaves out what the batch of the leave
  asked there; as the next run starts for a thread it was let go from, or taken into again, while
  it did not run (`AgentChannelState::renew_memberships`, which took `AgentBody::renew`'s place);
  and as it leaves its channel. What is held in a thread without a turn counts as work under way,
  so that a restart resumes it; what waits with a turn does not. `AgentChannelState` names the
  threads it has a turn in (`threads_with_a_turn`), which `Doing::waiting` reads as well; the
  external agent's machine asks `is_ready` as the agent's does. Traces in the machine's tests:
  stopped while a person's call is made, the next run built from the stored state answers what
  came before it once, nothing new reaching it; what waits with a turn waits on across a stop; let
  go meanwhile, it goes as the run starts; leaving, nothing is stored held. Behaviour changes: a
  stop no longer loses what was held; what was held in a thread let go from, or renewed, while the
  agent did not run, and what it held as it leaves its channel, are let go. Stored data: none
  breaks - a state without `batch` reads as holding nothing, and one holding nothing is written
  without it.
- **2026-12-13** — The maintainer decided the questions collected for the end review
  (`work/2026-12-13-645-questions.md`, its last section). Made on this branch before it is merged,
  each a step of its own: the presentation types move to `operation`; `CommandProvider` and
  `CommandSet` lose their type parameter and move into the kernel, `ChannelCommand` their one
  kind; `TurnKind` is dissolved, breaking stored agent states with a turn; collisions inside an
  agent are warned of once; calls are shown by their operation's words; a call nobody can approve
  is refused; and the follow-ups 40, 41 and 43 of the stored batch. Kept as they are, among
  others: anyone in the channel may ask for `/memory` and `/private-notes`, an answerer approving;
  external agents carry out no operation a person invokes; the persons' operations do not discover
  remote tools; step 3 follows 652, on a branch of its own.
- **2026-12-13** — Question 3 of the end review: what an operation's description declares of its
  calls moves from `caelumora_domain::tool` to `caelumora_domain::operation`, so that `operation`
  no longer imports `tool`: `ToolVisibility` into a module `visibility`, `ToolPresentation` into
  `presentation`, the module `access` (`Accesses`, `Access`, `AccessMode`, `ResourcePattern`)
  whole. `tool` keeps the sets and the calls. Along the way, imports of `operation` split over
  several lines of one block are merged. No behaviour change; nothing is renamed, the stored
  shapes stay as they were, and no stored data breaks.
- **2026-12-13** — Question 31, revising the decision recorded above that `CommandSet` lose its type
  parameter and move into the kernel, as the maintainer decided once the terminal's
  `TerminalCommand` showed to be a second kind of it: `CommandSet` keeps its type parameter, but no
  longer knows where its commands come from: `CommandSet::new` takes them by origin, each with the
  words that name it (`component 'help'`, `the terminal`), and `CommandSet::of` is gone in it.
  `CommandProvider` loses its type parameter and moves into the kernel beside `ChannelCommand`, the
  one kind components contribute, as `ToolProvider` lies beside `Tool`; `CommandExecutor::new` names
  each provider's commands by its component. `COMMANDS`, `COMPONENTS` and `PLUGINS` say so;
  `COMPONENTS` names `HelpCommand` where it named `CompactCommand`, which is gone. No behaviour
  change; the facet is named `CommandProvider` in what the kernel tells of a component's facets,
  where it was `CommandProvider<ChannelCommand>`. No stored data or configuration breaks: a
  component is configured by its kind, never by a facet's name.
- **2026-12-13** — As the maintainer decided: `ToolVisibility` is named `CallVisibility`, and
  `ToolPresentation` `CallPresentation`, in the code, the web UI's types and the documents, since
  they say what every operation declares of its calls - also of a person's `/memory`, which only a
  person invokes. The docs of the two types and of their constants, the module docs of
  `operation::access`, the web UI's docs of the types and CONFIDENTIALITY speak of the calls of an
  operation where they spoke of a tool's; TOOLS heads its section "Call visibility". No behaviour
  change. No stored data breaks: the stored and sent shapes are the fields that hold them
  (`visibility`, `presentation`), never the types' names.
- **2026-12-13** — `TurnKind` dissolved (question 28): its one kind left, `Answer { course,
  ending }`, was kept only as the stored shape. A turn holds its course and its ending itself
  (`TurnState::course`, `TurnState::ending`, both fields; the first decision of the ending stands
  by `end_as`), and `Course::standing` says where it stands. The getters the enum needed,
  `TurnState::course`, `course_mut` and `ending`, went with it; `course::testing::in_tools` gives
  a `Course`. `Ending`, which nothing of the course holds any more, moved beside the turn that
  decides it (`turn::Ending`); a test of `turn` holds that a decided end is no step, for every
  ending, and that the first decision stands. AGENT-STATES and AGENT-TURN name the fields. No
  behaviour change. Stored data that breaks: every stored agent channel state
  (`AgentChannelState`, the document of every state store) with a turn under way in one of its
  threads (`threads.<thread>.turn`) - its turn holds `kind: {kind: "answer", course, ending}`
  where `course` and `ending` are now read, and no longer loads; states without a turn load as
  they did.
- **2026-12-13** — Question 17 (collisions inside an agent warned once as it is built) was made
  already with the removal of the agents' commands, as the entry of that commit says: the agent
  warns once, as `AgentActor` is built, of each operation a person's line could not tell from one
  before it (`ToolProviders::for_persons`, `ToldApart::left_out`), for the tools it has then; one
  a remote side discovers later is left out unlogged, as COMMANDS says. What the warning is given
  of is now held by a test of `for_persons`: an operation a line cannot tell from one before it,
  of its own provider or of another, is left out and reported beside the one that hides it, one
  only the model may invoke neither kept nor left out. COMMANDS says that the kernel's warning of
  an operation a session command hides has the same limit, for the tools the agent has as it is
  built. Whether a remote side's collisions are to be warned of as they are discovered is put to
  the maintainer (question 45). No behaviour change; no stored data breaks.
- **2026-12-13** — Question 2: a call is shown by the words of its operation, as the tools are
  listed, no longer by the name a model calls it by - `load skill`, not `load_skill`. Its tool name
  is read back into words, the reverse of `OperationDescription::tool_name`, which is exact since no
  word holds `_`: in the terminal as a tool named in code is (`OperationName::of_tool_name`), in the
  web UI with each `_` a space - the two differ only for a name no operation is offered by, a remote
  tool's of old (`createIssue`). In the web UI `operationOf` (`messages.ts`) gives it to the frame
  of a call (`ToolCallView`), the approval card and the questions' card; in the terminal
  `screen::words::operation` to the line of a call and of its result, the call's head and ending in
  the full screen, what is put to whoever decides, and the questions' header. A rule offered on
  approval still names the tool its matcher matches (`ToolMatcher::tool`), quoted in the terminal
  now as the web UI shows it, and what the frontends do by the tool name - the web UI's
  `kill_command` - stays so. APPROVALS says which name a rule has. TOOLS and WEB-UI say it.
  Behaviour change: calls, their results, approvals and questions name the operation in its words.
  No stored data breaks.
- **2026-12-13** — A call nobody could approve is refused (question 11 of
  `work/2026-12-13-645-questions.md`, as the maintainer decided). The policy of calls decides
  whether a call is put to a person at all, its tool's own flag included: `admit_tool_call` takes
  the operation as the tool declares it (`OperationDescription::requires_approval`), and
  `CallPermit` answers `Ask` where a person is asked, `Unasked` (was `Open`, which left asking to
  the tool's flag) where nobody is, and `Unapprovable` where a person would be asked but the
  channel has no approver - another person's invocation, a call a rule of a place asks for, the
  model's call whose tool requires approval. The executor answers that at once, `denied`, without
  anyone's decision, the model told that nobody here can approve it (`results.unapprovable`), so
  that the agent's thread no longer waits for ever (issue 610). A person who answers for the agent
  still agrees by invoking there. A channel's approver is configured as it is made (issue 420),
  so nothing waits that an approver joining later would decide; with an approver, an inquiry
  nobody may approve is denied by it, as before. Tests: the decision for each invoker with and
  without an approver, also where a rule of a place asks for a tool that asks nobody (security
  suite), the executor's answer, and a model's call in a session's
  channel without an approver, denied at once with its turn going on; the executor's tests and
  `InASession`'s channel now have an approver, as calls put to a person wait there. APPROVALS,
  PERMISSION-CHECKS and TOOLS say so. Behaviour change: in a channel without an approver such a
  call is denied at once instead of waiting. No stored data breaks; a call stored waiting in such
  a channel before still waits as its turn resumes, since a resumed call is asked again, not
  admitted again - `/agent cancel` ends it. `WorkRuntime::admit_tool_call` takes the declared
  operation besides the call, a change of the agent side's interface with the kernel.
- **2026-12-13** — Question 40 of `work/2026-12-13-645-questions.md`: what the batch the agent's
  leave of a thread came in asked there before the leave is dropped by `Intake::take_in` as it
  takes the leave in, as what is held there is let go by the state (`leave_thread`), so that
  `BatchTaken::left` goes and `Batch::take` holds what a batch asked without asking where the
  agent left. Behaviour change: where the agent is taken into the thread again later in the same
  batch, what it is asked there since is answered - before, the leave held for the whole batch and
  dropped it too; rare, the join having to be recorded after the agent read its leave, as the test
  says. And a request of another thread after the leave no longer ends that batch, whose asked is
  empty then: it is taken into it, answered as before. The test of the agent's leave of a thread
  holds these, a leave keeping what was asked in another thread, and a retry alone let go. No
  stored data breaks.
- **2026-12-13** — Questions 41 and 43 of `work/2026-12-13-645-questions.md`. Between turns, a
  rest of a batch that may be answered is taken in only while the run goes on (`Life::Running`,
  `AgentMachine::advance`): a run that is stopped begins no turn for it and leaves it stored, for
  the next run to answer once; one that leaves its channel lets go of it at once. Behaviour
  changes: stopped between turns with a rest that may be answered, an agent no longer begins and
  prepares a turn first, and leaving it no longer begins turns only to give them up. A machine
  test holds it, and a channel test drives an agent let go from a thread, alone or taken in again,
  while stopped, holding a rest there, through its start: the rest is let go, its model not asked
  for it (43). The external agent is left as it is: it never holds a rest, a person's request of
  an operation never reaching it (its `event_filter`). No stored data breaks. Left to the
  maintainer (question 48): a batch taken in just before a stop or a leave lands is still handed
  out by `taken_in`, which asks no `Life`.
- **2026-12-13** — The maintainer kept the refusal of a call nobody can approve where it is
  admitted (`WorkRuntime::admit_tool_call` given the declared description), and had its text
  aligned with the approver's: an approval nobody taking part may approve - none from the start,
  none left, or its agent gone - was decided `Denied`, by nobody, and the model told "The user
  declined this tool call", which no user did. The approver now decides it with a status of its
  own, `ApprovalStatus::Unapprovable`, never a person's answer: decided by
  `ApprovalStrategy::decide` without anyone who may approve - `ApproverActor::handle_put` asks it
  through `PendingApproval::decision` instead of checking on its own, one place for the rule -,
  and by `discard_pending_of` as the agent leaves. `ToolStep::decide` answers it as
  `Unrun::Unapprovable`, the text a call refused at admission is given, one text for both ways,
  true on both: the model may tell the user that nobody here may approve its calls. The executor
  answers its refusal through `Unrun` as well (`unrun_result`, status and words from one place).
  Behaviour change: the model reads that nobody here can approve the call where it read that the
  user declined it. No stored data breaks: entries of old stay `Denied` and read as they did; new
  ones carry `Unapprovable` (the web UI's `ApprovalStatus` knows it; no frontend reads the status
  otherwise).
- **2026-12-13** — Questions 48 and 49, as the maintainer decided them. A batch taken in after a
  stop or a leave landed - between the shell's receiving it and its taking the signal - is handed
  out to nothing (`AgentMachine::taken_in` asking `Life`, as `advance` does): what it asked is
  held (`Batch::hold`, which `take` now builds on), stored for the next run to answer once, or let
  go as the agent leaves. A person's request in it is not dropped silently: it begins its call
  turn, whose call is not made (`begin_call`), and the turn is given up as a call cut off before
  it was made - with every turn as the agent leaves, as the next run begins after a stop - which
  tells the person why, the way a stop a moment later already did. The external agent, which no
  person's request reaches (`event_filter`), holds nothing of a batch: its `Batch::is_ready` in
  `advance` and its arm for a person's request went. Trace tests through the machine: stopped
  with and without a call, the next run gives the call up first and answers the rest once;
  leaving, both let go and the person told. Behaviour change: in that moment no turn is begun
  and no call made as the run ends. No stored data breaks.
- **2026-12-13** — What the review of the last entry found, and the maintainer's decision on it.
  Correction: what the batch asked begins no turn, but a person's request in it does begin its
  call turn - only its call is not made; and on a leave the turn was given up as `Left` with every
  turn, not as cut off. Decided: a stopping run, too, gives that call turn up at once, as a call
  cut off before it was made (`GivenUpReason::Failed`, `AgentMachine::give_up_uncalled`, which the
  cut-off call of `T45` is given up by as well) - stopping or leaving alike, so the person is told
  at once and no turn at `CallStep::Making` is stored for a next run that may never come. On a
  leave the call turn is thus given up as cut off, no longer as `Left`. `Batch::hold` takes what
  was asked alone, its callers taking the batch apart; a body that refuses the request in a run
  that is to end goes on to the end, taking in nothing more. The `Batch` doc keeps its own rule,
  the machine's in `begin_call` and `T46` (drawn now in AGENT-STATES' first diagram). Tests: a
  trace of `hold` through `Batch`; the stopping run tells `TurnGivenUp` and stores no call turn,
  the next run answering the rest once. No stored data breaks.
- **2026-12-13** — The maintainer decided the question of the review of `Unapprovable`: a
  person's answer is whether they approved, `ApprovalStatus` the approver's verdict alone. The
  approver keeps each answer as it arrives (`Answer::Approval::approved`) with their part
  (`PendingApproval::responses`), and `ApprovalStrategy::decide` counts those answers; which of
  them made the verdict is the approver's (`PendingApproval::decision`). A person answering
  `Timeout` or `Unapprovable` can no longer be written down. No behaviour change; no stored data
  changes: the answers are held while an approval is pending and never stored.
- **2026-12-13** — What the review of the last two entries found. Correction to the entry on
  the call turn begun as the run ends: the maintainer decided that a stop gives it up at once; a
  leave giving it up as a call cut off was no decision, and told the person "it failed", left
  the turn to be answered again - `Failed` may be, `Left` may not - and differed by a moment from
  a call cut off on a leave while it was made, which `T3` gives up as `Left`. On a leave the turn
  is now given up by `T3` with every turn, as `Left`, in the next move of the same run; on a stop
  alone `begin_call` gives it up at once as cut off (`give_up_uncalled`). The doc of
  `give_up_in` names why a stopped run's telling still reaches the channel
  (`ChannelLoop::end_actors` routes what an actor sends until its task has ended); `Batch::hold`
  says what it does alone. Tests: the leave gives the turn up as `Left`; a request of someone who
  is no person, refused as the run stops, ends the run with what was asked stored. No stored data
  breaks.
- **2026-12-13** — What the review of the last entry found, and the maintainer's decision it
  asked for: one rule for a stop and a leave. A person's call turn begun as the run ends is given
  up at once, in the same move (`begin_call`, by `Life`): on a stop as a call cut off
  (`give_up_uncalled`, `Failed`), on a leave as every turn of a leave is (`Left`), which is not
  answered again. Correction to the two entries before: on a leave the turn was given up first
  as cut off, then by `T3` in the next move - which stored it at `Making` for that move and told
  `ExecutingTools` for a call never made; neither happens now, on either arm. The doc of
  `give_up_in` names what lets a stopped or leaving actor's telling in: the run loop, until its
  task has ended (`handle_actor_event`, issue 262), a channel that stops waiting for its actors'
  tasks (`ChannelLoop::end_actors`, issue 187). The leave's test bounds its moves with the stop's
  (`moved_until_it_ends`) and checks the turn given up in the taking move; a request of someone
  who is no person is made by the helper of alice's. No stored data breaks.
- **2026-12-13** — What the review of the last entry found. The tests hold the rule for both
  arms in the taking move: on a stop the call turn is given up in it, and once; on a leave no
  call is made in it and no turn of the call is left after it. AGENT-STATES' diagram of a turn
  names `T46` among the ways a turn is given up as its agent leaves. The entries the last one
  corrects are those of the review of questions 48 and 49 and of its review, not the two just
  before it. No behaviour change; no stored data breaks.
- **2026-12-16** — The remaining steps cut anew with the maintainer. Three kinds of operation by
  their host: the kernel's, an agent's, and those that need neither - a calculator borrowed from an
  agent by a person made no sense. Step 3 is now the operations without a host: a `Function`
  (`caelumora_api::function`), called with its arguments alone, its result made of them; a
  component gives functions through `FunctionProvider` (`FixedFunctions`), and each host takes them
  by one bridge - the agent side as tools (`tool::functions`, the result classified as the turn's
  label), the kernel as commands of the channel where the component is among the commands
  (`command::function`, the result told to the issuer alone, a function its model's alone no
  command). No context and no classification of their own until a function needs them. The
  operations of the kernel for agents become step 4: one generic proxy on the agent side over an
  extension of the kernel, as tools of a remote side are, configured per personality by the
  operations it names - never all or nothing -; the call carrying where it was made; the issuer the
  acting participant as `CommandContext { viewer, person }` rather than a trait. Step 5 moves the
  tools that only wrap the kernel's work - the sub-agents, the workspace, the notes,
  `read_channel` - to operations of the kernel, so that no twin is left.
- **2026-12-16** — Step 3 made. `Function`, `FunctionError`, `FunctionProvider` and `FixedFunctions`
  in `caelumora_api::function`; `described` and `tool_text` moved from `caelumora_agents::tool` to
  `caelumora_api::operation`, where a library that links no agents describes its operations too. The
  agent asks its components for `FunctionProvider` beside `ToolProvider` and offers their functions
  as tools; the session's commands are built for it too, and a library may bring it there - a
  function reaches nothing but its arguments - while every other facet the kernel builds a session's
  commands or a channel with stays the kernel's and its plugins' (issue 516). The new library
  `caelumora-functions` (`FunctionsLibrary`, texts under `functions`) brings `calculator` and
  `echo`, under their kinds as before, so that configurations stay valid; a person gives `/calculate
  2 + 2` where `calculator` is among the commands, in no default. Behaviour that changes: the texts
  of a function are the defaults, changed by the variant `default` alone, never by a model's - a
  model's `functions.yaml` is read but not applied -; and since `calculator` and `echo` are no
  longer the agents', a variant whose `agents.yaml` overrides `tools.calculator` or `tools.echo`
  keeps the kernel from starting (a text the defaults do not have), so not every configuration stays
  valid: such texts move to the variant's `functions.yaml`. A library brings functions to a
  session's commands as long as their kind needs no other component, and the `Function` trait gives
  a function no context: both hold the exception to issue 516. Decided with the maintainer in the
  review: a function is its agent's model's tool alone - a person gives it as a command of the
  session, never borrowed through an agent's call turn -; the calculator tells a whole number
  without a fraction (`4`, `2.5` as it is), `echo` its message; `call` stays asynchronous, as a
  function that reaches out awaits. The providers of tools and of commands stand in the order of the
  configuration, whichever facet each provides (`ComponentContainer::get_all_or`). No stored data
  breaks.
- **2026-12-16** — Step 4, its three refactorings, decided with the maintainer, no step yet offering
  the kernel's operations to an agent. A discovered source reads the situation of the work it is
  discovered in (`ToolSource::discover(&Situation)`), and a set of discovered tools sends its
  arguments to its destination or nowhere outside (`DiscoveredTools` with an optional destination).
  The issuer of a command is the participant acting: what a command runs with is the operations of
  the session as its issuer reaches them (`SessionOperations`: who issues it, the context its acts
  are asked in, how what it reads is read, a person's actor through which it sends in their name -
  `/participant nudge` and `/workspace run` refuse where none is -, the channel and the session's
  commands) and the thread (`CommandContext`); which commands an issuer may invoke (`Invokers`) and
  see (`ShowCommand`) these decide, the `CommandExecutor` keeps the set and runs a command
  (`ExecuteCommand`). A channel is founded by the participant acting (`caller_id`), not by whoever
  caused the chain, who is for the record. The reader and the writer of the session's operations
  (`SessionOperationsReader`: `operations`, `begun_by`; `SessionOperationsWriter`: `invoke` by the
  name alone) are the one interface a person's line goes through wholly: the operation it begins,
  its arguments read by that operation's parameters, then invoked by its name. Accepted with it:
  `ShowCommand` is asked twice for a typed line, in `begun_by` and in `invoke`, and of a command the
  issuer may see but not run arguments it does not read are refused before the run is -
  `InvalidArguments` before `Forbidden`. A command's own `Unknown` (`/help nonsense`) is answered,
  never taken to the agents. Whether the issuer takes part in the thread named is checked on the
  agents' path, with the step that offers it. The `Invokers` of a function is decided as every
  command's, by the session's operations, no longer by the bridge: every function of a component
  among the commands is in the session's set, and one a person may not invoke is a command hidden
  from every person, as one `ShowCommand` hides - it takes its name, so that another command of that
  name keeps the session from starting, and an agent's operation of that name is left out
  (`told_apart`). A person's list of commands (`UserActor::visible_commands`) is read through the
  running channel and answers none once it is gone; neither the REST API nor the terminal asks it
  then, as both hold the channel's loop while they ask (`open_channel`, `Followed`). "Stage, then
  commit" holds for a service that keeps what a turn changes until it completes; every other writer
  acts as it is called. No stored data breaks.
- **2026-12-16** — Step 4, the kernel's operations for agents: the session's operations are bound
  to an agent's work as the workspace is (`SessionOperations::of_work`, reader and writer in the
  kernel's extensions), in the work's context - the agent acting for its owner -, reading from its
  place, invoked by its model (`Invoker::Model`) and only in a thread it takes part in. The
  agents' component `session_operations` offers the operations its parameter `operations` names,
  none unless named, discovered of the kernel as an MCP server's tools are (`DiscoveredTools`),
  each its model's alone, its result the command's text, classified as the channel; what a
  command fails with is told the model as a tool's failure (`From<CommandError> for ToolError`).
  Declared at the commands: `help`, `agent wakeup`, `agent cancel`, `participant nudge`,
  `workspace run` and the notes' `channel notes` are a person's alone; what changes the session
  requires approval, read for a model's call alone; what acts in the channel it is invoked in is
  heard there. `/channel leave` is worded for whoever leaves. Open, recorded here: making a
  session is no command of a channel, so 647's agent that makes a session is not served yet; an
  agent does not invoke another agent's operations (for
  [617](617-epic-a-company-that-works-on-its-own.md)); a channel-wide answer is announced for a
  person alone - the commands that answer so are persons'; a command answers a text, classified as
  the channel for a model, not a value classified by what it read (a finding for step 5 or after).
  An agent acting on itself ends its call without hanging: leaving its channel or removing itself
  interrupts the call as its turn ends with the leave; deleting itself is answered, and it rests in
  the channel. Step 5 follows.
- **2026-12-16** — Decided with the maintainer: the approval of an agent's call of a session's
  operation is obtained on the agent's side, as for every tool, and `invoke` does not ask for proof
  of it - a library is trusted for its honesty (issue 516), and an external agent invokes no
  operation of the session. Proof checked by the kernel would be a step of its own, once a library
  runs outside the process or is trusted less.
- **2026-12-16** — The sub-agents moved out of step 5 into
  [690](690-sub-agents-as-operations-of-the-session.md), with the maintainer, as an open question:
  given by persons directly, they reverse 596, and the plan raised where a person's thread hangs,
  how the turn guard of `ask_subagent` survives and where the list of personalities lives. A survey
  of the agents' tools for functions, at the maintainer's request: none is a function as the trait
  is today - `sleep` alone needs nothing but its arguments, but its kind needs the model's profile
  (`writing_for_the_model`) and it belongs to the model's own turn; `search_web`, `fetch_page`,
  `generate_image` and the MCP and OpenAPI tools would be functions with a context - the secrets
  of whoever acts, a check of where the arguments go, a store for what a result holds, a
  classification beyond the arguments -, none of them with one of these alone, the discovered sets
  also needing commands that change while a session runs. 18 tools wrap the kernel's work (step 5),
  the rest change the agent's own state and stay tools.
- **2026-12-17** — Step 5, the workspace, decided with the maintainer: its tools stay tools of the
  agent, and become its model's alone. The file tools keep what the agent knows of a file - the
  digest by which a write is checked against what it last knew (`Turn::last_known`), recorded by
  `read_file` -, which is the agent's own; a person reaches the files through the REST server and
  the web UI, never through a channel (WORKSPACE.md), so file commands would have no user.
  `run_command` and `/workspace run` are two operations over one effect, not one written twice:
  the model's work, followed for `wait_secs` and handed back with its id, approved by the places'
  rules and the rules on command lines; and a person's act, followed to its end and told to the
  channel as their heard call, asking the policy alone. One operation would need a result that
  carries a value and its classification, `describe` and `matcher` in the proxy, `heard` by
  invoker, the shell's configuration in the session, and would silently void the rules on
  `run_command`. What they share is written once: `caelumora_api::workspace::shell::run`
  starts a command and follows it - `Until::Waited` for the tool, `Until::Ended` for the command -,
  killing the process if the run is dropped; `kill_on_drop` and the command's own following are
  gone. Found while planning: none of the workspace's tools declared who may invoke it, so a person
  could have an agent carry one out - `/run command @helper ls` -, with its owner's rights, also
  where the operator left `shell` out of the session's commands; now every one is the model's alone
  (`Invokers::Model`), set once where the component describes its tools, and such a line is
  refused. Behaviour that changes: a person no
  longer runs a workspace tool through an agent. No configuration or stored data breaks.
- **2026-12-17** — Step 5 finished, decided with the maintainer: `read_notes` and `read_history`
  are the model's alone, as a person reads a channel's board and its history in their own name -
  by `/channel notes`, the REST server, the web UI and the terminal -; so are the tools of the
  attachments, which name an attachment by the number the agent's transcript gives it; a person
  keeps having an agent write, change, revoke or reclassify its notes, private notes and memory, its
  own state, which nothing else reaches - now documented in COMMANDS.md and MEMORY.md. Notes and
  history share their procedure already, as the workspace did not: the board
  (`AgentNotesBoard::notes`) and `history_page_of`; there is nothing to write once. Step 5 reworded
  as an operation bound to its invoker. Left out of this issue by the maintainer, as no part of
  what it asks, and not tracked further until a need brings them up again: a person has no search
  of a channel's history; the terminal reads no channel the user does not take part in;
  `create_skill` and `update_skill` are no true twins of the REST server's skills, as the tool
  writes a skill of the agent's owner's with a scope, and stay anyone's; `publish_artifact` is the
  only route to an artifact, and stays anyone's; the tools that reach outside - the web's, the
  images', MCP and OpenAPI - stay a person's operations of an agent until they become functions
  with a context. With it the issue is done: what it asks holds, and the sub-agents are
  [690](690-sub-agents-as-operations-of-the-session.md)'s.

