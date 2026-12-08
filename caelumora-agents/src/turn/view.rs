//! What a step of a turn - a tool's call, an activity, a command - reads of its turn (issue 667):
//! where the turn's work stands (`Situation`), what it staged, its plan, the calls of its step and
//! the results of its calls so far, what the agent knew and was given, what its model is given
//! along, and what it acts by in the turn's name.
//!
//! A [`Turn`] changes nothing of the turn: what a step changes of it - what it stages for a
//! system service, what it gives the agent to read, what it puts aside for the answer - comes with
//! its output (`ToolOutput`, `AgentCommandOutput`), which the agent takes over as the step
//! succeeds - a call's where the model is given its result. What a step does in the world - a file
//! written, an attachment copied - is its own, done through the writers the view hands out, and
//! not undone (issue 20). What the view answers names none of the agent's state beyond - no
//! transcript -, so that it can be built from what the agent holds apart for its steps while they
//! run, the state the agent's alone; for now it reads the state it borrows (issue 667, step 5).

use super::course::planned_steps;
use crate::situation::Situation;
use caelumora_api::error::AttachmentResult;
use caelumora_api::reader::ViewResult;
use caelumora_api::runtime::ActorRuntime;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentChannelState;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::content::{ContentId, ContentRef};
use caelumora_domain::context::{ContextItem, KnowledgeSource};
use caelumora_domain::digest::Digest;
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::store::Stored;
use caelumora_domain::tool::{ToolCallResult, ToolCallState, ToolContent};
use caelumora_domain::turn::{StagedChange, TurnState};
use caelumora_domain::work::TurnId;
use std::sync::Arc;

/// The view of a turn under way that a step of it - a tool's call, an activity, a command - is
/// given: what it reads of the turn, and what it acts by in the turn's name - never a change of
/// the turn.
#[derive(Debug, Clone, Copy)]
pub struct Turn<'a> {
    agent_name: &'a str,
    /// The thread the turn runs in: whose branch of the agent's transcript it reads.
    thread: ThreadId,
    agent_channel_state: &'a AgentChannelState,
    turn: &'a TurnState,
    runtime: &'a dyn ActorRuntime,
}

impl<'a> Turn<'a> {
    /// The view of `turn`, under way in `thread` of `agent_channel_state`, of the agent called
    /// `agent_name`, acting through `runtime`.
    pub(super) fn new(
        agent_name: &'a str,
        thread: ThreadId,
        agent_channel_state: &'a AgentChannelState,
        turn: &'a TurnState,
        runtime: &'a dyn ActorRuntime,
    ) -> Self {
        Self { agent_name, thread, agent_channel_state, turn, runtime }
    }

    /// Where the turn's work stands (issues 204, 399): who works, for whom, bound by what.
    pub fn situation(&self) -> Situation<'a> {
        let tool_sets = self.agent_channel_state.tool_sets(&self.turn.work);
        Situation::new(&self.turn.work, self.thread, tool_sets, self.runtime)
    }

    /// The agent's name, as the channel knows it.
    pub fn agent_name(&self) -> &'a str {
        self.agent_name
    }

    /// Which turn this is (issue 235).
    pub fn turn_id(&self) -> TurnId {
        self.turn.work.turn_id
    }

    /// What the turn has staged as `C` so far, in the order staged - what the calls of its step
    /// that succeeded staged included (issue 518): what its own view of the service is built from.
    ///
    /// # Errors
    /// If what was kept is no `C`.
    pub fn staged<C: StagedChange>(&self) -> serde_json::Result<Vec<C>> {
        self.turn.staged.of()
    }

    /// How many steps the plan has once the current step is collected, `None` where the turn has
    /// none and none is proposed (issue 412): what `create_plan` checks the size of a plan by.
    pub fn planned_steps(&self) -> Option<usize> {
        planned_steps(self.turn)
    }

    /// The results of the calls the turn has made so far, in the order made (issue 616): those of
    /// its earlier steps as its transcript holds them - none a compaction replaced -, then those of
    /// the current step that ended.
    pub fn tool_results(&self) -> Vec<ToolCallResult> {
        let turn_id = Some(self.turn.work.turn_id);
        let messages = self.agent_channel_state.transcript.messages(self.thread);
        let earlier = messages.into_iter().filter(|message| message.turn_id == turn_id);
        let current = self.turn.tool_step().map(|step| step.calls.as_slice());
        let current = current.unwrap_or_default().iter().filter_map(ToolCallState::result);
        earlier.flat_map(|message| message.tool_results).chain(current.cloned()).collect()
    }

    /// The message of the turn whose tool calls run now (issue 557): the one carrying the calls of
    /// its step (`ToolStep::message`) - what a call that opens a thread hangs it at. `None` outside
    /// a step of calls.
    pub fn calling_message(&self) -> Option<MessageId> {
        self.turn.tool_step().map(|step| step.message)
    }

    /// The digest of `place` within the entity of kind `T` with `id` as the agent last knew it
    /// (`AgentChannelState::last_known`, issue 538). `None` if it never knew its content.
    pub fn last_known<T: Stored>(&self, id: T::Id, place: &str) -> Option<Digest> {
        self.agent_channel_state.last_known::<T>(self.thread, id, place)
    }

    /// Whether `message`, giving the knowledge `source`, is given to the agent already
    /// (`AgentChannelState::given_already`, issue 541): what it gives again is not given twice.
    pub fn given_already(&self, message: &Message, source: &KnowledgeSource) -> bool {
        self.agent_channel_state.given_already(self.thread, message, source)
    }

    /// The attachment the agent's transcript numbers `reference` (issue 282): the message that
    /// carries it, and its id. `None` if it numbers none so.
    pub fn attachment_named(&self, reference: &str) -> Option<(MessageId, ContentId)> {
        self.agent_channel_state.attachments.named(reference)
    }

    /// The writer `T` a plugin or the kernel binds to the turn's work (`ActorRuntime::writer`,
    /// issue 516): what of the plugin's service a tool acts by - the skills' `SkillWriter`, say -,
    /// in the work's context. Asked for where it is used and not kept, as `Situation::reader` is.
    /// `None` if none is bound, if it is not offered here, or where the work reaches no session or
    /// may not read it.
    pub async fn writer<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        let situation = self.situation();
        self.runtime.writer(situation.initiator(), situation.classification()).await
    }

    /// The attachment `id` of message `message` in the agent's channel, copied in the turn's name
    /// for what the agent says there (`ActorRuntime::copy_attachment`, issues 282, 549).
    ///
    /// # Errors
    /// As `ActorRuntime::copy_attachment`.
    pub async fn copy_attachment(
        &self,
        message: MessageId,
        id: ContentId,
    ) -> ViewResult<ContentRef> {
        let (initiator, within) = (self.situation().initiator(), self.situation().classification());
        self.runtime.copy_attachment(initiator, within, message, id).await
    }

    /// Whether `files`, what a tool gives, classified `classification`, would be kept in the
    /// turn's name (`ActorRuntime::can_keep_content`, issue 553).
    pub fn can_keep_content(&self, classification: &Classification, files: &[ToolContent]) -> bool {
        self.runtime.can_keep_content(self.situation().initiator(), classification, files)
    }

    /// The messages the turn's model is given for `items`: a message as it is, a prompt part as a
    /// message of the agent in its role.
    pub fn messages_of(&self, items: Vec<ContextItem>) -> Vec<Message> {
        let classification = &self.turn.work.classification;
        items
            .into_iter()
            .map(|item| match item {
                ContextItem::Conversation { message } => message,
                ContextItem::Prompt { role, text, .. } => {
                    self.message_of_agent(role, text, classification.clone())
                }
            })
            .collect()
    }

    /// Puts their content on the attachments of `messages` the turn's model is given along
    /// (`ActorRuntime::load_attachments`, issue 282), and answers how each is classified: what is
    /// produced from them is classified at least so.
    ///
    /// # Errors
    /// As `ActorRuntime::load_attachments`: one cannot be read - a model told of an image it is
    /// not given makes one up.
    pub async fn load_attachments(
        &self,
        messages: &mut [Message],
    ) -> AttachmentResult<Vec<Classification>> {
        let profile = self.turn.work.context.frame.profile;
        self.runtime.load_attachments(messages, &profile).await
    }

    /// `text` as a message of the agent in `role`, classified `classification`: how a prompt
    /// part is given to the model.
    pub(super) fn message_of_agent(
        &self,
        role: MessageRole,
        text: String,
        classification: Classification,
    ) -> Message {
        Message {
            role,
            content: Some(text),
            sender_id: ActorId::Agent(self.situation().agent_id()),
            sender_name: self.agent_name.to_string(),
            ..Message::new(classification)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::turn::testing::message;
    use crate::turn::TurnUnderWay;
    use caelumora_domain::agent::{AgentChannelState, AgentId};
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::message::{Message, MessageId, MessageRole};
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCallResult, ToolCallState};
    use caelumora_domain::work::TurnId;

    /// Issue 557: the message whose calls run now is the one carrying the calls of the turn's
    /// step, not that of an earlier step; none outside a step of calls.
    #[tokio::test]
    async fn the_calling_message_is_the_one_carrying_the_calls_of_the_step() {
        let mut state = AgentChannelState::default();
        let mut turn = TurnUnderWay::begun(AgentId::new(), &mut state);
        let ready = || ToolCallState::approved(make_tool_call("start_subagent"));
        assert_eq!(turn.view().calling_message(), None, "outside a step of calls");

        let (first, second) = (MessageId::new(), MessageId::new());
        turn.tool_calls().register(first, vec![ready()]);
        assert_eq!(turn.view().calling_message(), Some(first));
        turn.tool_calls().register(second, vec![ready()]);
        assert_eq!(turn.view().calling_message(), Some(second), "each step's own");
    }

    /// Issue 616: the results of a turn's calls so far are those of its earlier steps and those of
    /// its current step that ended, in the order made - none of a turn before.
    #[tokio::test]
    async fn a_turn_has_the_results_of_its_calls_so_far() {
        use caelumora_domain::tool::ToolResultStatus;
        use caelumora_kernel::testing::Discard;
        let call = make_tool_call("a_tool");
        let result = |content: &str| {
            let classification = Classification::CHANNEL_DEFAULT;
            ToolCallResult::of(&call, ToolResultStatus::Ok, content.to_string(), classification)
        };
        let step = |content: &str| Message {
            role: MessageRole::Tool,
            tool_results: vec![result(content)],
            ..message("")
        };
        let mut state = AgentChannelState::default();
        let before = Message { turn_id: Some(TurnId::new()), ..step("a turn before") };
        state.said(ThreadId::default(), before);
        let mut turn = TurnUnderWay::begun(AgentId::new(), &mut state);
        turn.say(step("first step"), &Discard).await.unwrap();
        let ended = ToolCallState::answered(call.clone(), result("current step"));
        turn.tool_calls()
            .register(MessageId::new(), vec![ended, ToolCallState::approved(call.clone())]);

        let contents: Vec<_> = turn.view().tool_results().into_iter().map(|r| r.content).collect();
        assert_eq!(contents, ["first step", "current step"], "the turn's own, ended");
    }
}
