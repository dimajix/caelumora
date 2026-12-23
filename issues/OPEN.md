# Open Issues

The issues that are `open` or `in progress`: the bugs first, then by area, those of priority
`low` last; within a section by priority, then by number. Generated from the field lines of the
issue files by `issues/generate.sh`, like [INDEX.md](INDEX.md) - never edit it by hand.

## Bugs

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [666](666-a-session-whose-run-ended-stays-registered.md) | open | medium | bug | A channel that panics ends `SessionLoop::run` with every channel, but the session stays registered as running until it is stopped: none of its channels runs any more, a channel created in it never starts, and a procedure that waits for `run` of one of them - taking someone in, a founder's start, a thread opened - waits for ever, holding its locks. |
| [671](671-a-deletion-while-stopped-does-not-reach-the-actors.md) | open | medium | bug | Deleting a channel or a session that runs has its actors leave - agents give their turns up, an external agent cancels its open remote tasks -, but deleting one that does not run ends nothing of them: they stopped with their session keeping their turns and remote tasks, so an external agent's remote tasks are never cancelled, and restored and opened again, an agent resumes the turn of before the deletion. |
| [143](143-joining-a-channel-with-foreign-knowledge.md) | open | low | bug | A participant added to a channel later sees what its agents read from other sessions, whose participants never agreed to be read by them. |
| [588](588-a-person-s-call-is-released-without-its-result.md) | open | low | bug | A message carrying a person's call (issue 587) is reclassified and fitted into a lowered channel by its own classification alone, while its tool results keep theirs, so whoever is given the message is labelled below what it read, or loses more than the result. |
| [675](675-a-templates-access-lists-are-checked-only-when-a-session-is-made.md) | open | low | bug | The access lists a session template holds for the sessions and channels made of it - `SessionTemplate::access`, `ChannelTemplate::access` - are stored without anybody asking whether their entries name someone, or someone the policy lets be granted a right, so that a template naming an agent or nobody is stored, and every session made of it fails as it is stored. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [676](676-a-vaults-access-list-is-taken-unchecked-from-the-configuration.md) | open | low | bug | The access list of a vault of secrets is taken from the configuration (`VaultConfig::acl`) without asking whether its entries name someone, or someone the policy lets be granted a right, so that an entry for an agent is ignored without a word instead of being refused as the configuration is read. Part of epic [632](632-epic-architecture-of-the-core.md). |

## Persistence

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [669](669-a-deleted-agent-rests-in-its-channels.md) | open | medium | feature | Deleting an agent leaves it listed in every channel it took part in, resting, so that every place that meets it has to check whether it is still there - a running channel records its leave, a stopped one does not -, against the rule that deleting and restoring are events of an entity's lifecycle that stay visible as such, with all their consequences. Part of epic [632](632-epic-architecture-of-the-core.md). |

## Sessions and channels

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [381](381-inactive-channels-held-in-memory.md) | open | medium | feature | A channel nobody has spoken in for days keeps its loop, its actors and their states in memory until its session is stopped, and nothing notices that it is idle. Part of epic [378](378-resource-management-epic.md). |
| [382](382-agents-held-without-a-session.md) | open | medium | feature | An agent stays loaded with its memory while nothing uses it, and what still holds it once its sessions are unloaded has not been checked. Part of epic [378](378-resource-management-epic.md). |
| [612](612-an-agent-cannot-keep-an-appointment.md) | open | medium | feature | An agent works only when someone speaks to it: it cannot note that something is to be done at a time or again and again - a reminder, a daily report, a meeting - and nothing wakes it then, so whatever is to happen later needs a person to ask for it at that time. |
| [617](617-epic-a-company-that-works-on-its-own.md) | open | medium | epic | Epic for modelling a whole company in Caelumora that works on its own: nothing shows how agents, people, sessions and projects are to be put together so that a company does its work with little human help, and the gaps such a company runs into are not known; the goal is an example seed of a complete company and every gap closed it needs. |
| [618](618-nothing-outside-a-channel-starts-an-agent-s-work.md) | open | medium | question | An agent's work begins only with something said or given in a channel by a participant or a delegate; an event outside every channel - an appointment falling due, a mail arriving, a message on a messenger - has no way to become an agent's work, and nothing says who would bring it in, where it lands, in whose name it runs and what may flow. |
| [660](660-the-moderator-is-a-facet-nobody-can-implement.md) | open | medium | refactoring | `Moderator` is a component facet with one implementation, `pub(crate)` so that no plugin can implement it, whose `Routing::audience` only test moderators set, and the `PolicyModerator` keeps its own roster of actors and its own copy of the last messages, which a restart loses; what is extended in practice is the `ResponderPolicy`, and every thread builds its moderator from the channel's components though a thread was to have a policy of its own. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [662](662-participation-is-written-per-place.md) | open | medium | refactoring | Coming into and going out of a session, a channel and a thread are one concept - a participant's part in a place, entered or left by a way - written as three entry enums, four procedures where two would do, parallel `require_*`, `take_into_*` and `let_go_from_*` functions, and the membership code of `Session` and `Channel` twice. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [670](670-a-participant-whose-actor-cannot-be-built-looks-available.md) | open | medium | feature | A participant whose actor cannot be built - its personality withdrawn, its components unreadable - is left out by its running channel with nothing but a warning in the log, while the participant list, the agents' prompts and its memberships show it as if it took part, and a mention of it is plain text that draws no one in and tells the writer nothing. Part of epic [632](632-epic-architecture-of-the-core.md). |

## Identity and access management

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [142](142-roles.md) | in progress | high | feature | Users carry roles as strings, but nothing says which roles exist or what they grant - clearances among them. |
| [169](169-changing-classified-content.md) | open | high | feature | Nothing says who may change something classified once it is written, or that what the writer has seen must fit into its classification. |
| [402](402-login-attempts-unlimited.md) | open | high | feature | `/auth/login` takes any number of attempts from anyone, so passwords can be guessed without limit, and every attempt costs the server an Argon2 verification that a flood of requests turns into exhausted memory and CPU. |
| [27](27-ldap-user-backend.md) | open | medium | feature | Where identities are managed in a directory, the system has no way to authenticate against it or read its groups. |
| [608](608-a-component-a-user-writes-acts-with-the-servers-position.md) | open | medium | question | Whoever may write a component decides what the server does with its own position - which hosts it sends requests to from inside its network, which files it reads with its own rights - and nothing but the absence of routes keeps users from writing components. |

## Audit

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [140](140-audit-log.md) | open | medium | feature | Acts that change who may see what - releases, participants, approvals, deletions - leave no record of who did them and when. |

## Tools and approvals

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [226](226-concurrent-tool-calls.md) | open | medium | feature | The tool calls of one step run one after the other, because every tool holds the turn while it runs, so a step of several slow calls takes the sum of their durations. |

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

## Maintenance

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [378](378-resource-management-epic.md) | open | medium | epic | Epic for resource management: the bracket around 376, 379–383 and 218, which reduce what the server holds in memory, and their recommended order. |
| [718](718-an-agent-finds-its-way-by-reading-the-code.md) | in progress | medium | feature | An agent starting a session reads about 70,000 tokens before it works, most of them a list of issue titles, and then finds where a concept lives, what a word means and why it is so by reading the code, because no document maps modules, terms and decisions to the code. |

## Code structure

| No. | Status | Priority | Type | Issue |
|---|---|---|---|---|
| [632](632-epic-architecture-of-the-core.md) | open | medium | epic | Epic for the architecture review of the core of 2026-11-29: the bracket around issues 633–665, which make the core's concepts general - one machinery for entity kinds, one actor contract with capabilities, one model of operations, one record of what happened, one writer of a channel's state - so that a feature stops changing the core in many places, and their recommended order. |
| [692](692-epic-a-service-architecture.md) | open | medium | epic | Epic for cutting today's kernel into services that find each other through a microkernel: the kernel is cut by layer, one subject's parts lying in several of its directories, most of its modules reference each other in one cycle, and services, components and frontends are wired in several ways, so that no boundary between subjects shows in the crates or holds in the wiring. |
| [696](696-the-subjects-into-crates-of-their-own.md) | open | medium | refactoring | The kernel's subjects are modules of one crate, which see each other's implementations through `pub(crate)`, so that nothing but review keeps one from using another past its interface. Part of epic [692](692-epic-a-service-architecture.md). |
| [698](698-epic-the-code-follows-the-revised-rules.md) | open | medium | epic | Epic for bringing the code in line with the rulebook revised on 2026-12-19: comments carry history and issue numbers, methods are cut for their callers, concepts and layers repeat one another, and public methods serve tests alone. |
| [699](699-comments-say-what-holds.md) | open | medium | refactoring | Comments hold about 5,460 issue references, many tell how the code came to be or who calls it, and doc comments run longer than their code in asides between dashes, so that a reader has to dig the rule out of the history. Part of epic [698](698-epic-the-code-follows-the-revised-rules.md). |
| [700](700-methods-cut-for-their-callers.md) | open | medium | refactoring | Methods are named and cut for the one caller that needed them (a verb per method, a fixed argument, a choice between alternatives), so that every new caller gets a method of its own instead of composing a generic one. Part of epic [698](698-epic-the-code-follows-the-revised-rules.md). |
| [701](701-the-agent-side-is-granted-what-it-can-derive.md) | open | medium | refactoring | `Work`, `Situation`, `Turn` and the runtimes offer values the agent side can derive from data it is given already, and one concept under two names, so that the list of grants at the boundary is longer than what it grants. Part of epic [698](698-epic-the-code-follows-the-revised-rules.md). |
| [703](703-what-goes-with-an-entity-is-one-concept.md) | in progress | medium | refactoring | What goes with an entity as it is deleted, restored or purged is said by ten names from four families of words (`Holder`, `LiesIn`, `Companion`, `KeptBehind`, `KeepsBehind`, `Within`, `ScopedKind`, `ScopedEntities`, `Cascaded`, `ScopeHolders`), and `Stored::Within` means the opposite of the trait `Within`. Part of epic [698](698-epic-the-code-follows-the-revised-rules.md). |
| [705](705-concepts-to-merge.md) | open | medium | question | A reader of the kernel meets about 40 concepts, several of which do one thing by two names or two mechanisms, and the service architecture adds about ten more terms above the services. Part of epic [698](698-epic-the-code-follows-the-revised-rules.md). |
| [706](706-a-members-reach-is-its-types.md) | open | medium | refactoring | 1,359 methods and fields in 267 files carry a reach of their own (`pub(crate)`, `pub(super)`), so that a type can open a method to a single caller elsewhere without it being part of its interface, and 75 methods are opened so. Part of epic [698](698-epic-the-code-follows-the-revised-rules.md). |
| [708](708-the-channel-loop-is-still-one-type-of-some-150-methods.md) | open | medium | refactoring | `ChannelLoop` has 147 methods in production code over nine files after [689](689-the-channel-loop-holds-its-actors-tasks-and-table-itself.md) cut out the tasks of its actors and the table of its participants, six times what the rule on large types looks at, and the steps a procedure takes on it with the proof of its lock each have a private twin without one. Part of epic [698](698-epic-the-code-follows-the-revised-rules.md). |
| [715](715-the-texts-into-a-service-of-their-own.md) | open | medium | refactoring | The catalogue of the texts given to models lies in the domain and is built by the kernel's builder, which the plugins and libraries add their texts to as they register, so that the texts are no service the other services are wired with, and the kernel's builder carries a subject that is not the kernel's. Part of epic [692](692-epic-a-service-architecture.md). |
| [717](717-the-groups-into-a-service-of-their-own.md) | open | medium | refactoring | The groups - the teams, their manager and controllers, and the groups of the participants of sessions, channels and projects - lie in the kernel and are made by its builder, which also binds the memberships the policies read to its store of groups, so that the groups are no service and the policies stay registered by the kernel's plugin. Part of epic [692](692-epic-a-service-architecture.md). |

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
| [661](661-delegation-is-followed-twice.md) | open | low | question | The channel follows a delegation's recorded entries in `Delegation` and five `follow_*` methods and keeps the delegate actor in step, which follows the same entries again from its inbox in a state machine of its own and gives what it found back through the door, where the channel checks that both agree. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [664](664-views-hand-out-running-loops.md) | in progress | low | refactoring | `SessionView::session_loop` hands a plugin's writer the running session so that it can act on a channel, though a view offers nothing that acts; `Views` is a service locator of 15 fields, holding `Participation` for one listing; and `SecurityContext` carries a session and a channel that no decision reads and only the sub-agents' writer uses to find its channel. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [665](665-smaller-findings-of-the-architecture-review.md) | open | low | refactoring | A handful of small duplications and misplaced methods remain from the architecture review - a participant's security context built twice, three "own" checks, two message lookups, control written per target, a controller that announces what is no change of its document, live predicates beside their page filters, two byte stores with two path types. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [672](672-reclassifying-asks-a-verb-of-its-own-for-some-kinds-only.md) | open | low | question | Reclassifying an entry of an agent's memory asks a verb of its own (`ReclassifyMemory`), which admits the same people as changing the memory, while reclassifying a workspace or a skill asks the kind's update verb, so that a policy can decide releasing apart from changing for one owner-only kind and not for the others. |
| [673](673-the-rest-routes-act-on-running-loops.md) | open | low | refactoring | A REST route reaches a channel by opening its session and holding its running loops (`ensure_session`, `open_channel`), and then changes what the channel is at its controller, acts through the loop and reaches the session's workspace through it, so that the server, which is to map HTTP to the kernel only, starts sessions to change them, passes by the procedures and their holds, and is handed what no permission was asked for. Part of epic [692](692-epic-a-service-architecture.md). |
| [678](678-manager-names-several-roles.md) | open | low | question | The name "Manager" is given to the maker and entry of a kind, to a register of live objects, to the writer of a document without a controller and to the authentication, so that the name says nothing about what a type is. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [682](682-what-is-left-of-the-session-manager.md) | open | low | refactoring | After issue 639 the `SessionManager` holds the lifecycles of sessions and channels and nothing else, `SessionRegister::kernel` hands out the kernel only for the undo of a session's creation, and `Compensation` logs an undo that fails by its step's name alone, without the ids that the undos written by hand logged. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [683](683-rest-handlers-that-replace-a-value-are-named-two-ways.md) | open | low | refactoring | The handlers of the REST server that replace a value of a session, a channel or the profile are named `set_…` for some values and `update_…` for others, though issue 677 names every controller's setter `set_…`, and the private `update_project` runs the procedure `Move` rather than setting anything. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [685](685-the-views-find-each-kinds-store-by-hand.md) | open | low | refactoring | Every node of a stored entity names the store it is read from by hand (`EntityView::store`) - the kernel's kinds from `Views::stores`, a plugin's from its manager, which lends its store for that (`SkillManager::store`, `ArtifactManager::store`) -, so that a manager carries a read and each kind writes again how its store is found. Part of epic [632](632-epic-architecture-of-the-core.md). |
| [691](691-a-sub-agent-knows-nothing-of-where-it-was-started.md) | open | low | feature | A sub-agent begins with its personality's prompt and its brief alone - its branch of its thread begins at the root -, so that whoever starts it has to write into the brief everything said before that the task needs; there is no way to start a sub-agent that knows the conversation it was started from, as a fork of Claude Code does. |
| [697](697-one-container-for-services-and-components.md) | open | low | refactoring | Services and an owner's components are resolved by two engines - the microkernel's wiring and the `ComponentRegistry` with its graph -, which declare and resolve alike but are built twice. Part of epic [692](692-epic-a-service-architecture.md). |
| [702](702-public-methods-only-tests-call.md) | open | low | refactoring | 37 public methods and 10 crate-visible ones are called by tests alone, so that the API of their types holds what only tests use. Part of epic [698](698-epic-the-code-follows-the-revised-rules.md). |
| [704](704-types-with-many-methods.md) | open | low | refactoring | About 20 types have more than 25 methods, `ChannelLoop` 98, where 90 % of the types have at most 12, and each may hold parts of its own or variants of one method. Part of epic [698](698-epic-the-code-follows-the-revised-rules.md). |
| [709](709-the-views-of-channels-and-participants-lie-apart-from-their-subject.md) | open | low | question | The views of channels and participants lie in `session::view` with the sessions', not in `session::channel` beside the channel they show, as the plan of issue 695 had them; whether they stay one module of the views or follow their subject is undecided. Part of epic [692](692-epic-a-service-architecture.md). |
