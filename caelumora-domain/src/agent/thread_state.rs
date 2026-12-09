//! What an agent keeps of one thread of its channel (`AgentThreadState`, issue 602): its turn
//! there, at the step it stands at, what its model calls there used, and the membership it belongs
//! to (issue 659).

use crate::chain::Position;
use crate::message::TokenUsage;
use crate::tool::{ToolCallResult, ToolCallStatus, ToolResultStatus};
use crate::turn::TurnState;
use serde::{Deserialize, Serialize};
use tracing::warn;

/// What an agent keeps of one thread of its channel (issue 602): its turn there, at the step it
/// stands at, what its model calls there used, and the membership of its participant it belongs to
/// (issue 659). Its branch of the conversation is the head of
/// the thread in its transcript, which holds every thread's (`AgentChannelState::transcript`).
/// Where the agent stands outside a turn is its own as a whole (`AgentChannelState::asleep`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentThreadState {
    /// The turn under way in the thread, `None` between turns (issue 85), at the step it stands at
    /// (`TurnState::standing`). Stored with the rest, so that a turn cut off by a crash is resumed
    /// (issue 75). An external agent does not resume from it: it is resumed from its open tasks
    /// (issue 363).
    pub turn: Option<TurnState>,
    /// What the agent's model calls in the thread used (issue 209), each counted once
    /// (`TokenUsage::counted`): as the message it produced is recorded - said, or replacing older
    /// messages in a compaction -, or by its measures alone, for a further call of a compaction's
    /// strategy (`AgentChannelState::compact`) - rather than summed over the transcript (issue
    /// 376). `None` while no call reported its tokens; an external agent's never do. How full the
    /// context is, is the last call's measure, and after a compaction the new branch as estimated
    /// then (`AgentChannelState::compact`, issue 390): never read anew, however often it is asked
    /// for.
    pub used: Option<TokenUsage>,
    /// The membership of its participant in the thread that this part belongs to (issue 659): the
    /// position of the `ParticipantJoined` that began it, as the agent took that join in. `None`
    /// for a part begun before it took a join of the thread in, or stored before this was kept: it
    /// belongs to no membership the agent knows, and what is under way there is given up as it
    /// starts (`AgentChannelState::stale_threads`).
    pub membership: Option<Position>,
}

impl AgentThreadState {
    /// Makes it fit to run from (issue 75). A turn stored is a turn to resume - the server stopped
    /// or crashed in the middle of it - stored with the step that was to come next (issue 85), and
    /// most steps resume as they are: `Planning` asks the model with the turn so far,
    /// `WaitingForUser` keeps waiting, and a turn whose end is decided is ended, at whatever step
    /// (`TurnState::ending`). A deliberate end never leaves a turn in the store (`stop`, `cancel`,
    /// the stop tool).
    ///
    /// A tool step is the exception: a tool may have run, and running it again would repeat its
    /// effect (issue 20). Every call is stored as running before it starts and with its result as
    /// it ends, so a call still found running ran as the agent was cut off and is answered as
    /// interrupted - it ran, with its start, and may have taken effect -, and every call that was
    /// ready to run as not executed, at whatever step: at `ExecutingTools`, behind a call that
    /// waits for a person at `WaitingForUser` (`ToolCalls::to_run`) - its answers, never stored,
    /// are gone -, or in a turn cancelled, cut off before it ended, which then finds it answered
    /// so rather than as ended by the cancel.
    /// Each is answered with what `told` gives of the turn for how it is answered - what the model
    /// is told of it, in the variant the turn was begun with -, so that the step builds the tool
    /// message once every call has its result and the model decides again. Results stored stay.
    /// Returns how many calls were answered so.
    pub fn prepare_resume(
        &mut self,
        told: impl Fn(&TurnState, ToolResultStatus) -> String,
    ) -> usize {
        // A command turn is carried out between two stores and never stored under way (issue
        // 269); one found is dropped as its request would have been, unanswered - and so is
        // carrying it out (issue 299).
        if self.turn.as_ref().is_some_and(|turn| turn.command().is_some()) {
            warn!("A command turn was stored under way; it is dropped");
            self.turn = None;
        }
        let Some(turn) = self.turn.as_mut() else { return 0 };
        let not_executed = told(turn, ToolResultStatus::NotExecuted);
        let cut_off = told(turn, ToolResultStatus::Interrupted);
        let classification = turn.work.classification.clone();
        let Some(step) = turn.tool_step_mut() else { return 0 };
        let mut left_open = 0;
        for call in &mut step.calls {
            let (status, content) = match call.status {
                ToolCallStatus::Ready { .. } => (ToolResultStatus::NotExecuted, &not_executed),
                ToolCallStatus::Running { .. } => (ToolResultStatus::Interrupted, &cut_off),
                _ => continue,
            };
            let result = ToolCallResult::of(
                &call.tool_call,
                status,
                content.clone(),
                classification.clone(),
            );
            call.finish(result);
            left_open += 1;
        }
        left_open
    }

    /// Whether its turn goes on by itself once the channel runs again (issue 388): one whose end
    /// is decided, to be ended, or one stored at a step it resumes from - not one waiting for a
    /// person, whose answer starts the channel anyway, nor a command turn, which is never resumed.
    pub fn has_work_under_way(&self) -> bool {
        let goes_on = |turn: &TurnState| turn.ending().is_some() || turn.standing().answers();
        self.turn.as_ref().is_some_and(goes_on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::{ActorId, ActorState};
    use crate::approval::{ApprovalDecision, ToolMatcher};
    use crate::confidentiality::Classification;
    use crate::course::testing::in_tools;
    use crate::course::{Course, Ending, Landing, TurnKind};
    use crate::tool::testing::{make_tool_call, make_tool_description};
    use crate::tool::{ToolCall, ToolCallState};
    use crate::turn::CommandRequest;
    use chrono::Utc;

    #[test]
    fn a_resumed_turn_answers_unfinished_tool_calls_as_not_executed_or_interrupted_instead_of_running_them(
    ) {
        let tool_call =
            ToolCall { id: None, arguments: serde_json::json!({}), ..make_tool_call("write_note") };
        let ready = ToolCallState::approved(tool_call.clone());
        let started_at = Utc::now();
        let approval = vec![ApprovalDecision {
            by: ActorId::None,
            name: "Alice".to_string(),
            by_rule: None,
            at: started_at,
        }];
        let running = ToolCallState {
            status: ToolCallStatus::Running { started_at, answers: None },
            approval: approval.clone(),
            ..ToolCallState::approved(tool_call.clone())
        };
        let done = ToolCallState::answered(
            tool_call.clone(),
            ToolCallResult::of(
                &tool_call,
                ToolResultStatus::Ok,
                "done".to_string(),
                Classification::CHANNEL_DEFAULT,
            ),
        );
        let waiting = ToolCallState::pending(
            tool_call.clone(),
            false,
            Some(ToolMatcher::proposed(
                &make_tool_description(&tool_call.function_name),
                &tool_call.arguments,
            )),
            None,
        );
        let in_turn = |kind: TurnKind| AgentThreadState {
            turn: Some(TurnState { kind, ..Default::default() }),
            ..Default::default()
        };
        let in_step =
            || in_tools(vec![ready.clone(), running.clone(), done.clone(), waiting.clone()]);
        let calls = |state: &AgentThreadState| {
            let step = state.turn.as_ref().and_then(TurnState::tool_step);
            step.map(|step| step.calls.clone()).unwrap_or_default()
        };

        let told = |_: &TurnState, status: ToolResultStatus| format!("{status:?}");
        let mut executing = in_turn(in_step());
        assert_eq!(executing.prepare_resume(told), 2, "two approved calls had no result");
        let executing = calls(&executing);
        let [unfinished, cut_off, finished, pending] = executing.as_slice() else {
            panic!("four calls")
        };
        let unfinished = unfinished.result().expect("answered");
        assert_eq!(unfinished.status, ToolResultStatus::NotExecuted, "it never ran");
        assert_eq!(unfinished.content, "NotExecuted", "the model is told what it was given");
        let cut_off = cut_off.result().expect("answered");
        assert_eq!(cut_off.status, ToolResultStatus::Interrupted, "it may have taken effect");
        assert_eq!(cut_off.content, "Interrupted", "the model is told what it was given");
        assert_eq!(cut_off.started_at, Some(started_at), "it ran: told so to a retry (issue 145)");
        assert_eq!(unfinished.started_at, None, "it never ran");
        assert_eq!(cut_off.approval, approval, "who approved it is kept (issue 419)");
        assert_eq!(
            finished.result().map(|r| r.content.as_str()),
            Some("done"),
            "a stored result stays"
        );
        assert!(pending.approval_id().is_some(), "a call nobody approved is still waiting");

        // A turn waiting for a person keeps waiting; a call ready behind the one that waits has
        // lost its answers and never ran.
        let mut waiting_turn = in_turn(in_tools(vec![waiting.clone(), ready.clone()]));
        assert_eq!(waiting_turn.prepare_resume(told), 1, "the call behind the one that waits");
        let [still_waiting, behind] = calls(&waiting_turn).try_into().expect("two calls");
        assert!(still_waiting.approval_id().is_some(), "it still waits");
        assert_eq!(behind.result().map(|r| r.status), Some(ToolResultStatus::NotExecuted));
        let standing = waiting_turn.turn.as_ref().map(TurnState::standing);
        assert_eq!(standing, Some(ActorState::WaitingForUser));

        // At whatever step: one cut off before its cancelled turn ended as well.
        let mut cancelling = in_turn(in_step());
        cancelling.turn.as_mut().unwrap().end_as(Ending::Cancelled);
        assert_eq!(cancelling.prepare_resume(told), 2, "as in the tool step");
        assert_eq!(
            calls(&cancelling)[0].result().map(|r| r.status),
            Some(ToolResultStatus::NotExecuted)
        );
        let ending = cancelling.turn.as_ref().and_then(TurnState::ending);
        assert_eq!(ending, Some(Ending::Cancelled), "to be ended as it resumes");

        // A command turn is never resumed, nor carrying it out.
        let mut command = in_turn(TurnKind::Command { command: a_command() });
        command.prepare_resume(told);
        assert!(command.turn.is_none());
    }

    #[test]
    fn work_under_way_is_what_goes_on_by_itself_when_the_channel_runs_again() {
        let in_turn = |kind: TurnKind| AgentThreadState {
            turn: Some(TurnState { kind, ..TurnState::default() }),
            ..Default::default()
        };
        let ready = || ToolCallState::approved(make_tool_call("run"));
        let asking = || ToolCallState::pending(make_tool_call("ask"), false, None, None);
        let running = || ToolCallState {
            status: ToolCallStatus::Running { started_at: Utc::now(), answers: None },
            ..ready()
        };
        let ending = |ending| TurnKind::Answer { course: Course::default(), ending: Some(ending) };
        for going_on in [
            TurnKind::default(),
            in_tools(vec![ready()]),
            in_tools(vec![running(), asking()]),
            ending(Ending::Done { then: Landing::Awake }),
            ending(Ending::Cancelled),
        ] {
            assert!(in_turn(going_on.clone()).has_work_under_way(), "{going_on:?}");
        }
        assert!(!in_turn(in_tools(vec![asking()])).has_work_under_way(), "it waits for a person");
        let mut cancelled = in_turn(in_tools(vec![asking()]));
        cancelled.turn.as_mut().unwrap().end_as(Ending::Cancelled);
        assert!(cancelled.has_work_under_way(), "cancelled while it waited: it is to be ended");
        assert!(!AgentThreadState::default().has_work_under_way(), "idle");
        let command = in_turn(TurnKind::Command { command: a_command() });
        assert!(!command.has_work_under_way(), "a command turn is dropped");
    }

    fn a_command() -> CommandRequest {
        CommandRequest { command: "mark".to_string(), args: String::new(), issuer: ActorId::None }
    }
}
