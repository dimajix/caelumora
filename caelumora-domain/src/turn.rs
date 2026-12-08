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
use crate::course::{Course, Ending, ToolStep, TurnKind};
use crate::message::Message;
use crate::prompt_catalogue::KERNEL;
use crate::question::QuestionRequest;
use crate::tool::ToolCallStatus;
use crate::work::Work;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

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
    /// What the turn staged for system services - the agent's memory, its notes -, committed by
    /// the kernel when the turn completes (issues 518, 607).
    #[serde(default, skip_serializing_if = "StagedChanges::is_empty")]
    pub staged: StagedChanges,
    /// What the turn said that is not a step of it, as it said it
    /// (`AgentChannelState::said`, issue 417): its answer, which its end
    /// carries - kept with the turn, since a compaction in the middle of it
    /// may leave nothing of it in the transcript the agent holds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answer: Vec<Message>,
    /// What kind of turn it is - an answer with its course and its ending once decided, or a
    /// command (issues 269, 668) -, which says where it stands (`TurnState::standing`) and where
    /// its agent resumes it (issues 75, 85, 602).
    pub kind: TurnKind,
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

    /// Stages what `other` staged after what was staged of each kind before.
    pub fn append(&mut self, other: StagedChanges) {
        for (kind, mut changes) in other.0 {
            self.0.entry(kind).or_default().append(&mut changes);
        }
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
    /// Where it stands, as its agent tells it while it runs (`TurnKind::standing`).
    pub fn standing(&self) -> ActorState {
        self.kind.standing()
    }

    /// Its course, if it answers.
    pub fn course(&self) -> Option<&Course> {
        match &self.kind {
            TurnKind::Answer { course, .. } => Some(course),
            TurnKind::Command { .. } => None,
        }
    }

    /// Its course, if it answers, to change.
    pub fn course_mut(&mut self) -> Option<&mut Course> {
        match &mut self.kind {
            TurnKind::Answer { course, .. } => Some(course),
            TurnKind::Command { .. } => None,
        }
    }

    /// How it ends, if it answers and that is decided.
    pub fn ending(&self) -> Option<Ending> {
        match &self.kind {
            TurnKind::Answer { ending, .. } => *ending,
            TurnKind::Command { .. } => None,
        }
    }

    /// Decides that it ends as `decided` says, if it answers and its end is not decided yet: the
    /// first decision stands - a cancel or a retry over an answer that comes after it, and the
    /// other way round (issue 667). Whether it decided.
    pub fn end_as(&mut self, decided: Ending) -> bool {
        match &mut self.kind {
            TurnKind::Answer { ending: ending @ None, .. } => {
                *ending = Some(decided);
                true
            }
            TurnKind::Answer { .. } | TurnKind::Command { .. } => false,
        }
    }

    /// The command it carries out, if it is a command turn.
    pub fn command(&self) -> Option<&CommandRequest> {
        match &self.kind {
            TurnKind::Command { command } => Some(command),
            TurnKind::Answer { .. } => None,
        }
    }

    /// The tool step its course stands in, if it does.
    pub fn tool_step(&self) -> Option<&ToolStep> {
        self.course()?.tool_step()
    }

    /// The tool step its course stands in, if it does, to change.
    pub fn tool_step_mut(&mut self) -> Option<&mut ToolStep> {
        self.course_mut()?.tool_step_mut()
    }

    /// The approval requests of the calls of the current step that still
    /// wait for a decision, as the turn asks for them - the same ids every
    /// time, in the name of the agent the turn's context is sent by. The
    /// turn is their record (issue 172): the approver is asked again from
    /// it when the turn resumes, and a client is shown them from it. None
    /// for a turn whose context is sent by no agent.
    pub fn pending_approvals(&self) -> Vec<ApprovalRequest> {
        let ActorId::Agent(agent) = self.work.event_context.sender_id else { return Vec::new() };
        let calls = self.tool_step().map(|step| step.calls.as_slice()).unwrap_or_default();
        calls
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
        let calls = self.tool_step().map(|step| step.calls.as_slice()).unwrap_or_default();
        calls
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

    /// Issue 667: what a call staged is staged after what its turn staged, of each kind.
    #[test]
    fn what_is_appended_is_staged_after_what_was_staged_of_its_kind() {
        let (mut turn, mut call) = (StagedChanges::default(), StagedChanges::default());
        turn.push(&Said(1)).unwrap();
        call.push(&Said(2)).unwrap();
        call.push(&Done("it".to_string())).unwrap();
        turn.append(call);
        assert_eq!(turn.of::<Said>().unwrap(), [Said(1), Said(2)]);
        assert_eq!(turn.of::<Done>().unwrap(), [Done("it".to_string())]);
    }
}
