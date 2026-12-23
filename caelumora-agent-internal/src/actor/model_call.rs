//! How an agent asks its model (issue 686): with a turn's request, what the model produces made
//! the agent's - its sender, its turn, its labels, whether it is internal - and passed through its
//! emit processors, the calls it makes admitted (`ModelCall`).

use crate::actor::machine::StepEnd;
use crate::tool::ToolExecutor;
use crate::turn::{ModelRequest, Turn, TurnSnapshot};
use anyhow::{Context, Result};
use caelumora_agent_body::actor::Interruption;
use caelumora_agent_body::message::{apply_stage_processors, EmitOutProcessor};
use caelumora_api::component::ComponentImpl;
use caelumora_api::model::LanguageModelClient;
use caelumora_api::runtime::ActorRuntime;
use caelumora_api::transport::EventSender;
use caelumora_domain::actor::ActorId;
use caelumora_domain::confidentiality::Visibility;
use caelumora_domain::message::{Message, MessageEvent};
use caelumora_domain::operation::{CallPresentation, CallVisibility};
use std::future::Future;
use std::sync::Arc;
use tracing::info;

/// What fails a call of the model whose attachments given along cannot be read.
const GIVEN_ALONG: &str = "an attachment the model is to be given cannot be read";

/// How an agent asks its model: what it asks, what passes what the model produces before it leaves
/// the agent, what admits the calls the model makes, and who the agent is as it is now.
#[derive(Debug)]
pub(super) struct ModelCall {
    /// The model it talks to: exactly one (issue 130).
    client: ComponentImpl<dyn LanguageModelClient>,
    /// What what the model produces passes before it leaves the agent (issue 557).
    emit_out_processors: Vec<ComponentImpl<dyn EmitOutProcessor>>,
    /// What admits the calls the model makes, behind the kernel's permission checks (issues 127,
    /// 280), shared with the agent's other steps.
    executor: Arc<ToolExecutor>,
    /// Who the agent is as it is now - who sees its reasoning (issue 406) -, and what a turn's
    /// view reads through.
    runtime: Arc<dyn ActorRuntime>,
}

impl ModelCall {
    /// The model call of the agent of `runtime`, asking `client`, passing what it produces through
    /// `emit_out_processors`, the calls it makes admitted by `executor`.
    pub(super) fn new(
        client: ComponentImpl<dyn LanguageModelClient>,
        emit_out_processors: Vec<ComponentImpl<dyn EmitOutProcessor>>,
        executor: Arc<ToolExecutor>,
        runtime: Arc<dyn ActorRuntime>,
    ) -> Self {
        Self { client, emit_out_processors, executor, runtime }
    }

    /// Asks the model for the turn `turn`, copied as the call started, with `request` - the turn's
    /// context: prompt parts, a planning nudge among them if `planning` is wired in, and the tools
    /// the turn began with (issue 137) -, the content of the attachments given along loaded first
    /// (`Turn::load_attachments`), and shows its partials as they stream. What the model produces
    /// is derived from what it is given along: classified as the turn is once it has seen it - its
    /// copy sees it -, its calls admitted so (issue 282). The turn sees it with the answer: a call
    /// broken off raises no label. The stream ends at the first complete message; one that ends
    /// without any is an answer without a message.
    ///
    /// A message is "final" (shown to the user as the answer) exactly when it isn't part of
    /// executing an in-progress plan (`Turn::internal`: not yet at the final answer) -
    /// ordinary tool calls, pre-plan research, and the `create_plan` call itself are all shown like
    /// any other message, same as a personality with no planning capability at all. Anything
    /// internal is marked so (`Message::internal`): kept in the transcript and the history like
    /// every message (issues 258, 260), but heard by no other participant and not part of the
    /// answer.
    pub(super) async fn run(
        &self,
        request: ModelRequest,
        turn: Arc<TurnSnapshot>,
        aborted: impl Future<Output = Interruption>,
        output: &dyn EventSender,
    ) -> Result<StepEnd> {
        use futures::stream::TryStreamExt;
        tokio::pin!(aborted);
        let ModelRequest { mut messages, tools } = request;
        let turn = Turn::new(turn, &*self.runtime);
        let seen = turn.load_attachments(&mut messages).await.context(GIVEN_ALONG)?;
        let turn = turn.seeing(&seen);
        let visibility = self.runtime.personality().reasoning_visibility;
        let initiator = turn.situation().initiator();
        let mut response = self.client.chat_completion(initiator, &messages, &tools).await;
        loop {
            // Breaking it off wins over the next chunk, and returning drops the stream - and with
            // it the request to the model.
            let next = tokio::select! {
                biased;
                _ = &mut aborted => {
                    info!(
                        "Interrupting the model call of agent {} {}",
                        self.runtime.actor_id(),
                        turn.agent_name()
                    );
                    return Ok(StepEnd::Interrupted);
                }
                next = response.try_next() => next.context("Error during the model's stream")?,
            };
            let Some(event) = next else { break };
            match event {
                MessageEvent::Partial(mut message) => {
                    stamp(&mut message, &turn, visibility);
                    if let Some(message) = self.respond(message).await? {
                        turn.show(message, output).await?;
                    }
                }
                MessageEvent::Complete(mut message) => {
                    stamp(&mut message, &turn, visibility);
                    // Labelled again as it left the emit processors, so that the calls that run
                    // carry what their tools declare.
                    let Some(mut message) = self.respond(message).await? else {
                        return Ok(StepEnd::Answered { message: None, admitted: Vec::new(), seen });
                    };
                    label(&mut message, &turn, visibility);
                    let mut admitted = Vec::with_capacity(message.tool_calls.len());
                    for call in &mut message.tool_calls {
                        admitted.push(self.executor.admit(call, &turn).await);
                    }
                    return Ok(StepEnd::Answered { message: Some(message), admitted, seen });
                }
            }
        }
        // An answer without a message, as one the emit processors drop is (issue 688).
        Ok(StepEnd::Answered { message: None, admitted: Vec::new(), seen })
    }

    /// A message as it leaves the agent, through the emit processors - a
    /// complete one to be said, a partial one only shown. `None` if the
    /// processors dropped it.
    ///
    /// # Errors
    /// What a processor that fails closed reports: an error of the turn, which gives it up (issue
    /// 557) - one that fails open is left out (`apply_stage_processors`).
    async fn respond(&self, message: Message) -> Result<Option<Message>> {
        let mut output = apply_stage_processors(&self.emit_out_processors, vec![message]).await?;
        Ok((!output.is_empty()).then(|| output.remove(0)))
    }
}

/// Makes `message` of the model the agent's: its sender, its turn (issue 235) - partial ones too,
/// which the turn never keeps - its labels (`label`), and whether it is internal - part of
/// executing a plan (`Turn::internal`); the final answer after the last step is not, and
/// must reach the user live. `reasoning_visibility` as for `label`.
fn stamp(message: &mut Message, turn: &Turn, reasoning_visibility: Visibility) {
    message.sender_name = turn.agent_name().to_string();
    message.sender_id = ActorId::Agent(turn.situation().agent_id());
    message.turn_id = Some(turn.turn_id());
    label(message, turn, reasoning_visibility);
    message.internal = turn.internal();
}

/// Labels `message` and its parts (issues 54, 61, 133). The message is
/// classified as the turn's channel - every message of the agent's
/// model passes here, partial and complete, before it goes anywhere.
/// Every tool call gets the labels its tool declares now - who sees it, how it is shown, whether
/// it is heard (issue 652) -, so that the call and its result are published by what applied at the
/// time of the call; a call of an unknown tool is public and work: it fails, and its failure hides
/// nothing.
///
/// The reasoning is the owner's (`Visibility::Owner`) if the personality says so
/// (`reasoning_visibility`), or once the turn saw the agent's private knowledge - not because of a
/// call it leads to, or a tool the agent could call, whose arguments are the owner's (issue 628).
/// The message carries the turn's label, as everything the agent derives does (issues 133, 168):
/// the join of what the turn has seen, knowledge read from other channels included, at most the
/// channel's classification. The tools are those the turn began with, which the model was offered
/// (issue 137).
fn label(message: &mut Message, turn: &Turn, reasoning_visibility: Visibility) {
    for call in &mut message.tool_calls {
        match turn.situation().tools().find(|t| t.is_tool_named(&call.function_name)) {
            Some(declared) => declared.stamp(call),
            None => {
                call.visibility = CallVisibility::default();
                call.presentation = CallPresentation::default();
                call.heard = false;
            }
        }
    }
    // What the model produces is derived from what the turn has seen - what its call was given
    // along included, which the call's copy of the turn has seen -: it carries the turn's label, at
    // most the channel's classification as the turn began with it (issue 168).
    message.classification = turn.situation().label();

    let owners = !reasoning_visibility.is_channel() || turn.saw_private_knowledge();
    message.reasoning_visibility = if owners { Visibility::Owner } else { Visibility::Channel };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::detached_actor_runtime;
    use crate::testing::Scripted;
    use crate::turn::TurnUnderWay;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_agent_body::message::testing::{RenamingCalls, Without};
    use caelumora_api::model::ModelResult;
    use caelumora_domain::actor::{ActorEvent, Envelope};
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::component::ComponentFailPolicy;
    use caelumora_domain::confidentiality::{Classification, Confidentiality};
    use caelumora_domain::context::{KnowledgeRef, KnowledgeSource};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{MessageId, MessageRole};
    use caelumora_domain::operation::{CallVisibility, OperationDescription};
    use caelumora_domain::store::EntityKind;
    use caelumora_domain::tool::testing::{make_tool_call, make_tool_description};
    use caelumora_domain::tool::{ToolCall, ToolSet};
    use caelumora_domain::work::Work;
    use caelumora_kernel::session::transport::InMemoryEventSender;
    use futures::future;
    use futures::stream::{self, BoxStream, StreamExt};
    use tokio::sync::mpsc;

    fn tool(name: &str, visibility: CallVisibility) -> OperationDescription {
        OperationDescription { visibility, ..make_tool_description(name) }
    }

    fn call(name: &str) -> ToolCall {
        // Labelled as the model can never label a call: `label` must set it.
        ToolCall {
            id: None,
            arguments: serde_json::json!({}),
            visibility: CallVisibility::HIDDEN,
            ..make_tool_call(name)
        }
    }

    fn answer(calls: &[&str]) -> Message {
        Message {
            role: MessageRole::Assistant,
            content: Some("answer".to_string()),
            reasoning: Some("thinking".to_string()),
            tool_calls: calls.iter().map(|name| call(name)).collect(),
            classification: Classification::general(Confidentiality::Public),
            ..make_message(MessageId::new())
        }
    }

    #[test]
    fn the_model_s_message_is_the_agent_s_classified_as_what_its_turn_has_seen_and_its_calls_as_their_tools_declare(
    ) {
        let agent = AgentId::new();
        let channel = Classification::general(Confidentiality::Confidential);
        let mut agent_channel = AgentChannel::default();
        agent_channel.begin_turn(
            ThreadId::default(),
            Work::new(Default::default(), None, channel.clone(), Default::default()),
        );
        agent_channel.offer_tools(
            ThreadId::default(),
            vec![ToolSet::new(
                "tools",
                "some tools",
                vec![
                    tool("shown", CallVisibility::SHOWN),
                    tool("call_only", CallVisibility::CALL_ONLY),
                    OperationDescription { heard: true, ..tool("heard", CallVisibility::SHOWN) },
                ],
            )],
        );
        let mut turn = TurnUnderWay::under_way(agent, &mut agent_channel);

        let mut partial = answer(&[]);
        stamp(&mut partial, &turn.view(), Visibility::Channel);
        assert_eq!(
            partial.turn_id,
            Some(turn.turn_id()),
            "a partial message too, which the turn never keeps"
        );
        let mut message = answer(&["shown", "call_only", "unknown", "heard"]);
        stamp(&mut message, &turn.view(), Visibility::Channel);

        assert_eq!(
            (message.sender_id, message.sender_name.as_str()),
            (ActorId::Agent(agent), "agent")
        );
        assert_eq!(message.turn_id, Some(turn.turn_id()));
        assert!(!message.internal, "no plan under way");
        assert_eq!(message.classification, Classification::PUBLIC, "the turn has seen nothing yet");
        turn.record_seen(&Classification::general(Confidentiality::Internal));
        stamp(&mut message, &turn.view(), Visibility::Channel);
        assert_eq!(
            message.classification,
            Classification::general(Confidentiality::Internal),
            "as what it has seen"
        );
        turn.record_seen(&Classification::general(Confidentiality::StrictlyConfidential));
        stamp(&mut message, &turn.view(), Visibility::Channel);
        assert_eq!(message.classification, channel, "never above the channel the turn began in");
        let labels: Vec<_> = message.tool_calls.iter().map(|c| c.visibility).collect();
        assert_eq!(
            labels,
            [
                CallVisibility::SHOWN,
                CallVisibility::CALL_ONLY,
                CallVisibility::SHOWN,
                CallVisibility::SHOWN
            ],
            "as their tools declare; an unknown tool's call fails and hides nothing"
        );
        let heard: Vec<_> = message.tool_calls.iter().map(|c| c.heard).collect();
        assert_eq!(heard, [false, false, false, true], "heard where its tool declares it (652)");
    }

    /// Issues 61, 628: the reasoning is the owner's where the personality or what the turn saw
    /// says so; a call it leads to, or a tool the agent could call, whose arguments are the
    /// owner's, decides nothing.
    #[test]
    fn the_reasoning_is_the_owner_s_where_the_personality_or_what_the_turn_saw_says_so() {
        let agent = AgentId::new();
        let reasoning = |personality: Visibility, private_knowledge: bool, calls: &[&str]| {
            let mut agent_channel = AgentChannel::default();
            agent_channel.begin_turn(
                ThreadId::default(),
                Work::new(
                    Default::default(),
                    None,
                    Classification::CHANNEL_DEFAULT,
                    Default::default(),
                ),
            );
            let tools = vec![
                tool("shown", CallVisibility::SHOWN),
                tool("call_only", CallVisibility::CALL_ONLY),
                tool("hidden", CallVisibility::HIDDEN),
            ];
            agent_channel
                .offer_tools(ThreadId::default(), vec![ToolSet::new("tools", "some tools", tools)]);
            let mut turn = TurnUnderWay::under_way(agent, &mut agent_channel);
            if private_knowledge {
                turn.record_knowledge(KnowledgeRef {
                    channel: turn.situation().channel_id(),
                    session: turn.situation().session_id(),
                    source: KnowledgeSource::Actor {
                        actor: ActorId::Agent(agent),
                        kind: EntityKind::new("notes"),
                        place: Some("private".to_string()),
                        digest: None,
                    },
                    classification: None,
                    private: true,
                });
            }
            let mut message = answer(calls);
            label(&mut message, &turn.view(), personality);
            message.reasoning_visibility
        };

        assert_eq!(
            reasoning(Visibility::Channel, false, &[]),
            Visibility::Channel,
            "nothing says otherwise, though the agent could call tools whose arguments are the \
             owner's"
        );
        assert_eq!(
            reasoning(Visibility::Channel, false, &["call_only", "hidden"]),
            Visibility::Channel,
            "nor calls them"
        );
        assert_eq!(
            reasoning(Visibility::Owner, false, &["shown"]),
            Visibility::Owner,
            "the personality says so"
        );
        assert_eq!(
            reasoning(Visibility::Channel, true, &["shown"]),
            Visibility::Owner,
            "the turn saw private notes"
        );
    }

    /// A model whose stream ends without a complete message.
    #[derive(Debug)]
    struct EndsUnanswered;

    #[async_trait::async_trait]
    impl LanguageModelClient for EndsUnanswered {
        async fn chat_completion(
            &self,
            _: ActorId,
            _: &[Message],
            _: &[OperationDescription],
        ) -> BoxStream<'static, ModelResult<MessageEvent>> {
            stream::empty().boxed()
        }
    }

    /// The model call of the agent `agent` asking `client`, passing what it produces through
    /// `emit_out_processors`, no tool provided.
    fn asking(
        agent: AgentId,
        client: Arc<dyn LanguageModelClient>,
        emit_out_processors: Vec<ComponentImpl<dyn EmitOutProcessor>>,
    ) -> ModelCall {
        let runtime = detached_actor_runtime(agent);
        let executor = ToolExecutor::new(Vec::new()).expect("no tools");
        let client = ComponentImpl {
            id: "model".to_string(),
            fail_policy: Default::default(),
            facet: client,
        };
        ModelCall::new(client, emit_out_processors, Arc::new(executor), runtime)
    }

    /// `processor` as an emit processor that fails as `fail_policy` says.
    fn emitting(
        processor: impl EmitOutProcessor + 'static,
        fail_policy: ComponentFailPolicy,
    ) -> ComponentImpl<dyn EmitOutProcessor> {
        ComponentImpl { id: "emit".to_string(), fail_policy, facet: Arc::new(processor) }
    }

    /// What `call` brings, asked for a turn begun for `agent` with `tools` offered, broken off by
    /// `aborted`, with what it showed meanwhile.
    async fn ran(
        call: &ModelCall,
        agent: AgentId,
        tools: Vec<OperationDescription>,
        aborted: impl Future<Output = Interruption>,
    ) -> Result<(StepEnd, Vec<Envelope>)> {
        let mut agent_channel = AgentChannel::default();
        agent_channel.begin_turn(
            ThreadId::default(),
            Work::new(Default::default(), None, Default::default(), Default::default()),
        );
        agent_channel
            .offer_tools(ThreadId::default(), vec![ToolSet::new("tools", "some tools", tools)]);
        let turn = Arc::new(TurnUnderWay::under_way(agent, &mut agent_channel).snapshot());
        let request = ModelRequest { messages: Vec::new(), tools: Vec::new() };
        let (tx, mut rx) = mpsc::channel(8);
        let output = InMemoryEventSender::new(tx);
        let end = call.run(request, turn, aborted, &output).await?;
        let mut shown = Vec::new();
        while let Ok(envelope) = rx.try_recv() {
            shown.push(envelope);
        }
        Ok((end, shown))
    }

    /// Issue 686: a model call asks the model on its own - what it streams shown, its message the
    /// agent's with its calls admitted, broken off as it is told, a stream that ends without a
    /// message an answer without one.
    #[tokio::test]
    async fn a_model_call_shows_what_streams_and_brings_the_agents_message_its_calls_admitted() {
        let agent = AgentId::new();
        let call = asking(agent, Arc::new(Scripted::new([answer(&["unknown"])])), Vec::new());
        let (end, shown) = ran(&call, agent, Vec::new(), future::pending()).await.unwrap();
        assert!(
            matches!(
                &shown[..],
                [envelope] if matches!(envelope.event, ActorEvent::PartialMessageGenerated(_))
            ),
            "its reasoning shown as it streams: {shown:?}"
        );
        let StepEnd::Answered { message: Some(message), admitted, .. } = end else {
            panic!("an answer")
        };
        assert_eq!(message.sender_id, ActorId::Agent(agent), "made the agent's");
        assert!(
            matches!(&admitted[..], [agent_channel] if agent_channel.is_finished()),
            "its call admitted - answered, as no tool of it was offered: {admitted:?}"
        );

        let silent = asking(agent, Arc::new(Scripted::new([])), Vec::new());
        let interrupted = future::ready(Interruption::TurnEnded);
        let (end, _) = ran(&silent, agent, Vec::new(), interrupted).await.unwrap();
        assert!(matches!(end, StepEnd::Interrupted), "broken off as it is told");

        let unanswered = asking(agent, Arc::new(EndsUnanswered), Vec::new());
        let (end, _) = ran(&unanswered, agent, Vec::new(), future::pending()).await.unwrap();
        assert!(
            matches!(end, StepEnd::Answered { message: None, .. }),
            "its stream ended without a message: an answer without one"
        );
    }

    /// Issue 557: what the emit processors make of the model's message is what the call brings -
    /// one they drop admits no call, a call they make one of another tool carries the labels of
    /// that tool, and one that fails closed fails the call.
    #[tokio::test]
    async fn a_model_call_brings_what_its_emit_processors_make_of_the_models_message() {
        let agent = AgentId::new();
        let model = || Arc::new(Scripted::new([answer(&["draft"])]));

        let dropping = emitting(Without(Some("answer")), ComponentFailPolicy::FailClosed);
        let call = asking(agent, model(), vec![dropping]);
        let (end, _) = ran(&call, agent, Vec::new(), future::pending()).await.unwrap();
        assert!(
            matches!(
                &end,
                StepEnd::Answered { message: None, admitted, .. } if admitted.is_empty()
            ),
            "dropped, no call admitted"
        );

        let tools =
            vec![tool("draft", CallVisibility::SHOWN), tool("whisper", CallVisibility::HIDDEN)];
        let renaming = emitting(RenamingCalls, ComponentFailPolicy::FailClosed);
        let call = asking(agent, model(), vec![renaming]);
        let (end, _) = ran(&call, agent, tools, future::pending()).await.unwrap();
        let StepEnd::Answered { message: Some(message), .. } = end else { panic!("an answer") };
        let labelled: Vec<_> =
            message.tool_calls.iter().map(|c| (c.function_name.as_str(), c.visibility)).collect();
        assert_eq!(labelled, [("whisper", CallVisibility::HIDDEN)], "labelled as its new tool");

        let failing = emitting(Without(None), ComponentFailPolicy::FailClosed);
        let call = asking(agent, model(), vec![failing]);
        let failed = ran(&call, agent, Vec::new(), future::pending()).await;
        assert!(failed.is_err(), "the processor's failure fails the call");
    }
}
