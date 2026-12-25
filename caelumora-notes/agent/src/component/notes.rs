//! The `notes` component (issue 17): an agent notes what it wants to
//! remember in a channel, and is given what every agent of the channel noted.
//!
//! Its tools `write_note`, `update_note` and `revoke_note` change the agent's own notes - committed
//! by the plugin when the turn completes, see `TurnNotes`; `read_notes` reads the notes of
//! another channel of the session, or of all it may read. Every read is recorded as a
//! `KnowledgeRef` with the turn's messages. Its prompt part gives the model the notes of all agents
//! of the channel before the turn's input (`PromptPosition::BeforeTurnInput`) unless its
//! `position` says otherwise, not in the system prompt, so that changing notes do not invalidate
//! the prompt cache (issue 47).

use crate::component::turn::TurnNotes;
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agent_body::prompt::{
    texts_of, writing_for_the_model, ContextError, PositionParams, Prompt, PromptPosition,
    PromptProvider,
};
use caelumora_agent_body::situation::Situation;
use caelumora_agent_internal::tool::{
    classification_argument, id_argument, reclassify_parameters, text_argument, FixedTools,
    Invocation, Tool, ToolError, ToolOutput, ToolProvider, ToolResult, NOTE_PRESENTATION,
};
use caelumora_agent_internal::turn::Turn;
use caelumora_api::component::{ComponentFacets, ComponentKind, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::operation::{arguments, described, tool_text, Operation};
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{KnowledgeRef, KnowledgeSource};
use caelumora_domain::operation::{
    Access, Accesses, CallPresentation, CallVisibility, Invokers, OperationDescription, Parameter,
    Parameters, ValueSchema,
};
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use caelumora_domain::session::SessionId;
use caelumora_domain::value::operation_name::OperationName;
use caelumora_notes_domain::extension::{NotesReader, NotesWriter};
use caelumora_notes_domain::note::{AgentNotes, Note, NoteId, NoteKind, PublishedNotes};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
use tracing::warn;

/// The notes of channels read (issue 303): the `channels` of its result,
/// each with its `channel` name and its `notes` - each `by` whom, its
/// `text` and, in the reader's own channel, its `id`.
const NOTE_LIST_PRESENTATION: CallPresentation = CallPresentation::new("note_list");

pub const NOTES_KIND: &str = "notes";

const WRITE_NOTE_TOOL_NAME: &str = "write_note";
const UPDATE_NOTE_TOOL_NAME: &str = "update_note";
const REVOKE_NOTE_TOOL_NAME: &str = "revoke_note";
const READ_NOTES_TOOL_NAME: &str = "read_notes";
const RECLASSIFY_NOTE_TOOL_NAME: &str = "reclassify_note";

/// The text of its prompt part in the prompt catalogue.
const TEXT: &str = "notes.notes";

#[derive(Debug)]
struct NotesComponent {
    /// The texts of its prompt part (issue 57).
    prompts: PromptTexts,
    /// Where its prompt part goes: before the turn's input unless configured otherwise.
    position: PromptPosition,
}

impl NotesComponent {
    /// The component, its prompt part at `position`, its texts from `prompts`.
    pub(crate) fn new(position: PromptPosition, prompts: PromptTexts) -> Self {
        Self { prompts, position }
    }
}

/// The tools of the component, their texts from `prompts`.
///
/// # Errors
/// `PromptError` if one of them cannot be had.
fn tools(prompts: &PromptTexts) -> Result<FixedTools, PromptError> {
    let names = [
        WRITE_NOTE_TOOL_NAME,
        UPDATE_NOTE_TOOL_NAME,
        REVOKE_NOTE_TOOL_NAME,
        RECLASSIFY_NOTE_TOOL_NAME,
    ];
    let mut tools = note_tools(prompts, NOTES_KIND, NoteKind::Public, names)?;
    // The model's alone (issue 645): a person reads a channel's board by `/channel notes`, the
    // REST server and the web UI, in their own name.
    let read_notes = OperationDescription {
        summary: Some("Reads what the agents noted in a channel of the session.".to_string()),
        parameters: Parameters::new([Parameter::optional("channel")]),
        presentation: NOTE_LIST_PRESENTATION,
        accesses: Accesses::Declared(vec![Access::read(NOTES)]),
        invokers: Invokers::Model,
        ..OperationDescription::new(OperationName::of_tool_name(READ_NOTES_TOOL_NAME))
    };
    let description = described(prompts, NAMESPACE, NOTES_KIND, read_notes, ())?;
    tools.push(Arc::new(ReadNotesTool { description }));
    Ok(FixedTools::new(tool_text(prompts, NAMESPACE, NOTES_KIND, "description", ())?, tools))
}

/// What the calls of its tools touch (issue 667): the notes, of either kind - read by the one
/// tool, written by the others -, named as one, so that a read waits for a note written before it.
pub(super) const NOTES: &str = "notes://**";

/// The tools that write, update, revoke and reclassify the agent's notes of `kind`, named `write`,
/// `update`, `revoke` and `reclassify`, their texts those of the component kind `component` in
/// `prompts`: published notes' calls shown, private ones' hidden (issue 54). Reclassifying asks
/// for approval.
///
/// # Errors
/// `PromptError` if one of their texts cannot be had.
pub(crate) fn note_tools(
    prompts: &PromptTexts,
    component: &str,
    kind: NoteKind,
    [write, update, revoke, reclassify]: [&str; 4],
) -> Result<Vec<Arc<dyn Tool>>, PromptError> {
    let (visibility, note) = match kind {
        NoteKind::Public => (CallVisibility::SHOWN, "a note"),
        NoteKind::Private => (CallVisibility::HIDDEN, "a private note"),
    };
    // What every tool of the kind is, beside its own.
    let note_tool = |name: &str| OperationDescription {
        visibility,
        presentation: NOTE_PRESENTATION,
        accesses: Accesses::Declared(vec![Access::write(NOTES)]),
        ..OperationDescription::new(OperationName::of_tool_name(name))
    };
    let described = |tool| described(prompts, NAMESPACE, component, tool, ());
    let text = Parameters::new([Parameter::required("text")]);
    let id_and_text = Parameters::new([
        Parameter::required("id").taking(ValueSchema::number()),
        Parameter::required("text"),
    ]);
    let id = Parameters::new([Parameter::required("id").taking(ValueSchema::number())]);
    Ok(vec![
        Arc::new(WriteNoteTool {
            description: described(OperationDescription {
                summary: Some(format!("Writes {note} of the agent's.")),
                parameters: text,
                ..note_tool(write)
            })?,
            kind,
        }),
        Arc::new(UpdateNoteTool {
            description: described(OperationDescription {
                summary: Some(format!("Rewrites {note} of the agent's.")),
                parameters: id_and_text,
                ..note_tool(update)
            })?,
            kind,
        }),
        Arc::new(RevokeNoteTool {
            description: described(OperationDescription {
                summary: Some(format!("Revokes {note} of the agent's.")),
                parameters: id,
                ..note_tool(revoke)
            })?,
            kind,
        }),
        Arc::new(ReclassifyNoteTool {
            description: described(OperationDescription {
                summary: Some(format!("Changes how sensitive {note} of the agent's is.")),
                parameters: reclassify_parameters(prompts)?,
                requires_approval: true,
                ..note_tool(reclassify)
            })?,
            kind,
        }),
    ])
}

/// What a note tool answers where the agent has no note `id` of `kind` to act on, which it would
/// have `done`: the model is told which notes it may act on.
fn missing(kind: NoteKind, id: NoteId, done: &str) -> ToolError {
    ToolError::InvalidParameter(match kind {
        NoteKind::Public => {
            format!("you have no note #{id}; only your own current notes can be {done}")
        }
        NoteKind::Private => format!("you have no private note #{id} in this channel"),
    })
}

/// `write_note(text)`, `write_private_note(text)`: notes `text` in the ledger of its `kind`, taken
/// over when the turn completes.
#[derive(Debug)]
struct WriteNoteTool {
    description: OperationDescription,
    kind: NoteKind,
}

impl Operation for WriteNoteTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for WriteNoteTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let (id, change) = TurnNotes::note(
            turn,
            self.kind,
            text_argument(self.description(), invocation.arguments)?,
        )
        .await?;
        let status = match self.kind {
            NoteKind::Public => "noted",
            NoteKind::Private => "noted privately",
        };
        ToolOutput::of_turn(serde_json::json!({ "status": status, "id": id.0 }), turn)
            .stage(&change)
    }
}

/// `update_note(id, text)`, `update_private_note(id, text)`: changes the text of one of the
/// agent's own current notes of its `kind` in this channel.
#[derive(Debug)]
struct UpdateNoteTool {
    description: OperationDescription,
    kind: NoteKind,
}

impl Operation for UpdateNoteTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for UpdateNoteTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let id: NoteId = id_argument(self.description(), invocation.arguments)?;
        let updated = TurnNotes::update(
            turn,
            self.kind,
            id,
            text_argument(self.description(), invocation.arguments)?,
        )
        .await?;
        let change = updated.ok_or_else(|| missing(self.kind, id, "updated"))?;
        ToolOutput::of_turn(serde_json::json!({ "status": "updated", "id": id.0 }), turn)
            .stage(&change)
    }
}

/// `revoke_note(id)`, `revoke_private_note(id)`: revokes one of the agent's own current notes of
/// its `kind` in this channel.
#[derive(Debug)]
struct RevokeNoteTool {
    description: OperationDescription,
    kind: NoteKind,
}

impl Operation for RevokeNoteTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for RevokeNoteTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let id: NoteId = id_argument(self.description(), invocation.arguments)?;
        let revoked = TurnNotes::revoke(turn, self.kind, id).await?;
        let change = revoked.ok_or_else(|| missing(self.kind, id, "revoked"))?;
        ToolOutput::of_turn(serde_json::json!({ "status": "revoked", "id": id.0 }), turn)
            .stage(&change)
    }
}

/// `reclassify_note(id, level, compartments?)`, `reclassify_private_note(…)`: reclassifies one of
/// the agent's own current notes of its `kind` in this channel, as the policy allows.
#[derive(Debug)]
struct ReclassifyNoteTool {
    description: OperationDescription,
    kind: NoteKind,
}

impl Operation for ReclassifyNoteTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for ReclassifyNoteTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let id: NoteId = id_argument(self.description(), invocation.arguments)?;
        let classification = classification_argument(self.description(), invocation.arguments)?;
        let change = TurnNotes::reclassify(turn, self.kind, id, classification.clone()).await?;
        ToolOutput::of_turn(
            serde_json::json!({
                "status": "reclassified",
                "id": id.0,
                "classification": classification.to_string(),
            }),
            turn,
        )
        .stage(&change)
    }
}

/// `read_notes(channel?)`: the notes of the channel named, or of every channel that may be read -
/// of one read in part those released (issue 655) -, each read recorded as knowledge,
/// classified as the notes read (issue 168).
#[derive(Debug)]
struct ReadNotesTool {
    description: OperationDescription,
}

impl Operation for ReadNotesTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for ReadNotesTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        #[derive(Deserialize)]
        struct Asked {
            #[serde(default)]
            channel: Option<String>,
        }
        let Asked { channel } = arguments(self.description(), invocation.arguments)?;
        let Some(session) = turn.situation().session().await? else {
            return Err(ToolError::ExecutionFailed(
                "the turn is in no session to read from".to_string(),
            ));
        };
        let Some(reader) = turn.situation().reader::<dyn NotesReader>().await else {
            return Err(ToolError::ExecutionFailed("no notes can be read here".to_string()));
        };
        let channels = match channel.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            Some(name) => vec![session.channel_named(name).await?],
            None => session.channels().await,
        };
        let here = turn.situation().channel_id();
        let mut listed = Vec::new();
        let mut read = Vec::new();
        let mut knowledge = Vec::new();
        for channel in channels {
            let mut notes = Vec::new();
            for agent_notes in reader.published_in(channel.id()).await? {
                knowledge.extend(notes_ref(channel.id(), channel.session().id(), &agent_notes));
                for note in agent_notes.notes {
                    notes.push(listed_note(&agent_notes.name, &note, channel.id() == here));
                    read.push(note.classification);
                }
            }
            listed.push(serde_json::json!({ "channel": channel.name(), "notes": notes }));
        }
        let value = serde_json::json!({ "channels": listed });
        Ok(ToolOutput {
            classification: Classification::join_all(&read),
            knowledge,
            ..value.into()
        })
    }
}

/// A note as `read_notes` lists it. Its number only `here`, in the turn's channel: the tools change
/// notes of that channel only, and a number of another channel's ledger would name a different note
/// here.
fn listed_note(by: &str, note: &Note, here: bool) -> Value {
    if here {
        serde_json::json!({ "by": by, "id": note.id.0, "text": note.text })
    } else {
        serde_json::json!({ "by": by, "text": note.text })
    }
}

/// What reading `published` in `channel` of `session` records.
fn notes_ref(
    channel: ChannelId,
    session: SessionId,
    published: &PublishedNotes,
) -> Option<KnowledgeRef> {
    let ActorId::Agent(agent) = published.agent else { return None };
    let classification =
        Classification::join_all(published.notes.iter().map(|n| &n.classification));
    Some(KnowledgeRef {
        channel,
        session,
        source: KnowledgeSource::kept_by::<AgentNotes>(
            ActorId::Agent(agent),
            None,
            published.digest,
        ),
        classification,
        private: false,
    })
}

#[async_trait]
impl PromptProvider for NotesComponent {
    fn position(&self) -> PromptPosition {
        self.position
    }

    async fn get_prompt(&self, situation: &Situation<'_>) -> Result<Prompt, ContextError> {
        let Some(reader) = situation.reader::<dyn NotesReader>().await else {
            return Ok(Prompt::default());
        };
        let own = ActorId::Agent(situation.agent_id());
        let mut others = Vec::new();
        match reader.published_in(situation.channel_id()).await {
            Ok(published) => others = published,
            // The agent can still answer without the others' notes.
            Err(e) => {
                warn!("Reading the notes of channel {} failed: {}", situation.channel_id(), e)
            }
        }
        others.retain(|p| p.agent != own && !p.notes.is_empty());
        others.sort_by(|l, r| l.name.cmp(&r.name));
        let own_ledger = reader.own(NoteKind::Public);
        let own_notes = own_ledger.current();
        let text = render(
            &self.prompts,
            &own_notes,
            others.iter().map(|p| (p.name.as_str(), p.notes.as_slice())),
        )?;

        // What the part shows, as knowledge read (issue 17).
        let mut knowledge: Vec<KnowledgeRef> = others
            .iter()
            .filter_map(|p| notes_ref(situation.channel_id(), situation.session_id(), p))
            .collect();
        if !own_notes.is_empty() {
            let classification =
                Classification::join_all(own_notes.iter().map(|n| &n.classification));
            knowledge.push(KnowledgeRef {
                channel: situation.channel_id(),
                session: situation.session_id(),
                source: KnowledgeSource::kept_by::<AgentNotes>(own, None, own_ledger.digest()),
                classification,
                private: false,
            });
        }
        Ok(Prompt::of_knowledge(text, knowledge))
    }
}

/// The prompt part of `prompts` for `own` notes and those of `others` by
/// name, those without notes left out; empty if there are none.
fn render<'a>(
    prompts: &PromptTexts,
    own: &[Note],
    others: impl Iterator<Item = (&'a str, &'a [Note])>,
) -> Result<String, PromptError> {
    let numbered = |notes: &[Note]| {
        notes
            .iter()
            .map(|n| context! { id => n.id.to_string(), text => &n.text })
            .collect::<Vec<_>>()
    };
    let others: Vec<_> = others
        .filter(|(_, notes)| !notes.is_empty())
        .map(|(name, notes)| context! { name, notes => numbered(notes) })
        .collect();
    if own.is_empty() && others.is_empty() {
        return Ok(String::new());
    }
    prompts.render(
        TEXT,
        context! {
            own => numbered(own),
            others,
            write => WRITE_NOTE_TOOL_NAME,
            update => UPDATE_NOTE_TOOL_NAME,
            revoke => REVOKE_NOTE_TOOL_NAME,
        },
    )
}

pub(crate) fn register(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    kinds.register_async(
        writing_for_the_model(
            ComponentKind::new(NOTES_KIND)
                .params::<PositionParams>()
                .reads::<dyn NotesReader>()
                .writes::<dyn NotesWriter>()
                .provides::<dyn ToolProvider>()
                .provides::<dyn PromptProvider>(),
        ),
        |descriptor, context| async move {
            let texts = texts_of(&context).await?;
            let position =
                PositionParams::position_of(&descriptor.params, PromptPosition::BeforeTurnInput)?;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ToolProvider>(Arc::new(tools(&texts)?));
            facets.insert::<dyn PromptProvider>(Arc::new(NotesComponent::new(position, texts)));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PROMPTS;
    use caelumora_agent_internal::testing::prompts_with;
    use caelumora_domain::message::MessageId;
    use chrono::Utc;
    use std::iter;

    fn note(id: u32, text: &str) -> Note {
        Note {
            id: NoteId(id),
            text: text.to_string(),
            classification: Classification::CHANNEL_DEFAULT,
            after: MessageId::new(),
            origin: (),
            written_at: Utc::now(),
        }
    }

    /// Issue 645: `read_notes` is its agent's model's alone - a person reads a channel's board in
    /// their own name -, while the notes it keeps a person may have it write, as no other way
    /// reaches them.
    #[test]
    fn reading_the_notes_is_the_models_alone_writing_them_anyones() {
        let tools = tools(&prompts_with(NAMESPACE, PROMPTS)).unwrap().tools;
        for tool in tools {
            let description = tool.description();
            let invokers = match description.tool_name() == READ_NOTES_TOOL_NAME {
                true => Invokers::Model,
                false => Invokers::Anyone,
            };
            assert_eq!(description.invokers, invokers, "{}", description.tool_name());
        }
    }

    #[test]
    fn nothing_noted_gives_no_prompt_part() {
        assert_eq!(render(&prompts_with(NAMESPACE, PROMPTS), &[], iter::empty()).unwrap(), "");
    }

    #[test]
    fn the_prompt_part_lists_own_notes_first_then_the_others() {
        let others = [note(1, "The user is called Kaya.")];
        let text = render(
            &prompts_with(NAMESPACE, PROMPTS),
            &[note(2, "Answer in German.")],
            [("Sassy", &others[..])].into_iter(),
        )
        .unwrap();
        let own_at = text.find("#2: Answer in German.").unwrap();
        let others_at = text.find("Notes of Sassy:").unwrap();
        assert!(own_at < others_at, "{text}");
        assert!(text.contains("#1: The user is called Kaya."));
    }

    #[test]
    fn read_notes_numbers_only_the_notes_of_the_turns_channel() {
        let tea = note(3, "tea");
        assert_eq!(
            listed_note("Sassy", &tea, true),
            serde_json::json!({ "by": "Sassy", "id": 3, "text": "tea" })
        );
        assert_eq!(
            listed_note("Sassy", &tea, false),
            serde_json::json!({ "by": "Sassy", "text": "tea" })
        );
    }

    #[test]
    fn a_note_acted_on_is_shown_as_a_note_and_the_notes_read_as_a_list() {
        let tools: Vec<OperationDescription> = tools(&prompts_with(NAMESPACE, PROMPTS))
            .unwrap()
            .tools()
            .iter()
            .map(|t| t.description().clone())
            .collect();
        let notes: Vec<_> = tools
            .iter()
            .filter(|t| t.presentation == NOTE_PRESENTATION)
            .map(|t| t.tool_name())
            .collect();
        assert_eq!(
            notes,
            [
                WRITE_NOTE_TOOL_NAME,
                UPDATE_NOTE_TOOL_NAME,
                REVOKE_NOTE_TOOL_NAME,
                RECLASSIFY_NOTE_TOOL_NAME
            ]
        );
        let read = tools.iter().find(|t| t.is_tool_named(READ_NOTES_TOOL_NAME)).unwrap();
        assert_eq!(read.presentation, NOTE_LIST_PRESENTATION);
    }

    /// Issue 667: reading the notes reads them, every other tool writes them - so that a read
    /// waits for a note written before it, and reads run at once.
    #[test]
    fn its_tools_read_or_write_the_notes() {
        use caelumora_agent_internal::tool::ToolProvider;
        let tools = tools(&prompts_with(NAMESPACE, PROMPTS)).unwrap().tools();
        for tool in tools {
            let mode = match tool.description().tool_name().as_str() {
                READ_NOTES_TOOL_NAME => Access::read(NOTES),
                _ => Access::write(NOTES),
            };
            let accesses = tool.accesses(&Value::Null);
            assert_eq!(accesses, Accesses::Declared(vec![mode]), "{}", tool.description().name);
        }
    }
}
