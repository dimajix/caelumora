//! The tool calls of a turn's current step (issue 83) as its turn reaches them: registering them
//! with the approvals and the answers they wait for, the requests the turn makes of a person for
//! them, and - once every call has its result - the tool message that gives them to the model.
//! How each call goes on to its result is the step's (`ToolStep`, issue 687), which the view hands
//! what the agent words of a call that does not run (`UnrunResults`).
//!
//! The calls are part of the turn's working state, the tool step its course stands in (`ToolStep`),
//! stored with it so that a step resumes after a restart. [`ToolCalls`] is a view on them that
//! `TurnUnderWay::tool_calls` hands out for one use at a time: running a call needs the whole turn,
//! which a longer-lived view would hold. Running is the actor's - it owns the executor.

use crate::tool::unrun_results;
use caelumora_domain::actor::{ActorEvent, ActorId};
use caelumora_domain::approval::{ApprovalDecision, ApprovalId, ApprovalStatus};
use caelumora_domain::course::{LoopStep, ToolStep, TurnEnd, UnrunResults};
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::prompt_catalogue::PromptTexts;
use caelumora_domain::question::{Answers, QuestionError, QuestionId, Response};
use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolCallState};
use caelumora_domain::turn::TurnState;

/// The tool calls of the current step of a turn, of the agent the turn's
/// context is sent by, called `agent_name` now; what the model is told of
/// a call answered without running is worded by `unrun` (issue 57), labelled as the turn is now
/// (issue 168).
pub(crate) struct ToolCalls<'t> {
    turn: &'t mut TurnState,
    agent_name: &'t str,
    unrun: UnrunResults,
}

impl<'t> ToolCalls<'t> {
    pub(crate) fn new(turn: &'t mut TurnState, agent_name: &'t str, prompts: PromptTexts) -> Self {
        // A fixed text of the agents': as the turn (issue 168).
        let unrun = unrun_results(prompts, turn.work.label());
        Self { turn, agent_name, unrun }
    }

    /// Takes the calls of the model's last answer, the message `message` carries them, over as the
    /// turn's tool step, as the actor prepared them - some answered already (issue 118) -, and
    /// returns the requests for those that wait for a person (`requests`). Without calls, the turn
    /// stands where it stood.
    pub(crate) fn register(
        &mut self,
        message: MessageId,
        calls: Vec<ToolCallState>,
    ) -> Vec<ActorEvent> {
        if let Some(course) = self.turn.course_mut().filter(|_| !calls.is_empty()) {
            course.active_mut().step = LoopStep::Tools(ToolStep::new(message, calls));
        }
        self.requests()
    }

    /// The requests of the calls that wait for a person, as the turn makes
    /// them - the same ids every time: `ApprovalRequested` for those that
    /// wait for a decision (`TurnState::pending_approvals`),
    /// `QuestionRequested` for those that wait for answers
    /// (`TurnState::pending_questions`, issue 165).
    pub(crate) fn requests(&self) -> Vec<ActorEvent> {
        self.turn
            .pending_approvals()
            .into_iter()
            .map(|request| ActorEvent::ApprovalRequested { request, to: None })
            .chain(self.turn.pending_questions().into_iter().map(ActorEvent::QuestionRequested))
            .collect()
    }

    /// Records the decision on the approval `id` (`ToolStep::decide`). Returns the requests the
    /// decision leads to - the questions an approved call now asks - or `None` if no call waits
    /// for that approval.
    pub(crate) fn decide(
        &mut self,
        id: ApprovalId,
        decision: ApprovalStatus,
        decided_by: Vec<ApprovalDecision>,
    ) -> Option<Vec<ActorEvent>> {
        let step = self.turn.tool_step_mut()?;
        let asks = step.decide(id, decision, decided_by, &self.unrun)?.question_id();
        Some(
            self.turn
                .pending_questions()
                .into_iter()
                .filter(|request| Some(request.id) == asks)
                .map(ActorEvent::QuestionRequested)
                .collect(),
        )
    }

    /// Records the `responses` of `by`, called `by_name`, to the questions `id`
    /// (`ToolStep::answer`). Returns the event that closes the questions.
    ///
    /// # Errors
    /// As `ToolStep::answer`; `NotOpen` outside a tool step.
    pub(crate) fn answer(
        &mut self,
        id: QuestionId,
        by: ActorId,
        by_name: String,
        responses: Vec<Response>,
    ) -> Result<ActorEvent, QuestionError> {
        let step = self.turn.tool_step_mut().ok_or(QuestionError::NotOpen)?;
        step.answer(id, by, by_name, responses)
    }

    /// Records that `by`, called `by_name`, declined to answer the questions `id`
    /// (`ToolStep::decline`). Returns the event that closes the questions.
    ///
    /// # Errors
    /// As `ToolStep::decline`; `NotOpen` outside a tool step.
    pub(crate) fn decline(
        &mut self,
        id: QuestionId,
        by: ActorId,
        by_name: String,
    ) -> Result<ActorEvent, QuestionError> {
        let step = self.turn.tool_step_mut().ok_or(QuestionError::NotOpen)?;
        step.decline(id, by, by_name, &self.unrun)
    }

    /// Takes `participant`, who left the channel, off the questions of the step
    /// (`ToolStep::left`). Returns the events that withdraw what the calls nobody is left to
    /// answer waited for.
    pub(crate) fn left(&mut self, participant: ActorId) -> Vec<ActorEvent> {
        let Some(step) = self.turn.tool_step_mut() else { return Vec::new() };
        step.left(participant, &self.unrun)
    }

    /// The place of the call `id` among those of the step a user may interrupt alone, and whether
    /// it runs (`ToolStep::interruptible_call`, issue 276).
    pub(crate) fn interruptible(&self, id: &str) -> Option<(usize, bool)> {
        self.turn.tool_step()?.interruptible_call(id)
    }

    /// The calls that may run now, for the actor to run (`ToolStep::to_run`).
    pub(crate) fn to_run(&self) -> Vec<(usize, ToolCall, Option<Answers>)> {
        self.turn.tool_step().map(ToolStep::to_run).unwrap_or_default()
    }

    /// Marks the call at `index` of the step as running since now (`ToolStep::start`).
    pub(crate) fn start(&mut self, index: usize) {
        if let Some(step) = self.turn.tool_step_mut() {
            step.start(index);
        }
    }

    /// Records `result` as what the call at `index` of the step gave (`ToolStep::record`).
    pub(crate) fn record(&mut self, index: usize, result: ToolCallResult) {
        if let Some(step) = self.turn.tool_step_mut() {
            step.record(index, result);
        }
    }

    /// Answers the call at `index` of the step, which a user, `by`, interrupted before it ran, as
    /// not executed (`ToolStep::skip`): the turn goes on.
    pub(crate) fn skip(&mut self, index: usize, by: &str) {
        if let Some(step) = self.turn.tool_step_mut() {
            step.skip(index, by, &self.unrun);
        }
    }

    /// Ends the step as its turn ends (issue 148): answers every call not yet finished as not
    /// executed, because the turn ended so - `end` - (`ToolStep::abandon`), and makes the tool
    /// message as `collect` does, so that no call is left unanswered and the results of those
    /// that ran are kept. Returns the calls it abandoned as they stood before, and the step
    /// collected, if the turn stood in one (`collect`).
    pub(crate) fn abandon(
        &mut self,
        end: TurnEnd<'_>,
        internal: bool,
    ) -> (Vec<ToolCallState>, Option<(Message, ToolStep)>) {
        let abandoned = match self.turn.tool_step_mut() {
            Some(step) => step.abandon(end, &self.unrun),
            None => Vec::new(),
        };
        (abandoned, self.collect(internal))
    }

    /// Once every call has its result, collects the step: takes it out of the turn, whose loop
    /// asks the model next, and makes the tool message that gives the results to the model, for
    /// the turn to say (`TurnUnderWay::close_step`) - `internal` like the step that made the calls.
    /// Returns the message and the step, whose calls tell the course how it goes on and whose
    /// `after_step` follows the message. `None` while a call has no result yet, and outside a
    /// tool step: there is nothing to give.
    pub(crate) fn collect(&mut self, internal: bool) -> Option<(Message, ToolStep)> {
        if !self.turn.tool_step()?.finished() {
            return None;
        }
        let step = self.turn.course_mut()?.active_mut().take_tools()?;
        // What a call asked of the course is the step's, read from its calls
        // (`TurnUnderWay::collected`): the message holds what the model is given, and the record of
        // it.
        let results = step.calls.iter().filter_map(ToolCallState::result);
        let tool_results: Vec<_> =
            results.map(|result| ToolCallResult { steering: None, ..result.clone() }).collect();
        // The model sees the results from here on (issue 168).
        for result in &tool_results {
            self.turn.work.see(&result.classification);
        }
        let message = Message {
            id: MessageId::new(),
            sender_id: self.turn.work.event_context.sender_id,
            sender_name: self.agent_name.to_string(),
            role: MessageRole::Tool,
            tool_results,
            content: None,
            internal,
            turn_id: Some(self.turn.work.turn_id),
            ..Message::new(self.turn.work.label())
        };
        Some((message, step))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::approval::ToolMatcher;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::question::testing::make_questions;
    use caelumora_domain::tool::testing::{make_named_call, make_tool_description};
    use caelumora_domain::tool::ToolResultStatus;
    use caelumora_domain::user::UserId;
    use chrono::Utc;

    fn view(turn: &mut TurnState) -> ToolCalls<'_> {
        ToolCalls::new(turn, "agent", testing::prompts())
    }

    fn a_turn() -> TurnState {
        let mut turn = TurnState::default();
        turn.work.event_context.sender_id = ActorId::Agent(AgentId::default());
        turn
    }

    #[test]
    fn a_steps_calls_are_answered_run_and_given_back_to_the_model_in_one_message() {
        let mut turn = a_turn();
        // It has seen nothing but what is public, below its channel (issue 168).
        turn.work.seen = Some(Classification::PUBLIC);

        // Registering asks for the approvals still to be given.
        let requests = view(&mut turn).register(
            MessageId::new(),
            vec![
                ToolCallState::approved(make_named_call("run")),
                ToolCallState::pending(
                    make_named_call("ask"),
                    false,
                    Some(ToolMatcher::proposed(
                        &make_tool_description("ask"),
                        &make_named_call("ask").arguments,
                    )),
                    None,
                ),
            ],
        );
        let [ActorEvent::ApprovalRequested { request, .. }] = requests.as_slice() else {
            panic!("one approval asked for: {requests:?}")
        };
        assert_eq!(request.tool_call.function_name, "ask");

        // Waiting for one of them, there is no tool message yet.
        let to_run = view(&mut turn).to_run();
        let [(index, run, _)] = to_run.as_slice() else { panic!("one to run: {to_run:?}") };
        let ran = ToolCallResult::of(
            run,
            ToolResultStatus::Ok,
            "ran".to_string(),
            Classification::CHANNEL_DEFAULT,
        );
        view(&mut turn).record(*index, ran);
        assert!(view(&mut turn).collect(false).is_none(), "one call still waits");

        // A denial answers the other without running it, and asks nothing.
        let denied = view(&mut turn).decide(request.id, ApprovalStatus::Denied, Vec::new());
        assert_eq!(denied.map(|e| e.len()), Some(0));
        assert!(
            view(&mut turn).decide(ApprovalId::new(), ApprovalStatus::Denied, Vec::new()).is_none(),
            "no such call"
        );
        let (message, _) = view(&mut turn).collect(false).expect("every call has its result");
        let results: Vec<_> =
            message.tool_results.iter().map(|r| (r.tool_name.as_str(), r.status)).collect();
        assert_eq!(results, [("run", ToolResultStatus::Ok), ("ask", ToolResultStatus::Denied)]);
        assert!(
            message.tool_results[1].content.contains("Do not repeat it"),
            "worded by the agent's texts"
        );
        assert_eq!(
            message.tool_results[1].classification,
            Classification::PUBLIC,
            "labelled as the turn, not as its channel"
        );
        assert_eq!(message.role, MessageRole::Tool);
        assert!(view(&mut turn).collect(false).is_none(), "nothing is left to give");
    }

    /// An approved call that asks questions is asked by the turn, under the id the step gave them,
    /// and asked again as a resumed turn would ask.
    #[test]
    fn an_approved_call_asks_its_questions_as_the_turn_asks_them() {
        let alice = ActorId::User(UserId::new());
        let mut turn = a_turn();
        let requests = view(&mut turn).register(
            MessageId::new(),
            vec![
                ToolCallState::pending(
                    make_named_call("approved"),
                    false,
                    None,
                    Some(make_questions(alice)),
                ),
                ToolCallState::asking(make_named_call("asking"), make_questions(alice)),
            ],
        );
        let [ActorEvent::ApprovalRequested { request: approval, .. }, ActorEvent::QuestionRequested(asked)] =
            requests.as_slice()
        else {
            panic!("an approval first, the questions of the other call: {requests:?}")
        };
        assert_eq!(asked.tool_call.function_name, "asking");

        let approved_by = ApprovalDecision {
            by: alice,
            name: "alice".to_string(),
            by_rule: None,
            at: Utc::now(),
        };
        let after = view(&mut turn)
            .decide(approval.id, ApprovalStatus::Approved, vec![approved_by])
            .expect("the call waited for it");
        let [ActorEvent::QuestionRequested(asked_after)] = after.as_slice() else {
            panic!("its questions: {after:?}")
        };
        assert_eq!(asked_after.tool_call.function_name, "approved");
        assert_ne!(asked_after.id, asked.id, "under an id of their own");
        assert_eq!(
            view(&mut turn).requests().len(),
            2,
            "both ask now, as a resumed turn would ask again"
        );
    }

    /// Issue 668: what a call asked of the course stays with the step's calls, for the course, and
    /// is no part of the tool message, which holds what the model is given and its record.
    #[test]
    fn what_a_call_asks_of_the_course_is_no_part_of_the_tool_message() {
        use caelumora_domain::course::{Landing, Steering};
        let mut turn = a_turn();
        let call = make_named_call("ending");
        let result = ToolCallResult {
            steering: Some(Steering::End { then: Landing::Awake }),
            ..ToolCallResult::of(&call, ToolResultStatus::Ok, String::new(), Default::default())
        };
        view(&mut turn).register(MessageId::new(), vec![ToolCallState::answered(call, result)]);
        let (message, step) = view(&mut turn).collect(false).expect("every call has its result");
        assert!(message.tool_results[0].steering.is_none(), "not in the message");
        assert!(step.calls[0].result().is_some_and(|r| r.steering.is_some()), "the step's");
    }
}
