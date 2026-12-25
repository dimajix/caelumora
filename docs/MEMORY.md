# Memory

What an agent remembers beyond the turn it is in: the notes it publishes in a channel, its private
notes, and its memory across channels and sessions; how it reads what other channels know; and how
every read is recorded. How a turn takes over what it staged is described in
[AGENT-TURN.md](AGENT-TURN.md); what may travel between channels in
[CONFIDENTIALITY.md](CONFIDENTIALITY.md). The principles behind all of it are recorded in
[19](../issues/19-memory-tiers.md); the words are defined under [Terms](#terms) below.

## Common rules

All three kinds of memory work alike:

*   **Ledgers that are only appended to.** Each is a ledger (`caelumora_domain::ledger::Ledger`, one
    type for both): a chain of changes on the generic `Chain` type (see
    [AGENT-TURN.md](AGENT-TURN.md#the-transcript-as-a-tree)), an entry added, updated, removed or
    reclassified, with the numbers handed out for new entries. What stands now is the chain read
    from start to end. A number is handed out once and never given again, and an entry updated
    keeps its own.
*   **Only the author changes them.** An agent notes, updates, revokes, remembers and forgets only
    its own entries.
*   **A person may have the agent change them.** What an agent keeps a person may have it write,
    change, revoke or reclassify by its operations (`/write note @agent …`, `/remember @agent …` and
    their kin, see [COMMANDS.md](COMMANDS.md#operations-of-an-agent), issue 645), as nothing else
    reaches them: the agent writes them still, in the person's call, approved as any call is (see
    [APPROVALS.md](APPROVALS.md#the-policy-of-calls)).
*   **Commit, don't write.** A tool stages its change on the turn; the change is applied when the
    turn is taken over, and a turn that fails leaves none. The one thing written at once is the
    number of a new entry, which its plugin reserves (below).
*   **What the turn sees** is the entries as they stand with the turn's own staged changes in them.
    An entry revoked in the turn that wrote it is revoked like any other: both changes are taken
    over, and its number is used up.
*   **The logic is a wrapper around the turn.** `TurnUnderWay` knows nothing of notes or memory; the
    notes' `TurnNotes` and the memory's `TurnMemory` hold the logic, and the components use them.
    What may be read of them, and which of a turn's changes are applied, their plugins decide.
*   **Every read is recorded** as knowledge (see [Recording what was
    read](#recording-what-was-read)).
*   **Written without approval.** What an entry says may rest on a claim the model did not verify -
    a participant's message posing as another's - and stands in the agent's name from then on; see
    [APPROVALS.md](APPROVALS.md#what-needs-approval).
*   **Shown alike.** The web UI shows a tool call on one entry as the entry's number, what was done
    to it and its new text where there is one - not the text of an entry revoked, forgotten or
    reclassified.

## Notes

The `notes` component lets an agent note what it wants to remember in a channel. Its tools
`write_note`, `update_note` and `revoke_note` change the agent's own notes; its prompt part gives
the model the notes of every agent in the channel. Notes belong to the agent that wrote them and are
published in the channel. The notes, public and private, are a system service of their own, brought
by the crates of `caelumora-notes/`: a plugin of the platform that keeps and decides
(`caelumora-notes`), one of the agent side with the components `notes` and `private_notes`
(`caelumora-notes-agent`), which a program lists as it lists the memory, what both name of them
(`caelumora-notes-domain`) and their routes (`caelumora-notes-rest`).

*   **Where they live.** The notes of an agent in a channel are one document of the plugin's kind
    (`notes`), kept under the agent and the channel (`AgentNotesId::of`) and owned by the agent's
    owner; it holds both ledgers, the public and the private one, and is made by the first number
    reserved. Every entry records the message it follows.
    It goes when its agent is purged, and when its channel is purged with its session or taken
    back as it is made (`Dependent`, see [PLUGINS.md](PLUGINS.md#what-a-plugin-is)).
*   **Reached as a system service.** A work reads its agent's ledgers in its channel, and what it
    may read of the notes elsewhere, through the `NotesReader` of its situation; a tool's call
    stages its changes with its output (`ToolOutput::stage`, a `NoteChange`), which the plugin
    commits when the turn completes through the `NotesWriter` it paired with them (see
    [PLUGINS.md](PLUGINS.md#what-a-system-service-offers-an-agents-work)).
*   **Updating** replaces the text of an entry that stands, which keeps its number and its place.
    The new text carries the label of the turn that wrote it, as a new entry does: a release of the
    old text does not carry over. The entry stands where it was updated.
*   **Numbers.** Notes are numbered per agent and ledger, counting up, and a number is never given
    again, so that a model can repeat it to update or revoke. The number of a new note is reserved
    at once by the plugin (`NotesWriter::reserve_id`) and stored with the notes, in the name of the
    work, so that every process counts on from it: the agent's turns in the channel's threads note
    at the same time, one waiting for a person while another is taken, and would otherwise give
    the same number. A note is committed only of a number reserved in its ledger.
*   **Changed where they were written.** The tools change notes of the turn's channel only; the
    ledger of another channel is written by the agent's actor there. A number names a note in one
    ledger, so numbers are shown only for notes of the turn's channel: notes of other channels are
    listed without them, public and private alike.
*   **Committed after the answer.** The writer of the agent's notes in the channel
    (`NotesController`) commits a turn's changes when the turn is taken over, after its last message
    in the history and before `TurnFinished` ends it, so that whoever reacts to the end of the turn
    reads the notes it left. It checks each, all or none: of the ledgers of the work's agent in the
    work's channel alone, a new note of a number reserved and never given, a note changed one that
    stands, each classified within the work, a reclassification as the policy lets its author
    (`ReclassifyNote`). What is stored is announced to whoever reads the channel, as its
    `NOTES_CHANGED`, without content.
*   **Reading.** Others read published notes as they are stored, so only notes of finished turns
    are ever seen.
*   **Prompt part.** A part before the turn's input unless its `position` says otherwise, empty
    when nothing is noted: the agent's own notes first, then those of the other agents of the
    channel.
*   **Read as the channel's.** Though each note is its author's, what is noted in a channel is read
    as the channel's, as a notice board is: whoever reads the channel reads the notes of its agents
    (`AgentNotesBoard`, an extension of the channel's view), nothing asked of the agents themselves.
    Clients read them per agent over REST as they open the channel, and again when the global
    stream announces a change (see
    [WEB-UI.md](WEB-UI.md#participants-moderator-and-notes)); `/channel notes` shows them (see
    [COMMANDS.md](COMMANDS.md)).
*   **Taken along.** Only the agents taking part in a channel are read there: the notes of one that
    leaves, is removed or is deleted - resting in the channel - are no longer read as the
    channel's. They are kept and read again when it returns or is restored; purged, they go with it
    ([581](../issues/581-the-notes-of-an-agent-that-left-fall-off-the-board.md)). Its notes are
    what it holds while it takes part, and only it could revoke them.
*   **Read in part.** Of a channel read in part, which shows no participants (see
    [CONFIDENTIALITY.md](CONFIDENTIALITY.md#reading-a-channel-in-part)), the board holds only the
    agents listed in it whose notes were released to the reader - those notes, the agent named as
    their author, as a released message names its sender; none released, the board is empty. Such a
    channel is reached only where one of its messages was released: notes released in a channel of
    which no message was are not read (issue 655).

## Private notes

The `private_notes` component gives an agent a second ledger per channel, with its own tools
`write_private_note`, `update_private_note` and `revoke_private_note`, staged and taken over like
public notes.

*   **Own numbering.** Private notes are numbered separately, so that gaps in the public numbers do
    not reveal them.
*   **Prompt part.** Its part, before the turn's input unless its `position` says otherwise, shows
    the agent its private notes of this channel and of every other channel of the session it takes
    or took part in, as far as they may be copied into this one (see
    [reading other channels](#reading-other-channels)). It reaches them through the agent itself,
    not through the channels (`NotesReader::own_private_elsewhere`). A note carries
    [the turn's label](CONFIDENTIALITY.md#what-a-turn-writes-as), stamped when it is written, and is
    read note by note; `reclassify_private_note` changes it (see
    [CONFIDENTIALITY.md](CONFIDENTIALITY.md#reclassification)).
*   **Hidden calls.** The tools are hidden, so their calls are never published to the channel.
    "Private" means private from other agents and other users, not from the agent's owner, who
    sees them in the context panel, in the chat as whoever may read the agent's context does
    (issue 651), and - from every channel of the session they may read - in the private notes
    panel (see [WEB-UI.md](WEB-UI.md)). `/private-notes @agent`, an operation of the agent a
    person invokes, shows whoever invoked it what the prompt part shows the model - one who
    does not answer for the agent once one who does approved it by their own click, never by a
    rule (see [APPROVALS.md](APPROVALS.md#rules-of-a-person)) -, read through the agent, as the
    agent reads them, so also of a channel it left that the owner may not read, which the panel,
    reading through the channels, leaves out; whoever may read the agent's context is shown it
    too, as every hidden call.

## Agent memory

The `agent_memory` component lets an agent remember what it should know across its channels and, for
agents of user or global scope, across sessions. It is an alternative to private notes, chosen per
personality. The memory is a system service of its own, cut into a crate per boundary as the skills
are: `caelumora-memory` the plugin of the platform that keeps and decides, `caelumora-memory-agent`
the plugin of the agent side with the component, and `caelumora-memory-domain` what both name, the
memory and the faces the work reaches it by. A program lists both plugins.

*   **Where it lives.** The memory of an agent is one document of the plugin's kind (`memory`), kept
    under the agent's id and owned by its owner; it holds the ledger. Every change records where it
    was made: the channel, and the privacy of that channel's session then. It is read and written
    in the agent's name, each read and write asked of the policy as for any document, and removed
    when the agent is purged.
*   **Tools.** `remember(text)`, `update_memory(id, text)` and `forget(id)`, all hidden: like
    private notes, memory is the agent's own, seen by its owner in the context panel and in the
    chat as whoever may read the agent's context (issue 651), and through `/memory @agent`, an
    operation of the agent a person invokes, which shows whoever invoked it what may be recalled
    where it is invoked, as the prompt part shows it - one who does not answer for the agent once
    one who does approved it by their own click, never by a rule (see
    [APPROVALS.md](APPROVALS.md#rules-of-a-person)) -, and whoever may read the agent's context.
*   **Reached as a system service.** A work reads what it may recall through the `MemoryReader` of
    its situation, and a turn reserves numbers through the `MemoryWriter` it is given and stages its
    changes, which the plugin commits when the turn completes (see
    [PLUGINS.md](PLUGINS.md#what-a-system-service-offers-an-agents-work)). Both are bound to the
    work's session as it reads it; a turn that reaches none neither recalls nor remembers.
*   **Where it is recalled.** Every entry carries the label of the turn that wrote it
    ([CONFIDENTIALITY.md](CONFIDENTIALITY.md#what-a-turn-writes-as)) and is recalled only where that
    may be read. The plugin decides it as it makes the reader, in the context of the work - the
    agent's, with its owner's rights - once per channel the entries come from; the agent side is
    handed only what it may recall (issue
    [518](../issues/518-memory-is-reached-through-the-agents-state.md)): a plugin of the agent side
    that left a question out would recall what it may not. Under the ownership policy an entry is
    recalled where its classification flows into the current channel's - within the session, and
    beyond it only where the entry's session permits it. In another session an entry is recalled
    only where both the privacy its session had when it was written and the privacy that session has
    now permit it, so that what was said under a private policy stays private and a session made
    private again takes back what it let go. The current privacy is looked up in the system's name,
    not along an edge the agent could follow; of a session that is gone, the one kept decides, and
    one that cannot be looked up recalls nothing.
*   **Changed where recalled.** Only entries recalled in a channel, or remembered in the turn, can
    be updated, forgotten or reclassified there (`reclassify_memory`, see
    [CONFIDENTIALITY.md](CONFIDENTIALITY.md#reclassification)). The component checks it so that its
    tool can answer the model; the plugin checks every change again as it commits it, all or none:
    an entry changed is one recalled there or added in the same turn, a new entry one of a number
    reserved and never given, each classified within the work, a reclassification as the policy
    lets the memory's owner.
*   **Prompt part.** A part before the turn's input unless its `position` says otherwise lists what
    may be recalled in the channel, as the memory is now. What it recalls is recorded as the agent's
    private knowledge.
*   **Taken over on the current state.** A turn's changes are checked and applied by the writer of
    the agent's memory (`MemoryController`) to the memory as it is stored when the turn is taken
    over, under its lock, so
    that actors of the same agent in other channels and sessions neither lose nor overwrite each
    other's changes; changed meanwhile by another process, the memory is read and checked again.
    What is stored is announced, without what changed, to whoever may read the memory - its
    owner -, made as `Created`, changed as `Updated`.
    Where a change was made - the channel, and the privacy its session has then -
    the plugin derives from the place of the work, never from what the agent side tells.
*   **Numbers.** As a note's, the number of a new entry is reserved at once by the plugin and
    stored with the memory, since turns in several channels may remember at the same time:
    deliberately the exception to "commit, don't write". A memory is made by its first number
    reserved.

## Reading other channels

Components read what other channels know through the readers of the situation they are given
(`Situation::session`, a `SessionReader`, see [SECURITY.md](SECURITY.md#views)): the agent's
session, its channels and their histories; and through the `NotesReader`, the notes of the channels
and the agent's own private notes of the other channels, which the notes' plugin reads by the same
rules.

*   **From the own channel.** The agent reads as a viewer *from a place*: its channel, the
    classification its turn began with and its session's privacy.
*   **Who may read what.** Another channel is reached if the agent's owner may read it or the agent
    takes part in it itself (`GetChannel`), as a user reaches a channel they may read. Of a channel
    reached, the agent reads it as a whole if it may be copied into its own by their
    classifications (`may_copy_information`); otherwise entry by entry - message, its
    attachments, note - as each entry's classification may be copied. An entry released below its
    channel is read where the channel as a whole is not (see
    [CONFIDENTIALITY.md](CONFIDENTIALITY.md#reading-another-channel)), but no release reaches an
    agent that may not reach its channel.
*   **What the agent knows itself.** Its private notes of the session's other channels and its
    memory are reached through the agent, not through the channels: no `GetChannel` is asked, each
    entry is copied by the classifications alone. It heard or wrote them, and keeps them whoever
    takes part in those channels now - also of a channel it left and its owner may not read. A user
    who looks at an agent's private notes reaches them through the channels, as far as they may read
    them.
*   **No probing.** A channel that does not exist and one that may not be read, and of which no
    message was released, are the same error, so channels cannot be probed.
*   **Tools.** `read_notes(channel?)` in `notes` reads the notes of another channel, or without a
    channel of every channel it reaches - of one read in part those released, if any.
    `read_history(channel, last?, query?)` in
    `channel_history` reads another channel's conversation: the last messages, or those containing
    a text, read from the store back from the end only as far as they lie (issue 379). The calls
    heard in it - a command a person ran - are read as an agent in the channel hears them, in the
    same words (`calls_in_words`, issues 587, 652), found by a text in their description
    (`Filter::with_a_heard_call_containing`), and classified with what they answered
    (`Message::classification_with_results`). Both are the model's alone (issue 645): a person
    reads a channel's board and its history in their own name, by `/channel notes`, the REST
    server, the web UI and the terminal.

## Recording what was read

Every read is recorded as a `KnowledgeRef` - and what a tool wrote, which the agent knows as it
wrote it: the channel and its session, so that knowledge from another session can be told, and what
was read there (`KnowledgeSource`) with its digest - what an agent keeps (`Actor`), by the kind
that keeps it: its notes in the channel, the part `private` its private notes there, its memory
once per channel its recalled entries were written in; the channel's history up to where and from
where; an entity - a skill loaded into the turn as a whole, a file or directory of the session's
workspace by its place within it, its path.

A read is recorded with the turn (`TurnUnderWay::record_knowledge`) and goes into the `ContextRef`
of every message produced after it. A `PromptProvider` returns the knowledge its part contains with
the part, so prompt parts record their reads as well; a tool returns what it read with its output,
which the `ToolExecutor` keeps on the result and the turn records as it takes the call's end over
(`TurnUnderWay::take_call`), so that the transcript holds it (see [TOOLS.md](TOOLS.md)). What the
transcript holds is read back too: the file tools write a file only as the agent last knew it
(`Known::last_known`, read through `Turn::last_known`), and a compaction gives again what the agent
knew whole in the part it replaces (see [AGENT-TURN.md](AGENT-TURN.md#compaction)). What was read
is shown with the context of a message (see
[AGENT-TURN.md](AGENT-TURN.md#asking-what-an-agent-saw)). A turn that read private notes or memory
has seen private knowledge, which whoever records the reading marks so (`KnowledgeRef::private`),
and which makes its reasoning private (see [CONFIDENTIALITY.md](CONFIDENTIALITY.md)).

## Terms

The words for what an agent remembers are used in one sense each.

| Term | Meaning | Scope | Lifetime |
|---|---|---|---|
| **History** | The record of what happened, never rewritten or compressed: one per channel, for every participant (issue 417) - every message said, with what an agent's own was produced from, a plan's steps and a turn given up too, how each turn ended, the commands an agent carried out, who joined or left, what an agent was given and where it stopped reading a prompt part given -, each entry with whom it went to, so that each reader is given what reached them. | channel | session |
| **Transcript** | The sequence of messages an agent's context is built from: its own messages in full, with tool calls and internal steps, and what others said as it received them; may be compacted. Not the history, which is the channel's public record. | agent in channel | session |
| **Prompt part** | Text given besides the conversation - the system prompt, notes - transient, recorded by digest, or given into the transcript where it changed, and then a message of it (see [AGENT-TURN.md](AGENT-TURN.md#prompt-parts)). | turn, or agent in channel as the transcript | transient, or as the transcript |
| **Context** | What one call of the model is given: prompt parts, the transcript and the tools offered - "context" in the usual LLM sense; reconstructable through `ContextRef` ("what the agent saw"). | one call | transient |
| **Turn state** | The working state of a turn: plan, pending tool calls, the changes staged for its notes and its memory. | agent in channel | turn |
| **Notes** | Entries in an agent's public ledger of notes of one channel, published there, with provenance; only the author writes and revokes. | agent in channel | session |
| **Session memory** | The union of the public ledgers of notes of all agents in all channels of a session - a view, not a store. | session | session |
| **Agent memory** | An alternative to private notes, chosen per personality: what an agent remembers across its channels and sessions, each entry recalled only where its label may be read. | agent | beyond the session |
| **Private notes** | An agent's private ledger of notes in one channel - the same mechanism as notes, readable only by the agent. | agent in channel | session |
| **Agent session memory** | The union of an agent's private ledgers of notes across its channels - a view, readable only by the agent, each note only where its classification allows. | agent in session | session |
| **Workspace** | Documents several channels edit together; every change an effect ([20](../issues/20-transactional-effects.md)). | session or beyond | until deleted |

A **skill** is no tier of memory ([SKILLS.md](SKILLS.md)): not what an agent knows but how a task is
done, a document a user owns and edits, which an agent loads into a turn - where it stands in the
transcript as any message does - and may write for its owner.

Two technical words are not tiers: **state** is the container the `StateStore` keeps (history,
context and turn state live *in* state), as opposed to **entities** in the `EntityStore` - the
notes and the memory among them; and
the structs named `…Context` (`SecurityContext`, `EventContext`, `ComponentContext`,
`CommandContext`, `TurnUnderWay`) are *operation contexts*, the circumstances an operation runs in,
unrelated to the model's context. In prose, "context" alone always means the model's context; the
others are named in full.
