# Open Issues

The issues that are `open` or `in progress`: the bugs first, then by area, those of priority
`low` last; within a section by priority, then by number. Generated from the field lines of the
issue files by `issues/generate.sh`, like [INDEX.md](INDEX.md) - never edit it by hand.

## Bugs

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [666](666-a-session-whose-run-ended-stays-registered.md) | open | medium | bug | A channel that panics ends `SessionLoop::run` with every channel, but the session stays registered as running until it is stopped: none of its channels runs any more, a channel created in it never starts, and a procedure that waits for `run` of one of them - taking someone in, a founder's start, a thread opened - waits for ever, holding its locks. |
| [143](143-joining-a-channel-with-foreign-knowledge.md) | open | low | bug | A participant added to a channel later sees what its agents read from other sessions, whose participants never agreed to be read by them. |
| [588](588-a-person-s-call-is-released-without-its-result.md) | open | low | bug | A message carrying a person's call (issue 587) is reclassified and fitted into a lowered channel by its own classification alone, while its tool results keep theirs, so whoever is given the message is labelled below what it read, or loses more than the result. |

## Persistence

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [638](638-attributes-are-changed-by-copies-per-kind.md) | in progress | medium | refactoring | What every named, owned and shared entity has - a name in a scope, a description, an access list - is changed by methods and update variants written again for each kind, the registry of shared controllers is copied five times and the revision retry four times. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [669](669-a-deleted-agent-rests-in-its-channels.md) | open | medium | feature | Deleting an agent leaves it listed in every channel it took part in, resting, so that every place that meets it has to check whether it is still there - a running channel records its leave, a stopped one does not -, against the rule that deleting and restoring are events of an entity's lifecycle that stay visible as such, with all their consequences. Part of epic [632](632-epic-architecture-of-the-core.md). |

## Sessions and channels

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [381](381-inactive-channels-held-in-memory.md) | open | medium | feature | A channel nobody has spoken in for days keeps its loop, its actors and their states in memory until its session is stopped, and nothing notices that it is idle. Part of epic [378](378-resource-management-epic.md). |
| [382](382-agents-held-without-a-session.md) | open | medium | feature | An agent stays loaded with its memory while nothing uses it, and what still holds it once its sessions are unloaded has not been checked. Part of epic [378](378-resource-management-epic.md). |
| [612](612-an-agent-cannot-keep-an-appointment.md) | open | medium | feature | An agent works only when someone speaks to it: it cannot note that something is to be done at a time or again and again - a reminder, a daily report, a meeting - and nothing wakes it then, so whatever is to happen later needs a person to ask for it at that time. |
| [617](617-epic-a-company-that-works-on-its-own.md) | open | medium | epic | Epic for modelling a whole company in Caelumora that works on its own: nothing shows how agents, people, sessions and projects are to be put together so that a company does its work with little human help, and the gaps such a company runs into are not known; the goal is an example seed of a complete company and every gap closed it needs. |
| [618](618-nothing-outside-a-channel-starts-an-agent-s-work.md) | open | medium | question | An agent's work begins only with something said or given in a channel by a participant or a delegate; an event outside every channel - an appointment falling due, a mail arriving, a message on a messenger - has no way to become an agent's work, and nothing says who would bring it in, where it lands, in whose name it runs and what may flow. |
| [643](643-the-actor-trait-is-an-agents-trait.md) | open | medium | refactoring | Ten of the 19 methods of `Actor` are an agent's - turns, cancelling, retrying, interrupting a call, its tools and components - and the user's, approver's and delegate's actors leave them at defaults, so that every new turn feature changes every actor; the channel decides by `ActorId` kind where it means a capability - having turns, watching the whole channel. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [649](649-users-and-agents-differ-without-a-reason.md) | open | medium | feature | Only users may nudge, a mentioned agent is asked to respond while a mentioned user is not, a person opens threads only at the line while an agent opens them anywhere, and where users and agents rightly differ - questions, deletion - the reason stands nowhere at the check. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [650](650-the-history-records-a-copy-of-the-event.md) | open | medium | refactoring | `HistoryEntry` mirrors `ActorEvent` variant by variant, `Envelope::entry` and `HistoryEntry::event` convert between them, `Recorded` keeps the envelope's head beside entries that repeat it, and each new kind of event therefore adds variants to two enums, arms to about 13 exhaustive matches and a hand-written digest scheme that nothing verifies. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [652](652-a-person-is-told-by-the-chat-role.md) | open | medium | feature | The channel's record decides that a call is a person's public act, heard by the other agents with its result, by `role == User`, and that an agent's calls are its work by `role == Assistant`, so that the kernel's record carries a model's view, and an agent cannot act in public as a person does. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [659](659-procedures-start-a-session-to-change-it.md) | open | medium | feature | Ten procedures open their session, starting it if it does not run - resuming agents' turns and loading channels -, against the principle that what changes while an object does not run is written to its document and reconciled as it starts, and the hold of a session against other processes is taken by hand at six places beside the procedure's locks. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [660](660-the-moderator-is-a-facet-nobody-can-implement.md) | open | medium | refactoring | `Moderator` is a component facet with one implementation, `pub(crate)` so that no plugin can implement it, whose `Routing::audience` only test moderators set, and the `PolicyModerator` keeps its own roster of actors and its own copy of the last messages, which a restart loses; what is extended in practice is the `ResponderPolicy`, and every thread builds its moderator from the channel's components though a thread was to have a policy of its own. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [662](662-participation-is-written-per-place.md) | open | medium | refactoring | Coming into and going out of a session, a channel and a thread are one concept - a participant's part in a place, entered or left by a way - written as three entry enums, four procedures where two would do, parallel `require_*`, `take_into_*` and `let_go_from_*` functions, and the membership code of `Session` and `Channel` twice. Part of epic [632](632-epic-architecture-of-the-core.md). |

## Identity and access management

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [142](142-roles.md) | in progress | high | feature | Users carry roles as strings, but nothing says which roles exist or what they grant - clearances among them. |
| [169](169-changing-classified-content.md) | open | high | feature | Nothing says who may change something classified once it is written, or that what the writer has seen must fit into its classification. |
| [402](402-login-attempts-unlimited.md) | open | high | feature | `/auth/login` takes any number of attempts from anyone, so passwords can be guessed without limit, and every attempt costs the server an Argon2 verification that a flood of requests turns into exhausted memory and CPU. |
| [641](641-who-may-own-what-is-made-is-decided-in-twelve-places.md) | open | high | refactoring | The rule that rights belong to whoever answers for them - who may own what is made, and to whom rights may be granted - is written in about twelve places of the domain, the managers and the policy, which disagree: the domain admits an agent as owner while the managers refuse it, skills may belong to the system and artifacts may not. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [27](27-ldap-user-backend.md) | open | medium | feature | Where identities are managed in a directory, the system has no way to authenticate against it or read its groups. |
| [608](608-a-component-a-user-writes-acts-with-the-servers-position.md) | open | medium | question | Whoever may write a component decides what the server does with its own position - which hosts it sends requests to from inside its network, which files it reads with its own rights - and nothing but the absence of routes keeps users from writing components. |
| [640](640-views-and-access-questions-are-written-per-kind.md) | open | medium | refactoring | The views of agents, workspaces, projects, groups, skills and artifacts are one navigation written six times with a not-found variant each, `AccessQuestions` and three plugin traits are 25 wrappers that differ in the kind they ask about, and `view/mod.rs` mixes the root of the navigation with the kernel's directory of names and the rule of reaching. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [642](642-kernel-acts-are-variants-instead-of-verbs.md) | open | medium | refactoring | Nine acts of the kernel carry one entity's attributes and are decided by its rights, yet are variants of `ActionType`, so that each new act grows five places; whether the acting agent counts beside its principal is decided by which helper an arm happens to call, so that an agent taking part in a channel may read it but not open a thread there. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [651](651-who-sees-what-is-decided-by-method-pairs.md) | open | medium | feature | What a reader sees of a message is decided by parallel methods - `published`, `published_with_reasoning`, `for_context_readers` - on `Message`, `ActorEvent`, `Envelope` and `HistoryEntry`, by two flags in the store and by a cache of readers in the channel, and the readers of an agent's context get its owner-only reasoning live but not its owner-only tool arguments and results. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [654](654-a-clearance-is-not-the-flow-rule.md) | open | medium | feature | A clearance with a compartment does not see general information, while general information flows into every compartmented channel, so that a person cleared `confidential {hr}` alone may not read a general `confidential` channel but reads its messages once they are published into an `{hr}` channel - two rules, of which one promises more than it keeps. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [655](655-a-person-reads-a-channel-whole-or-not-at-all.md) | open | medium | question | An agent reads the entries of a channel that were released to the level of its place, even where it may not read the channel whole, while a person who may read a channel but is not cleared for it reads nothing of it - not even what was released to a level they are cleared for, which reaches them only through an agent. Part of epic [632](632-epic-architecture-of-the-core.md). |

## Audit

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [140](140-audit-log.md) | open | medium | feature | Acts that change who may see what - releases, participants, approvals, deletions - leave no record of who did them and when. |

## Tools and approvals

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [226](226-concurrent-tool-calls.md) | open | medium | feature | The tool calls of one step run one after the other, because every tool holds the turn while it runs, so a step of several slow calls takes the sum of their durations. |
| [645](645-tools-and-commands-are-described-twice.md) | open | medium | refactoring | An operation an actor may invoke is described twice - `ToolDescription` and `CommandDescription` with six more pairs of parallel types and five policy actions for invoking -, the same capability is written as a tool and as a command with two error translations, and `CommandContext` names its issuer `&UserActor` though commands use of it nothing a user alone has. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [646](646-a-persons-invocation-of-an-agents-operation-is-a-command-turn.md) | open | medium | feature | Tools, agent commands and activities all carry out an operation in an agent's turn and differ only in who triggers it, but a command runs as a turn of its own with events of its own, its answer is not classified or withheld as a tool's result is, and any participant may make an agent act with its owner's rights without anyone who answers for the agent agreeing. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [648](648-approvals-and-questions-are-implemented-twice.md) | open | medium | refactoring | A call that waits for people - for their approval, or for their answers to its questions - is put, answered, declined, withdrawn and decided by two parallel sets of types, events and registries, and an approval request names the agent but not who caused the call, so that whoever approves does not see on whose request the agent acts. Part of epic [632](632-epic-architecture-of-the-core.md). |

## User interaction

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [208](208-generated-artifacts.md) | open | high | feature | The images and resources of an MCP tool's result and the file parts of an external agent's answer are dropped; only their text is kept, and an MCP result without text is put into the context as JSON, base64 and all. |
| [298](298-pick-users-and-roles-to-share-with.md) | open | medium | feature | The web UI shares a workspace or an artifact only with the members of a session or channel, not with a user or a role by name, since the REST API lists neither. |
| [615](615-the-full-screen-terminal-lists-no-channels-or-threads.md) | in progress | medium | feature | `caelumora-tui`'s full-screen view shows nothing below the line typed and has a status line only while an answer is under way, so whoever works there does not see which channels the session has, which threads the channel talked in has, where they are, or anything else of the session at a glance, as Claude Code's status line shows it. |

## Context and knowledge

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [58](58-notes-in-every-prompt.md) | open | high | feature | Every note is put into every prompt in full, which grows without bound, and the writing agent sees its notes a second time as tool calls - revoked ones included. |
| [55](55-notes-by-reflection.md) | open | medium | feature | Notes are written only when the model thinks of calling a note tool while answering, so what an agent learnt in a turn is kept unreliably and never tidied up. |
| [166](166-memory-as-topic-documents.md) | open | medium | feature | Agent memory is a flat list of one-line entries, all of them in every prompt, with nothing to group, revise or fetch them by topic. |
| [550](550-a-skill-is-an-entity-alone.md) | open | medium | feature | A skill exists only as a `Skill` entity and cannot come from a Markdown file with a header, as other agent tools keep them, and it says nothing of itself but its name and one line, so nothing but the model's reading of that line can bring it into a turn without being asked. |
| [582](582-a-soul-the-agent-writes-itself.md) | open | medium | feature | An agent is what its personality makes it, word for word, so it cannot develop a character, a manner or values of its own over time, and what it learns about itself is either lost or mixed into its memory of facts. |
| [606](606-no-notes-belong-to-the-channel.md) | open | medium | feature | Every note in a channel belongs to the agent that wrote it and is read there only while that agent takes part, so a channel has no notes of its own - nothing that stays on its board when its author leaves, that users can write, or that another than its author can correct. |
| [653](653-the-agent-sides-recording-rules-lie-in-the-domain.md) | open | medium | refactoring | `AgentChannelState` holds both what the kernel reads of an agent - its transcript, the texts and tools it was given - and the agent side's rules of recording a turn, whose production callers are all on the agent side, imports `ContextResolver`, which imports it, and keeps an unsaved outbox as a field of stored state. Part of epic [632](632-epic-architecture-of-the-core.md). |

## Maintenance

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [378](378-resource-management-epic.md) | open | medium | epic | Epic for resource management: the bracket around 376, 379–383 and 218, which reduce what the server holds in memory, and their recommended order. |

## Code structure

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [556](556-what-an-id-lies-in-is-found-by-searching.md) | open | medium | question | The stores, the state stores and the storages of content are told an entity by its id alone, so a backend whose layout follows what encloses an entity - `home` of issue 554 - has to search for it; the events answered the same question with `Address`, and whether an access path derived from an id should serve both is open. |
| [632](632-epic-architecture-of-the-core.md) | open | medium | epic | Epic for the architecture review of the core of 2026-11-29: the bracket around issues 633–665, which make the core's concepts general - one machinery for entity kinds, one actor contract with capabilities, one model of operations, one record of what happened, one writer of a channel's state - so that a feature stops changing the core in many places, and their recommended order. |
| [639](639-a-kinds-lifecycle-is-assembled-from-five-pieces.md) | open | medium | refactoring | What happens when an entity is made, deleted, restored or purged is spread over `Lifecycle`, `ScopeHolders`, two names for what lies behind it and the group of its participants ordered by hand at 61 call sites, so that five managers look alike, the cascade of a scope's holder is written three times for each verb, and the `SessionManager` is a register, a guard and two lifecycles at once. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [644](644-the-actor-runtime-takes-the-work-at-every-call.md) | open | medium | refactoring | Twelve of the 28 methods of `ActorRuntime` take the initiator of the work, nine also its classification, which `Situation` and `Turn` curry back together, while `secrets` binds the work once - two styles for one concept, and every capability an agent needs adds the pair again. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [667](667-an-agents-state-machine-is-implicit.md) | open | medium | refactoring | `ActorState` flattens an agent's lifecycle, its sleep and the step of a turn into one enum beside a step kept per turn, its steps block the run loop so that control reaches it past the events through `RunControl`, and the rules of when what happens cut across every state in `AgentActor::run`. Part of epic [632](632-epic-architecture-of-the-core.md). |

## Integrations

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [548](548-a-workspace-container-has-to-run-a-server.md) | open | medium | feature | A workspace of an `open_terminal_docker` storage can only run in Open Terminal's image, needs a network Caelumora reaches it through, and keeps a key and a server beside the commands it is meant to contain, although Caelumora holds the Docker daemon that could reach the container without any of them. |
| [613](613-an-agent-cannot-read-or-send-email.md) | open | medium | feature | An agent has no mailbox: it cannot read mail from an IMAP account, learn that a new mail arrived, or send one, so mail - the way most people and companies outside reach each other - stays out of its reach, and with it any work that begins with a mail. |
| [614](614-no-messenger-reaches-a-channel.md) | open | medium | feature | Nobody can talk with an agent through a messenger - Telegram, Matrix, Signal, Slack -: a user can reach a channel only through the web UI or the terminal, and an agent cannot take part in a chat of people who are no users of Caelumora. |

## Low priority

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [07](07-session-deletion-audit.md) | in progress | low | feature | Deletion works since `540e482`; what remains open is whether and how a deletion is recorded. |
| [26](26-database-user-backend.md) | open | low | feature | A file cannot serve several processes or an existing corporate user table; no database-backed user provider exists. |
| [42](42-export-import-chats.md) | open | low | feature | Chats cannot be exported or imported, so a conversation cannot leave the server it happened on or be brought into another. |
| [59](59-retrieval-of-notes.md) | open | low | feature | Knowledge reaches the model only in full or when the model itself searches for it; nothing selects what is relevant to the turn. |
| [122](122-several-instances.md) | open | low | feature | The server cannot run in several instances: everything live is in one process, and nothing keeps agents and users in step between processes. |
| [124](124-observer-participants.md) | open | low | feature | Nobody can join a channel just to watch it: joining makes a participant who can write, and without joining it cannot be followed live. |
| [139](139-mcp-result-classification.md) | open | low | feature | An MCP server cannot classify its results one by one, only be configured with one classification for all of them. |
| [173](173-message-inspection.md) | open | low | feature | Nothing examines what a message says before the channel routes it, so content that should be classified stricter, redacted or refused reaches every participant. |
| [181](181-where-roles-decide.md) | open | low | question | Nobody has reviewed where a user's roles - and soon an agent's - enter a permission check; today only the clearance at a channel's door asks for them. |
| [182](182-entity-reads-not-cached.md) | open | low | feature | Personalities, agents and users are read from the store again for every use - for every member of a channel, on every turn - though they change rarely. |
| [237](237-erasing-a-message.md) | open | low | feature | A message written by mistake can be taken back but not erased: it stays in every participant's record and in the contexts built on it. |
| [238](238-retry-of-an-older-answer.md) | open | low | feature | Only an agent's last answer can be asked for again, and the alternatives of an answer are not kept. |
| [256](256-workspace-versions.md) | open | low | feature | A workspace has no versions: what a person, a file tool or a command overwrote cannot be taken back, and who changed what is not recorded. |
| [272](272-artifacts-in-s3.md) | open | low | feature | Artifacts can be kept only on the server's own disk, not in S3 or another object storage. |
| [283](283-show-agent-components.md) | open | low | feature | The web UI does not show what an agent was built from, so its owner cannot see which components it has or which came from an included list. |
| [287](287-memberships-cache.md) | open | low | feature | Every check of a membership or a role in an access list reads the entity store, for every event of a session or channel and every subscriber. |
| [305](305-skill-versions.md) | open | low | feature | A skill keeps only its current text: every change overwrites what it said, nobody sees what changed, and an earlier version cannot be made current again. |
| [307](307-load-and-performance-tests.md) | open | low | feature | Nothing measures how Caelumora behaves under load, so its bottlenecks are guessed at, and a real model would hide them behind its own latency. |
| [339](339-default-access-of-new-versions.md) | open | low | feature | Whom a new version of an artifact reaches is fixed to the channel it is published in, and neither a default for new versions nor a version's own list can be changed. |
| [340](340-teams-as-owners.md) | open | low | question | Only a person owns anything: no team can own what is done in its name, as a company does, so what is a team's result is one member's and goes with them. |
| [342](342-invitations.md) | open | low | feature | Nobody can be invited to a session or channel: who is added is taken in without being asked, told nothing beforehand and unable to decline. |
| [343](343-users-bring-their-own-secrets.md) | open | low | feature | A user cannot bring a secret of their own: every secret is the operator's, put into the configured providers, so an agent of one's own cannot reach a remote system with its owner's credential. |
| [346](346-subscription-topics-for-every-kind.md) | open | low | feature | The event bus has subscription topics only for sessions, channels, agents and users, so a plugin cannot follow a single entity - an artifact, say - without reading every event. |
| [433](433-mcp-tools-list-changed.md) | open | low | feature | An MCP server that announces a change of its tools (`notifications/tools/list_changed`) is not heard, so an agent follows the change only once its list of the server's tools expires. |
| [443](443-errors-carry-only-an-english-text.md) | open | low | feature | What an error tells a person - a problem detail of the REST API, what a failed turn or command tells its owner - is an English text written by the runtime, with nothing beside it from which a frontend could say the same in the person's language. |
| [444](444-texts-compiled-in-cannot-be-exported.md) | open | low | feature | A variant of the texts given to models is a directory of files of the form of those compiled in, but whoever runs the program without its sources has no copy of them to begin one with. |
| [454](454-rustdoc-warnings-unchecked.md) | open | low | refactoring | `cargo doc --workspace` warns 31 times that public documentation links to a private item, and neither clippy nor the pre-commit hook runs rustdoc, so such warnings only grow. |
| [460](460-kinds-kept-in-one-form-in-postgres.md) | open | low | feature | The Postgres store keeps every kind alike - a table of id, name, mark and body, searched by a GIN index of the body -, so a kind that is reached in a way of its own, such as the groups by their members, cannot have a table or column of its own that answers that faster. |
| [490](490-functions-longer-than-100-lines-since-rustfmt.md) | open | low | refactoring | Laid out by rustfmt (issue 487), 63 functions - 8 of production code, 55 tests - are longer than the 100 lines `clippy::too_many_lines` allows, and carry an `expect` of the lint instead of being split. |
| [508](508-bus-queue-unbounded.md) | in progress | low | feature | What is published waits for the event bus's dispatcher in a queue without a bound, so when the dispatcher falls behind, memory grows and every subscriber waits longer, and nothing tells. |
| [540](540-what-an-agent-saw-worded-anew.md) | open | low | feature | What an agent saw when it wrote a message is resolved with the catalogue's texts and the resolver's code as they are when it is asked, so it differs from what was sent once a template or the resolver changed, and nothing tells that it does. |
| [543](543-told-when-a-file-read-changed.md) | open | low | feature | A file the agent read and somebody else changed since is refused to be written over, but the agent learns of the change only when it tries to write, and answers and plans from what it read until then. |
| [647](647-agents-cannot-invoke-the-kernels-operations.md) | open | low | feature | What a person does through the session's channel commands - make a channel, take someone in, let them go, run a command in the workspace - an agent cannot do, since channel commands are kernel code admitted from users alone and no tool offers them, so that agents cannot start or shape work on their own. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [661](661-delegation-is-followed-twice.md) | open | low | question | The channel follows a delegation's recorded entries in `Delegation` and five `follow_*` methods and keeps the delegate actor in step, which follows the same entries again from its inbox in a state machine of its own and gives what it found back through the door, where the channel checks that both agree. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [664](664-views-hand-out-running-loops.md) | open | low | refactoring | `SessionView::session_loop` hands a plugin's writer the running session so that it can act on a channel, though a view offers nothing that acts; `Views` is a service locator of 15 fields, holding `Participation` for one listing; and `SecurityContext` carries a session and a channel that no decision reads and only the sub-agents' writer uses to find its channel. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [665](665-smaller-findings-of-the-architecture-review.md) | open | low | refactoring | A handful of small duplications and misplaced methods remain from the architecture review - a participant's security context built twice, three "own" checks, two message lookups, control written per target, a controller that announces what is no change of its document, live predicates beside their page filters, two byte stores with two path types. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [668](668-the-work-of-a-turn-is-not-composed.md) | open | low | refactoring | How a turn works towards its answer - the plain loop of model calls and tools, a plan worked through step by step, an activity such as compacting the context - is decided inside the agent's steps by checks of its own each, so that a new way of working changes the steps instead of being composed with the existing ones. Part of epic [632](632-epic-architecture-of-the-core.md). |
