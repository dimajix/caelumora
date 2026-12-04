//! The working state of an agent's turn (issue 85): what one turn of an
//! agent run here is and what it has produced and staged so far, stored with
//! the agent's `AgentChannelState` while it runs. What a turn does to that
//! state when it begins, says something and ends are rules of the state
//! (`AgentChannelState::begin_turn`, `said`, `finish_turn`, `give_up_turn`).
//! What it says is not kept here: it goes into the agent's transcript and
//! history as it is said (issue 260). What it stages for a system service it
//! keeps by the kind of the change (`StagedChanges`, issue 518), committed by
//! the kernel when the turn completes.

use crate::actor::{ActorId, ActorState};
use crate::approval::ApprovalRequest;
use crate::confidentiality::Classification;
use crate::content::ContentRef;
use crate::context::KnowledgeRef;
use crate::message::Message;
use crate::plan::PlanState;
use crate::prompt_catalogue::KERNEL;
use crate::question::QuestionRequest;
use crate::tool::{ToolCallState, ToolCallStatus};
use crate::transcript::TranscriptEntry;
use crate::work::Work;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// What came to a turn while the calls of its step ran, put aside to be
/// written after the step's tool message (`TurnState::after_step`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AfterStep {
    /// A message it was given to read, with the knowledge it is, if it is
    /// knowledge (`AgentChannelState::given`, issue 389).
    Given { message: Message, knowledge: Option<KnowledgeRef> },
    /// A brief it was given (`AgentChannelState::given_brief`, issue 619) - none is known to come
    /// during a step, which the delegation's order of briefs rules out.
    Brief { message: Message },
    /// Who joined or left, as the transcript notes it (`AgentChannelState::note_announced`, issues
    /// 408, 482), or a change of a message of the whole channel
    /// (`AgentChannelState::record_change`, issue 602).
    Noted { entry: TranscriptEntry },
}

/// Why a turn was given up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GivenUpReason {
    /// It failed; `message` is what its users were told.
    Failed { message: String },
    /// The channel's classification was lowered to `channel` while the
    /// turn ran (issue 141): what the turn saw may not flow into it any
    /// more.
    Lowered { channel: Classification },
    /// The agent left the channel: removed from it, or the channel or its
    /// session deleted (issue 377). Who did that is a matter of that act,
    /// not of its consequence - the audit log's (issue 140). An agent whose
    /// session merely stops keeps its turn, to be resumed - unless it is let
    /// go meanwhile: it gives the turn up as it starts again (issue 659).
    Left,
    /// Its answer was asked for again while it was under way (issue 235):
    /// a turn of its own answers instead.
    Retried,
    /// It asked its model `calls` times, as often as a turn - or a step of
    /// its plan (issue 412) - may, and was not done (issue 411): the limit
    /// is a safety net against a model that does not come to an end, so
    /// reaching it is no answer.
    CallLimit { calls: u32 },
}

impl GivenUpReason {
    /// Whether the agent may be asked to answer anew after a turn given up
    /// so (issue 259): one that failed, whose channel was lowered below it
    /// or that reached the limit of its model calls (issue 411). One asked
    /// for again is answered anew already; one given up as it left belongs
    /// to an agent that left.
    pub fn may_be_answered_again(&self) -> bool {
        matches!(
            self,
            GivenUpReason::Failed { .. }
                | GivenUpReason::Lowered { .. }
                | GivenUpReason::CallLimit { .. }
        )
    }

    /// The key of the text of the prompt catalogue that tells its agent's
    /// model why (issue 57): `kernel.given_up_cause.<kind>`, its kind as it is
    /// stored.
    pub fn cause_key(&self) -> String {
        let kind = match self {
            GivenUpReason::Failed { .. } => "failed",
            GivenUpReason::Lowered { .. } => "lowered",
            GivenUpReason::Left => "left",
            GivenUpReason::Retried => "retried",
            GivenUpReason::CallLimit { .. } => "call_limit",
        };
        format!("{KERNEL}.given_up_cause.{kind}")
    }

    /// Why the turn was given up, as logs and frontends tell it: "… because
    /// it failed". A fixed text, which says nothing of the conversation.
    /// What its agent's model is told is the prompt catalogue's
    /// (`kernel.given_up_cause`).
    pub fn cause(&self) -> &'static str {
        match self {
            GivenUpReason::Failed { .. } => "it failed",
            GivenUpReason::Lowered { .. } => "the channel's classification was lowered",
            GivenUpReason::Left => "you left the channel",
            GivenUpReason::Retried => "your answer was asked for again",
            GivenUpReason::CallLimit { .. } => {
                "it asked the model as often as one answer, or one step of a plan, may"
            }
        }
    }
}

/// The working state of one turn (issue 85): what the turn is - fixed when
/// it begins - and what it has staged so far, none of it taken over yet;
/// what it said is in the transcript already (issue 260). Taking the turn over (`Turn::commit`) or
/// giving it up (`Turn::give_up`, issue 145) ends it as a whole; a branch switch (issue
/// 08) will give it up the same way.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TurnState {
    /// What the turn is done in and as, what it has seen, and what its
    /// next message is produced from (`Work::context`): the transcript so
    /// far - its head, the turn's own messages included - the prompt parts
    /// placed in it, the tools offered, the knowledge read, the rules
    /// of the model. Resolved by `crate::context::ContextResolver`; what is
    /// recorded with each message. Stored in line, as the turn's own fields
    /// were before work was one type.
    #[serde(flatten)]
    pub work: Work,
    /// The step the turn stands at (issues 75, 85, 602): where its agent resumes it, written in by
    /// its actor whenever it stores - a turn cut off in the middle stands at the step that was to
    /// come next.
    pub step: ActorState,
    /// What the turn staged for system services - the agent's memory, its notes -, committed by
    /// the kernel when the turn completes (issues 518, 607).
    #[serde(default, skip_serializing_if = "StagedChanges::is_empty")]
    pub staged: StagedChanges,
    /// The tool calls of the current step, with their approvals and results.
    pub tool_calls: Vec<ToolCallState>,
    /// What came to the turn while the calls of its step ran, in order:
    /// written after the step's tool message (`AgentChannelState::said`),
    /// since nothing may stand between calls and their results (issue 389).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after_step: Vec<AfterStep>,
    /// What the turn said that is not a step of it, as it said it
    /// (`AgentChannelState::said`, issue 417): its answer, which its end
    /// carries - kept with the turn, since a compaction in the middle of it
    /// may leave nothing of it in the transcript the agent holds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answer: Vec<Message>,
    /// The plan in progress, if any.
    pub plan: Option<PlanState>,
    /// Set by a tool (the stop tool): the turn ends with this tool step, and
    /// the agent lands in this state instead of `Idle`.
    pub requested_state: Option<ActorState>,
    /// How many times the turn asked its model so far - kept with the turn,
    /// so that its limit holds for a turn resumed after a restart too
    /// (issue 157).
    #[serde(default)]
    pub model_calls: u32,
    /// The activities the turn tried since its last model call (issues 284,
    /// 464), each by the id of the component that does it: it tries each
    /// once before a call, not again when it changed nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub activities_tried: Vec<String>,
    /// The command the turn carries out (issue 269), `None` for a turn
    /// that answers. A command turn has no tools and no context of its
    /// own; one resumed after a restart runs its command again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandRequest>,
    /// What the turn put aside for its answer (issue 282): copies of
    /// attachments, waiting for that message as an upload waits - in
    /// memory, so not stored: a turn resumed after a restart has lost them,
    /// not its answer, which its channel would reject with them.
    #[serde(skip)]
    pub attachments: Vec<ContentRef>,
}

/// A command an agent was asked to carry out (issue 269), as the turn
/// keeps it: the command's name without the slash, its arguments as they
/// came - without the handle that named the agent -, and who asked, the
/// request's initiator, kept here so that the record of the turn's end
/// needs nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandRequest {
    pub command: String,
    pub args: String,
    pub issuer: ActorId,
}

/// A change a turn stages for a system service (issue 518), committed when the turn completes: kept
/// with the turn by the name of its kind, so that a turn resumed after a restart still has it.
pub trait StagedChange: Serialize + DeserializeOwned + Send + Sync + 'static {
    /// The name its changes are kept and committed under, the same in every build.
    const KIND: &'static str;
}

/// What a turn staged for system services (`StagedChange`), by kind, each in the order staged.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StagedChanges(BTreeMap<String, Vec<Value>>);

impl StagedChanges {
    /// Stages `change` after what was staged of its kind before.
    ///
    /// # Errors
    /// If it cannot be written as JSON.
    pub fn push<C: StagedChange>(&mut self, change: &C) -> serde_json::Result<()> {
        let value = serde_json::to_value(change)?;
        self.0.entry(C::KIND.to_string()).or_default().push(value);
        Ok(())
    }

    /// What was staged of the kind `C`, in the order staged.
    ///
    /// # Errors
    /// If one of them is no `C`.
    pub fn of<C: StagedChange>(&self) -> serde_json::Result<Vec<C>> {
        let staged = self.0.get(C::KIND).map(Vec::as_slice).unwrap_or_default();
        staged.iter().map(|value| serde_json::from_value(value.clone())).collect()
    }

    /// The names of the kinds of which something was staged.
    pub fn kinds(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// Whether nothing was staged.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl TurnState {
    /// The approval requests of the calls of the current step that still
    /// wait for a decision, as the turn asks for them - the same ids every
    /// time, in the name of the agent the turn's context is sent by. The
    /// turn is their record (issue 172): the approver is asked again from
    /// it when the turn resumes, and a client is shown them from it. None
    /// for a turn whose context is sent by no agent.
    pub fn pending_approvals(&self) -> Vec<ApprovalRequest> {
        let ActorId::Agent(agent) = self.work.event_context.sender_id else { return Vec::new() };
        self.tool_calls
            .iter()
            .filter_map(|c| match &c.status {
                ToolCallStatus::WaitingApproval { id, explicit, suggested, .. } => {
                    Some(ApprovalRequest {
                        id: *id,
                        session_id: self.work.event_context.session_id,
                        channel_id: self.work.event_context.channel_id,
                        thread_id: self.work.event_context.thread_id,
                        agent_id: agent,
                        tool_call: c.tool_call.clone(),
                        explicit: *explicit,
                        suggested: suggested.clone(),
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// The questions the calls of the current step still wait for the
    /// answers to (issue 165), as the turn asks them - the same ids every
    /// time, in the name of the agent the turn's context is sent by. The
    /// turn is their record, as for approvals. None for a turn whose
    /// context is sent by no agent.
    pub fn pending_questions(&self) -> Vec<QuestionRequest> {
        let ActorId::Agent(agent) = self.work.event_context.sender_id else { return Vec::new() };
        self.tool_calls
            .iter()
            .filter_map(|c| match &c.status {
                ToolCallStatus::WaitingUser { id, questions } => Some(QuestionRequest {
                    id: *id,
                    session_id: self.work.event_context.session_id,
                    channel_id: self.work.event_context.channel_id,
                    thread_id: self.work.event_context.thread_id,
                    agent_id: agent,
                    tool_call: c.tool_call.clone(),
                    questions: questions.clone(),
                }),
                _ => None,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Said(u32);
    impl StagedChange for Said {
        const KIND: &'static str = "said";
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Done(String);
    impl StagedChange for Done {
        const KIND: &'static str = "done";
    }

    #[test]
    fn what_is_staged_is_kept_by_its_kind_in_the_order_staged() {
        let mut staged = StagedChanges::default();
        assert!(staged.is_empty());
        staged.push(&Said(2)).unwrap();
        staged.push(&Done("it".to_string())).unwrap();
        staged.push(&Said(1)).unwrap();
        assert_eq!(staged.of::<Said>().unwrap(), [Said(2), Said(1)]);
        assert_eq!(staged.of::<Done>().unwrap(), [Done("it".to_string())]);

        let stored: StagedChanges =
            serde_json::from_value(serde_json::to_value(&staged).unwrap()).unwrap();
        assert_eq!(stored, staged, "kept with the turn as it was staged");
        assert_eq!(stored.kinds().collect::<Vec<_>>(), ["done", "said"]);
    }
}
