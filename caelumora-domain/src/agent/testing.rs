//! Personalities and states of an agent to write beside, what it is asked (`asked_in`,
//! `requested_operation`), and what the tests read of an agent's state past its API, for the
//! tests of this crate and of others; agents stored with a personality of their own are
//! `caelumora_store::testing::stored_agent`.

use super::{
    AgentChannelRecord, AgentChannelState, AgentId, AgentThreadState, Personality, PersonalityId,
    ToAnswer,
};
use crate::actor::{ActorEvent, ActorId, Envelope, EventContext, RequestReason};
use crate::approval::Approval;
use crate::channel::{ChannelId, ThreadId};
use crate::context::{ContextRef, FrameRef};
use crate::course::testing::in_tools;
use crate::kept::Kept;
use crate::message::Message;
use crate::scope::Scope;
use crate::security::SecurityAttributes;
use crate::session::SessionId;
use crate::store::StoreRecord;
use crate::tool::{ToolCall, ToolCallState, ToolSet};
use crate::turn::TurnState;
use crate::value::name::ScopedName;
use std::collections::BTreeMap;

/// A personality `name` of the global scope, the system's as a seed's is, and naming nothing
/// else: internal, without roles, description or introduction, with the default components,
/// reasoning visibility and hearing during a turn.
#[expect(
    clippy::expect_used,
    reason = "test code: a name that is none fails the test that gives it"
)]
pub fn make_personality(name: &str) -> Personality {
    Personality {
        id: PersonalityId::new(),
        name: ScopedName::new(name, Scope::GlobalScope)
            .expect("a test's name of a personality is one"),
        kind: Default::default(),
        roles: None,
        description: None,
        introduction: None,
        components: Default::default(),
        security_attributes: SecurityAttributes::systems(),
        reasoning_visibility: Default::default(),
        hears_during_turn: Default::default(),
        record: StoreRecord::default(),
    }
}

/// The state of `agent` in the channel `channel_id` of the session `session_id`, whose turn in the
/// channel's line waits for the approval of `calls` (issue 172), each described as
/// `call <function name>`, none suggesting a rule: what it stores while it waits, from which the
/// approvals pending are read.
pub fn waiting_for_approval(
    session_id: SessionId,
    channel_id: ChannelId,
    agent: AgentId,
    calls: Vec<ToolCall>,
) -> AgentChannelState {
    let sender = ActorId::Agent(agent);
    let mut turn = TurnState::default();
    turn.work.event_context = EventContext::new(session_id, channel_id, sender, sender.to_string());
    let calls = calls.into_iter().map(|call| {
        let description = Some(format!("call {}", call.function_name));
        ToolCallState::pending(ToolCall { description, ..call }, Approval::default(), None)
    });
    turn.course = in_tools(calls.collect());
    let waiting = AgentThreadState { turn: Some(turn), ..Default::default() };
    AgentChannelState {
        threads: BTreeMap::from([(ThreadId::line(channel_id), waiting)]),
        ..AgentChannelState::default()
    }
}

/// What one turn is asked in `thread`: a request to respond, for a mention.
pub fn asked_in(thread: ThreadId) -> ToAnswer {
    let context = EventContext { thread_id: thread, ..EventContext::default() };
    let asked = ActorEvent::ResponseRequested { reason: RequestReason::Mentioned };
    ToAnswer { request: Some(Envelope::new(context, asked)), retries: Vec::new() }
}

/// A person's request in `context` of the operation `note`, of the agent `agent`: what ends a
/// batch an agent takes in (issue 645).
pub fn requested_operation(context: EventContext, agent: ActorId) -> Envelope {
    let requested =
        ActorEvent::CommandRequested { command: "note".to_string(), args: String::new(), agent };
    Envelope::new(context, requested)
}

/// What the tests read of an agent's state past its own API.
impl AgentChannelState {
    /// The context `message`, said by the agent, was produced from, as the
    /// state holds it (issue 426): its frame read from what is held. For a
    /// test that resolves what its turns said in memory; `None` if the
    /// message was not produced from a context, or its frame is stored and
    /// let go (`keep_window`).
    pub fn context_of(&self, message: &Message) -> Option<ContextRef> {
        let (transcript, frame) = message.produced_from()?;
        Some(ContextRef { transcript, frame: self.record.frames().get(&frame)?.clone() })
    }
}

/// What the tests read of an agent's record past its own API: what it keeps by digest, which a
/// store writes and reads apart and the resolver reads within the crate.
impl AgentChannelRecord {
    /// The prompt texts it holds, by digest (`keep_prompt`).
    pub fn prompts(&self) -> &Kept<String> {
        &self.prompts
    }

    /// The tool sets it holds, by the digest of each offer (`keep_offer`).
    pub fn offered_tools(&self) -> &Kept<Vec<ToolSet>> {
        &self.offered_tools
    }

    /// The frames of contexts it holds, by digest, until stored (`keep_frame`).
    pub fn frames(&self) -> &Kept<FrameRef> {
        &self.frames
    }
}
