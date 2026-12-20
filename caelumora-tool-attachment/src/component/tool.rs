//! The facet `ToolProvider` of `attachments` (issue 282): the tools with which an agent reaches the
//! attachments it heard, by the numbers its transcript gave them (`a3`) - shows its model an image
//! again, reads a text a page at a time, copies one into the workspace it may use to work on it
//! there, or attaches one to its next message. Each reads the message that carries the attachment
//! as it stands, through the view of the agent's channel: one a change removed is not found, and
//! its label is the current one. What `attach` attaches, it has copied in its turn's name
//! (`Turn::copy_attachment`); what `copy_attachment` copies, the workspace's files write none
//! larger than its storage takes (issue 516).

use super::{AttachmentsComponent, ATTACHMENTS_KIND};
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agents::situation::Situation;
use caelumora_agents::tool::{
    page_of, page_parameters, workspace_reader, workspace_writer, Invocation, TextPosition, Tool,
    ToolError, ToolOutput, ToolProvider, ToolResult,
};
use caelumora_agents::turn::Turn;
use caelumora_api::content::ByteStream;
use caelumora_api::error::ContentError;
use caelumora_api::operation::{self, described, tool_text, Operation};
use caelumora_api::reader::ChannelReader;
use caelumora_api::workspace::files::WorkspacePath;
use caelumora_domain::content::{ContentId, ContentRef};
use caelumora_domain::message::MessageId;
use caelumora_domain::operation::{
    CallPresentation, Invokers, OperationDescription, Parameter, Parameters,
};
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use caelumora_domain::value::operation_name::OperationName;
use futures::TryStreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

const VIEW_ATTACHMENT: &str = "view_attachment";
const READ_ATTACHMENT: &str = "read_attachment";
const COPY_ATTACHMENT: &str = "copy_attachment";
const ATTACH: &str = "attach";

/// How many bytes of a text `read_attachment` gives at once, as `read_file` gives 64 KiB unless
/// configured.
const MAX_PAGE_BYTES: usize = 64 * 1024;

/// Where `copy_attachment` puts an attachment unless told: under this directory, by its name.
const COPIED_TO: &str = "attachments";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    #[serde(rename = "ref")]
    reference: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    #[serde(rename = "ref")]
    reference: String,
    #[serde(default)]
    start_line: Option<usize>,
    #[serde(default)]
    start_offset: Option<usize>,
    #[serde(default)]
    line_count: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyTo {
    #[serde(rename = "ref")]
    reference: String,
    #[serde(default)]
    path: Option<String>,
}

/// `tool`, a tool of this component, described for a model by its texts from `prompts`
/// (`described`) - its model's alone (issue 645): an attachment is named by the number the agent's
/// transcript gives it, which only its model knows, and a person reads and keeps the attachments
/// of a channel in their own name, through the REST server and the web UI.
///
/// # Errors
/// `PromptError` if one of its texts cannot be had.
fn described_as(
    prompts: &PromptTexts,
    tool: OperationDescription,
) -> Result<OperationDescription, PromptError> {
    let tool = OperationDescription { invokers: Invokers::Model, ..tool };
    described(prompts, NAMESPACE, ATTACHMENTS_KIND, tool, context! { copied_to => COPIED_TO })
}

/// The parameter every tool takes: the attachment's number.
fn reference() -> Parameter {
    Parameter::required("ref")
}

/// The attachment the model of `turn` names `reference`: the message that carries it, and its id.
///
/// # Errors
/// `InvalidParameter` if its transcript numbered none so.
fn attachment_named(turn: &Turn<'_>, reference: &str) -> ToolResult<(MessageId, ContentId)> {
    turn.attachment_named(reference).ok_or_else(|| {
        ToolError::InvalidParameter(format!(
            "there is no attachment '{reference}' in this conversation"
        ))
    })
}

/// Where the attachment the model of `turn` names `reference` lies (`attachment_named`) - and the
/// view of the agent's channel, through which it is read as that message stands.
///
/// # Errors
/// As `attachment_named`; `ExecutionFailed` if the turn is in no channel, and what reading the
/// channel reports.
async fn place_of(
    turn: &Turn<'_>,
    reference: &str,
) -> ToolResult<((MessageId, ContentId), Box<dyn ChannelReader>)> {
    let place = attachment_named(turn, reference)?;
    let channel = turn
        .situation()
        .channel()
        .await?
        .ok_or_else(|| ToolError::ExecutionFailed("the turn is in no channel".to_string()))?;
    Ok((place, channel))
}

/// The attachment the model of `turn` names `reference`, as its message stands, read through the
/// view of the agent's channel.
///
/// # Errors
/// As `place_of`; `InvalidParameter` if its message no longer carries it.
async fn attachment(turn: &Turn<'_>, reference: &str) -> ToolResult<ContentRef> {
    let ((message, id), channel) = place_of(turn, reference).await?;
    Ok(channel.attachment(message, id).await?)
}

/// The same with its content.
///
/// # Errors
/// As `attachment`; `ExecutionFailed` if its storage fails.
async fn attachment_content(
    turn: &Turn<'_>,
    reference: &str,
) -> ToolResult<(ContentRef, ByteStream)> {
    let ((message, id), channel) = place_of(turn, reference).await?;
    let (attachment, _, content) = channel.attachment_content(message, id).await?;
    Ok((attachment, content))
}

#[async_trait]
impl ToolProvider for AttachmentsComponent {
    fn description(&self) -> String {
        self.description.clone()
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        [&self.view, &self.read, &self.copy, &self.attach].map(Arc::clone).into()
    }

    /// All of them, also before anything is numbered - a tool may give one in the turn under way,
    /// whose tools are fixed as it begins -, but `view_attachment` only to a model that sees
    /// images, `copy_attachment` only where a workspace may be written to, as the workspace's tools
    /// offer their writes.
    async fn offered(&self, situation: &Situation<'_>) -> Result<Vec<Arc<dyn Tool>>, String> {
        let sees = situation.profile().sees_images();
        let writable = match workspace_reader(situation).await {
            Ok(workspace) => workspace.may_write().await,
            Err(_) => false,
        };
        Ok([(&self.view, sees), (&self.read, true), (&self.copy, writable), (&self.attach, true)]
            .into_iter()
            .filter(|(_, offered)| *offered)
            .map(|(tool, _)| Arc::clone(tool))
            .collect())
    }
}

/// The tool `view_attachment`: an image the agent heard, shown its model again.
#[derive(Debug)]
pub(super) struct ViewAttachmentTool {
    description: OperationDescription,
}

impl ViewAttachmentTool {
    /// The tool, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(prompts: &PromptTexts) -> Result<Self, PromptError> {
        let parameters = Parameters::new([reference()]);
        Ok(Self {
            description: described_as(
                prompts,
                OperationDescription {
                    summary: Some(
                        "Shows the agent an image attached in the channel again.".to_string(),
                    ),
                    parameters,
                    ..OperationDescription::new(OperationName::of_tool_name(VIEW_ATTACHMENT))
                },
            )?,
        })
    }
}

impl Operation for ViewAttachmentTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for ViewAttachmentTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let Named { reference } = operation::arguments(self.description(), invocation.arguments)?;
        let attachment = attachment(turn, &reference).await?;
        if !attachment.is_image() {
            return Err(ToolError::InvalidParameter(format!(
                "'{reference}' is no image but {}; read it or copy it into the workspace instead",
                attachment.media_type
            )));
        }
        let value = json!({ "ref": reference, "name": attachment.name.as_str(), "shown": true });
        let classification = attachment.classification.clone();
        Ok(ToolOutput { shown: vec![attachment], ..ToolOutput::classified(value, classification) })
    }
}

/// The tool `read_attachment`: a text the agent heard, a page at a time.
#[derive(Debug)]
pub(super) struct ReadAttachmentTool {
    description: OperationDescription,
    /// The texts its results give.
    prompts: PromptTexts,
}

impl ReadAttachmentTool {
    /// The tool, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(prompts: &PromptTexts) -> Result<Self, PromptError> {
        let parameters = Parameters::new([reference()].into_iter().chain(page_parameters()));
        let description = described_as(
            prompts,
            OperationDescription {
                summary: Some("Reads the text of an attachment of the channel.".to_string()),
                parameters,
                ..OperationDescription::new(OperationName::of_tool_name(READ_ATTACHMENT))
            },
        )?;
        Ok(Self { description, prompts: prompts.clone() })
    }
}

impl Operation for ReadAttachmentTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for ReadAttachmentTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let Read { reference, start_line, start_offset, line_count } =
            operation::arguments(self.description(), invocation.arguments)?;
        let (attachment, content) = attachment_content(turn, &reference).await?;
        let bytes: Vec<u8> = content
            .map_ok(|chunk| chunk.to_vec())
            .try_concat()
            .await
            .map_err(ContentError::unavailable)?;
        // Its bytes decide, not its label, which goes by its first bytes alone (issue 552).
        let text = String::from_utf8(bytes).map_err(|_| {
            ToolError::InvalidParameter(format!("'{reference}' cannot be read as text: it is {} and not UTF-8; copy it into the workspace to work on it there", attachment.media_type))
        })?;
        let mut value = page_of(
            &text,
            &format!("'{reference}'"),
            TextPosition::asked(start_line, start_offset),
            line_count,
            MAX_PAGE_BYTES,
        )?
        .value(&self.prompts);
        value["ref"] = json!(reference);
        value["name"] = json!(attachment.name.as_str());
        Ok(ToolOutput::classified(value, attachment.classification))
    }
}

/// The tool `copy_attachment`: an attachment the agent heard, written into the workspace the turn
/// may use. It writes into the workspace: always asked, as a write there is.
#[derive(Debug)]
pub(super) struct CopyAttachmentTool {
    description: OperationDescription,
}

impl CopyAttachmentTool {
    /// The tool, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(prompts: &PromptTexts) -> Result<Self, PromptError> {
        let parameters = Parameters::new([reference(), Parameter::optional("path")]);
        Ok(Self {
            description: described_as(
                prompts,
                OperationDescription {
                    summary: Some(
                        "Copies an attachment of the channel into the workspace.".to_string(),
                    ),
                    parameters,
                    requires_approval: true,
                    ..OperationDescription::new(OperationName::of_tool_name(COPY_ATTACHMENT))
                },
            )?,
        })
    }
}

impl Operation for CopyAttachmentTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for CopyAttachmentTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let CopyTo { reference, path } =
            operation::arguments(self.description(), invocation.arguments)?;
        // A workspace used in the channel takes what the channel holds: the attachment's
        // label flows into it as the channel's does.
        let writer = workspace_writer(turn).await?;
        let (workspace, files) = writer.files().await?;
        let (attachment, content) = attachment_content(turn, &reference).await?;
        let at = WorkspacePath::parse(
            &path.unwrap_or_else(|| format!("{COPIED_TO}/{}", attachment.name.as_str())),
        )?;
        let written = files.write(&at, content).await?;
        Ok(ToolOutput::classified(
            json!({ "ref": reference, "path": at.to_string(), "bytes": written }),
            workspace.classification,
        ))
    }

    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        let CopyTo { reference, path } = operation::arguments(self.description(), arguments)?;
        Ok(Some(match path {
            Some(path) => format!("Copy attachment '{reference}' into the workspace as '{path}'"),
            None => {
                format!("Copy attachment '{reference}' into the workspace under '{COPIED_TO}/'")
            }
        }))
    }
}

/// The tool `attach`: a copy of an attachment the agent heard, put aside for the turn's next
/// answer. What it attaches is shown by the answer that carries it; the call would only say so
/// again (`CallPresentation::QUIET`).
#[derive(Debug)]
pub(super) struct AttachTool {
    description: OperationDescription,
    /// What its result tells of what it did: that the copy goes with the next answer.
    attached: String,
}

impl AttachTool {
    /// The tool, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(prompts: &PromptTexts) -> Result<Self, PromptError> {
        let parameters = Parameters::new([reference()]);
        let description = described_as(
            prompts,
            OperationDescription {
                summary: Some(
                    "Attaches an attachment of the channel to the agent's next answer.".to_string(),
                ),
                parameters,
                presentation: CallPresentation::QUIET,
                ..OperationDescription::new(OperationName::of_tool_name(ATTACH))
            },
        )?;
        let attached = tool_text(prompts, NAMESPACE, ATTACHMENTS_KIND, "attached", ())?;
        Ok(Self { description, attached })
    }
}

impl Operation for AttachTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for AttachTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let Named { reference } = operation::arguments(self.description(), invocation.arguments)?;
        let (message, id) = attachment_named(turn, &reference)?;
        let copy = turn.copy_attachment(message, id).await?;
        let (classification, name) = (copy.classification.clone(), copy.name.clone());
        let value = json!({ "ref": reference, "name": name.as_str(), "attached": self.attached });
        Ok(ToolOutput::classified(value, classification).put_aside(copy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::prompts;
    use bytes::Bytes;
    use caelumora_agents::agent_channel::AgentChannel;
    use caelumora_agents::testing::{self, agent_runtime};
    use caelumora_agents::turn::TurnUnderWay;
    use caelumora_api::content::ByteStream;
    use caelumora_domain::actor::{ActorEvent, ActorId};
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::context::ModelProfile;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{Message, MessageRole};
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::Grant;
    use caelumora_domain::tool::ToolContent;
    use caelumora_domain::workspace::Workspace;
    use caelumora_kernel::session::view::Viewer;
    use caelumora_kernel::session::SessionLoop;
    use caelumora_kernel::testing::{participant_runtime_in, permissions, World};
    use caelumora_kernel::workspace::WorkspaceSpec;
    use futures::stream;
    use std::fs;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nthe rest";

    fn bytes(content: &'static [u8]) -> (u64, ByteStream) {
        (content.len() as u64, Box::pin(stream::iter([Ok(Bytes::from_static(content))])))
    }

    /// A session of alice's with her agent "helper" and her workspace "docs" in it.
    async fn session_with_helper(world: &World) -> (Arc<SessionLoop>, AgentId, Workspace) {
        let personality = world.personality("plain", None, &[]).await;
        let helper = world.agent("helper", world.alice, &personality).await;
        let alice = World::as_user(world.alice);
        let docs = world
            .kernel
            .workspace_manager()
            .create(
                &alice,
                WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "shell"),
            )
            .await
            .unwrap();
        let session = world.shared_session(&[helper], &[]).await;
        world
            .kernel
            .attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write))
            .await
            .unwrap();
        (session, helper, docs)
    }

    /// Alice says a message carrying `text` and an image in the first channel of `session`: the
    /// message as its history holds it.
    async fn said_with_attachments(
        world: &World,
        session: &SessionLoop,
        text: &'static [u8],
    ) -> Message {
        let main = &session.channels()[0];
        let channel = main.channel();
        let hers = World::as_user(world.alice);
        let attachments = world.kernel.attachment_manager();
        let notes =
            attachments.create(&hers, &channel, "notes.txt", None, bytes(text)).await.unwrap();
        let chart =
            attachments.create(&hers, &channel, "chart.png", None, bytes(PNG)).await.unwrap();
        main.user_actor(world.alice)
            .unwrap()
            .send_message(None, Some("look".to_string()), None, vec![notes.id, chart.id])
            .await
            .unwrap();
        let view =
            world.kernel.views(Viewer::new(hers)).channel(session.id(), main.id()).await.unwrap();
        time::timeout(Duration::from_secs(5), async {
            loop {
                let page = view.history_page(None, 10).await.unwrap();
                if let Some(message) = page
                    .events()
                    .filter_map(ActorEvent::said)
                    .find(|said| !said.attachments.is_empty())
                {
                    break message.clone();
                }
                time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("said")
    }

    fn tool() -> AttachmentsComponent {
        AttachmentsComponent::new(&prompts()).unwrap()
    }

    /// Issue 645: every tool of the attachments is its agent's model's alone - it names an
    /// attachment by the number the agent's transcript gives it, and a person reaches a channel's
    /// attachments in their own name.
    #[test]
    fn every_tool_is_the_models_alone() {
        for tool in tool().tools() {
            let description = tool.description();
            assert_eq!(description.invokers, Invokers::Model, "{}", description.tool_name());
        }
    }

    /// A text of one line, longer than a page.
    static LONG_LINE: [u8; MAX_PAGE_BYTES + 1] = [b'x'; MAX_PAGE_BYTES + 1];

    #[tokio::test]
    async fn a_line_longer_than_a_page_is_read_in_parts_of_it() {
        let world = testing::world().await;
        let (session, helper, _) = session_with_helper(&world).await;
        let tool = tool();
        let mut agent_channel = AgentChannel::default();
        let said = said_with_attachments(&world, &session, &LONG_LINE).await;
        agent_channel.record_heard(
            ThreadId::line(session.channels()[0].id()),
            vec![Message { role: MessageRole::User, ..said }],
        );
        let turn = testing::turn(&session, helper, world.alice, &mut agent_channel);

        let args = json!({ "ref": "a1" });
        let first = testing::tool_named(&tool, READ_ATTACHMENT)
            .execute(&Invocation::by_model(&args), &turn.view())
            .await
            .unwrap()
            .value;
        assert_eq!(first["content"].as_str().map(str::len), Some(MAX_PAGE_BYTES));
        assert!(first["next"].as_str().unwrap().contains("start_offset 65536"), "{first}");
        let args = json!({ "ref": "a1", "start_offset": MAX_PAGE_BYTES });
        let last = testing::tool_named(&tool, READ_ATTACHMENT)
            .execute(&Invocation::by_model(&args), &turn.view())
            .await
            .unwrap()
            .value;
        assert_eq!(last["content"], "x");
        assert!(last.get("next").is_none(), "{last}");
    }

    /// Issue 552: whether an attachment can be read is told by all of its bytes. UTF-8 is read
    /// whatever control characters it holds, with none of them replaced; what is not UTF-8 is
    /// refused, also where only its end shows it and its label says text.
    #[tokio::test]
    async fn an_attachment_is_read_as_text_if_its_bytes_are_utf8() {
        let world = testing::world().await;
        let (session, helper, _) = session_with_helper(&world).await;
        let main = &session.channels()[0];
        let runtime = agent_runtime(participant_runtime_in(main, ActorId::Agent(helper)));
        let classification = main.classification();
        let mut late = vec![b'x'; 4096];
        late.push(0xff);
        let given = [
            ("colours.txt", Bytes::from_static(b"\x1b[1mbold\x1b[0m\x00\n")),
            ("late.txt", Bytes::from(late)),
        ]
        .map(|(name, bytes)| ToolContent { name: name.to_string(), bytes });
        let work =
            runtime.work(&testing::work_for(ActorId::User(world.alice), classification.clone()));
        let kept = work.create_content(classification.clone(), given.to_vec()).await.unwrap();
        assert_eq!(kept[1].media_type, "text/plain", "by its first bytes");
        let mut agent_channel = AgentChannel::default();
        let unrecorded =
            Message { attachments: kept, classification, ..make_message(MessageId::new()) };
        agent_channel.record_heard(ThreadId::line(session.channels()[0].id()), vec![unrecorded]);
        let turn = testing::turn(&session, helper, world.alice, &mut agent_channel);
        let tool = tool();

        let args = json!({ "ref": "a1" });
        let read = testing::tool_named(&tool, READ_ATTACHMENT)
            .execute(&Invocation::by_model(&args), &turn.view())
            .await
            .unwrap();
        assert_eq!(read.value["content"], "\u{1b}[1mbold\u{1b}[0m\0\n", "nothing replaced");
        let args = json!({ "ref": "a2" });
        let refused = testing::tool_named(&tool, READ_ATTACHMENT)
            .execute(&Invocation::by_model(&args), &turn.view())
            .await;
        assert!(
            matches!(&refused, Err(ToolError::InvalidParameter(e)) if e.contains("not UTF-8")),
            "{refused:?}"
        );
        drop(turn);
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    /// Issue 547: what a tool gave is read and copied by its number in the step after the call,
    /// before the channel has recorded the message of the result.
    #[tokio::test]
    async fn what_a_tool_kept_is_read_and_copied_before_its_channel_recorded_it() {
        let world = testing::world().await;
        let (session, helper, _) = session_with_helper(&world).await;
        let main = &session.channels()[0];
        let runtime = agent_runtime(participant_runtime_in(main, ActorId::Agent(helper)));
        let classification = main.classification();
        let page =
            ToolContent { name: "page.txt".to_string(), bytes: Bytes::from_static(b"text\n") };
        let work =
            runtime.work(&testing::work_for(ActorId::User(world.alice), classification.clone()));
        let kept = work.create_content(classification.clone(), vec![page]).await.unwrap();
        let mut agent_channel = AgentChannel::default();
        let unrecorded =
            Message { attachments: kept, classification, ..make_message(MessageId::new()) };
        agent_channel.record_heard(ThreadId::line(session.channels()[0].id()), vec![unrecorded]);
        let turn = testing::turn(&session, helper, world.alice, &mut agent_channel);
        let tool = tool();

        let args = json!({ "ref": "a1" });
        let read = testing::tool_named(&tool, READ_ATTACHMENT)
            .execute(&Invocation::by_model(&args), &turn.view())
            .await
            .unwrap();
        assert_eq!(read.value["content"], "text\n");
        let copied = testing::tool_named(&tool, COPY_ATTACHMENT)
            .execute(&Invocation::by_model(&args), &turn.view())
            .await
            .unwrap();
        assert_eq!(copied.value["path"], "attachments/page.txt");
        drop(turn);
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    async fn an_attachment_heard_is_reached_by_its_number_as_its_message_stands() {
        let world = testing::world().await;
        let (session, helper, docs) = session_with_helper(&world).await;
        let tool = tool();
        let mut agent_channel = AgentChannel::default();
        let before: Vec<String> = tool
            .offered(&testing::turn(&session, helper, world.alice, &mut agent_channel).situation())
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.description().tool_name())
            .collect();
        assert_eq!(
            before,
            [READ_ATTACHMENT, COPY_ATTACHMENT, ATTACH],
            "before anything is numbered too: a tool may give one in the turn under way"
        );
        let line = ThreadId::line(session.channels()[0].id());
        agent_channel.reload_with(|state| state.threads.entry(line).or_default().turn = None);
        let said = said_with_attachments(&world, &session, b"line one\nline two\n").await;
        agent_channel.record_heard(
            ThreadId::line(session.channels()[0].id()),
            vec![Message { role: MessageRole::User, ..said.clone() }],
        );
        let turn = testing::turn(&session, helper, world.alice, &mut agent_channel);
        let offered: Vec<String> = tool
            .offered(&turn.situation())
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.description().tool_name())
            .collect();
        assert_eq!(
            offered,
            [READ_ATTACHMENT, COPY_ATTACHMENT, ATTACH],
            "no image to a model that does not see"
        );

        let (notes, chart) = (&said.attachments[0], &said.attachments[1]);
        let read = testing::tool_named(&tool, READ_ATTACHMENT)
            .execute(&Invocation::by_model(&json!({ "ref": "a1", "line_count": 1 })), &turn.view())
            .await
            .unwrap();
        assert_eq!(
            (read.value["content"].as_str(), read.value["total_lines"].as_u64()),
            (Some("line one\n"), Some(2)),
            "a page at a time"
        );
        assert_eq!(
            read.classification.as_ref(),
            Some(&notes.classification),
            "classified as it is"
        );
        assert!(
            matches!(
                testing::tool_named(&tool, READ_ATTACHMENT)
                    .execute(&Invocation::by_model(&json!({ "ref": "a2" })), &turn.view())
                    .await,
                Err(ToolError::InvalidParameter(e)) if e.contains("image/png")
            ),
            "an image is no text"
        );

        let viewed = testing::tool_named(&tool, VIEW_ATTACHMENT)
            .execute(&Invocation::by_model(&json!({ "ref": "a2" })), &turn.view())
            .await
            .unwrap();
        assert_eq!(
            viewed.shown.iter().map(|shown| shown.id).collect::<Vec<_>>(),
            [chart.id],
            "shown, as it is attached"
        );
        assert!(
            matches!(
                testing::tool_named(&tool, VIEW_ATTACHMENT)
                    .execute(&Invocation::by_model(&json!({ "ref": "a1" })), &turn.view())
                    .await,
                Err(ToolError::InvalidParameter(e)) if e.contains("text/plain")
            ),
            "a text is no image"
        );
        assert!(
            matches!(
                testing::tool_named(&tool, VIEW_ATTACHMENT)
                    .execute(&Invocation::by_model(&json!({ "ref": "a9" })), &turn.view())
                    .await,
                Err(ToolError::InvalidParameter(_))
            ),
            "none numbered so"
        );

        let copied = testing::tool_named(&tool, COPY_ATTACHMENT)
            .execute(&Invocation::by_model(&json!({ "ref": "a2" })), &turn.view())
            .await
            .unwrap();
        assert_eq!(copied.value["path"], "attachments/chart.png");
        let place = world.files.path().join("shell").join(docs.id.to_string());
        assert_eq!(
            fs::read(place.join("attachments").join("chart.png")).unwrap(),
            PNG,
            "into the workspace"
        );
        assert_eq!(copied.classification.as_ref(), Some(&docs.classification));
        assert!(
            testing::tool_named(&tool, COPY_ATTACHMENT).description().requires_approval,
            "a write, always asked"
        );

        let attached = testing::tool_named(&tool, ATTACH)
            .execute(&Invocation::by_model(&json!({ "ref": "a1" })), &turn.view())
            .await
            .unwrap();
        let told = tool_text(&prompts(), NAMESPACE, ATTACHMENTS_KIND, "attached", ()).unwrap();
        assert_eq!(attached.value["attached"], told, "says what it did");
        let aside = &attached.changes.put_aside;
        assert_eq!(aside.len(), 1, "put aside with its output");
        assert!(
            aside[0].id != notes.id && aside[0].key != notes.key && aside[0].digest == notes.digest,
            "a copy of its own: {aside:?}"
        );
        assert_eq!(
            testing::tool_named(&tool, ATTACH).description().presentation,
            CallPresentation::QUIET,
            "the answer shows what was attached, not the call"
        );
        drop(turn);

        // She takes the text away again: its number names nothing any more.
        let main = &session.channels()[0];
        main.user_actor(world.alice)
            .unwrap()
            .modify_message(said.id, Some("look".to_string()), None, vec![chart.id])
            .await
            .unwrap();
        let view = world
            .kernel
            .views(Viewer::new(World::as_user(world.alice)))
            .channel(session.id(), main.id())
            .await
            .unwrap();
        time::timeout(Duration::from_secs(5), async {
            while view.message(said.id).await.unwrap().attachments.len() != 1 {
                time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("modified");
        let turn = testing::turn(&session, helper, world.alice, &mut agent_channel);
        assert!(
            matches!(
                testing::tool_named(&tool, READ_ATTACHMENT)
                    .execute(&Invocation::by_model(&json!({ "ref": "a1" })), &turn.view())
                    .await,
                Err(ToolError::InvalidParameter(_))
            ),
            "as its message stands"
        );
        drop(turn);

        // A model that sees is offered to look at an image again.
        drop(testing::turn(&session, helper, world.alice, &mut agent_channel));
        let line = ThreadId::line(session.channels()[0].id());
        agent_channel.reload_with(|state| {
            let begun = state.threads.get_mut(&line).and_then(|part| part.turn.as_mut());
            if let Some(begun) = begun {
                begun.work.context.frame.profile =
                    ModelProfile { max_images: 4, ..ModelProfile::default() };
            }
        });
        let seeing = TurnUnderWay::of(
            &mut agent_channel,
            ThreadId::line(session.channels()[0].id()),
            agent_runtime(participant_runtime_in(&session.channels()[0], ActorId::Agent(helper))),
        )
        .unwrap();
        let offered: Vec<String> = tool
            .offered(&seeing.situation())
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.description().tool_name())
            .collect();
        assert_eq!(offered, [VIEW_ATTACHMENT, READ_ATTACHMENT, COPY_ATTACHMENT, ATTACH]);
        drop(seeing);
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    /// M5 of the security suite: an agent reaches an attachment it heard (issue 282) through the
    /// view of its channel, as its owner, by the number its transcript gave it - asking what
    /// reaching the channel asks, nothing of its own; copying one into the workspace asks what
    /// writing there asks, and attaching one to its answer nothing more.
    #[tokio::test]
    async fn an_agent_reaches_what_it_heard_attached_as_its_owner_reads_the_channel() {
        let world = testing::world().await;
        let (session, helper, _) = session_with_helper(&world).await;
        let said = said_with_attachments(&world, &session, b"line one\nline two\n").await;
        let mut agent_channel = AgentChannel::default();
        agent_channel.record_heard(
            ThreadId::line(session.channels()[0].id()),
            vec![Message { role: MessageRole::User, ..said }],
        );
        let turn = testing::turn(&session, helper, world.alice, &mut agent_channel);
        let tool = tool();
        let (_, read) = world
            .asked(
                testing::tool_named(&tool, READ_ATTACHMENT)
                    .execute(&Invocation::by_model(&json!({ "ref": "a1" })), &turn.view()),
            )
            .await;
        let (_, attached) = world
            .asked(
                testing::tool_named(&tool, ATTACH)
                    .execute(&Invocation::by_model(&json!({ "ref": "a1" })), &turn.view()),
            )
            .await;
        let (_, copied) = world
            .asked(
                testing::tool_named(&tool, COPY_ATTACHMENT)
                    .execute(&Invocation::by_model(&json!({ "ref": "a1" })), &turn.view()),
            )
            .await;
        let reaching = [
            "alice as helper: GetSession(alice's) yes",
            "alice as helper: GetChannel(alice's) yes",
        ];
        assert_eq!(
            read.permissions(),
            permissions(&reaching),
            "reaching the channel as its owner, nothing of its own"
        );
        assert_eq!(attached.permissions(), permissions(&reaching), "nor attaching it");
        let writing = [
            "alice as helper: GetWorkspace(alice's) yes",
            "alice as helper: Publish yes",
            "alice as helper: WriteWorkspace(alice's) yes",
        ];
        assert_eq!(
            copied.permissions(),
            permissions(&[&reaching[..], &writing[..]].concat()),
            "copying: what writing into the workspace asks, besides reaching the channel"
        );
        drop(turn);
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }
}
