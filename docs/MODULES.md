# Modules

The module map: every Rust file of the crates, under its crate, with the first sentence of its
module docs, which names the module's one responsibility. It is generated from the module docs
by `scripts/gen-module-map.sh` and never edited by hand: change the module docs, and the pre-commit
hook (`.githooks/pre-commit`) or a run of the script brings it up to date. What each crate holds
is in [ARCHITECTURE.md](ARCHITECTURE.md#crates). A file whose line is empty has no module docs.
`scripts/gen-module-map.sh --check` fails if this file is not up to date.

## caelumora-a2a

| File | Responsibility |
|---|---|
| `caelumora-a2a/src/agent/client.rs` | The transport of the A2A agent (issue 210): one A2A agent reached over JSON-RPC, its answers handed back as they are on the wire - the result of a request, or the responses of a stream of server-sent events. |
| `caelumora-a2a/src/agent/mod.rs` | An external agent reached over the Agent2Agent protocol, A2A v1.0 (issue 179): its agent card says where and how to reach it; what is said is sent as a message over JSON-RPC, and what comes back - a task, its status, its artifacts, or a message of its own - is translated to `ExternalEvent`s. |
| `caelumora-a2a/src/agent/translation.rs` | Between the wire and the facet (`caelumora_agent_external::external`): what is said, as the message sent to the remote agent; and what the remote agent sends - a task, its status and its artifacts, or a message of its own - as `ExternalEvent`s. |
| `caelumora-a2a/src/agent/wire.rs` | The protocol of A2A v1.0 over JSON-RPC as far as it is spoken here (issue 210): the methods called and their parameters; what is read of an agent card, of a JSON-RPC response and of what a task, a message or an update carries; and the constants of the protocol. |
| `caelumora-a2a/src/lib.rs` | External agents reached over the Agent2Agent protocol (issue 326): the component kind `a2a_agent`, which provides the kernel's `ExternalAgent` facet for one remote A2A agent (`agent`), and the plugin of the agent side that registers it (`plugin`). |
| `caelumora-a2a/src/plugin.rs` | How external agents reached over A2A are joined to the kernel (issue 326): by their component kind alone. |

## caelumora-agent-body

| File | Responsibility |
|---|---|
| `caelumora-agent-body/src/actor/agent_control.rs` | What controls an agent's actor from outside its task (`AgentControl`), alike for both kinds of agent. |
| `caelumora-agent-body/src/actor/body.rs` | The body of an agent in one channel (`AgentBody`): what an agent is there and what it works with, alike for both kinds of agent. |
| `caelumora-agent-body/src/actor/intake.rs` | What reaches an agent and how it takes it in (issues 196, 206, 222, 234), the same for both kinds of agent - the `AgentActor` and the `ExternalAgentActor`: what others said, as it passes the agent's perceive processors, a message modified or taken back since - into its transcript, and where it stands in its channel's history into its state (issue 223); what it was offered is its channel's history (issue 417). |
| `caelumora-agent-body/src/actor/mod.rs` | What the actor of every agent shares, whatever its kind: its body, intake, threads and control, on the one shell each kind's machine moves by. |
| `caelumora-agent-body/src/actor/shell.rs` | The shell of an agent's machine: it carries out what each move leaves to do, runs the effects the machine starts and takes in what reaches the agent, its control's signals first. |
| `caelumora-agent-body/src/actor/threads.rs` | The threads an agent follows, as far as it has taken in (issue 602): changed by its own join or leave of one, and what happens in one it does not follow is not for it. |
| `caelumora-agent-body/src/actor/waiting.rs` | The turns of an agent that wait (issue 602), as what comes between turns is judged against them: in which threads one waits, and what declines the questions one waits for answers to (issue 690). |
| `caelumora-agent-body/src/agent_channel/known.rs` | What an agent knows on the branch of a thread (issues 538, 541): the knowledge it was given and the knowledge it holds whole, read from its transcript once, for what a step of a turn asks of it without the transcript (issue 667). |
| `caelumora-agent-body/src/agent_channel/mod.rs` | An agent's part of one channel (issue 653): its `AgentChannel` - its state there, as the domain stores it (`AgentChannelState`), and the rules by which it is kept -, and what it knows on a branch (`Known`). |
| `caelumora-agent-body/src/agent_channel/tests.rs` | The tests of the rules an agent's part of a channel is kept by (`AgentChannel`, issue 653). |
| `caelumora-agent-body/src/error.rs` | What a person is told of an error of the agents' logic: the errors of the facets every agent has, judged here, and the message an answer that failed ends with (`failure_message_with`). |
| `caelumora-agent-body/src/lib.rs` | What every agent shares, whatever its kind: its body and the shell its actor moves on (`actor`, `AgentBody`), and its state in a channel (`agent_channel`, `AgentChannel`). |
| `caelumora-agent-body/src/message.rs` | The facets of an actor's message stages: components that see the messages an actor perceives (`PerceiveInProcessor`) or an agent emits (`EmitOutProcessor`), and may drop, change or add messages (issue 196). |
| `caelumora-agent-body/src/plugin.rs` | What every agent is given, as a plugin of the agent side (`AgentBodyPlugin`): the facet of its context, the kinds of the prompt parts any agent may have, and their texts. |
| `caelumora-agent-body/src/program.rs` | What the program running the agents tells them of itself, as a plugin of the agent side (`ProgramPlugin`): the kind `program_log`, which tells an agent where the program writes its log and what the log's lines about its session and its channel carry. |
| `caelumora-agent-body/src/prompt/channel_briefing.rs` | The `channel_briefing` component (issue 245): tells the agent where it works - its session and its channel by their names (issue 575) and their ids (issue 577), and what they are for, their summaries and briefings as whoever may change them wrote them -, so that it need not be told again in every request. |
| `caelumora-agent-body/src/prompt/channel_language.rs` | The `channel_language` component (issue 56): tells the agent which language its channel's conversation is held in, so that it writes in it - although its instructions, its tools and the parts the agents add are in English, which pulls a model towards English. |
| `caelumora-agent-body/src/prompt/channel_mentions.rs` | The `channel_mentions` component (issue 442): reminds an agent, late in what it is given, when to write an @handle and when a name - an @handle only for an answer or an action needed from that participant now, never to greet, thank, praise, agree with or refer to someone. |
| `caelumora-agent-body/src/prompt/channel_participants.rs` | The `channel_participants` component (issue 176): tells the agent who it is and who else is in its channel - every current user and agent, by name, `@` handle and introduction. |
| `caelumora-agent-body/src/prompt/current_time.rs` | The `current_time` component (issue 424): tells the agent the current date and time, in its session's time zone. |
| `caelumora-agent-body/src/prompt/mod.rs` | What an agent's model is given (issue 47): the facets that build it - a `ContextProvider` assembles it, `PromptProvider`s contribute prompt parts -, what their components share, and the built-in components that provide them alone, one file per component kind. |
| `caelumora-agent-body/src/prompt/store_directories.rs` | The `store_directories` component (issue 577): tells the agent where the program keeps its data on its host - everything, its session's and its channel's -, so that an agent asked how something was kept can look there with a shell that reaches it. |
| `caelumora-agent-body/src/prompt/system_prompt.rs` | The `system_prompt` component: a fixed prompt part, the system prompt by default (parameters `prompt`, `position` and `classification`), under the title `title` if it names one (issue 249), in the form of every part the agents write (`agent_body.titled` of the prompt catalogue, issue 57). |
| `caelumora-agent-body/src/situation.rs` | The situation of a piece of work of an agent, to read (issues 204, 399): where it stands and what it sees from there - who works, for whom and bound by what, what it has seen so far, the tools it was offered, and its session to navigate. |
| `caelumora-agent-body/src/staged.rs` | What a turn taken over staged for system services, committed in the turn's name once its answer is out (`StagedCommit`). |
| `caelumora-agent-body/src/telling.rs` | What an agent tells its channel as it works (issue 667): the events of what it did, gathered in the order it did it and sent once the state they follow from is stored (issues 65, 405), so that whoever reacts to one reads the state as it left the agent. |
| `caelumora-agent-body/src/testing.rs` | What the tests of every kind of agent share, behind the feature `test-support` as the kernel's `testing` is. |

## caelumora-agent-external

| File | Responsibility |
|---|---|
| `caelumora-agent-external/src/actor/external_agent/exchange.rs` | An external agent's answer under way to a request (issue 179): the exchange with its remote agent (`Exchange`) and what came back so far (`Answer`) - its counterpart of a turn under way. |
| `caelumora-agent-external/src/actor/external_agent/machine.rs` | What an external agent decides (issue 667): where it stands, and what comes next from there and from what reaches it - a move at a time, none of which awaits anything, driven by the shell every agent's machine has (`shell::run`). |
| `caelumora-agent-external/src/actor/external_agent/mod.rs` | The actor of an external agent (issue 179): an agent that runs elsewhere and is reached through its personality's `ExternalAgent` component. |
| `caelumora-agent-external/src/actor/external_agent/open_tasks.rs` | The open tasks an external agent follows between requests (issue 591): what it keeps of them (`OpenTasks`); what it does with them is its machine's (`ExternalMachine`), and the streams it follows them by are its effects (`Effect::Follow`). |
| `caelumora-agent-external/src/actor/mod.rs` | The actor of an agent that runs elsewhere (`ExternalAgentActor`), moving by its machine on the shell every agent's actor shares. |
| `caelumora-agent-external/src/channel_tests.rs` | The external agent actor in a running channel: what it is given, how it answers, and the remote tasks it keeps open. |
| `caelumora-agent-external/src/external/mod.rs` | The facet through which an external agent is reached (issue 179): an agent that runs elsewhere and takes part in a channel through an `ExternalAgentActor`. |
| `caelumora-agent-external/src/lib.rs` | The kind of agent that runs elsewhere (`ExternalAgentActor`): its actor (`actor`), the facet it reaches its remote agent through (`external`) and its context (`prompt::external_context`). |
| `caelumora-agent-external/src/plugin.rs` | The kind of agent that runs elsewhere, as a plugin of the agent side (`ExternalAgentPlugin`): its actor (`ExternalAgentActor`), the facet it reaches its agent through and its context. |
| `caelumora-agent-external/src/prompt/external_context.rs` | The `external_context` component (issue 214): what an external agent's remote agent is given besides what was said - the prompt parts of every `PromptProvider` of its personality, such as who is in the channel (issue 204). |
| `caelumora-agent-external/src/prompt/mod.rs` | The context of an agent that runs elsewhere (`external_context`). |
| `caelumora-agent-external/tests/security_suite.rs` | The part of the security suite of an agent that runs elsewhere: what it does in someone's name, in the world of the kernel's suite. |

## caelumora-agent-internal

| File | Responsibility |
|---|---|
| `caelumora-agent-internal/src/activity.rs` | What an agent does of its own accord within a turn, before a model call (issues 284, 464, 645), as a facet of its components - compacting its context -: an operation of its component, which the agent invokes itself once it is due. |
| `caelumora-agent-internal/src/actor/agent.rs` | The actor of an agent run here (issue 667): its machine (`AgentMachine`), driven by the shell (`shell::run`), and the steps it runs for it (`Effects`) - preparing a turn, a model call (`ModelCall`), an activity, a tool's call, making a person's call. |
| `caelumora-agent-internal/src/actor/doing.rs` | What an agent run here works on, and how far its step is (`Doing`). |
| `caelumora-agent-internal/src/actor/machine.rs` | What an agent run here decides (issue 667): where it stands, and what comes next from there and from what reaches it - a move at a time, none of which awaits anything. |
| `caelumora-agent-internal/src/actor/mod.rs` | The actor of an agent whose model runs here (`AgentActor`), moving by its machine on the shell every agent's actor shares. |
| `caelumora-agent-internal/src/actor/model_call.rs` | How an agent asks its model (issue 686): with a turn's request, what the model produces made the agent's - its sender, its turn, its labels, whether it is internal - and passed through its emit processors, the calls it makes admitted (`ModelCall`). |
| `caelumora-agent-internal/src/channel_tests/agent.rs` | The agent actor in a running channel: its turns, plans, retries, approvals, tool calls, and how it is cancelled, removed or lowered. |
| `caelumora-agent-internal/src/channel_tests/mod.rs` | The tests of an agent whose model runs here in a running channel, and what only they share. |
| `caelumora-agent-internal/src/channel_tests/persons_calls.rs` | What a person has an agent carry out in a running channel (issues 269, 645): a call of one of its operations, made in a turn of its own as a model's call is; which moves with the agents' logic (issue 370). |
| `caelumora-agent-internal/src/channel_tests/questions.rs` | Questions an agent's tool call puts to the users of a running channel. |
| `caelumora-agent-internal/src/channel_tests/session_operations.rs` | The session's operations an agent's model invokes (issue 645): the component `session_operations` offering those its personality names as tools, the kernel carrying each call out in the agent's context - asked as every call is, approved where the operation asks for it, recorded as the agent's message and classified as the channel -, also where the agent acts on itself. |
| `caelumora-agent-internal/src/components/channel_history.rs` | The `channel_history` component (issue 17): an agent reads the history of another channel of its session - the latest messages, or those that contain a text, in their words or in the description of a call heard there -, each with what it says and the attachments it carries (issue 282), and the calls heard in it - a command a person ran, a call an agent's operation declares heard -, in the words a model is given them in its own channel (`calls_in_words`, issues 587, 652), whoever made them. |
| `caelumora-agent-internal/src/components/mod.rs` | The built-in components that belong to no facet's own directory, one file per component kind (issue 52). |
| `caelumora-agent-internal/src/components/planning.rs` | The `planning` component: the `create_plan` tool, and the planning prompt that nudges the model towards it (extended planning). |
| `caelumora-agent-internal/src/lib.rs` | The kind of agent whose model runs here (`AgentActor`): its actor and its machine (`actor`), its turn (`turn`), its tools (`tool`) and what it does of its own accord (`activity`). |
| `caelumora-agent-internal/src/plugin.rs` | The kind of agent whose model runs here, as a plugin of the agent side (`InternalAgentPlugin`): its actor, the kinds of its components and its texts. |
| `caelumora-agent-internal/src/prompt/mod.rs` | The prompt parts only an agent whose model runs here is given (`request_reason`, `tool_sets`), and its context (`turn_context`), one file per component kind. |
| `caelumora-agent-internal/src/prompt/request_reason.rs` | The `request_reason` component (issue 439): tells an agent the channel's responder policy chose - nobody mentioned it, nobody nudged it - that it was only chosen, and that with nothing to add it stays silent. |
| `caelumora-agent-internal/src/prompt/tests.rs` | The prompt parts of an agent whose model runs here, as the kernel builds them: their positions, and the variant of their texts. |
| `caelumora-agent-internal/src/prompt/tool_sets.rs` | The `tool_sets` component (issues 32, 194): tells the agent's model which of its tool sets are unavailable, and why in general terms. |
| `caelumora-agent-internal/src/prompt/turn_context.rs` | The `turn_context` component: what the model of an agent run here is given in a turn besides the conversation - the prompt parts of every `PromptProvider` of the agent, placed around its transcript or given into it (issues 47, 99, 537). |
| `caelumora-agent-internal/src/testing.rs` | What the tests of an agent whose model runs here share, behind the feature `test-support` as the kernel's `testing` is. |
| `caelumora-agent-internal/src/tool/arguments.rs` | The arguments tools share (issue 111): the number of an entry, a classification asked for, a text - each read as every argument is (`caelumora_api::operation::arguments`) -, and the parameters of a tool that reclassifies (`reclassify_parameters`). |
| `caelumora-agent-internal/src/tool/ask_user.rs` | The `ask_user` component (issue 165): the tool `ask_user`, with which an agent asks users of its channel and waits for their answers. |
| `caelumora-agent-internal/src/tool/discovered.rs` | The tools of a component discovered of its remote side (issues 126, 252): `DiscoveredTools` over a `ToolSource` - an MCP server, an OpenAPI service, the kernel's operations of the session (issue 645) -, which plugs in how its tools are discovered and made, while `DiscoveredTools` keeps what was discovered for a time, discovers again in the name of whoever acts, keeps the tools discovered before when that fails, and describes itself as configured or as the source says of itself. |
| `caelumora-agent-internal/src/tool/error.rs` | What a tool call fails with (`ToolError`): the kinds of failure a tool reports, how what the services it uses fail with is told the model as one of them, and the status and the result the model is given for each (issue 57). |
| `caelumora-agent-internal/src/tool/executor.rs` | What runs an agent's tool calls (`ToolExecutor`, issues 127, 280): with the tools of its providers, and with the checks the kernel keeps to itself. |
| `caelumora-agent-internal/src/tool/functions.rs` | Functions as tools (issue 645): the bridge by which an agent's model calls an operation that needs no host (`Function`) - the providers of an agent's tools, its function components among them (`tool_providers`), the tools of a component that gives functions (`FunctionTools`), each a function as a tool of the model alone (`FunctionTool`), its result classified as the turn's label. |
| `caelumora-agent-internal/src/tool/kept.rs` | The preview that stands in for a text too long for a tool's result (issues 547, 552): from how many bytes on the whole is kept beside it (`KeepWholeAbove`, a parameter of the components that do so), what the tool then gives (`ToolOutput::kept`), and a text cut to that size which is not kept (`cut_to_preview`). |
| `caelumora-agent-internal/src/tool/mod.rs` | Tools (issues 52, 584): a tool (`Tool`) and what a call of it is carried out with (`Invocation`), the facet that gives an agent tools (`ToolProvider`, `FixedTools`, and `DiscoveredTools` for tools discovered of a remote side) with which of their calls require approval (`ApprovalMode`), and what goes with them, a module each: what a call fails with (`error`), what a tool gives back (`output`), the arguments and parameters tools share (`arguments`), what the model is given as a call's result (`result`), and the `ToolExecutor` that runs an agent's tool calls with the tools of its providers and with the checks the kernel keeps to itself (`executor`, issues 127, 280), and the bridge by which functions are an agent's tools (`functions`, issue 645). |
| `caelumora-agent-internal/src/tool/output.rs` | What a tool gives back (`ToolOutput`, issue 133): its value, how sensitive it is, and what goes with it to its model and to its turn. |
| `caelumora-agent-internal/src/tool/page.rs` | A text given a page at a time (issues 282, 546): what a tool that reads a text - a workspace's file, an attachment, a page of the web - gives its model of it at once, and where it reads on. |
| `caelumora-agent-internal/src/tool/providers.rs` | `ToolProviders`: the tools of every `ToolProvider` of an agent, found by their names (issues 100, 280, 584). |
| `caelumora-agent-internal/src/tool/result.rs` | What the model is given as the result of a tool call: what the tool gave, marked where the channel does not see it, or what happened instead and what to do next. |
| `caelumora-agent-internal/src/tool/session_operations.rs` | The component kind `session_operations` (issue 645): the operations of the session an agent takes part in - the session's commands, carried out by the kernel - offered to its model as tools, those its personality names and no other. |
| `caelumora-agent-internal/src/tool/sleep.rs` | The `sleep` component: a tool that takes its time, for testing what happens while a tool runs - a cancel, a stop, a lowered channel. |
| `caelumora-agent-internal/src/tool/turn_end.rs` | The `turn_end` component: tools with which an agent ends its part in a conversation - `stop`, `bye` and `silence`. |
| `caelumora-agent-internal/src/turn/changes.rs` | What a step of a turn changes of it (issue 667): a tool's call, a command or an activity reads its turn and changes nothing of it itself; what it changes it brings as [`TurnChanges`], which the agent takes over as the step succeeds (`TurnUnderWay::take_changes`), and drops where it fails. |
| `caelumora-agent-internal/src/turn/context.rs` | What the model of a turn is given (issues 47, 49, 63, 136, 137): the transcript, which holds the turn's messages (issue 260), the prompt parts placed in it - each kept once by digest - and the tools the turn offers, resolved the way a recorded message's context is. |
| `caelumora-agent-internal/src/turn/course.rs` | How the turn follows its course as a step ends, and how its plan is worded for the model (issues 668, 688): the course goes on by its own transitions (`Course::answered`, `Course::collected`) and returns what happened, and the turn places the instructions of its plan for the model, tells the steps finished and begun, and decides its end (`follow`). |
| `caelumora-agent-internal/src/turn/ending.rs` | How a turn ends: taken over when it completes (`TurnUnderWay::commit`), or given up when it fails or is stopped (`TurnUnderWay::give_up`, issue 145). |
| `caelumora-agent-internal/src/turn/mod.rs` | The turn of an agent: what one cognitive cycle of an `AgentActor` works with (see `docs/AGENT-TURN.md`). |
| `caelumora-agent-internal/src/turn/snapshot.rs` | What a step of a turn reads of it, copied as the step starts (issue 667): the turn's working state and the little it needs of the agent's state beside it - no transcript -, so that the step runs without the agent's state lent to it. |
| `caelumora-agent-internal/src/turn/tool_calls.rs` | The calls of the turn's tool step (issue 83) as the turn reaches them: taken over as its step, with the requests they make of a person; the step itself, for whoever moves its calls on, with what the turn answers a call that does not run (`UnrunResults`); and - once every call has its result - the step collected: the tool message that gives the results to the model said, and what came to the turn while the calls ran written after it. |
| `caelumora-agent-internal/src/turn/view.rs` | What a step of a turn - a tool's call, an activity, a command - reads of its turn (issue 667): where the turn's work stands (`Situation`), what it staged, its plan, the calls of its step, what the agent knew and was given, what its model is given along, and what it acts by in the turn's name. |
| `caelumora-agent-internal/tests/security_suite.rs` | The part of the security suite of an agent whose model runs here: what it does in someone's name, in the world of the kernel's suite. |

## caelumora-agents

| File | Responsibility |
|---|---|
| `caelumora-agents/src/controller.rs` | `AgentController`: the one writer of an agent's document in this instance (issue 121). |
| `caelumora-agents/src/lib.rs` | The platform's agents as entities, with their personalities, apart from the actor that runs an agent in a channel; and the service `agents` that makes their manager (`plugin`). |
| `caelumora-agents/src/manager.rs` | `AgentManager`: making, deleting, restoring and purging agents, their lifecycle, and handing out what this instance holds of each. |
| `caelumora-agents/src/personality.rs` | `LivePersonality`: a personality as this instance holds it, shared by the running agents of it (issue 406). |
| `caelumora-agents/src/plugin.rs` | How the agents are joined to a program: as the service `agents` of the microkernel, which makes their manager over the lifecycle of agents. |
| `caelumora-agents/src/spec.rs` | `AgentSpec`: what a new agent should be, as it was asked. |

## caelumora-api

| File | Responsibility |
|---|---|
| `caelumora-api/src/actor.rs` | What the kernel runs of the actor of a plugin of the agent side (see CHANNELS.md): the `Actor` trait, the turns of one that answers in turns of its own (`Turns`), and the context an actor answers in (`Answering`). |
| `caelumora-api/src/cache.rs` | A value read and kept for a time, read again once it is outdated (`ExpiringCache`, issue 126): what a component reads of its remote side - the tools of an MCP server, where an A2A agent is reached. |
| `caelumora-api/src/command.rs` | What commands are made of, whoever runs them (issues 28, 269, 583): each an operation as a person invokes it (`crate::operation::Operation`); the set they are found in (`CommandSet`); the arguments a line gives one (`read_arguments`, issues 574, 645) and how one fails (`CommandError`). |
| `caelumora-api/src/component.rs` | What a plugin of the agent side declares and is given of components (`ComponentKind`), as the factory defines it: a kind with its factory, what a component is built with and held as, and its errors. |
| `caelumora-api/src/content.rs` | Binary content as a plugin of the agent side reads and writes it, in pieces (`ByteStream`): the content of a workspace's file, of an attachment, of an artifact, of what a storage of content keeps. |
| `caelumora-api/src/decision.rs` | What is given of a decision model (issue 551): the facet `DecisionModelClient`, through which one of the decision models the platform offers is asked typed questions about a text, with what it is asked (`Question`) and what it answers (`Answer`). |
| `caelumora-api/src/directories.rs` | Where the program keeps the session and the channel of an agent's work on its host, as the work reads it (`StoreDirectoriesReader`, issue 577). |
| `caelumora-api/src/end_on_drop.rs` | What ends work a call started outside Caelumora when the call is dropped before it ended (`EndOnDrop`, issues 161, 512): a process in a workspace, a prompt on a server. |
| `caelumora-api/src/error.rs` | The errors the kernel's calls answer a plugin of the agent side in, beside those of their own module, and how the API's errors are judged: what a person is told of them. |
| `caelumora-api/src/function.rs` | Operations that need no host (issue 645): neither an agent's turn nor the kernel (`Function`), what a call of one fails with (`FunctionError`), and the facet of a component that gives them (`FunctionProvider`, `FixedFunctions`). |
| `caelumora-api/src/image.rs` | What an agent is given of an image model (issue 525): the facet `ImageModelClient`, through which it asks one of the image models the platform offers, with what it asks (`ImageRequest`) and what it is given (`Image`). |
| `caelumora-api/src/lib.rs` | The kernel's API: the interface of the agent side, what a plugin of the agent side is given and brings, and nothing that decides. |
| `caelumora-api/src/logging.rs` | The spans an envelope is handled in and an agent works in, opened by the channel and the agents. |
| `caelumora-api/src/model.rs` | What an agent is given of the models the platform offers (issues 130, 520, 525): the facet of its language model, `LanguageModelClient`, through which it asks it, the profile by which its context is written for that model (`ModelProfileProvider`), and the errors of a call of any model (`ModelError`) - an image model's facet is `image`'s. |
| `caelumora-api/src/operation.rs` | What an operation is, whoever invokes it and wherever it runs (issues 583, 645): what it says of itself (`Operation`), how it is described by the texts of the prompt catalogue (`described`, `tool_text`), and how its arguments are read (`arguments`). |
| `caelumora-api/src/reader.rs` | What the agent side reads of its session (issue 516): the readers, each the part of a view an agent's work reads through - a session (`SessionReader`), a channel (`ChannelReader`), a participant (`ParticipantReader`) -, and what reading fails with (`ViewError`). |
| `caelumora-api/src/runtime.rs` | `ActorRuntime`: the interface the kernel gives the actor of an agent, on the agent side (issue 516) - who it is, its channel and its state, and each of its pieces of work bound as a `WorkRuntime`, through which it reads and asks the kernel to decide (issue 644) -, which the kernel serves (`AgentRuntime`, `AgentWork`). |
| `caelumora-api/src/session_operations.rs` | The operations of a session (issue 645): the one interface by which whoever issues them lists the session's operations and finds the one a line begins (`SessionOperationsReader`), and has the kernel carry one out (`SessionOperationsWriter`). |
| `caelumora-api/src/staging.rs` | What a turn stages for a system service, committed by the service (issue 518): the writer the kernel or a plugin binds to the work is handed the changes of its kind (`StagedChange`) when the turn completes (`Committing`), and what committing them fails with (`CommitError`). |
| `caelumora-api/src/transport.rs` | How an actor hears and speaks in its channel (issue 223): what it receives by (`EventReceiver`) and what it sends through (`EventSender`), whatever carries the envelopes. |
| `caelumora-api/src/workspace/files.rs` | The files of a workspace as a plugin of the agent side is handed them: the handle to them (`WorkspaceFiles`), its reading part (`WorkspaceFilesReader`), the paths inside a workspace (`WorkspacePath`) and what a directory lists (`FileEntry`); how they are served is the storages' (`caelumora_workspaces::storage`). |
| `caelumora-api/src/workspace/mod.rs` | The workspace as a plugin of the agent side is handed it: as an agent's work uses it, cut into a reader - what of the workspace of its session the work may use in its channel it reads, and its files to read (`WorkspaceReader`) - and a writer - its files to change and its shell (`WorkspaceWriter`) -, what using a workspace fails with (`WorkspaceError`), its files (`files`) and its processes (`shell`), and what its storage answers them with (`StorageError`). |
| `caelumora-api/src/workspace/shell.rs` | The processes of a workspace as a plugin of the agent side is handed them: its `Shell`, how a command is run - the one way, for a person's `/workspace run` and an agent's `run_command` alike (`run`, issue 645) -, and how running one is called (`RUN_COMMAND`, `run_description`), shown (`SHELL_PRESENTATION`) and answered - by its `ProcessState` with the end of its output (`ProcessState::keeping_last`, by default `MAX_OUTPUT_BYTES`), read back by `process_state`; how it is served is the storages' (`caelumora_workspaces::storage`). |

## caelumora-app

| File | Responsibility |
|---|---|
| `caelumora-app/build.rs` | Makes sure the web UI is built before it is embedded (issue 323). |
| `caelumora-app/src/main.rs` | Caelumora as one program: the composition root that lists the plugins of the platform and of the agent side, builds the kernel with them, serves the REST API with the plugins' routes under `/api` and - with the feature `web-ui` - the web UI at `/`, from the binary. |
| `caelumora-app/src/web_ui.rs` | The web UI, served from the binary (issue 323): what `npm run build` made in `caelumora-web-ui/dist`, embedded in a release build and read from there in a debug build, so that a new build of the UI needs no new build of the program while it is developed. |

## caelumora-artifacts/agent

| File | Responsibility |
|---|---|
| `caelumora-artifacts/agent/src/component/mod.rs` | The component kind `artifacts` (issues 271, 534): what it is configured with - whether a publication is asked for, what its tool set is for -; its tool `publish_artifact`, which publishes a file of the session's workspace as a version of an artifact, is `tool`'s; the component is its `ToolProvider`, which offers it where a file can be published. |
| `caelumora-artifacts/agent/src/component/tool.rs` | The tool of `artifacts`, `publish_artifact`: it publishes a file of the session's workspace as a version of an artifact. |
| `caelumora-artifacts/agent/src/lib.rs` | Artifacts on the agent side: the `artifacts` component, which publishes through the `ArtifactPublisher` the platform binds, and the plugin that registers it with its texts. |
| `caelumora-artifacts/agent/src/plugin.rs` | How artifacts are joined to the agent side: the plugin that registers the `artifacts` component and its texts (`ArtifactsAgentPlugin`). |
| `caelumora-artifacts/agent/tests/artifacts.rs` | Artifacts through the whole kernel as an agent publishes them, with both plugins of artifacts. |

## caelumora-artifacts/domain

| File | Responsibility |
|---|---|
| `caelumora-artifacts/domain/src/artifact.rs` | An artifact (issue 271): a result an agent published, kept as fixed versions beyond the workspace it was copied from. |
| `caelumora-artifacts/domain/src/extension.rs` | The part of the kernel's API that is artifacts': what an agent's work does with them, and what that fails with. |
| `caelumora-artifacts/domain/src/lib.rs` | What every trust names of artifacts: the artifact, what an agent's work publishes through, and the wire. |
| `caelumora-artifacts/domain/src/wire.rs` | The wire of artifacts (issue 271): as their owner or a reader of a channel sees them, and how they are kept. |

## caelumora-artifacts/rest

| File | Responsibility |
|---|---|
| `caelumora-artifacts/rest/src/lib.rs` | Artifacts in the API, the routes of the REST server: their owner describes, shares, deletes and restores theirs. |
| `caelumora-artifacts/rest/tests/artifacts.rs` | The routes of artifacts through the whole kernel, served behind its login as the web UI reads them. |

## caelumora-artifacts/service

| File | Responsibility |
|---|---|
| `caelumora-artifacts/service/src/controller.rs` | `ArtifactController`: the one writer of an artifact's attributes (issue 677) - what it says it is, who may read and change it, and the versions published of it -, writing it as stored, since nothing holds an artifact live (`StoredDocument`). |
| `caelumora-artifacts/service/src/lib.rs` | Artifacts: results an agent published, kept as fixed versions beyond the workspace they were copied from, as the service of the platform that keeps them. |
| `caelumora-artifacts/service/src/manager.rs` | The one owner of an artifact and its content (`ArtifactManager`): it publishes versions, deletes, restores and purges artifacts, and hands their controllers out. |
| `caelumora-artifacts/service/src/plugin.rs` | How artifacts are joined to a program: as the service `artifacts` of the microkernel, which makes their `ArtifactManager` as its section of the configuration says (`ArtifactsPlugin`). |
| `caelumora-artifacts/service/src/testing.rs` | What the tests of artifacts share, behind the feature `test-support` as the kernel's `testing` is: the plugins of the platform, the artifacts' manager and store, a file, and publishing one. |
| `caelumora-artifacts/service/src/view.rs` | Artifacts as a viewer reaches them: the node of an artifact (`ArtifactView`, an `EntityView` of the kernel's views) and the plugin's extensions of the views. |
| `caelumora-artifacts/service/tests/artifacts.rs` | The service of artifacts through the whole kernel, without the plugin of their agent side. |

## caelumora-commons

| File | Responsibility |
|---|---|
| `caelumora-commons/src/error.rs` | An error described with its chain of causes as one line (`describe_chain`). |
| `caelumora-commons/src/file.rs` | Files on Caelumora's host written whole or not at all (`write_whole`). |
| `caelumora-commons/src/lib.rs` | Small generic functions that know no subject of Caelumora, each used by several crates. |
| `caelumora-commons/src/sync.rs` | Locks taken also when a panic poisoned them, the value as the panic left it (`locked`, `read_locked`, `write_locked`, `into_inner`). |

## caelumora-compaction

| File | Responsibility |
|---|---|
| `caelumora-compaction/src/compactor.rs` | A compaction of an agent's context carried out: the transcript cut, the older part replaced by what the agent's strategy puts there, and what the agent knew in it given again (issues 284, 413). |
| `caelumora-compaction/src/component/activity.rs` | The operation `compact` of `compaction` (issues 284, 645), and the activity it is invoked by: the agent compacts its context on its own once its context fills `threshold` of its model's context size. |
| `caelumora-compaction/src/component/mod.rs` | The component kind `compaction` (issues 269, 284, 464, 534): an agent's context compacted, on its own and when asked; configured with how full the context may be and how much of it is kept. |
| `caelumora-compaction/src/component/testing.rs` | What the tests of the component and of its facets share: the component with a strategy of a test, and what an agent's turn did before it compacts. |
| `caelumora-compaction/src/cut.rs` | Where an agent's transcript is cut for a compaction: the part replaced and the part kept. |
| `caelumora-compaction/src/lib.rs` | Compaction (issues 16, 464): an agent's context replaced by a shorter one when it grows too long for its model, as a plugin of the agent side (`plugin::CompactionPlugin`). |
| `caelumora-compaction/src/plugin.rs` | How compaction is joined to the kernel (issue 464): its texts, the `compaction` component and the strategies, and the strategy as a facet of which an agent has exactly one. |
| `caelumora-compaction/src/summary_compaction.rs` | The `summary_compaction` component: the older part of an agent's context summarised by its own model, which stands in its place, with what of what was given there the agent still needs. |
| `caelumora-compaction/src/testing.rs` | What the tests of the crate share: the texts, a strategy that answers as it is told, and a turn whose context can be compacted. |
| `caelumora-compaction/tests/compaction.rs` | Compaction through the whole kernel: its plugin joined to the world of the security suite - the ownership policy, recording what it is asked, and alice, bob and carol (`caelumora_kernel::testing`) - with the agents whose model runs here (`InternalAgents`). |

## caelumora-components

| File | Responsibility |
|---|---|
| `caelumora-components/src/builder.rs` | The builder of the components of a configuration (`ComponentBuilder`): it plans them with the bundles of its store and checks their credentials before it builds them as a graph. |
| `caelumora-components/src/lib.rs` | The builder of the components of a configuration (`ComponentBuilder`), and the service `components` that makes it with the lifecycle of the component bundles (`plugin`). |
| `caelumora-components/src/plugin.rs` | How the components are joined to a program: as the service `components` of the microkernel, which makes their builder (`ComponentsPlugin`). |
| `caelumora-components/src/testing.rs` | What tests share to build components without a program (`builder_of`): a builder over kinds bound by hand, no bundle stored and no secret known, and the context it builds in. |

## caelumora-content

| File | Responsibility |
|---|---|
| `caelumora-content/src/lib.rs` | Where binary content lies: the storages of content (`ContentStorage`), which keep bytes under keys and ask nothing, and the service `content` that makes them (`plugin`). |
| `caelumora-content/src/local.rs` | The `local` storage of content (`LocalContentStorage`): a file per key under a root on Caelumora's host. |
| `caelumora-content/src/plugin.rs` | How the storages of content are joined to a program: as the service `content` of the microkernel, over the backends the plugins bring. |

## caelumora-decision

| File | Responsibility |
|---|---|
| `caelumora-decision/src/lib.rs` | Choosing by a decision model (issue 403): the component kind `decision_policy`, a `ResponderPolicy` that asks one of the decision models the platform offers which agents should respond to a message (`policy`), and the plugin that registers it (`plugin`). |
| `caelumora-decision/src/plugin.rs` | How choosing by a decision model is joined to a program: as a plugin of the platform that brings the component kind `decision_policy` and its texts. |
| `caelumora-decision/src/policy.rs` | The `decision_policy` component (issue 403): a `ResponderPolicy` that asks a decision model which of the candidates should respond to what was said, by what it says and by how each candidate is introduced. |

## caelumora-domain

| File | Responsibility |
|---|---|
| `caelumora-domain/src/actor/envelope.rs` | An event on its way through a channel (`Envelope`): when it was sent, where and in which chain (`EventContext`, by the ids `EventId` and `SpanId`), whom it goes to, what is kept of it and how the pieces of a partial message become one (`absorb`) - and what an actor does with one it looks at in its inbox (`Pick`). |
| `caelumora-domain/src/actor/event.rs` | What happens in a channel as an actor sends it or is sent it (`ActorEvent`): messages and turns, commands, asks for approvals and questions - with why an actor is asked to answer (`RequestReason`), what an answer asked for again is about (`RetryTarget`), why an agent does not answer again (`RetryRefused`), and why the channel did not let an event in (`Rejection`). |
| `caelumora-domain/src/actor/mod.rs` | The actors of a channel: who they are, what passes between them, and how far each is in its work. |
| `caelumora-domain/src/actor/state.rs` | How far an actor is in its work (`ActorState`), as other tasks - the moderator, the channel - read it while the actor's run loop moves it on (`ProcessingStateHolder`). |
| `caelumora-domain/src/actor/testing.rs` | Contexts of events for the tests of this crate and of others, which write beside them only what they differ in. |
| `caelumora-domain/src/agent/attachments.rs` | The numbers an agent's transcript gives the attachments it holds (issue 282): how its model names them. |
| `caelumora-domain/src/agent/batch.rs` | What an agent was asked and is yet to answer (`Batch`, issues 269, 645): what the batches it took in asked before a person's request of an operation ended them, kept with its state so that a run that ends does not lose it. |
| `caelumora-domain/src/agent/branch.rs` | The branch of a thread of an agent's transcript as a piece of work reads it (issue 667): its entries, and what the model of the work is given of them - what an activity of the agent works on, a compaction say -, and what replaces its start when it is compacted (`BranchReplacement`). |
| `caelumora-domain/src/agent/channel_state.rs` | An agent in one channel as it is kept: its `AgentChannelState` - its record (`AgentChannelRecord`), its part of each thread - and the changes by which a store records it (`AgentChannelStateChange`). |
| `caelumora-domain/src/agent/mod.rs` | An agent: what it is made of, and what it keeps as it runs. |
| `caelumora-domain/src/agent/personality.rs` |  |
| `caelumora-domain/src/agent/record.rs` | What an agent saw and was given in one channel (issue 653): its `AgentChannelRecord` - the transcript, what its contexts name by digest, the numbers it gave attachments -, which the kernel reads of the agent and contexts are resolved from. |
| `caelumora-domain/src/agent/testing.rs` | Personalities and states of an agent to write beside, what it is asked (`asked_in`, `requested_operation`), and what the tests read of an agent's state past its API, for the tests of this crate and of others; agents stored with a personality of their own are `caelumora_store::testing::stored_agent`. |
| `caelumora-domain/src/agent/thread_state.rs` | What an agent keeps of one thread of its channel (`AgentThreadState`, issue 602): its turn there, at the step it stands at, what its model calls there used, and the membership it belongs to (issue 659). |
| `caelumora-domain/src/approval/mod.rs` | The approval of tool calls: who is asked and how their answers decide (`Approver`, `ApprovalStrategy`), what an approval asks (`Approval`, put to people as an `Inquiry` of `crate::inquiry`), and the answers to it and how it stands (`ApprovalVerdict`, `ApprovalDecision`, `ApprovalStatus`). |
| `caelumora-domain/src/approval/rule.rs` | The rules on tool calls: which calls a rule is about (`ToolMatcher`, `ArgumentMatcher`), where it applies (`Reach`), what it decides (`RuleDecision`) and how much of a call it covers (`Coverage`), why one is refused (`RuleError`), and the limits a rule is held to. |
| `caelumora-domain/src/approval/shell.rs` | Reading a bash command line for the rules on tool calls (issue 247): its simple commands, each as the words that run - or that it cannot be judged. |
| `caelumora-domain/src/chain.rs` | A chain of entries that is only appended to, each node carrying a digest over its entry and the digest before it (issue 48): every entry follows the one added before it. |
| `caelumora-domain/src/channel/history_access.rs` | How much of a channel's history a participant is given (`HistoryAccess`), and where the history they may read begins (`HistoryStart`). |
| `caelumora-domain/src/channel/mod.rs` | A channel of a session (`Channel`): its name, language and classification, who takes part in it and what of its history they read, how it is stored and asked for (`ChannelField`), and the events of its changes (`ChannelUpdateEvent`). |
| `caelumora-domain/src/channel/participant.rs` | Who is in a session or a channel, by reference: those who take part (`Participant`, issue 120), the actors that belong to a channel itself without taking part (`InternalActor`, issue 420), and those that left it (`FormerParticipant`, issue 164). |
| `caelumora-domain/src/channel/state.rs` | What a channel holds while it runs (`ChannelState`): its history and from where it holds it, who took part in it when and where, its threads, and what of it changed since it was stored (`ChannelStateChange`, issue 193). |
| `caelumora-domain/src/channel/testing.rs` | Channels and their states for the tests of this crate and of others, which write beside them only what they differ in. |
| `caelumora-domain/src/channel/thread.rs` | The threads of a channel (issue 557): the conversations within it, each named by its `ThreadId`, the channel's own line among them. |
| `caelumora-domain/src/command.rs` | User commands (issue 28): a line that starts with `/`, a command of the system or of an agent, such as `/help` or `/wakeup`. |
| `caelumora-domain/src/component.rs` | The bundles of components (`ComponentBundle`) that several configurations include by `kind: "ref"`, beside how components are written down, which is the factory's. |
| `caelumora-domain/src/confidentiality/classification.rs` | How sensitive a piece of information is and for whom it is meant (issue 133): a level of a fixed scale (`Confidentiality`) and an audience of compartments (`Compartment`), as the administrator configured them and which reads which (`Compartments`), and the one flow rule over them (`Classification::flows_to`). |
| `caelumora-domain/src/confidentiality/clearance.rs` | Who may see what (issue 133): a clearance a role grants (`Clearance`), and the bound of a reader - what flows into one of a set of classifications (`Clearances`, issues 654, 655). |
| `caelumora-domain/src/confidentiality/label.rs` | What set the label of a message (issue 170, `LabelCauses`): which of the classifications in its context made the label what it is. |
| `caelumora-domain/src/confidentiality/mod.rs` | Confidentiality (issue 133): who may know what - how sensitive a piece of information is and for whom it is meant, who is cleared for it, how far a reader reads it, and whether it leaves its owner at all. |
| `caelumora-domain/src/confidentiality/reading.rs` | How far a reader reads what lies at a place (issues 133, 134, 421): the places a copy goes between (`Place`) and the bound of a reading (`Reading`). |
| `caelumora-domain/src/confidentiality/testing.rs` | Classifications and compartments as the tests of this crate and of others write them. |
| `caelumora-domain/src/confidentiality/visibility.rs` | Who sees a part of what an actor produces (issue 133, `Visibility`): an ownership flag beside the classification, not a level of sensitivity. |
| `caelumora-domain/src/config.rs` | What a person writes for the program, and how it is read: the configuration (`AppConfig`) and its sections, YAML as the program reads it (`parse_yaml`), and the fields of what was written that the value read from it does not keep (`unread_fields`). |
| `caelumora-domain/src/content.rs` | References to binary content kept in a storage of content (issue 282): what is known of the content, how it is classified, and where its bytes lie. |
| `caelumora-domain/src/context/item.rs` | What a context is made of and what refers to it (issues 06, 47, 49): the items a model is given (`ContextItem`), the prompt parts and the knowledge they come from (`PromptRef`, `PromptPart`, `KnowledgeRef`, `KnowledgeSource`), and the references a turn keeps (`ContextRef`, `FrameRef`). |
| `caelumora-domain/src/context/mod.rs` | What an agent's model is given, and what is recorded of it (issues 06, 47, 49, 63; see `docs/AGENT-TURN.md`). |
| `caelumora-domain/src/context/profile.rs` | How an agent's model is to be given its context (issues 57, 63, 135, `ModelProfile`): which reasoning it is given again, where it keeps system messages, how the messages of others are marked and when they were written - and a message framed by these rules. |
| `caelumora-domain/src/context/resolver.rs` | How an agent's data in a channel is resolved into what a receiver is given (issues 47, 387, `ContextResolver`): the context a reference names, for its model's next call as for a message produced earlier, the conversation alone for a model to work on, and the transcript's messages for a remote agent that keeps its own conversation. |
| `caelumora-domain/src/context/testing.rs` | What the tests of the context's parts share: a message saying a text. |
| `caelumora-domain/src/course/call.rs` | Where a person's call of one of the agent's operations stands (`CallStep`, issue 645): being made, its one tool step, or made - a course of its own, which no model step can be taken for. |
| `caelumora-domain/src/course/mod.rs` | How an agent's turn goes (`Course`, issue 668) - the plain loop of model calls and tools, a plan worked through step by step, each holding its own part of the turn's stored state, or a person's call (`CallStep`, issue 645). |
| `caelumora-domain/src/course/tool_step.rs` | The calls of the model's last answer as a step of a turn (`ToolStep`, issue 83), and how each goes from waiting for a person or being ready to its result: decided, answered, declined, left unanswered, started, recorded, skipped, abandoned, or answered as its turn is resumed (issue 687). |
| `caelumora-domain/src/course/turn_loop.rs` | A loop of model calls and tools (`Loop`, issue 668): the plain loop of a turn, or that of a step of its plan or of its final answer - what it counted since it began, the step that comes next (`LoopStep`), and how it goes on (issue 688): asking the model within its limit, trying an activity once before each call, entering the tool step of the model's last answer and leaving it once every call has its result. |
| `caelumora-domain/src/digest.rs` | Content digests (issue 06): SHA-256 hashes that identify what an agent saw - a chain of messages, a prompt - by their content. |
| `caelumora-domain/src/event.rs` |  |
| `caelumora-domain/src/external_agent.rs` | What Caelumora keeps of an external agent (issue 179): an agent that runs elsewhere and takes part in a channel through an `ExternalAgentActor`. |
| `caelumora-domain/src/group.rs` | A group (issues 286, 304): a list of actors that an access list names as one subject (`Subject::Group`), so that what is shared with a team, or with whoever takes part in a session or a channel, follows who belongs to it without a copy of its members in every list. |
| `caelumora-domain/src/history/filter.rs` | What a page of a history is filtered by (issues 421, 451): an item as it is kept to be judged (`KeptItem`) - the item as it is recorded, its position, how far it is seen and the thread it happened in -, the fields of it a filter names (`HistoryField`), and the conditions over them (`Filter<HistoryField>`): what a reader may be given of each entry (`Filter::seen_by`, as `Recorded::as_seen_by` decides it, issue 417), the messages of one sender, those heard, those of a classification the reader may copy - conditions as data, so that a database answers them as a `WHERE`. |
| `caelumora-domain/src/history/mod.rs` | The history of a channel (issues 06, 417): the chain of what happened in it - messages said, each of an agent's own with what it was produced from, reclassifications (issue 133), changes to what was said (issue 234), where the steps of a plan began (issue 263), how turns ended (issue 258) and who joined or left (issue 408) - read into the messages as they stand (issue 197). |
| `caelumora-domain/src/history/reader.rs` | Who reads a channel's record and where they stand in it (issues 223, 417, 651): the reader, who is given what of an envelope they may see, from the history or live (`Reader`), how a participant takes in its channel (`Takes`), the positions delivered to them (`Heard`), and where they took part (`Attended`, issue 557). |
| `caelumora-domain/src/history/recorded.rs` | What happened in a channel as it is recorded (issue 417, `Recorded`): the envelope it came in, as the history records its event (issues 223, 650), whose word it was and whom it went to - as a moderator decides it (`Audience`), resolved as it is recorded (`Recipients`) -; and what a reader is given of it (`Recorded::seen_by`, `Recorded::as_seen_by`). |
| `caelumora-domain/src/history/standing.rs` | What a history folds as it is written (issues 379, 417, 657): its items as they stand - every message with every change since folded into it (`StandingItems`) - and who took part when and where (`Attendance`), both taken from the chain node by node and made anew from it at any time; what a store keeps of them is told by `HistoryFold`, the history's `Fold`. |
| `caelumora-domain/src/history/testing.rs` | What the tests of several crates read of a history held in memory, and how they record in it by hand (issues 392, 599): its items and messages as they stand, what a message was produced from, and what happened, recorded without an envelope of its own where a context says. |
| `caelumora-domain/src/inquiry.rs` | A tool call that waits for people (issue 648): put to them as an `Inquiry` - for their approval before it runs, or for their answers to the questions its tool asks - and answered by them: what a person replies (`InquiryReply`), made by their actor into their answer (`Answer`). |
| `caelumora-domain/src/intern.rs` | Names read back as `&'static str` (issue 323): the name of an `EntityKind` and of a custom `EntityChange` are constants of the code that defines them, and an event that comes from another instance (issue 122) names them as text. |
| `caelumora-domain/src/kept.rs` | Values kept once by digest (issues 47, 137, 426): the texts of an agent's prompt parts, the sets of tools its model was offered and the frames of its contexts, which the messages in its history point to. |
| `caelumora-domain/src/ledger.rs` | A ledger: entries of text that are added, updated, removed and reclassified, kept as a chain of those changes with the numbers handed out for new entries. |
| `caelumora-domain/src/lib.rs` | The domain: its entities, the values and messages they hold, and the rules about them, which every crate of a subject builds on (docs/ARCHITECTURE.md). |
| `caelumora-domain/src/lock.rs` | `Key`: what a procedure locks, an object of the logical graph named by its path from the top. |
| `caelumora-domain/src/macros.rs` | Macros for defining common types in Caelumora. |
| `caelumora-domain/src/mention.rs` | `@`-mentions: addressing a channel participant by its handle (see issue 29). |
| `caelumora-domain/src/message.rs` | Messages: what an actor says in a channel - its text, its reasoning, its attachments, its tool calls and results -, with the rules by which a message is heard, published, modified, reclassified, fitted into its channel and taken back, and goes on as it streams in, and what a model's calls report and use (`CallMeasures`, `TokenUsage`). |
| `caelumora-domain/src/operation/access.rs` | What the call of an operation reads and writes (`Accesses`, issue 667), and when two calls conflict: when one of them writes what both name. |
| `caelumora-domain/src/operation/description.rs` | What an operation says of itself (issue 645): `OperationDescription`, one for a tool and a command alike - its name and short forms, its texts for a person and for a model, what it takes, and how its calls are approved, shown and classified. |
| `caelumora-domain/src/operation/invoker.rs` | Who invoked a call of an operation, and who may (issue 645): its agent's model, a person by a command, or the agent of its own accord (`Invoker`); anyone, or the model or a person alone (`Invokers`). |
| `caelumora-domain/src/operation/mod.rs` | What an operation is, what it takes, who may invoke it and invoked a call of it, and what it declares of its calls - who sees them, how they are shown, what they touch (issue 645): one description for a tool and a command alike (`OperationDescription`, `description`), its parameters, in the order a line gives them, each with what a person types and a model is told of it, who may invoke it (`Invokers`) and the `Invoker` of a call; who sees its calls (`visibility`), how they are shown (`presentation`), what a call reads and writes (`access`, issue 667). |
| `caelumora-domain/src/operation/presentation.rs` | How a frontend shows the calls of an operation (`CallPresentation`, issue 165), as its description declares it (issue 645). |
| `caelumora-domain/src/operation/value.rs` | The schema of a value an operation takes (issue 645): its type and description, and of an object or an array what it holds, as JSON Schema writes it for a model (`ValueSchema`) - built, described by the texts of the prompt catalogue, or read of a JSON Schema a remote side gives -, and the language a string is written in (`ArgumentLanguage`). |
| `caelumora-domain/src/operation/visibility.rs` | Who sees the calls of an operation (`CallVisibility`, issues 54, 133, 281), as its description declares it (issue 645). |
| `caelumora-domain/src/plan.rs` | A plan an agent's turn works through step by step (issue 263): what `create_plan` proposes, and where a plan in play stands - kept by the turn's course (`Course::Plan`, issue 668). |
| `caelumora-domain/src/privacy.rs` | Privacy between sessions (issue 134): a session as privacy sees it (`SessionPrivacy`), and the policy it chose (`PrivacyConfig`); the policies themselves, whom a session lets read what was said in it, are `caelumora-security`'s (issue 517). |
| `caelumora-domain/src/project.rs` | A project (issue 467): the bracket above a session that holds what outlasts one piece of work - its results - and the name space they are found in. |
| `caelumora-domain/src/prompt_catalogue.rs` | The texts given to models (issue 57): prompt parts, and whatever else a model is told in prose, kept as templates apart from the code that fills them in, so that a text can be tuned without a change of code. |
| `caelumora-domain/src/query/field.rs` | What a condition of a query names and compares (issue 293): a field of a kind - a path into the document as it is serialized (`Field`, `FieldPath`, `NoField`) - and a value in the forms serde writes (`FieldValue`), made without serde, so that making a condition cannot fail. |
| `caelumora-domain/src/query/filter.rs` | The condition of a query (issue 293, `Filter`): purely declarative, judged here on a document as it is serialized, as a database judges it in a `WHERE`. |
| `caelumora-domain/src/query/mod.rs` | Queries of a store's lists (issue 293): a declarative condition, a limit and a cursor, which a store evaluates in memory and a database could push into a `WHERE` clause. |
| `caelumora-domain/src/query/testing.rs` | What the tests of the kinds whose values a query compares share. |
| `caelumora-domain/src/question.rs` | Questions a tool asks a person before it runs, and the answers it runs with (issue 165): the contract between the tool that asks, the kernel that waits for the answers, and the frontends that show the questions and send the answers. |
| `caelumora-domain/src/remote.rs` | Where a remote system is reached and how one authenticates there - the `endpoint` that `mcp_server`, `openapi_server`, `a2a_agent` and `web_search` are given in their `params` and a model of Ollama, a decision model or a storage of workspaces in its configuration (issues 179, 188, 251, 252, 520, 544, 551) - and how it is shown in messages: without what may carry a credential. |
| `caelumora-domain/src/removal.rs` | Deleting marks (issue 164): what a user deletes stays stored with a `Removal` - which deletion, who and when - and is hidden from every read of the stores except those that ask for what was deleted. |
| `caelumora-domain/src/role.rs` | Roles (issues 23, 133, 142): what someone is in the organisation, as the administrator configures it - each role with a stable id, the name it is written by, and the clearances it grants. |
| `caelumora-domain/src/scope.rs` | `Scope`: where something lies, and what a `Holder` of a scope holds. |
| `caelumora-domain/src/secret.rs` | What is read of a secret, and how reading one fails (issue 516): the secrets bound to one name (`Secrets`), which a component that talks to a remote system resolves its credential by, by what names it (`SecretRef`, issue 310). |
| `caelumora-domain/src/security/attributes.rs` | What an entity carries of who may reach it (issues 11, 23): its owner and its access list, and what a policy learns besides of the groups the list names. |
| `caelumora-domain/src/security/mod.rs` | What an entity carries of who may reach it, and what a refusal says (issues 11, 23, 304): `SecurityAttributes` (`attributes`) - its owner and its access list of `Subject`s and their `Grant`s - and `Refused` (`refused`), an action refused, as the error it ends in carries it. |
| `caelumora-domain/src/security/refused.rs` | `Refused`: an action the policy refused, as the error it ends in carries it. |
| `caelumora-domain/src/security/testing.rs` | Actors and the attributes that share an entity with them, as the tests of this crate and of others write them. |
| `caelumora-domain/src/session.rs` | A session (issue 88): the container of one interaction - who takes part, its channels, how private it is, the workspace it is done in and the project its results go to - and its changes. |
| `caelumora-domain/src/snapshot.rs` | Sessions and channels as one viewer sees them at one moment (issue 80): what a client lists and offers, taken by the kernel's views (`session::view`) for running and stopped sessions alike, and only of what the viewer may read. |
| `caelumora-domain/src/store/mod.rs` | What the domain says of being stored. |
| `caelumora-domain/src/store/state.rs` | What a state is to the `StateStore` (issue 657): its kind and where it lies (`StateKind`, `StateKey`, and of a part of it `PartKey`), its document, journaled (`Journaled`), and the parts it keeps apart from it (`Part`) - chains, with what each folds as it is written (`Fold`), and values kept by digest -, each written by what it added since it was stored and loaded as far as its holder holds it, through what a store keeps of it (`ChainReader`). |
| `caelumora-domain/src/store/testing.rs` | What the domain's tests check a journaled state (`Journaled`) by: as a store holds it (`stored`), and what its changes replay onto (`replayed`). |
| `caelumora-domain/src/template.rs` | Session templates: what a session is made of - its participants and channels - before there is one. |
| `caelumora-domain/src/testing.rs` | What the tests of every crate wait by for what a task of its own brings about: `eventually`. |
| `caelumora-domain/src/text.rs` | Texts measured in characters, not bytes: shortening one where it must stay short (issue 619). |
| `caelumora-domain/src/tool/call.rs` | A call of a tool as it is recorded (`ToolCall`), how it ended (`ToolCallResult`, `ToolResultStatus`) with what its tool gave its model (`ToolContent`), and where it stands while its turn runs (`ToolCallState`, `ToolCallStatus`). |
| `caelumora-domain/src/tool/mod.rs` | Tools as a model is offered them in sets and their calls as they are recorded: the `ToolSet` of a provider, a `ToolCall` and how it ended (`ToolCallResult`) - with what its tool gave its model (`ToolContent`) -, and where a call stands while its turn runs (`ToolCallState`). |
| `caelumora-domain/src/transcript.rs` | An agent's transcript (issue 50): the tree of messages its context is built from, a branch for every thread (issue 602), their modifications and revocations (issue 234) and how each of its turns ended (issues 145, 258), where a compaction's part of a branch ends (issue 387) and who joined or left its channel (issue 408), as what happened (issue 197). |
| `caelumora-domain/src/turn.rs` | The working state of an agent's turn (issue 85): what one turn of an agent run here is and what it has produced and staged so far, stored with the agent's `AgentChannelState` while it runs. |
| `caelumora-domain/src/user.rs` | A user: their record, what they say of themselves, and how far they have read in each channel. |
| `caelumora-domain/src/value/identifier.rs` | What the configuration names things by (issue 512): `Identifier`, lower case letters, digits, `_` and `-` - a variant of the texts. |
| `caelumora-domain/src/value/language.rs` | The language a conversation is held in (issue 56): `Language`, a BCP 47 tag such as `de` or `en-GB`. |
| `caelumora-domain/src/value/mod.rs` | Values with rules (issue 248): a field whose text may only be what its rules allow has a type of its own, made only through its constructor and checked again when it is read - so that it cannot hold anything else, wherever it comes from. |
| `caelumora-domain/src/value/name.rs` | Names that things are looked up by (issue 177): `Name`, and `ScopedName` for what is found by name within its scope - and a session's, which it could be looked up by (issue 248). |
| `caelumora-domain/src/value/operation_name.rs` | What an operation is called (issues 560, 645): `OperationName`, its words from its group to itself, by which a person types it as a command and a model is offered it as a tool, joined by `_` - a variant of the identifiers. |
| `caelumora-domain/src/value/origin.rs` | Where a request is sent (issue 310): `Origin`, the scheme, host and port of an `http` or `https` URL - a variant of the texts. |
| `caelumora-domain/src/value/secret_ref.rs` | What names a secret (issue 310): `SecretRef`, its vault and its key, written `vault/KEY` - a variant of the texts. |
| `caelumora-domain/src/value/text.rs` | Free text people write for others to read (issue 248): `Text<R>`, checked alike wherever it comes from - not empty, not of whitespace alone, bounded in length, and without control characters that could break out of where it is placed - and kept exactly as written: it is checked, not changed. |
| `caelumora-domain/src/value/time_zone.rs` | The time zone a session is held in (issue 424): `TimeZone`, an IANA name such as `Europe/Berlin`. |
| `caelumora-domain/src/work.rs` | A piece of work of an agent (issues 85, 211, 212): what it is done in and as, whether it is a turn of an agent run here (`TurnState`) or an exchange of an external agent with its remote agent and the task it may begin (`OpenTask`). |
| `caelumora-domain/src/workspace/mod.rs` | A workspace (issue 253): a tree of files that belongs to a user and is attached to sessions, where the people and agents of the channels that may use it share it (issue 251, decision 10). |
| `caelumora-domain/src/workspace/process.rs` | Where a process of a workspace's shell stands (`ProcessStatus`), and what it printed since an offset (`ProcessState`) - as the shell answers it, a shell tool gives it its model and the REST API answers it. |

## caelumora-entity

| File | Responsibility |
|---|---|
| `caelumora-entity/src/compensation.rs` | What can be taken back (`Compensation`), the log of the steps a change of several steps did, undone the last first if a later one fails (`CompensationLog`), and what a step did with how it is taken back (`Compensated`). |
| `caelumora-entity/src/controller.rs` | The controllers this instance shares of one kind (`SharedControllers`). |
| `caelumora-entity/src/dependent.rs` | What goes with an entity unconditionally, in the system's name: its dependents. |
| `caelumora-entity/src/document.rs` | The document a controller is the one writer of, and the `Writing` of a change of it. |
| `caelumora-entity/src/lib.rs` | The machinery every kind of entity is built on: its lifecycle, the writing of its document, the registry of its live objects and the shared controllers of a kind. |
| `caelumora-entity/src/lifecycle.rs` | `Lifecycle`: the lifecycle of one kind of document as its manager carries it out. |
| `caelumora-entity/src/registry.rs` | `LiveRegistry`: the objects of one kind this instance holds live and shares among all that use them, by id. |
| `caelumora-entity/src/scoped.rs` | What lies in a scope goes with what holds it. |
| `caelumora-entity/src/testing.rs` | What the tests of the machinery and of the kinds built on it make their lifecycles by and hear announcements through. |

## caelumora-events

| File | Responsibility |
|---|---|
| `caelumora-events/src/bus.rs` | The event bus: what happens to entities, delivered to each subscriber that follows it and may read it, in the order it was published. |
| `caelumora-events/src/lib.rs` | The event bus of the platform: what happens to entities, announced to whoever follows them and may read them. |
| `caelumora-events/src/plugin.rs` | How the event bus is joined to a program: as one service of the microkernel. |

## caelumora-factory

| File | Responsibility |
|---|---|
| `caelumora-factory/src/backend.rs` | The backends of a service: how one is configured (`BackendConfig`), the factories of its types (`Backends`), those a plugin brings (`BackendFactories`), the backends made of what the configuration names (`NamedBackends`), and why one could not be made (`BackendError`). |
| `caelumora-factory/src/component/config.rs` | How components are written down (`ComponentConfig`): the descriptors of a configuration, each with its kind, its params and its fail policy. |
| `caelumora-factory/src/component/container.rs` | The graph of a configuration's components (`Graph`): each component built when it is asked for, the rest in the order of the configuration, and the defaults of the singles. |
| `caelumora-factory/src/component/mod.rs` | What a component is declared, configured and built as (`ComponentKind`): its kind with its factory and the parameters it takes, and what a component is built with and held as. |
| `caelumora-factory/src/component/plan.rs` | The plan of a configuration's components (`ComponentPlan`): its entries resolved and checked against the kinds of a registry, before anything is built. |
| `caelumora-factory/src/component/registry.rs` | The registry of component kinds (`ComponentRegistry`): what each kind provides and needs, and how a component of a kind is built. |
| `caelumora-factory/src/component/testing.rs` | What tests share to build components (`Named`): facets, kinds of components that provide them, descriptors, configurations and bundles, and the graph of a configuration. |
| `caelumora-factory/src/error.rs` | What making, registering and finding a backend or a component fails with (`FactoryError`), as far as it is not the made thing's own. |
| `caelumora-factory/src/lib.rs` | What makes a backend or a component of its configuration (`Params`, `Backends`, `component`), generic in what it makes. |
| `caelumora-factory/src/params.rs` | The parameters a backend or a component is configured with, read and checked. |
| `caelumora-factory/src/registration.rs` | What is registered of one sort, each under its key once, with who registered it (`Registrations`, `Registrar`). |
| `caelumora-factory/src/service.rs` | The services a backend or a component is made with, found by their type. |
| `caelumora-factory/src/type_map.rs` | Values by their type: the facets a component provides, the services of the kernel, the stores a backend opened. |

## caelumora-functions

| File | Responsibility |
|---|---|
| `caelumora-functions/src/calculator.rs` | The `calculator` component: a function that evaluates mathematical expressions. |
| `caelumora-functions/src/echo.rs` | The `echo` component: a function that gives back what it is given, for testing. |
| `caelumora-functions/src/lib.rs` | Operations that need no host (issue 645): the component kinds (`calculator`, `echo`) whose functions an agent's model calls as tools and a person gives as commands, the texts they are described by (`texts_of`), and the plugin of the agent side that joins them to the kernel (`plugin`). |
| `caelumora-functions/src/plugin.rs` | How the functions are joined to the kernel (issue 645): their texts and the component kinds `calculator` and `echo`. |
| `caelumora-functions/src/testing.rs` | What the tests of the functions share: their texts, and a function found by its name. |
| `caelumora-functions/tests/functions.rs` | The functions in the world of the security suite (issue 645): given by a person as commands where they are configured among them. |

## caelumora-groups

| File | Responsibility |
|---|---|
| `caelumora-groups/src/controller.rs` | `TeamController`: the one writer of a team's attributes (issue 677), its name and its members, writing it as stored, since nothing holds a team live (`StoredDocument`). |
| `caelumora-groups/src/lib.rs` | Groups: the teams users make, and the groups that sessions, channels and projects keep of who belongs to them; and the service `groups` that makes their manager (`plugin`). |
| `caelumora-groups/src/manager.rs` | `GroupManager`: making, deleting, restoring and purging teams, and handing out their controllers. |
| `caelumora-groups/src/participants.rs` | `ParticipantGroups`: the groups of the participants of a session or a channel, and of the members of a project, as a dependent part of its lifecycle and of its documents. |
| `caelumora-groups/src/plugin.rs` | How the groups are joined to a program: as the service `groups` of the microkernel, which tells the policies who belongs to a group. |
| `caelumora-groups/src/spec.rs` | `GroupSpec`: what a new team should be, as it was asked. |
| `caelumora-groups/src/testing.rs` | What the tests of the groups and of the controllers whose groups they keep make on their own: a store of groups that fails when told to (`FailingGroups`), and the manager and the groups of participants past the service (`GroupManager::permitting`, `ParticipantGroups::permitting`). |

## caelumora-kernel

| File | Responsibility |
|---|---|
| `caelumora-kernel/src/component/mod.rs` | What a plugin names of components through the kernel (`ComponentRegistry`): the registry it registers its kinds with, and the kinds of a `ref` and of a default. |
| `caelumora-kernel/src/component/testing.rs` | What tests share to build components (`built`): for the tests of a kind that a plugin of the agent side or of the platform registers, a component of it built through a kernel. |
| `caelumora-kernel/src/dependent.rs` | The dependents of the kernel's kinds, the kernel's own. |
| `caelumora-kernel/src/error.rs` | Turning errors into messages that may be shown to users (issue 02). |
| `caelumora-kernel/src/kernel/acting.rs` | In whose name something acts or is built (`Acting`): what the kernel builds the context of each call from, never handed in by whoever acts. |
| `caelumora-kernel/src/kernel/actor.rs` | `ParticipantRuntime`: what the actor of a participant runs with in its channel (issue 69), made by the kernel of the participant, and asking the kernel in its name. |
| `caelumora-kernel/src/kernel/agent.rs` | `AgentRuntime`: the kernel's implementation of the interface it gives the actor of an agent (`caelumora_api::runtime::ActorRuntime`, issue 516). |
| `caelumora-kernel/src/kernel/builder.rs` | `KernelBuilder`: what makes the `Kernel` of a process, of its own services and managers and of what the plugins of either trust bring. |
| `caelumora-kernel/src/kernel/call_policy.rs` | `CallPolicy`: the policy of calls (issue 645, T9.4 of the architecture review) - what the kernel decides of a call an agent's work makes: whether the access policy lets it be called (`CallTool`), what the strongest rule of the system, the session and the channel decides of it (issue 13), whether a person who invoked it agreed to it by invoking it, and else whether a person is asked - by a rule, its invoker or its tool's own flag - and could be. |
| `caelumora-kernel/src/kernel/channel.rs` | `ChannelRuntime`: what a channel is built with (issues 360, 361), and the one source of the runtimes of its participants. |
| `caelumora-kernel/src/kernel/directories.rs` | How the kernel tells an agent's work where the stores keep its session and its channel on the host (issue 577): an extension of the kernel's, the reader `StoreDirectoriesReader`, found as it is bound from the `StoreDirectories` made beside the entity store, where its type has them. |
| `caelumora-kernel/src/kernel/extension.rs` | The extensions of the kernel (issue 516): what a plugin, or the kernel itself, binds to the session of an agent's work as the work reads it - a reader, which the work reads by, or a writer, which it acts by -, each a service made from that reading, so that it acts in the work's context. |
| `caelumora-kernel/src/kernel/mod.rs` | The kernel: what everything in a process shares, built once, and the runtimes it gives a channel and an actor. |
| `caelumora-kernel/src/kernel/plugin.rs` | How the kernel is joined to a program: as services of the microkernel. |
| `caelumora-kernel/src/kernel/work.rs` | `AgentWork`: the kernel's implementation of a piece of work of an agent as the agent side is given it (`caelumora_api::runtime::WorkRuntime`, issue 644). |
| `caelumora-kernel/src/lib.rs` |  |
| `caelumora-kernel/src/lock/mod.rs` | `KernelExecutor`: the lock service's executor bound to the kernel, which the kernel's procedures are carried out in. |
| `caelumora-kernel/src/lock/testing.rs` | What the tests of procedures share: a procedure that holds a key until it is let go, against which a test sees which keys another procedure locks, and how - or keeps one waiting, as a plugin's test keeps its procedure. |
| `caelumora-kernel/src/project/mod.rs` | The procedures of projects, which hold a shared one with the sessions in it (`procedure`). |
| `caelumora-kernel/src/project/procedure.rs` | The procedures of a project's lifecycle (issue 593): deleting, restoring and purging a shared one, with the sessions that lie in it and what lies in its scope, by the lifecycle the `ProjectManager` holds, and lifting a session's own into a shared one. |
| `caelumora-kernel/src/scoped.rs` | The holders of the scopes of the kernel's kinds, named once (`scope_holders`). |
| `caelumora-kernel/src/seed.rs` | Demo data a binary puts into its stores at startup (issue 105): the files `AppConfig::seed` names - a directory naming the files in it -, each holding component bundles, personalities and session templates as the stores keep them (`examples/seed`), and the sections of the plugins, the skills among them (issue 323). |
| `caelumora-kernel/src/session/actor/approval.rs` | `ApproverActor`: the actor that decides the approvals the agents of its channel ask for, by the answers of those taking part who may approve (issues 14, 81). |
| `caelumora-kernel/src/session/actor/delegate.rs` | The delegate of a thread (issue 557): the kernel's internal actor that carries what is delegated into a thread - each brief given its recipient to read, one at a time - and brings what came of it back to its giver, given to read where the thread was opened. |
| `caelumora-kernel/src/session/actor/kinds.rs` | The kinds of agent a program runs (`AgentKinds`), and what builds an agent's actor and its components by them (`AgentBuilder`). |
| `caelumora-kernel/src/session/actor/mod.rs` | The kernel's own actors of a channel, their outboxes (`OutboxManager`), and the building of an agent's actor by its kind (`AgentBuilder`). |
| `caelumora-kernel/src/session/actor/outbox.rs` | The outboxes of actors, which outlive their runs (issue 386): what an actor shows its user what happens in a channel through, which whoever follows the channel keeps while the channel is stopped, and which the actor of the next run shows to again. |
| `caelumora-kernel/src/session/actor/user.rs` | `UserActor`: a user's actor in a channel, through which what they say, run and answer goes, and through whose outbox a frontend follows the channel for them (`ChannelWatch`, issue 386). |
| `caelumora-kernel/src/session/actor/user/open_inquiries.rs` | The inquiries shown to a user that are open, as their actor keeps them (issues 165, 594, 603, 648): what waits for them, and what they may answer and in which thread. |
| `caelumora-kernel/src/session/attachment/cache.rs` | The content of attachments held in memory for the models given it along (issue 282): every model call gives a model every image of its context again, which is read from a storage once. |
| `caelumora-kernel/src/session/attachment/manager.rs` | The `AttachmentManager`: what is uploaded or copied for a message - checked, kept and waiting for the message that claims it - or given a model by a tool, what a message may carry as its channel admits it, and the content of an attachment for a download or for a model given it along. |
| `caelumora-kernel/src/session/attachment/mod.rs` | What messages carry besides their text (issue 282): the one owner of the content of attachments, the `AttachmentManager` - what is uploaded for a message not yet sent, what a message claims as its channel admits it, what a tool gave its model (issue 512), what is read for a download or given a model along - held in memory for its next calls -, and what goes with a channel purged. |
| `caelumora-kernel/src/session/channel/actors.rs` | The actors of a channel's participants and the handles by which a mention names them, kept together (`ChannelActors`): read from anywhere, changed by the channel alone. |
| `caelumora-kernel/src/session/channel/control.rs` | Controlling the actors of a channel: cancelling, waking, interrupting and stopping them. |
| `caelumora-kernel/src/session/channel/controller.rs` | `ChannelController`: the one writer of a channel's document in this instance. |
| `caelumora-kernel/src/session/channel/delegation.rs` | Delegating into the threads of a running channel (issue 557): a brief given by a thread's delegate to its recipient, and what came of it brought back to its giver where the thread was opened - each thread's delegation kept in the channel's state, which its `ChannelStateController` writes. |
| `caelumora-kernel/src/session/channel/directory.rs` | `ActorDirectory`: the users and agents the sessions name, resolved to what they are in this instance. |
| `caelumora-kernel/src/session/channel/door.rs` | The door of a running channel: whether what an actor sends may enter it, and as what (issues 304, 516, 567, 658) - the one way what an actor sends reaches a moderator (`Admitted`). |
| `caelumora-kernel/src/session/channel/history.rs` | Where a participant takes part in a channel's history and what part of it they see, read from the store: the history a participant may read begins at a position, and it is read in pages from its end only as far back as is needed; whose attendance is still open is what a channel reconciles as it is built. |
| `caelumora-kernel/src/session/channel/inbox.rs` | An actor's inbox in its channel (issue 223): a bounded queue of the envelopes the channel delivers live, and behind it the channel's history, which the inbox reads from wherever the queue fell short. |
| `caelumora-kernel/src/session/channel/invocations.rs` | The requests to invoke an operation of an agent that the channel's door admitted (issue 645): what the kernel checks a call a person invoked against - who invoked it, of which agent, which operation and with what arguments -, rather than take the agent side's word for it. |
| `caelumora-kernel/src/session/channel/live_state.rs` | `LiveState`: a state a controller is the one writer of, as it stands (issue 658), and the `StateWriting` of a change of it. |
| `caelumora-kernel/src/session/channel/mod.rs` | The channels of a session: the one writer of each one's document and state, whether it runs or not, and the `ChannelLoop` of one that runs. |
| `caelumora-kernel/src/session/channel/participants.rs` | The participants of a running channel: their actors started and ended, taken into further threads and let go from one (issue 602), following whether their agents exist, their mentions, and finding them by name. |
| `caelumora-kernel/src/session/channel/participation.rs` | `Participation`: the decisions on participants - whether one may run, take part in a channel, and act for whom, by its own act or as its owner. |
| `caelumora-kernel/src/session/channel/resolved.rs` | `ResolvedParticipant`: a participant as a document names it, resolved to what it is in this instance - what its actor is built from, and what its context and clearances follow from. |
| `caelumora-kernel/src/session/channel/run.rs` | The run loop of a channel: starting and stopping its actors, admitting, routing, recording and appending to the history what they send. |
| `caelumora-kernel/src/session/channel/running.rs` | The tasks of the actors a channel's `run` runs, with their inboxes (issue 689): started, delivered to, let leave and waited for by `run` alone, whose `JoinSet` they end with (issue 91). |
| `caelumora-kernel/src/session/channel/spec.rs` | What a caller chooses of a new thread of a channel: `ThreadSpec`, taken by `session::procedure::thread::Open` and `session::procedure::thread::open`, which take its founders in, and by `ChannelLoop::open_thread`, which opens it at its origin with its circle. |
| `caelumora-kernel/src/session/channel/state_controller.rs` | `ChannelStateController`: the one writer of a channel's state - its history, its threads and their delegations (issue 658). |
| `caelumora-kernel/src/session/channel/states.rs` | `ChannelStates`: the states of the channels in this instance, written by one controller each. |
| `caelumora-kernel/src/session/channel/testing.rs` | What the tests of a running channel share (issue 370): those of the kernel, which run scripted agents (`testing::ScriptedAgents`), and those of the agents' logic, which run real ones - a channel of alice and her agent, started, and what is waited for in it. |
| `caelumora-kernel/src/session/channel/testing/listener.rs` | A test actor that tells what is delivered to it (issue 689): for the tests of the channel's run loop and of the tasks it runs, which read what reaches an actor as it reaches it. |
| `caelumora-kernel/src/session/channel/tests/commands.rs` | The user commands in a running channel - `/help`, `/agent wakeup`, `/agent cancel`, `/participant nudge`, `/participant add`, `/agent create`, `/agent usage` - and the nudges they ask for. |
| `caelumora-kernel/src/session/channel/tests/mod.rs` | The tests of `ChannelLoop` itself, and the fixtures of every test of a running channel. |
| `caelumora-kernel/src/session/channel/tests/threads.rs` | Who takes part in a thread of a running channel (issue 602): whom a thread draws in - whoever says something in it, and whom it mentions by name -, nobody where its circle is closed, and what taking someone in and closing a thread make of someone drawn in meanwhile. |
| `caelumora-kernel/src/session/channel/thread.rs` | A thread of a running channel (issue 557): what decides whom the events that happen in it go to and who is asked to respond in it. |
| `caelumora-kernel/src/session/channel/threads.rs` | Opening and closing the threads of a running channel (issue 557): a thread is opened at a message of another, with its founders, closed once nobody takes part in it any more, and built again from the channel's state as the channel starts - with the checks that ask it, of the channel's state, whether the channel runs or not (issue 659). |
| `caelumora-kernel/src/session/channel/user_states.rs` | The states of the users in channels, each reached by that user alone (`UserChannelStates`), and written by one controller (`UserChannelStateController`), which is had from there alone. |
| `caelumora-kernel/src/session/channels.rs` | The channels of a running session: finding them, adding and removing them as they run, and holding those that do not run. |
| `caelumora-kernel/src/session/command/agent/cancel.rs` | The built-in `/agent cancel` command (issue 611), `/cancel` for short. |
| `caelumora-kernel/src/session/command/agent/create.rs` | The built-in `/agent create` command (issues 555, 560). |
| `caelumora-kernel/src/session/command/agent/delete.rs` | The built-in `/agent delete` command (issue 560). |
| `caelumora-kernel/src/session/command/agent/list.rs` | The built-in `/agent list` command (issue 560). |
| `caelumora-kernel/src/session/command/agent/mod.rs` | The built-in command group `agent` (issue 560): the commands on the agents of a session - `agent list`, `create`, `delete`, `wakeup`, `cancel` and `usage` -, contributed by one component, one file per command. |
| `caelumora-kernel/src/session/command/agent/usage.rs` | The built-in `/agent usage` command (issue 573): how full the contexts of the channel's agents are, and what their calls used. |
| `caelumora-kernel/src/session/command/agent/wakeup.rs` | The built-in `/agent wakeup` command (issues 28, 560), `/wakeup` for short. |
| `caelumora-kernel/src/session/command/channel/briefing.rs` | The built-in `/channel briefing` command (issue 560). |
| `caelumora-kernel/src/session/command/channel/create.rs` | The built-in `/channel create` command (issue 560). |
| `caelumora-kernel/src/session/command/channel/delete.rs` | The built-in `/channel delete` command (issue 560). |
| `caelumora-kernel/src/session/command/channel/describe.rs` | The built-in `/channel describe` command (issue 560). |
| `caelumora-kernel/src/session/command/channel/join.rs` | The built-in `/channel join` command (issue 560). |
| `caelumora-kernel/src/session/command/channel/leave.rs` | The built-in `/channel leave` command (issue 562). |
| `caelumora-kernel/src/session/command/channel/list.rs` | The built-in `/channel list` command (issue 560). |
| `caelumora-kernel/src/session/command/channel/mod.rs` | The built-in command group `channel` (issue 560): the commands on the channels of a session - `channel list`, `describe`, `create`, `delete`, `join`, `leave`, `rename`, `summary` and `briefing` -, contributed by one component, one file per command; `channel notes` is the notes plugin's (issue 607). |
| `caelumora-kernel/src/session/command/channel/rename.rs` | The built-in `/channel rename` command (issue 560). |
| `caelumora-kernel/src/session/command/channel/summary.rs` | The built-in `/channel summary` command (issue 560). |
| `caelumora-kernel/src/session/command/function.rs` | Functions as commands (issue 645): the bridge by which a person gives an operation that needs no host (`Function`) as a command of the channel - the command providers of components built for a session's commands, its function components among them (`command_providers`), the commands of a component that gives functions (`FunctionCommands`), each a function as a command (`FunctionCommand`), its result told to the issuer alone. |
| `caelumora-kernel/src/session/command/help.rs` | The built-in `/help` command (issues 28, 560). |
| `caelumora-kernel/src/session/command/mod.rs` | User commands (issue 28): components contribute the commands run on the channel (`ChannelCommand`, issue 583) through `CommandProvider`, a session's `CommandExecutor` holds and runs them, and the operations of the session as their issuer reaches them find them (`SessionOperations`, issue 645). |
| `caelumora-kernel/src/session/command/operations.rs` | The operations of a session as one issuer reaches them (`SessionOperations`, issue 645): the kernel's side of `SessionOperationsReader` and `SessionOperationsWriter`, by which a person's line is found and carried out through their actor, and an agent's model's calls are carried out, bound to its work - the session's commands, as the issuer may invoke and see them, carried out in the issuer's context, reading as the issuer reads. |
| `caelumora-kernel/src/session/command/participant/add.rs` | The built-in `/participant add` command (issues 555, 560), `/add` for short. |
| `caelumora-kernel/src/session/command/participant/list.rs` | The built-in `/participant list` command (issue 560). |
| `caelumora-kernel/src/session/command/participant/mod.rs` | The built-in command group `participant` (issue 560): the commands on who takes part in a channel - `participant list`, `add`, `remove` and `nudge` -, contributed by one component, one file per command. |
| `caelumora-kernel/src/session/command/participant/nudge.rs` | The built-in `/participant nudge` command (issues 278, 560), `/nudge` for short. |
| `caelumora-kernel/src/session/command/participant/remove.rs` | The built-in `/participant remove` command (issue 560). |
| `caelumora-kernel/src/session/command/workspace/mod.rs` | The command group `workspace` (issue 587): the commands a person runs in the session's workspace - `workspace run` -, contributed by one component of the kind `shell`, one file per command; `workspace` is the kind of the agents' tools on it. |
| `caelumora-kernel/src/session/command/workspace/run.rs` | The `/workspace run` command (issue 587): a shell command run in the session's workspace in the issuer's name, and told to the channel as a call they made - `run_command`, with its result. |
| `caelumora-kernel/src/session/controller.rs` | `SessionController`: the one writer of a session's document in this instance. |
| `caelumora-kernel/src/session/manager.rs` | `SessionManager`: the lifecycles of sessions and their channels, by which the procedures of a session and of a channel make, delete, restore and purge them (`session::procedure`, `session::procedure::channel`), the sessions' own projects, which go with them, and the one controller of each session and channel in this instance. |
| `caelumora-kernel/src/session/mod.rs` | Sessions, with all that lies in them: their channels and the actors in these, the moderators and commands of a channel, the attachments of its messages, and the views of it all. |
| `caelumora-kernel/src/session/moderator/broadcast_policy.rs` | The `broadcast_policy` component: asks every agent to respond. |
| `caelumora-kernel/src/session/moderator/mentions_only_policy.rs` | The `mentions_only_policy` component: asks nobody, so that agents respond only when a user mentions them (issue 44). |
| `caelumora-kernel/src/session/moderator/mod.rs` | The moderators, as components of a channel (issue 174). |
| `caelumora-kernel/src/session/moderator/policy_moderator.rs` | The `policy_moderator` component: the moderator every channel has unless it is configured with another (issue 174). |
| `caelumora-kernel/src/session/moderator/random_policy.rs` | The `random_policy` component: asks one agent to respond, chosen at random. |
| `caelumora-kernel/src/session/moderator/round_robin_policy.rs` | The `round_robin_policy` component: the agents take turns, in the order of their ids. |
| `caelumora-kernel/src/session/moderator/user_driven_policy.rs` | The `user_driven_policy` component: asks every agent to respond to what a user wrote, and nobody to what an agent wrote (issue 175). |
| `caelumora-kernel/src/session/procedure/channel.rs` | The procedures of a channel (issue 593): creating a channel with its founders, deleting and restoring it, building again the channels left out as their session started, and reclassifying one. |
| `caelumora-kernel/src/session/procedure/follower.rs` | The follower of the kernel (issues 593, 598): an entry point that carries out, for the running sessions, what follows from events outside any procedure - the running channels following whether their agents exist (`participant::Follow`), and a thread whose delegation was let go closed with the agent it owns (`thread::Close`) -, which every program that runs sessions starts with its kernel: without it, a deleted agent keeps running in the channels of a running session until the session starts again, and a sub-agent nobody ends stays. |
| `caelumora-kernel/src/session/procedure/holder.rs` | The cascade of a holder, a session, a channel or a project, written once. |
| `caelumora-kernel/src/session/procedure/in_session.rs` | `InSession`: the step type of every procedure within a session (issues 636, 659) - one that opens the session its caller reaches, or changes it or what lies in it -, which reaches the session for its caller, locks it and finds it for the procedure, running or stored (`SessionAt`), and a channel of it (`ChannelAt`). |
| `caelumora-kernel/src/session/procedure/mod.rs` | The procedures of a session: opening, stopping, deleting, restoring and purging it, changing what it is, and stopping every session as the process ends. |
| `caelumora-kernel/src/session/procedure/participant.rs` | The procedures of a participant (issue 593): taking someone into a session - and into a channel of it -, or a participant of a channel into a further thread of it (issue 602), added or joining, letting them go, removed or leaving, from the session with every channel of it, from one channel or from one thread, and following an agent's deletion and restoring in the channels that list it. |
| `caelumora-kernel/src/session/procedure/thread.rs` | The procedures of a thread (issue 593): opening a thread of a channel with its founders, and closing it once nobody takes part in it - with the agents it owns (issue 598). |
| `caelumora-kernel/src/session/register.rs` | `SessionRegister`: the sessions that run in this process, which it starts, leases against the other processes that share the stores and stops, and where a session is found - running here, or stored (issues 554, 601, 639). |
| `caelumora-kernel/src/session/spec.rs` | What a caller chooses of a new session and of a new channel: `SessionSpec` and `ChannelSpec`. |
| `caelumora-kernel/src/session/testing.rs` | What tests of the kernel need to build it as a binary does, and the fixtures the tests of sessions, channels and the views share: one of each, for building a kernel, recording users, storing and starting a session, and the views an actor of a running session navigates (issue 315). |
| `caelumora-kernel/src/session/transport/memory.rs` |  |
| `caelumora-kernel/src/session/transport/mod.rs` | How envelopes are carried within one process (issue 223): through queues in memory, which the channel and its actors send and receive by. |
| `caelumora-kernel/src/session/view/agent.rs` | An agent as a viewer reached it on its own, not as a participant of a channel (issues 164, 227): one they may read (`GetAgent`), with what they may do with it and the channels it takes part in that they may read. |
| `caelumora-kernel/src/session/view/channel.rs` | A channel as its viewer reached it, and its participants. |
| `caelumora-kernel/src/session/view/context.rs` | What an agent saw in a channel (issue 41): its state there, as stored, for a viewer who may read its context (`ReadContextAgent`). |
| `caelumora-kernel/src/session/view/entity.rs` | The node of one stored entity and the navigation to it, alike for every kind that is read as it is stored - agents, workspaces, projects, groups, session templates, a plugin's skills and artifacts: reached by its id, listed, listed by a condition, and listed as deleted, each asked of the kind's store in the viewer's name. |
| `caelumora-kernel/src/session/view/group.rs` | A group as a viewer reaches it (issue 286): a team its owner keeps or someone belongs to, or the participants of a session or channel they read. |
| `caelumora-kernel/src/session/view/mod.rs` | Views: the sessions, their channels and their participants, as one viewer navigates them (issue 163). |
| `caelumora-kernel/src/session/view/names.rs` | What the views read of actors, groups and scopes in the system's name: what each is called, as a node shows it - an entry of an access list too -, an agent's document and who deleted it; since what a name makes known is decided by where it stands, not by whether its record may be read. |
| `caelumora-kernel/src/session/view/participant.rs` | What a participant of a channel is, as its kind makes it: a user, an agent run here, an external agent (issue 179) - or one that no longer exists. |
| `caelumora-kernel/src/session/view/project.rs` | A project as a viewer reached it (issue 467): one they own, work on or are shared, or the one the results of a session they read go to. |
| `caelumora-kernel/src/session/view/reach.rs` | Where an edge of the views leads (`Reached`): to what is there, to what is gone, or to what was never there. |
| `caelumora-kernel/src/session/view/reader.rs` | How the views serve the readers of the API (issue 516): each reader is the part of a view an agent's work reads through (`caelumora_api::reader`). |
| `caelumora-kernel/src/session/view/session.rs` | A session as its viewer reached it: its document, and its loop if it runs. |
| `caelumora-kernel/src/session/view/template.rs` | A session template as a viewer reached it (`TemplateView`): one they may read. |
| `caelumora-kernel/src/session/view/testing.rs` | What the views' tests share: viewers, sessions stored with their channels, channels like another, agents, and how what a channel shows is read in them. |
| `caelumora-kernel/src/session/view/workspace.rs` | A workspace as a viewer reached it (`WorkspaceView`): directly, as its access list lets them, or by an agent in a channel in which the session's workspace may be used. |
| `caelumora-kernel/src/testing/backend_plugin.rs` | A plugin of the platform for the kernel's tests, which brings the backends of one service. |
| `caelumora-kernel/src/testing/checks.rs` | What the policy of the security suite was asked while an action ran (issue 633): its checks, in order, each with the context it was asked in and the answer - the questions in order (`Checks::lines`), the permissions the action needs (`Checks::permissions`), and the order every action keeps, checked over all of them (`Checks::assert_in_order`). |
| `caelumora-kernel/src/testing/mod.rs` | The world the security suite runs in (issue 198), for the suite and for the tests of a plugin (issue 323), behind the feature `test-support`: the kernel with the ownership policy, recording every question it is asked (`Recorder`), and three users - alice and bob on the staff, carol a stranger to everything of theirs. |
| `caelumora-kernel/src/testing/scripted_agent.rs` | An agent whose answers are scripted: an actor of a kind of agent, registered in place of those of the agents' plugins (`ScriptedAgents`), with nothing of an agent's logic - no model, no tools, no turn - for the tests of what a channel, a session and the views do with an agent among their participants. |
| `caelumora-kernel/src/testing/stand_in.rs` | An actor that stands in a channel or before a moderator and does nothing (issue 372): for the tests of what a channel or a moderator does with its participants - whom it finds, wakes or cancels - where who they are does not matter and no agent has to be stored: with turns of its own and taking in its threads, as an agent (`StandIn::new`), without turns (`StandIn::without_turns`), or without turns and taking in the whole channel, as a person's frontend (`StandIn::watching`). |
| `caelumora-kernel/src/testing/unasked_language_model.rs` | The model a test's agents talk to unless the test gives them another (`UnaskedLanguageModel`, issue 520): the kernel offers no model of its own - the models are a plugin's -, but an agent has one. |
| `caelumora-kernel/src/workspace/extension.rs` | How the kernel serves the workspace an agent's work uses (issue 516): an extension of the kernel's, its reader and its writer (`caelumora_api::workspace`) bound to the session of every piece of work as the work reads it, and the workspace's controller asking in the work's context at every use of its files or its shell (`WorkspaceController::files_in`, `shell_in`). |
| `caelumora-kernel/src/workspace/mod.rs` | How the kernel's sessions use workspaces: an agent's work reaches its channel's workspace through the kernel's extension (`UsableWorkspace`), and the processes nobody may run any longer are ended (`ProcessReaper`). |
| `caelumora-kernel/src/workspace/reaper.rs` | The `ProcessReaper` (issues 254, 344): ends the processes of the storages that nobody may run any longer, and those of a stopped session's channels. |
| `caelumora-kernel/src/workspace/testing.rs` | What tests that reach a workspace share: a running session whose channel "main" an agent takes part in, with a workspace attached that its storage gives a shell; and the workspace's files and shell in a channel, as a frontend reaches them. |
| `caelumora-kernel/tests/security_suite.rs` | The security suite (issue 198): users with different permissions doing different things, through the whole kernel - the stores checking with the ownership policy, the `SessionRegister`, running channels and the views - as a frontend would. |

## caelumora-locks

| File | Responsibility |
|---|---|
| `caelumora-locks/src/executor.rs` | `ProcedureExecutor`: carries procedures out, each in a task of its own, while it holds the objects it changes. |
| `caelumora-locks/src/leases.rs` | The leases of this process on sessions against the other processes that share the stores: the backend that holds a session (`SessionLocks`), and `SessionLeases`, one lease per session, shared by whoever needs it - a session's run, and every procedure that locks it. |
| `caelumora-locks/src/lib.rs` | What keeps guarded structural changes apart: the trait `Procedure` each is written as, and the `ProcedureExecutor`, which carries it out while it holds the objects it locks (`Key`). |
| `caelumora-locks/src/locks.rs` | How a procedure holds its objects: the table of what each holds and which waits where, `Locks`, through which a procedure enumerating its objects locks them, and the run of a procedure under them (`carry_out`). |
| `caelumora-locks/src/testing.rs` | What the tests of the locks and of their users share: sessions held against another process as the lock of a file would hold them, which a test tells what that process holds; and locks of a table of a test's own, whose proofs a test hands a step. |

## caelumora-logging

| File | Responsibility |
|---|---|
| `caelumora-logging/src/lib.rs` | Log setup shared by the binaries (issues 01, 330). |

## caelumora-memory/agent

| File | Responsibility |
|---|---|
| `caelumora-memory/agent/src/component/mod.rs` | The `agent_memory` component (issues 62, 518): an agent remembers what it should know across its channels and sessions - kept by the plugin for the agent, not in one channel. |
| `caelumora-memory/agent/src/component/tool.rs` | The tools of `agent_memory`: `remember`, `update_memory`, `forget` and `reclassify_memory`, each a type of its own. |
| `caelumora-memory/agent/src/component/turn.rs` | An agent's memory as a turn sees and changes it (issues 62, 518). |
| `caelumora-memory/agent/src/lib.rs` | An agent's memory on the agent side: the `agent_memory` component, and the plugin that registers it with its texts. |
| `caelumora-memory/agent/src/plugin.rs` | How an agent's memory is joined to the agent side: the plugin that registers the `agent_memory` component and its texts (`MemoryAgentPlugin`). |
| `caelumora-memory/agent/tests/memory.rs` | An agent that remembers, through the whole kernel with both plugins of the memory. |

## caelumora-memory/domain

| File | Responsibility |
|---|---|
| `caelumora-memory/domain/src/extension.rs` | An agent's memory as its work reaches it (issue 518): what of it the work may recall where it reads from (`MemoryReader`), and what a turn changes of it (`MemoryWriter`), each bound by the plugin to every piece of work, which decides what may be recalled and checks every change as it commits it. |
| `caelumora-memory/domain/src/lib.rs` | What every trust names of an agent's memory: the memory and what an agent's work reaches it by. |
| `caelumora-memory/domain/src/memory.rs` | What an agent remembers across its channels and sessions (issues 62, 518): its entries, the changes a turn stages of them, and the document that keeps them, one per agent. |

## caelumora-memory/service

| File | Responsibility |
|---|---|
| `caelumora-memory/service/src/controller.rs` | `MemoryController`: the one writer of an agent's memory in this instance. |
| `caelumora-memory/service/src/lib.rs` | An agent's memory: what an agent remembers across its channels and sessions, as the service of the platform that keeps it. |
| `caelumora-memory/service/src/manager.rs` | `MemoryManager`: the one keeper of agents' memory. |
| `caelumora-memory/service/src/plugin.rs` | How an agent's memory is joined to a program: as the service `memory` of the microkernel, which makes the `MemoryManager` (`MemoryPlugin`). |
| `caelumora-memory/service/src/testing.rs` | What the tests of agents' memory share, behind the feature `test-support` as the kernel's `testing` is. |
| `caelumora-memory/service/src/view.rs` | How an agent's work reaches its memory: its reader (`WorkMemoryReader`) and its writer (`WorkMemoryWriter`), made by the plugin from the session of every piece of work. |
| `caelumora-memory/service/tests/memory.rs` | The service of agents' memory through the whole kernel, without the plugin of its agent side. |

## caelumora-microkernel

| File | Responsibility |
|---|---|
| `caelumora-microkernel/src/error.rs` | How the start of a program fails: each error names what failed and whom it concerns. |
| `caelumora-microkernel/src/lib.rs` | The microkernel: makes the services of a program of each other, by type and by reach, and opens them. |
| `caelumora-microkernel/src/microkernel.rs` | The start of a program: its plugins listed, their services made, then opened, and its frontends built. |
| `caelumora-microkernel/src/opening.rs` | What a service opens once every service is made. |
| `caelumora-microkernel/src/plugin.rs` | What a plugin registers: its services, each as it is declared, and the claim of its section of the configuration. |
| `caelumora-microkernel/src/reach.rs` | Whom an interface may be handed to: how far code is trusted, the roles of each trust, and the reach over both. |
| `caelumora-microkernel/src/section.rs` | The sections of a program's configuration (`Sections`): those of each trust, each claimed by the plugin of its name as it registers, and read as it claims it (`Claims`). |
| `caelumora-microkernel/src/wiring.rs` | How the interfaces of the services reach those that use them: who provides which, in which order the services are made, and what each is handed as it is made. |
| `caelumora-microkernel/tests/binding.rs` | How an interface is bound: handed to each service that binds it once its provider is made, which may be made of that service. |
| `caelumora-microkernel/tests/common/mod.rs` | What the tests of the microkernel share: a plugin that registers the services a test gives it, and programs of such plugins. |
| `caelumora-microkernel/tests/extension.rs` | How an extension point is collected: from every service that provides it, by the one that collects it, and by nobody else. |
| `caelumora-microkernel/tests/opening.rs` | What the services open: after all are made, in their order, until one fails. |
| `caelumora-microkernel/tests/sections.rs` | The sections of the configuration: claimed by the plugins as they register, among those of their trust, and refused where none claimed one once all registered. |
| `caelumora-microkernel/tests/wiring.rs` | How services are made of each other: in which order, and what is refused. |

## caelumora-model-comfyui

| File | Responsibility |
|---|---|
| `caelumora-model-comfyui/src/client.rs` | A ComfyUI server reached over HTTP (issue 512): a graph queued, followed until it is done, its images fetched - or the prompt ended in ComfyUI once whoever waits for it gives up. |
| `caelumora-model-comfyui/src/lib.rs` | Image models served by ComfyUI (issues 512, 525): the backend `comfyui` of the image models of `caelumora-model` (`model`) - one workflow the operator configured (`workflow`) on one ComfyUI server, reached by a client of it (`client`) - and the plugin that registers it (`plugin`). |
| `caelumora-model-comfyui/src/model.rs` | The backend `comfyui` (issue 525): an image model the platform offers, one workflow (`workflow`) run on one ComfyUI server (`client`). |
| `caelumora-model-comfyui/src/plugin.rs` | How image models served by ComfyUI are joined to a program: as a plugin of the platform that brings backends of the image models of the plugin `caelumora-model` alone. |
| `caelumora-model-comfyui/src/workflow.rs` | A workflow of ComfyUI the operator configured (issues 512, 525): what one image model of the backend `comfyui` runs, a graph in ComfyUI's API format with what it says of itself beside it, read from the path its model names and checked whole when the kernel is built. |

## caelumora-model-ollama

| File | Responsibility |
|---|---|
| `caelumora-model-ollama/src/client.rs` | The backend `ollama`: a language model the platform offers, served by Ollama (issues 130, 520), one entry of `plugins.model.language`, which an agent's model names (the kind `language_model` of `caelumora-model`) - or the one a program offers where none is configured (`plugin::with_local_model`, issue 329): a local Ollama and the model `DEFAULT_MODEL`. |
| `caelumora-model-ollama/src/control_tokens.rs` | A model's control tokens, kept apart from text (issues 149, 625). |
| `caelumora-model-ollama/src/lib.rs` | Language models served by Ollama (issues 329, 520): the backend `ollama` of the models of `caelumora-model` (`client`), with how a model's control tokens are kept apart from text (`control_tokens`, issues 149, 625), and the plugin that registers it (`plugin`). |
| `caelumora-model-ollama/src/plugin.rs` | How models served by Ollama are joined to a program: as a plugin of the platform that brings backends of the models of the plugin `caelumora-model` alone. |

## caelumora-model-systemone

| File | Responsibility |
|---|---|
| `caelumora-model-systemone/src/lib.rs` | Decision models reached through the contract `POST /v1/systemone` (issue 551), which Ollama serves since version 0.35 and some hosted services implement too: the backend `systemone` of the decision models of `caelumora-model` (`model`) and the plugin that registers it (`plugin`). |
| `caelumora-model-systemone/src/model.rs` | The backend `systemone` (issue 551): a decision model reached through the contract `POST /v1/systemone`, which answers typed questions about one text with probabilities. |
| `caelumora-model-systemone/src/plugin.rs` | How decision models reached through `/v1/systemone` are joined to a program: as a plugin of the platform that brings backends of the decision models of the plugin `caelumora-model` alone. |

## caelumora-model

| File | Responsibility |
|---|---|
| `caelumora-model/src/decision_model.rs` | The kind `decision_model` (issue 551): one of the decision models the platform offers, as a component is given it - its client, which is built for whoever it is a component of alone. |
| `caelumora-model/src/image_model.rs` | The kind `image_model` (issue 525): one of the image models the platform offers, as an agent is given it - its client, which is built for this agent alone. |
| `caelumora-model/src/language_model.rs` | The kind `language_model` (issue 520): an agent's language model, one of those the platform offers, as the agent is given it - its client, which is built for this agent alone, and the profile by which its context is framed for that model. |
| `caelumora-model/src/lib.rs` | The models the platform offers (issues 520, 525, 551), as a plugin: a service whose backends other plugins bring - of language models (`LanguageModelBackend`), of image models (`ImageModelBackend`) and of decision models (`DecisionModelBackend`) -, configured by kind and name in the section `plugins.model`. |
| `caelumora-model/src/manager.rs` | The models the platform offers, by their kind and their names, and the clients it builds of them (`ModelManager`, issues 520, 525, 551). |
| `caelumora-model/src/plugin.rs` | How the models are joined to a program: as the service `model` of the microkernel, which builds the clients of the models its section names and brings the kinds of components that offer them. |
| `caelumora-model/src/testing.rs` | The models of the tests of this crate: the backend `answering`, a language model that answers what it is configured to, the backend `drawing`, an image model that draws what it is asked, the backend `judging`, a decision model that answers every question alike, and the kernel that offers the models a section configures. |

## caelumora-notes/agent

| File | Responsibility |
|---|---|
| `caelumora-notes/agent/src/component/mod.rs` | The components of an agent's notes: `notes`, by which it notes what it publishes in a channel and is given what every agent there noted, and `private_notes`, for what it keeps for itself. |
| `caelumora-notes/agent/src/component/notes.rs` | The `notes` component (issue 17): an agent notes what it wants to remember in a channel, and is given what every agent of the channel noted. |
| `caelumora-notes/agent/src/component/private_notes.rs` | The `private_notes` component (issue 51): an agent notes what only it should remember, and recalls it in all its channels of the session where that tells no one anything new. |
| `caelumora-notes/agent/src/component/turn.rs` | An agent's notes in a channel (issue 17) and its private notes there (issue 51), as a turn sees and changes them (issue 607). |
| `caelumora-notes/agent/src/lib.rs` | An agent's notes on the agent side: the components `notes` and `private_notes`, and the plugin that registers them with their texts. |
| `caelumora-notes/agent/src/plugin.rs` | How agents' notes are joined to the agent side: the plugin that registers the components `notes` and `private_notes` and their texts (`NotesAgentPlugin`). |
| `caelumora-notes/agent/tests/notes.rs` | Agents' notes through the whole kernel as an agent reaches them, with both plugins of the notes. |

## caelumora-notes/domain

| File | Responsibility |
|---|---|
| `caelumora-notes/domain/src/extension.rs` | An agent's notes as its work reaches them (issue 607): what the work reads of them - its agent's own in its channel, those published where it may read, its agent's private notes of the session's other channels (`NotesReader`) -, and what a turn changes of them (`NotesWriter`), each bound by the plugin to every piece of work, which decides what may be read and checks every change as it commits it. |
| `caelumora-notes/domain/src/lib.rs` | What every trust names of an agent's notes: the notes, what an agent's work reaches them by, and the wire. |
| `caelumora-notes/domain/src/note.rs` | What an agent notes in a channel (issues 17, 51, 607): its notes, published there, and its private notes, read by it alone - each a ledger (`caelumora_domain::ledger`, issue 92) of the agent in the channel, kept in one document of the plugin's kind per agent and channel. |
| `caelumora-notes/domain/src/wire.rs` | The wire of notes (issues 17, 233, 607): the notes of a channel's board, and an agent's private notes, as a client reads them. |

## caelumora-notes/rest

| File | Responsibility |
|---|---|
| `caelumora-notes/rest/src/lib.rs` | Agents' notes in the API, the routes of the REST server: the board of a channel and an agent's private notes. |

## caelumora-notes/service

| File | Responsibility |
|---|---|
| `caelumora-notes/service/src/command.rs` | The command `/channel notes` (issues 574, 607): what the agents noted in a channel, read as the channel's, as a notice board is read - of the component `agent_notes`, which a session's components name (the seed's bundle `session-basics`). |
| `caelumora-notes/service/src/controller.rs` | `NotesController`: the one writer of the notes of an agent in a channel in this instance. |
| `caelumora-notes/service/src/lib.rs` | An agent's notes in a channel: what it publishes there and what it keeps there for itself, as the service of the platform that keeps them. |
| `caelumora-notes/service/src/manager.rs` | `NotesManager`: the one keeper of agents' notes. |
| `caelumora-notes/service/src/plugin.rs` | How agents' notes are joined to a program: as the service `notes` of the microkernel, which makes their `NotesManager` (`NotesPlugin`). |
| `caelumora-notes/service/src/testing.rs` | What the tests of agents' notes share, behind the feature `test-support` as the kernel's `testing` is. |
| `caelumora-notes/service/src/view.rs` | How agents' notes are reached: by an agent's work, through its reader and its writer, and by whoever reads a channel or an agent, through the extensions of the kernel's views. |
| `caelumora-notes/service/tests/notes.rs` | The service of agents' notes through the whole kernel, without the plugin of their agent side. |

## caelumora-open-terminal

| File | Responsibility |
|---|---|
| `caelumora-open-terminal/src/client.rs` | The requests to one Open Terminal instance: its endpoint, its key and how its answers and failures are told. |
| `caelumora-open-terminal/src/docker.rs` | The `open_terminal_docker` storage (issue 251, part A): a volume and an Open Terminal container per workspace, started by Caelumora over the Docker daemon its environment names (`DOCKER_HOST`, else the local socket). |
| `caelumora-open-terminal/src/lib.rs` | Storages of workspaces backed by Open Terminal (issues 251, 327): `open_terminal_shared`, one instance started outside Caelumora, and `open_terminal_docker`, a container per workspace started over the Docker daemon - behind the feature `docker`. |
| `caelumora-open-terminal/src/plugin.rs` | How the Open Terminal storages are joined to a program: as a plugin of the platform that brings backends of the storages of workspaces alone. |
| `caelumora-open-terminal/src/shared.rs` | The `open_terminal_shared` storage (issue 251, part A): one Open Terminal instance, started outside Caelumora, that has the storage at `mount`; a workspace is the directory `<mount>/<id>` there. |
| `caelumora-open-terminal/src/stand_in.rs` | A stand-in for Open Terminal 0.14.0, for the tests: the routes the storages use, answered as the instance answers them - read from its sources - over a temporary directory that it has at `/workspaces`. |
| `caelumora-open-terminal/src/terminal.rs` | Open Terminal (issue 251): an instance that has a storage's workspaces at a path of its own, reached over its REST API - the files through `/files/*`, the shell through `/execute`. |
| `caelumora-open-terminal/src/wire.rs` | Open Terminal's requests and answers, as its version 0.14.0 has them (read from its sources; 0.13.0 answers alike). |

## caelumora-procedures

| File | Responsibility |
|---|---|
| `caelumora-procedures/src/lib.rs` | The procedures across services: creating a session from a template (`template`), putting a session into a project (`project`), and attaching a workspace to one (`workspace`). |
| `caelumora-procedures/src/plugin.rs` | How the procedures across services are joined to a program: as the service `procedures` of the microkernel, which holds the services they act by and provides them to the frontends. |
| `caelumora-procedures/src/project.rs` | Putting a session into a project, or taking it out into one of its own: the procedure over the sessions, whose document names the project, and the projects, which are shared with the session's participants. |
| `caelumora-procedures/src/template.rs` | Creating a session from a template: the procedure over the sessions, the agents, the workspaces and the projects. |
| `caelumora-procedures/src/testing.rs` | What the tests of the procedures across services share, and the tests of other crates carry them out by. |
| `caelumora-procedures/src/workspace.rs` | Attaching a workspace to a session and taking it away: the procedures over the sessions, whose document names the workspace, and the workspaces, which are shared with the session's participants. |

## caelumora-projects

| File | Responsibility |
|---|---|
| `caelumora-projects/src/controller.rs` | `ProjectController`: the one writer of a live project in this instance (issue 467). |
| `caelumora-projects/src/lib.rs` | Projects, what holds the results of sessions, as entities; and the service `projects` that makes their manager (`plugin`). |
| `caelumora-projects/src/manager.rs` | `ProjectManager`: making shared projects, the lifecycle by which every project is made, deleted, restored and purged, and handing out their controllers. |
| `caelumora-projects/src/own.rs` | `OwnProject`: a session's own project, found, made and kept in step with the session. |
| `caelumora-projects/src/plugin.rs` | How the projects are joined to a program: as the service `projects` of the microkernel, which makes their manager over the lifecycle of projects. |
| `caelumora-projects/src/spec.rs` | `ProjectSpec`: what a new shared project should be, as it was asked. |

## caelumora-rest-api

| File | Responsibility |
|---|---|
| `caelumora-rest-api/src/access.rs` | Access lists as they are written and shown (issue 23): whom an entry grants what. |
| `caelumora-rest-api/src/actor.rs` | How a path of the REST API names an actor (issue 590): by its kind and its id, so that the server hands the actor on as it is, and whether it takes part is asked where it is asked anyway, by the kernel or the views. |
| `caelumora-rest-api/src/agent.rs` | Agents on their own, not as participants of a channel (issues 164, 227), and the personalities they are made of. |
| `caelumora-rest-api/src/auth.rs` | Logging in (issue 10): what a user logs in with, and who they are then. |
| `caelumora-rest-api/src/channel.rs` | Channels and what is done in them: making and changing one, its participants, messages, approvals, answers to questions and commands. |
| `caelumora-rest-api/src/compartment.rs` | The compartments a classification may name (issue 133). |
| `caelumora-rest-api/src/context.rs` | What an agent saw and has (issues 06, 47, 194, 270): the context of a message, the knowledge it was produced with, its tools and components. |
| `caelumora-rest-api/src/deleted.rs` | What was deleted and is kept until it is purged (issue 164). |
| `caelumora-rest-api/src/group.rs` | Groups (issue 286): teams, the participants of a session or a channel, and the members of a project (issue 467). |
| `caelumora-rest-api/src/history.rs` | Histories (issue 258): what was said and how turns went, item by item. |
| `caelumora-rest-api/src/lib.rs` | The wire of Caelumora's REST API (issue 323): the requests a client sends and the responses the server answers, as `serde` reads and writes them. |
| `caelumora-rest-api/src/profile.rs` | The logged-in user's profile (issue 176) and their answers given in advance (issue 13). |
| `caelumora-rest-api/src/project.rs` | Projects (issue 467): what holds the results of sessions, as whoever may read one sees it, and how one is made, changed, lifted and chosen for a session. |
| `caelumora-rest-api/src/scope.rs` | Where something lies that is kept in a scope: a workspace, a skill, a group, an agent, a personality, a project (issue 467). |
| `caelumora-rest-api/src/session.rs` | Sessions: making, describing and listing them, and their participants. |
| `caelumora-rest-api/src/stream.rs` | What the event streams are asked and start with (issue 34). |
| `caelumora-rest-api/src/template.rs` | Session templates (issue 106), as a client offers them for a new session. |
| `caelumora-rest-api/src/workspace.rs` | Workspaces (issue 253): as their owner or a user sees them, their files and the commands of their shell (issue 294). |

## caelumora-rest-server

| File | Responsibility |
|---|---|
| `caelumora-rest-server/src/auth.rs` | Authentication for the REST server (issue 10). |
| `caelumora-rest-server/src/error.rs` | Error responses of the REST API (issue 02). |
| `caelumora-rest-server/src/lib.rs` | The REST server, as a crate the program links (issue 323): what a handler needs - the logged-in user (`auth`), the errors it answers with and the extractors that answer like them (`error`), the state handlers share (`state`), the event streams (`sse`) - and the routes of the API (`routes::api`): the kernel's and those of the plugins (`plugin::PluginRoutes`), which the program nests where it serves the API. |
| `caelumora-rest-server/src/plugin.rs` | A plugin's routes (issue 323). |
| `caelumora-rest-server/src/routes/agents.rs` | The agents a user may read, on their own (issues 164, 227): listing and reading them, with the channels they take part in; making one of a personality, renaming, deleting, restoring and purging it. |
| `caelumora-rest-server/src/routes/attachments.rs` | The attachments of messages (issue 282): a file uploaded for a message the user is about to say, and an attachment of a message downloaded. |
| `caelumora-rest-server/src/routes/channels.rs` | Channels in the API: making, reading, changing, deleting and restoring them, following them live, and what is done in them - their participants, messages, commands, approvals and questions. |
| `caelumora-rest-server/src/routes/compartments.rs` |  |
| `caelumora-rest-server/src/routes/events.rs` | The global event stream of the API: what happens to whatever a user may read, from the event bus in their name, begun with a snapshot of their sessions if asked (issues 34, 39, 80). |
| `caelumora-rest-server/src/routes/groups.rs` | Groups (issue 286): a user makes teams, names their members and shares workspaces and artifacts with them by naming a team in an access list. |
| `caelumora-rest-server/src/routes/mod.rs` | The routes of the API (issue 323): the kernel's, behind the login, with the plugins', and what the handlers share to reach the kernel as the user who asks. |
| `caelumora-rest-server/src/routes/profile.rs` | The logged-in user's own profile (issue 176): how they introduce themselves to the agents of every channel they take part in, and their answers to tool calls given in advance (issue 13). |
| `caelumora-rest-server/src/routes/projects.rs` | Projects (issue 467): a user makes shared projects, names their members, shares and lifts them; whoever may read a project - its owner, its members, whom its list names, the participants of a session that lies in it - lists and reads it; its owner changes, deletes and restores it. |
| `caelumora-rest-server/src/routes/sessions.rs` | Sessions in the API: making them - in a shared project if asked (issue 467) -, listing, reading, changing, deleting and restoring them, and taking participants in and letting them go. |
| `caelumora-rest-server/src/routes/templates.rs` |  |
| `caelumora-rest-server/src/routes/testing.rs` | What the tests of the routes share: an API's state on a kernel of memory stores, logging in to it, asking it, a session of a user's in it, and reading a stream it sends. |
| `caelumora-rest-server/src/routes/workspaces.rs` | Workspaces (issue 253): its owner lists, makes, changes, shares, deletes and restores theirs; whoever its access list lets reads its files, or changes them (issue 23) - by the workspace, never through a channel. |
| `caelumora-rest-server/src/sse.rs` | What every server-sent event stream has in common (issue 33). |
| `caelumora-rest-server/src/state.rs` | `AppState`: what every handler of the API shares. |

## caelumora-secrets

| File | Responsibility |
|---|---|
| `caelumora-secrets/src/env.rs` | `EnvSecretBackend`: the secrets of the environment of the process. |
| `caelumora-secrets/src/file.rs` | `FileSecretBackend`: the secrets of a flat JSON file. |
| `caelumora-secrets/src/lib.rs` | The secrets of a process: its named vaults (`Vault`), each a source of secrets (`SecretBackend`) with what the configuration gives it, and the `SecretManager` that asks the policy whether a vault may be used (`USE`) before it is read, in the name it is asked in. |
| `caelumora-secrets/src/plugin.rs` | How the secrets are joined to a program: as the service `secrets` of the microkernel, over the backends the plugins bring. |
| `caelumora-secrets/src/testing.rs` | What the tests of other crates read secrets by: the managers of their vaults (`SecretManager::of_test_vaults`) and the backend of no secrets behind them (`NoSecrets`). |

## caelumora-security

| File | Responsibility |
|---|---|
| `caelumora-security/src/access.rs` | The `AccessPolicy`, and what every policy offers by it: the questions asked from outside an entity (`AccessQuestions`) and the way an operation enforces its own permission (`Enforcement`). |
| `caelumora-security/src/action.rs` | What the `AccessPolicy` is asked about (issue 323): the actions, among them the verbs on stored entities. |
| `caelumora-security/src/admission.rs` | Which entities a context is admitted to by their security attributes alone (issue 332): the policy's rule for a verb on entities, in a form a store can apply to a whole list as well as to one entity. |
| `caelumora-security/src/confidentiality.rs` | The flow decisions (`ConfidentialityPolicy`): whether information may go where an act takes it, and whether someone is cleared for it. |
| `caelumora-security/src/context.rs` | In whose name something is done (issues 255, 341): the `SecurityContext` every act is asked in. |
| `caelumora-security/src/lib.rs` | Who may do what, and what may flow where (issues 11, 23, 304, 517): in whose name something is done, what is asked, and who decides. |
| `caelumora-security/src/memberships.rs` | `Memberships`: what a policy is told of the groups an access list names. |
| `caelumora-security/src/ownership.rs` | The access policy of a process (issues 11, 23), deciding by who owns an entity and whom its access list names. |
| `caelumora-security/src/plugin.rs` | How the policies are joined to a program: as the service `policies` of the microkernel, which learns who belongs to a group from the memberships it binds. |
| `caelumora-security/src/policies.rs` | `Policies`: the `AccessPolicy` and the `ConfidentialityPolicy` of a process, as one pair. |
| `caelumora-security/src/privacy.rs` | The policies of privacy between sessions (issue 134): whom a session lets read what was said in it (`PrivacyPolicy`), one for each policy a session may choose (`PrivacyConfig`). |
| `caelumora-security/src/testing.rs` | What tests decide by: the policies a test opens the stores by (`Policies::permitting_all`, `Policies::by_default_rules`), for the tests of this crate and of others; and what this crate's tests share (`fixtures`). |

## caelumora-skills/agent

| File | Responsibility |
|---|---|
| `caelumora-skills/agent/src/component/knowledge.rs` | The facet `KnowledgeRestorer` of `skills` (issue 323): the skills loaded in what a compaction summarises, given again as they are now - where the agent may still load them. |
| `caelumora-skills/agent/src/component/mod.rs` | The component kind `skills` (issues 22, 534): what an agent can look up - skills, instructions written down for it to follow - and how a skill reaches it; configured with where its catalogue goes and whether writing a skill is asked. |
| `caelumora-skills/agent/src/component/prompt.rs` | The facet `PromptProvider` of `skills` (issue 22): the catalogue - name and description of every skill the agent may load where it is (`SkillReader::usable_skills`), in the system prompt by default (parameter `position`) - it changes rarely, and the model has to know what it could load. |
| `caelumora-skills/agent/src/component/tool.rs` | The tools of `skills` (issues 22, 281, 301, 584): those that list and load the skills the agent may load, and write and change those of its owner's, each a type of its own. |
| `caelumora-skills/agent/src/lib.rs` | Skills on the agent side: the `skills` component, which reaches skills through the `SkillReader` and the `SkillWriter` the platform binds, and the plugin that registers it with its texts. |
| `caelumora-skills/agent/src/plugin.rs` | How skills are joined to the agent side: the plugin that registers the `skills` component and its texts (`SkillsAgentPlugin`). |
| `caelumora-skills/agent/tests/skills.rs` | Skills through the whole kernel as an agent reaches them, with both plugins of skills. |

## caelumora-skills/domain

| File | Responsibility |
|---|---|
| `caelumora-skills/domain/src/extension.rs` | The part of the kernel's API that is skills': what an agent's work does with them, and what that fails with. |
| `caelumora-skills/domain/src/lib.rs` | What every trust names of skills: the skill, what an agent's work does with skills, and the wire. |
| `caelumora-skills/domain/src/skill.rs` | A skill (issue 22): a named, self-contained piece of procedural knowledge - "how we write a release note" - that exists apart from any personality and is loaded into a turn when it is needed. |
| `caelumora-skills/domain/src/wire.rs` | The wire of skills (issue 22): as whoever may read them sees them, and how they are written. |

## caelumora-skills/rest

| File | Responsibility |
|---|---|
| `caelumora-skills/rest/src/lib.rs` | Skills in the API, the routes of the REST server: whoever may read them lists and reads them, their owner makes, changes, deletes and restores them. |

## caelumora-skills/service

| File | Responsibility |
|---|---|
| `caelumora-skills/service/src/access.rs` | What a skill is asked about beside what every kind is (issues 22, 640): the skill's own verb, which `AccessQuestions::may` asks like the verbs every kind has. |
| `caelumora-skills/service/src/controller.rs` | `SkillController`: the one writer of a skill's attributes (issue 677) - its name, what it is for, what it tells the model and how it is classified -, writing it as stored, since nothing holds a skill live (`StoredDocument`). |
| `caelumora-skills/service/src/lib.rs` | Skills: instructions written down for agents to follow, as the service of the platform that keeps them. |
| `caelumora-skills/service/src/manager.rs` | The one maker of skills (issue 22): it makes, deletes, restores and purges them - stored first, then announced -, and hands out their controllers, which change them (`SkillController`, issue 677). |
| `caelumora-skills/service/src/plugin.rs` | How skills are joined to a program: as the service `skills` of the microkernel, which makes their `SkillManager` (`SkillsPlugin`). |
| `caelumora-skills/service/src/testing.rs` | What the tests of skills share, behind the feature `test-support` as the kernel's `testing` is: the plugins of the platform, the skills' manager and store, and a session with an agent. |
| `caelumora-skills/service/src/view.rs` | Skills as a viewer reaches them: among the skills they may read, the node of a skill (`SkillView`, an `EntityView` of the kernel's views) and what else the plugin's views offer (`SkillViews`). |
| `caelumora-skills/service/tests/skills.rs` | The service of skills through the whole kernel, without the plugin of their agent side. |

## caelumora-store-home

| File | Responsibility |
|---|---|
| `caelumora-store-home/src/content.rs` | The content of a program of one person (issue 554): what is kept under a key lies with what the key's second segment names - the attachments of a channel in `content` of the channel's directory, the versions of an artifact in that of its project's. |
| `caelumora-store-home/src/definitions.rs` | Definitions as files named by their names (issue 554): a skill, a personality, a bundle or a template is a file a person writes and keeps, in a directory of its kind, its name the file's, its id its own or derived from its name. |
| `caelumora-store-home/src/layout.rs` | Where the documents and the states of the backend `home` lie (issue 554): the layouts its `FileDocuments` and `JsonStates` are given, over its `Places`. |
| `caelumora-store-home/src/lib.rs` | The backends of a program of one person (issue 554), each laying out what it keeps below one data directory: the stores (`HomeStore`), every session a directory of its own and what lies in a scope in that scope's directory, with what holds their sessions (`HomeLocks`) and tells those directories (`Places`), and the content (`HomeContent`), with what it belongs to; registered as the backends `home` by its plugin (`HomeStorePlugin`). |
| `caelumora-store-home/src/places.rs` | Where things lie below the data and the configuration directory (issue 554), told from their ids, names and scopes: a kind's documents are found by looking through the directories things can lie in, and what is found is remembered. |
| `caelumora-store-home/src/plugin.rs` | How the stores and the content of a program of one person are joined to it: as a plugin of the platform that brings backends alone, what holds the sessions of the stores and tells their directories among them. |

## caelumora-store-json

| File | Responsibility |
|---|---|
| `caelumora-store-json/src/chains.rs` | A chain of a state, as `JsonStates` keeps it (issues 379, 380, 657): per chain a directory beside its state's snapshot, with the nodes in segments of `SEGMENT` positions (`chain-<from>.json`), each with the message it is about, and `head.json`, which says where the chain ends and what its head is. |
| `caelumora-store-json/src/documents.rs` | The documents of one kind as files (issue 446), where a `DocumentLayout` puts them and as a `DocumentFormat` writes them, so that another backend over files can keep them in places and forms of its own (issue 554). |
| `caelumora-store-json/src/folded.rs` | What a chain of a state folds as it is written, as `JsonStates` keeps it (issues 379, 657): beside the chain, in its directory, the items in segments of the chain's positions (`items-<from>.json`), each with the message it is about, and `folded.json` - the chain's document and up to where it is folded. |
| `caelumora-store-json/src/layout.rs` | Where documents and states lie as files (issue 554): a backend over files says so with a `DocumentLayout` and a `StateLayout`, and `FileDocuments` and `JsonStates` keep them there. |
| `caelumora-store-json/src/lib.rs` | The JSON store (issue 446): a backend of the stores that keeps every document and every state in files below a directory (`JsonFileStore`), registered as the backend `json` by its plugin (`JsonStorePlugin`). |
| `caelumora-store-json/src/plugin.rs` | How the JSON store is joined to a program: as a plugin of the platform that brings a backend of the stores alone. |
| `caelumora-store-json/src/states.rs` | The states as JSON files (issues 193, 657), where a `StateLayout` puts them (issue 554), each by its kind and its key: in the directory of its channel, below that of its kind, under the name of its holder - `channel` for the channel's own -, its document as `<holder>.json` and its parts beside it, each in a directory `<holder>.<part>` - a chain (`chains`) and what it folds (`folded`), or values kept by digest, a file `<digest>.json` each. |

## caelumora-store-postgres

| File | Responsibility |
|---|---|
| `caelumora-store-postgres/src/access.rs` | The access entries of the documents of a kind (issue 332): written with each document, and an admission as a condition of SQL over them. |
| `caelumora-store-postgres/src/chains.rs` | A chain of a state, as the Postgres store keeps it (issues 379, 380, 657): a row per node in `state_chain_nodes`, by the state's key, the chain's name and the node's position (`seq`), each with the message it is about, which an index finds it by, and its head in `state_chains`. |
| `caelumora-store-postgres/src/connection.rs` | The connection to the database: a pool per secret and schema, made when it is first needed. |
| `caelumora-store-postgres/src/documents.rs` | The documents of one kind in its table. |
| `caelumora-store-postgres/src/filter.rs` | A filter as a condition of SQL (issue 03): what of a query the database judges, so that a scan reads what meets it rather than every document of the kind. |
| `caelumora-store-postgres/src/folded.rs` | What a chain of a state folds as it is written, as the Postgres store keeps it (issues 379, 657): the items in `state_folded_items`, each as it stands, by the chain's key and its position, found by the message it is about through an index, and the chain's document with up to where it is folded in `state_chains`, beside its head. |
| `caelumora-store-postgres/src/lib.rs` | The stores in Postgres (issues 03, 04): a backend of the stores (`PersistenceBackend`) that keeps the documents of every kind in a table of its own, `entity_<kind>`, with their access entries (`access`, issue 332), and the states by their core in generic tables (`states`, issue 657), each chain a row per node (`chains`). |
| `caelumora-store-postgres/src/plugin.rs` | How the Postgres store is joined to a program: as a plugin of the platform that brings a backend of the stores alone. |
| `caelumora-store-postgres/src/states.rs` | The states, as the Postgres store keeps them (issues 04, 657): each by its kind and its key - its channel and its holder, '' for the channel's own - in generic tables: its document in `states`, as serde writes it, written whole by every put, with whether it has work under way; its chains (`chains`), what they fold (`folded`), and its values kept by digest in `state_kept_values`. |
| `caelumora-store-postgres/src/tests.rs` | The Postgres store against a database: the one `test/docker-compose.yml` starts, named by the variable `CAELUMORA_TEST_POSTGRES_URL` - each test in a schema of its own, dropped when it is done. |

## caelumora-store

| File | Responsibility |
|---|---|
| `caelumora-store/src/access.rs` | The access checks every `EntityStore` makes (issue 11). |
| `caelumora-store/src/directories.rs` | Where a backend that keeps its data in files on the host keeps what lies in a scope (`StoreDirectories`, issue 577): what the kernel tells an agent's work of where its session and its channel are kept, for it to read there. |
| `caelumora-store/src/documents.rs` | The documents of a kind as a backend keeps them, and the one `EntityStore` over them (issue 446). |
| `caelumora-store/src/history.rs` | A history as a store keeps it (issue 379): its chain, which is the truth and only appended to, and beside it what it folds as it is written (`HistoryFold`: the items as they stand and who took part when and where), folded anew from the chain at any time. |
| `caelumora-store/src/lib.rs` | The stores (issues 93, 323, 517): the entities of every kind behind one checked interface (`EntityStore`), opened from a backend (`Persistence`), and the state, the histories and the transcripts of what runs (`StateStore`). |
| `caelumora-store/src/memberships.rs` | What the policy learns of actors from the store (issues 23, 286): the group an access list names, with who belongs to it. |
| `caelumora-store/src/memory.rs` | The backend in memory: the documents of every kind and the states by their core, for tests and throwaway setups, gone when the process ends. |
| `caelumora-store/src/plugin.rs` | How the stores are joined to a program: as the service `stores` of the microkernel, over the backends the plugins bring. |
| `caelumora-store/src/states.rs` | How a state is put and read by what it declares (issue 657), the same for every backend, over the core of the `StateStore`: a put gathers what each part added and what the chains fold of their new nodes, writes it with the document in one `write`, and marks the state and its parts stored once that returned; a get replays the journal onto the snapshot (`get_document`) and loads every part as far as the state holds it, a chain with what its fold keeps of it. |
| `caelumora-store/src/suite.rs` | The behaviour every store implementation owes (issue 93): one suite that every backend runs - the `MemoryStore` here, the `JsonFileStore` in `caelumora-store-json` (issue 446), with the feature `test-support` -, so that they can't drift apart. |
| `caelumora-store/src/testing.rs` | What tests store their world by, and stand-ins for the stores. |
| `caelumora-store/src/transcript.rs` | An agent's transcript as a store keeps it (issue 380): every branch it ever had, written by the put of the agent's state in the channel (`StateStore::put`), while the agent's actor holds only what its heads reach. |

## caelumora-subagents

| File | Responsibility |
|---|---|
| `caelumora-subagents/src/command.rs` | The operations on sub-agents (issue 690): `start subagent` - its short form `subagent` -, `ask subagent` and `end subagent`, commands of the session's component `subagents`, which a person gives as commands and an agent's model through `session_operations`, each carried out for its giver (`SubAgents`). |
| `caelumora-subagents/src/giver.rs` | Sub-agents as their giver starts, asks and ends them (issues 558, 690), a person or an agent's model, in the giver's context, each operation of the kernel checking itself: the giver gives, whom it acts for owns what it starts. |
| `caelumora-subagents/src/lib.rs` | Sub-agents (issue 558): an agent made for a brief, which works on it apart, in a thread of its own, and gives back only what came of it - started, asked and ended by whoever gives it, a person or an agent's model, as operations of the session (issue 690). |
| `caelumora-subagents/src/names.rs` | The names of sub-agents (issue 558): an adjective and the handle of the personality - `curious-researcher`, `steady-reviewer` -, never one their channel has had, among its participants or its former ones, so that its history never shows two sub-agents under one name. |
| `caelumora-subagents/src/plugin.rs` | How sub-agents are joined to a program: as a plugin of the platform that brings their texts and the session's component `subagents`. |
| `caelumora-subagents/tests/subagents.rs` | Sub-agents through the whole kernel (issues 558, 690): the plugin joined to the world of the security suite (`caelumora_kernel::testing`), its operations a session's - an agent's model starting a sub-agent through `session_operations`, given back what it answered, asking it again and ending it; a person doing the same by command. |

## caelumora-templates

| File | Responsibility |
|---|---|
| `caelumora-templates/src/lib.rs` | The session templates, what sessions are started of, as entities kept in their scopes; and the service `templates` that makes their lifecycle (`plugin`). |
| `caelumora-templates/src/plugin.rs` | How the session templates are joined to a program: as the service `templates` of the microkernel, which makes their lifecycle. |

## caelumora-tool-attachment

| File | Responsibility |
|---|---|
| `caelumora-tool-attachment/src/component/mod.rs` | The component kind `attachments` (issues 282, 533, 534): what it is built of and how - its tools, with which an agent reaches the attachments it heard by the numbers its transcript gave them, are `tool`'s; the component is their `ToolProvider`, which offers each where it can be used. |
| `caelumora-tool-attachment/src/component/tool.rs` | The facet `ToolProvider` of `attachments` (issue 282): the tools with which an agent reaches the attachments it heard, by the numbers its transcript gave them (`a3`) - shows its model an image again, reads a text a page at a time, copies one into the workspace it may use to work on it there, or attaches one to its next message. |
| `caelumora-tool-attachment/src/lib.rs` | The tools on the attachments an agent heard (issues 282, 533): the component kind `attachments` (`component`), whose tools reach them by the numbers its transcript gave them, and the plugin of the agent side that joins it to the kernel (`plugin`). |
| `caelumora-tool-attachment/src/plugin.rs` | How the tools on attachments are joined to the kernel (issue 533): their texts and the component kind `attachments`. |
| `caelumora-tool-attachment/src/testing.rs` | What the tests of the tools share: the texts they are given. |

## caelumora-tool-image

| File | Responsibility |
|---|---|
| `caelumora-tool-image/src/component/mod.rs` | The component kind `image_generation` (issues 512, 525, 534): what it is configured with and built of - the image models its agent is given (`ImageModelClient`, of components of the kind `image_model`) -; its tool `generate_image`, which generates an image with one of them, is `tool`'s, given as the tools of a `FixedTools`. |
| `caelumora-tool-image/src/component/tool.rs` | The tool of `image_generation` (issues 512, 525, 584): `generate_image`, which generates an image with one of the image models its agent is given, and gives it the agent's model to see. |
| `caelumora-tool-image/src/lib.rs` | The tool that generates images (issues 512, 525): the component kind `image_generation` (`component`), whose tool generates an image with one of the image models its agent is given, and the plugin of the agent side that joins it to the kernel (`plugin`). |
| `caelumora-tool-image/src/plugin.rs` | How the tool that generates images is joined to the kernel (issue 525): its texts and the component kind `image_generation`. |
| `caelumora-tool-image/src/testing.rs` | What the tests of the tool share: the texts it is given. |

## caelumora-tool-mcp

| File | Responsibility |
|---|---|
| `caelumora-tool-mcp/src/component/mod.rs` | The component kind `mcp_server` (issues 78, 126, 180, 534): what it is configured with - one remote MCP server, how its tools are approved and classified, what it is cleared for -; the tools of that server, discovered as they are offered, are `tool`'s, and their `ToolProvider` is a `DiscoveredTools` over the server (issue 252). |
| `caelumora-tool-mcp/src/component/tool.rs` | The tools of `mcp_server` (issues 32, 126, 161, 188, 194, 246, 584): those of the component's MCP server, which is their `ToolSource` (issue 252), each an `McpTool` made of what was discovered; the server describes itself by its `instructions`, and says in general terms why its tools could not be discovered (`Undiscovered`). |
| `caelumora-tool-mcp/src/lib.rs` | The tools of MCP servers (issue 325): the component kind `mcp_server` (`component`), which offers an agent the tools of one remote MCP server, and the plugin of the agent side that registers it (`plugin`). |
| `caelumora-tool-mcp/src/plugin.rs` | How the tools of MCP servers are joined to the kernel (issue 325): by their component kind alone. |
| `caelumora-tool-mcp/tests/mcp_server_integration.rs` | The `mcp_server` component against an MCP server of the test's own, over streamable HTTP. |

## caelumora-tool-openapi

| File | Responsibility |
|---|---|
| `caelumora-tool-openapi/src/component/document.rs` | The reading of an OpenAPI 3.x document (issue 252): the operations chosen of it, each as a tool offers it - what it does, its arguments as one object - and as a call sends it - its method, its path, where each argument goes. |
| `caelumora-tool-openapi/src/component/mod.rs` | The component kind `openapi_server` (issue 252): what it is configured with - one server described by an OpenAPI 3.x document, where the document lies, which of its operations are offered, how they are approved and classified, what the server is cleared for -; the document is read by `document`, the tools of its operations and their calls are `tool`'s, and their `ToolProvider` is a `DiscoveredTools` over the server. |
| `caelumora-tool-openapi/src/component/tool.rs` | The tools of `openapi_server` (issues 32, 126, 161, 188, 252, 552): the operations chosen of the component's server, which is their `ToolSource`, each an `OpenApiTool` made of what was read of the document; the server describes itself by the document's `info.description`, and says in general terms why its operations could not be read (`Undiscovered`). |
| `caelumora-tool-openapi/src/lib.rs` | The operations of servers described by OpenAPI: the component kind `openapi_server` (`component`), which offers an agent the chosen operations of one server as tools, and the plugin of the agent side that registers it (`plugin`). |
| `caelumora-tool-openapi/src/plugin.rs` | How the operations of servers described by OpenAPI are joined to the kernel (issue 252): by their component kind alone. |
| `caelumora-tool-openapi/tests/openapi_server_integration.rs` | The `openapi_server` component against a server of the test's own, which serves its OpenAPI document and answers its operations. |

## caelumora-tool-web

| File | Responsibility |
|---|---|
| `caelumora-tool-web/src/component/mod.rs` | The component kinds of the tools that reach the web (issue 544), a module each: `web_fetch`, whose tool fetches a page by its URL, and `web_search`, whose tool searches the web. |
| `caelumora-tool-web/src/component/web_fetch/address.rs` | Which addresses a page may be fetched from (issue 544): those of the public internet, not those of the network the server runs in, so that a URL a model writes - or that a page it read told it to write - reaches no service the server reaches and the internet does not: the server itself, a host of its network, the metadata service of a cloud. |
| `caelumora-tool-web/src/component/web_fetch/client.rs` | How a page is fetched (issue 544): through the proxy the environment names, as the server reaches the internet, and never from an address inside the network (`address::is_public`): an address written in the URL always, on every redirect too (`Reach::follows`), a name where the client resolves it itself, for a host the proxy is not asked for (`PublicResolver`). |
| `caelumora-tool-web/src/component/web_fetch/mod.rs` | The component kind `web_fetch` (issue 544): what it is configured with and built of - the client that fetches its pages (`client`), from what addresses (`address`), read as text (`text`) -; its tool `fetch_page` is `tool`'s, given as the tools of a `FixedTools`. |
| `caelumora-tool-web/src/component/web_fetch/text.rs` | What a page says, as text (issue 544): an HTML page as Markdown, without what only a browser needs or what stands around the content on every page of a site - scripts, styles, navigation, footer, sidebars -; plain text and JSON as they are; each decoded by its charset. |
| `caelumora-tool-web/src/component/web_fetch/tool.rs` | The tool of `web_fetch` (issues 544, 584): `fetch_page`, which fetches a page of the web by its URL and gives it as text, a page at a time (`page_of`, issue 282), public as anything anyone can fetch. |
| `caelumora-tool-web/src/component/web_search/mod.rs` | The component kind `web_search` (issue 544): what it is configured with and built of - the provider it searches with, of those Caelumora knows (`Provider`, Tavily's API in `tavily`), and what a search finds, whoever finds it (`Found`) -; its tool `search_web` is `tool`'s, given as the tools of a `FixedTools`. |
| `caelumora-tool-web/src/component/web_search/tavily.rs` | A search with Tavily (issue 544): its API's request - the query, how many results, no answer of its own and no content of the pages beyond a snippet - and its answer, read as what was found (`Found`). |
| `caelumora-tool-web/src/component/web_search/tool.rs` | The tool of `web_search` (issues 544, 584): `search_web`, which searches the web with the component's provider and gives what it found - title, URL and snippet of each page, and nothing of the query -, public as the web it found it on. |
| `caelumora-tool-web/src/lib.rs` | The tools that reach the web (issue 544): the component kinds (`component`) `web_fetch`, whose tool fetches a page by its URL and gives it its model as text, and `web_search`, whose tool searches the web with a provider, and the plugin of the agent side that joins them to the kernel (`plugin`). |
| `caelumora-tool-web/src/plugin.rs` | How the tools that reach the web are joined to the kernel (issue 544): their texts and the component kinds `web_fetch` and `web_search`. |
| `caelumora-tool-web/src/testing.rs` | What the tests of the tools share: the texts they are given. |

## caelumora-tool-workspace

| File | Responsibility |
|---|---|
| `caelumora-tool-workspace/src/component/knowledge.rs` | The facet `KnowledgeRestorer` of `workspace` (issue 538): the files the agent knew in what a compaction summarises - read or written whole by its file tools, or given again before -, given again as they are now, where its channel may still use the workspace. |
| `caelumora-tool-workspace/src/component/mod.rs` | The component kind `workspace` (issues 251, part C, 532 and 534): the session's workspace, for the agents of the channels that may use it - what it is configured with: how long a process is followed, how much a result holds, which calls ask, where its prompt part goes and which files say how to work on a workspace. |
| `caelumora-tool-workspace/src/component/prompt.rs` | The facet `PromptProvider` of `workspace` (issue 251, part C7): the part that tells the agent which workspace it works on in its channel - its name, how it is classified, what it holds as its owner describes it, and whether it can run commands there - or that it has none here, so that it does not try. |
| `caelumora-tool-workspace/src/component/testing.rs` | What the tests of the component and of its facets share: the component, built as `register` builds it. |
| `caelumora-tool-workspace/src/component/tool/files/delete_file.rs` | The tool `delete_file` of `workspace`: a file, or an empty directory, of the workspace deleted. |
| `caelumora-tool-workspace/src/component/tool/files/grep_files.rs` | The tool `grep_files` of `workspace`: the lines of the files of the workspace that match a pattern, bounded in the files read, the matches given and the length of a pattern. |
| `caelumora-tool-workspace/src/component/tool/files/list_files.rs` | The tool `list_files` of `workspace`: what a directory of the workspace holds, at most `MAX_ENTRIES` entries. |
| `caelumora-tool-workspace/src/component/tool/files/mod.rs` | The file tools of `workspace` (issue 251, step 9), each a type of its own (issue 584): the workspace's files through `WorkspaceFiles`, whatever its storage - a shell is not needed -, those that only read through a `WorkspaceFilesReader` (`reading`, issue 516), those that change through a `WorkspaceFiles` (`changing`). |
| `caelumora-tool-workspace/src/component/tool/files/move_file.rs` | The tool `move_file` of `workspace`: a file or directory of the workspace moved or renamed (issue 267), never over something; where it lies now is known as the agent knew it. |
| `caelumora-tool-workspace/src/component/tool/files/publish_file.rs` | The tool `publish_file` of `workspace`: a file of the workspace offered for download, as a link to it as it is now with its digest (issue 273); it gives nothing away and never asks (issue 275). |
| `caelumora-tool-workspace/src/component/tool/files/read_file.rs` | The tool `read_file` of `workspace`: a file of the workspace as text, a page at a time of at most what a result holds, given with its digest as what the agent knows of it. |
| `caelumora-tool-workspace/src/component/tool/files/replace_in_file.rs` | The tool `replace_in_file` of `workspace`: a text replaced in a file of the workspace - once, unless every occurrence is to be replaced -, only as the agent knew the file, if it did. |
| `caelumora-tool-workspace/src/component/tool/files/write_file.rs` | The tool `write_file` of `workspace`: a file of the workspace written whole - only as the agent knew it, if it did -, what it wrote given as what the agent knows of the file now. |
| `caelumora-tool-workspace/src/component/tool/mod.rs` | The facet `ToolProvider` of `workspace` (issues 251, 290, 584): the tools on the session's workspace, each a type of its own. |
| `caelumora-tool-workspace/src/component/tool/shell.rs` | The shell tools of `workspace`, each a type of its own (issue 584): processes in the workspace, through the `Shell` the workspace's writer hands out (`WorkspaceWriter::shell`, reached by `shell`), which sees the processes started in that channel alone. |
| `caelumora-tool-workspace/src/lib.rs` | What an agent is given to work on the session's workspace (issues 428, 532): the component kind `workspace` (`component`), with the tools on its files and those of its shell, and the prompt part that tells the agent which workspace it works on, and the plugin of the agent side that registers it (`plugin`). |
| `caelumora-tool-workspace/src/plugin.rs` | How the tools of the workspace are joined to the kernel (issues 428, 532): their texts and the component kind `workspace`. |
| `caelumora-tool-workspace/src/testing.rs` | What the tests of the tools share: the texts they are given. |
| `caelumora-tool-workspace/tests/workspace_tools.rs` | The tools of the workspace through the whole kernel (issues 251, 264, 267, 290, 428): the plugin joined to the world of the security suite - the ownership policy, recording what it is asked, and alice, bob and carol (`caelumora_kernel::testing`) - with the agents (`caelumora_agent_internal::testing`). |

## caelumora-tui

| File | Responsibility |
|---|---|
| `caelumora-tui/src/activity.rs` | What goes on in the session followed, as the screen shows it: the answers of the thread followed, and every place the user can be (issues 572, 615). |
| `caelumora-tui/src/asking.rs` | What the terminal asks the user to decide now (issue 571): an approval pending in the channel talked in, or the next of the questions put to them, with what the choices they answer it by mean - which both ways of drawing word alike (`screen/words.rs`), each styling them its own way. |
| `caelumora-tui/src/channels.rs` | The channels of a session the terminal follows for the user, and the one they talk in (issue 561). |
| `caelumora-tui/src/commands/agent.rs` | The terminal's command on the agents (issue 570): `/agent retry`. |
| `caelumora-tui/src/commands/approval.rs` | The terminal's commands on the calls waiting for approval (issues 570, 571): `/approval approve` and `deny`. |
| `caelumora-tui/src/commands/channel.rs` | The terminal's command on the channels of the session (issue 570): `/channel switch`. |
| `caelumora-tui/src/commands/exit.rs` | `/exit` (issue 570): the program ended. |
| `caelumora-tui/src/commands/mod.rs` | The commands the terminal carries out itself (issues 570, 583): each a type of its own, named by the rules of the commands of a channel, and what `/help` tells of them. |
| `caelumora-tui/src/commands/question.rs` | The terminal's commands on the questions put to the user (issues 570, 571): `/question answer` and `decline`. |
| `caelumora-tui/src/commands/session.rs` | The terminal's commands on the sessions of the directory (issues 570, 571): `/session list`, `new`, `resume` and `delete`. |
| `caelumora-tui/src/commands/thread.rs` | The terminal's commands on the threads of the channel talked in (issue 595): `/thread list`, `/thread follow` and `/thread line`. |
| `caelumora-tui/src/followed.rs` | A channel as the terminal follows it for the user: what it prints and shows of what the channel shows, and what the user's commands there need of it (issues 561, 615). |
| `caelumora-tui/src/here.rs` | The place of the directory the terminal program was started in (issue 554): the storage of workspaces that keeps every workspace there, and the project and the workspace that belong to the directory, found by its name. |
| `caelumora-tui/src/home.rs` | Where the terminal program keeps what a person writes and what it writes itself (issue 554): the directories of XDG, the configuration it is built with unless given another, and the files of a first start. |
| `caelumora-tui/src/id_prefix.rs` | What the terminal names by the beginning of its id (issue 571) - a session, an approval, questions -, since no id is typed in full: the one alone that begins so, or why there is none. |
| `caelumora-tui/src/lib.rs` |  |
| `caelumora-tui/src/main.rs` | The terminal frontend: a user talks, line by line, in the channels of a session of the directory the program was started in (issue 554) - one started from a template, or one of the directory continued or resumed -, in one at a time (issue 561); or it is asked what a definition's file is to its store (`id`). |
| `caelumora-tui/src/printed.rs` | What the terminal prints of the channels it follows and of itself, by its meaning, which each way of drawing shows its own way (issue 569). |
| `caelumora-tui/src/screen/full/call.rs` | A tool call as the full-screen terminal shows it (issue 586): one entry of what was printed - a head telling who calls what and how it ended, and below it, folded until the user unfolds it, what its result's presentation shows of the call and its result. |
| `caelumora-tui/src/screen/full/choosing.rs` | What is asked of the user in the full-screen terminal, as a choice above the line typed: the choice the cursor stands on, those checked, and the keys and clicks that move, check and choose (issues 571, 576). |
| `caelumora-tui/src/screen/full/clipboard.rs` | The clipboard and the primary selection what the user marks in the full-screen terminal is copied to (issue 576). |
| `caelumora-tui/src/screen/full/input.rs` | The line the user types in the full-screen terminal, as keys edit it: its text, where the cursor stands in it, what was deleted and the changes to undo, and the lines typed before (issues 569, 629). |
| `caelumora-tui/src/screen/full/mod.rs` | The way of drawing `full`: the terminal's whole window, what was printed scrolled above and the line typed below, as Claude Code draws it (issue 569). |
| `caelumora-tui/src/screen/full/scrollback.rs` | What the full-screen terminal printed, and what streams after it, as the lines its upper part scrolls through (issue 569): what was printed as lines, and the tool calls among it as entries of their own, which their results join and which fold and unfold (issue 586). |
| `caelumora-tui/src/screen/full/selection.rs` | What the user marks with the mouse in the full-screen terminal, as a terminal marks it (issue 576). |
| `caelumora-tui/src/screen/full/styled.rs` | How the full-screen terminal draws what it prints and what goes on: in lines styled by what they tell (issues 569, 572, 615). |
| `caelumora-tui/src/screen/line.rs` | The way of drawing `line`: what is printed is written line by line, and what the user types is read by rustyline (issue 569), which completes it at Tab from what can be typed (`Completing`, issue 579) - listing the candidates at a second Tab, as lines a screen reader reads, and hinting nothing beside the cursor. |
| `caelumora-tui/src/screen/mod.rs` | How the terminal shows what it prints and reads what the user types: one way of drawing per implementation of [`Screen`] (issue 569). |
| `caelumora-tui/src/screen/words.rs` | The words in which both ways of drawing tell what is printed and what is asked, each styling them its own way (issues 569, 571). |
| `caelumora-tui/src/sessions.rs` | The sessions of the directory the terminal program works in (issues 554, 570), as its user reaches them: those of its project, listed by their last message, newest first, started, continued, resumed, stopped as the terminal leaves them, and deleted. |
| `caelumora-tui/src/talk.rs` | The talk of the user in the terminal (issues 28, 570, 571, 579): the channels it follows, what a line typed does in them - a command of the terminal carried out, what is asked of the user answered, or what is left sent to the channel talked in -, what they show, what is asked, and what the user can type there. |
| `caelumora-tui/src/typeable.rs` | What the user can type, how a line typed is read, and what completes a line from it (issue 579): a snapshot of the commands, handles, channels, personalities, sessions and templates the talk knew when it was last read, which both ways of drawing complete what is typed from. |
| `caelumora-tui/src/under_way.rs` | An answer of an agent under way in a channel, as the terminal keeps it from what the channel shows (issue 569). |

## caelumora-users

| File | Responsibility |
|---|---|
| `caelumora-users/src/accept_any.rs` | `AcceptAnyUserBackend`: a development stand-in that accepts every username with any credential (issue 25), giving the users it names their roles. |
| `caelumora-users/src/controller.rs` | `UserController`: the live user of this instance, with their profile (issue 121). |
| `caelumora-users/src/file.rs` | `FileUserBackend`: the users of a YAML file written by hand (issue 25) - the smallest source of identities that verifies a credential. |
| `caelumora-users/src/lib.rs` | Users: the sources of their identities, the verification of their credentials, their controllers, and the service `users` that makes their manager (`plugin`). |
| `caelumora-users/src/manager.rs` | `UserManager`: the ordered chain of `UserBackend`s and the one writer of user records. |
| `caelumora-users/src/plugin.rs` | How the users are joined to a program: as the service `users` of the microkernel, over the backends the plugins bring. |

## caelumora-workspaces

| File | Responsibility |
|---|---|
| `caelumora-workspaces/src/controller.rs` | `WorkspaceController`: the one writer of a live workspace in this instance, with its storage. |
| `caelumora-workspaces/src/lib.rs` | Workspaces, the places where files lie and processes run, as entities; and the service `workspaces` that makes their manager (`plugin`). |
| `caelumora-workspaces/src/manager.rs` | `WorkspaceManager`: making, deleting, restoring and purging workspaces, stored first, then announced, each with its place in its storage, and handing out their controllers. |
| `caelumora-workspaces/src/plugin.rs` | How the workspaces are joined to a program: as the service `workspaces` of the microkernel, which makes their manager over the storages the configuration names. |
| `caelumora-workspaces/src/spec.rs` | `WorkspaceSpec`: what a new workspace should be, as it was asked. |
| `caelumora-workspaces/src/storage/local.rs` | The `local` storage (issue 251, part A): a directory per workspace under a root on Caelumora's host, read and written by Caelumora itself - or, as the storage `directory` (issue 554), every workspace in the one directory a program of one person was started in. |
| `caelumora-workspaces/src/storage/local_shell.rs` | The shell of the `local` storage (issue 251): commands run with `bash -c` in the workspace's directory on Caelumora's host, as its user - so it is opt-in (`shell` of the storage) and meant for development, tests, and a program of one person, whose commands are its user's. |
| `caelumora-workspaces/src/storage/mod.rs` | How a workspace is reached (issue 251, part A): every workspace lies in a storage (`WorkspaceStorage`), which makes and removes the place of a workspace there and hands out its `WorkspaceFiles` - the one handle through which its files are read and written, writing no file larger than its storage takes (`max_file_bytes`, a parameter of the storage). |
| `caelumora-workspaces/src/storage/processes.rs` | The processes of the workspaces of one storage: each by its workspace, the scope it was started with and its id. |
