//! The calls of the turn's tool step (issue 83) as the turn reaches them: taken over as its step,
//! with the requests they make of a person; the step itself, for whoever moves its calls on, with
//! what the turn answers a call that does not run (`UnrunResults`); and - once every call has its
//! result - the step collected: the tool message that gives the results to the model said, and
//! what came to the turn while the calls ran written after it.
//!
//! How each call goes on to its result is the step's (`ToolStep`, issue 687); the calls are part
//! of the turn's working state, stored with it so that a step resumes after a restart. Running a
//! call is the actor's - it owns the executor.

use super::TurnUnderWay;
use crate::telling::Telling;
use crate::tool::unrun_results;
use anyhow::Result;
use caelumora_domain::actor::ActorEvent;
use caelumora_domain::course::{ToolStep, UnrunResults};
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::question::QuestionId;
use caelumora_domain::tool::{ToolCallResult, ToolCallState};

impl TurnUnderWay<'_> {
    /// Takes the calls of the model's last answer, the message `message` carries them, over as the
    /// turn's tool step, as the actor prepared them - some answered already (issue 118) -, and
    /// returns the requests for those that wait for a person (`requests`). Without calls, the turn
    /// stands where it stood.
    ///
    /// # Errors
    /// If the turn carries out a command: it runs no loop (`running_loop`).
    pub(crate) fn register_calls(
        &mut self,
        message: MessageId,
        calls: Vec<ToolCallState>,
    ) -> Result<Vec<ActorEvent>> {
        self.running_loop_mut()?.enter_tools(message, calls);
        Ok(self.requests())
    }

    /// The requests of the calls of its step that wait for a person, as the turn makes them - the
    /// same ids every time: `ApprovalRequested` for those that wait for a decision
    /// (`TurnState::pending_approvals`), `QuestionRequested` for those that wait for answers
    /// (`TurnState::pending_questions`, issue 165).
    pub(crate) fn requests(&self) -> Vec<ActorEvent> {
        let turn = self.current();
        turn.pending_approvals()
            .into_iter()
            .map(|request| ActorEvent::ApprovalRequested { request, to: None })
            .chain(turn.pending_questions().into_iter().map(ActorEvent::QuestionRequested))
            .collect()
    }

    /// The request of the questions `id` a call of its step waits for the answers to, as the turn
    /// asks them (`QuestionRequested`); `None` if no call waits for them.
    pub(crate) fn question_request(&self, id: QuestionId) -> Option<ActorEvent> {
        let mut requests = self.current().pending_questions().into_iter();
        requests.find(|request| request.id == id).map(ActorEvent::QuestionRequested)
    }

    /// The tool step the turn stands in, if it does.
    pub(crate) fn tool_step(&self) -> Option<&ToolStep> {
        self.current().tool_step()
    }

    /// The tool step the turn stands in, if it does, to move its calls on.
    pub(crate) fn tool_step_mut(&mut self) -> Option<&mut ToolStep> {
        self.current_mut().tool_step_mut()
    }

    /// What the turn answers a call of its step with that does not run: worded in the variant
    /// the turn was begun with, labelled as the turn is now (`unrun_results`).
    pub(crate) fn unrun_results(&self) -> UnrunResults {
        unrun_results(self.runtime.prompts(), &self.current().work)
    }

    /// Once every call has its result, collects the step (issue 688): takes it out of the turn,
    /// whose loop asks the model next, says the tool message that gives the results to the model -
    /// internal like the step that made the calls -, and writes after it what came to the turn
    /// while the calls ran (`AgentChannelState::write_after_step`, issues 389, 482). Returns the
    /// step's calls, which tell the course how it goes on (`collected`). `None`, and nothing said,
    /// while a call has no result yet, and outside a tool step: there is nothing to give.
    pub(crate) fn collect_step(&mut self, telling: &mut Telling) -> Option<Vec<ToolCallState>> {
        let internal = self.internal();
        let step = self.current_mut().course_mut()?.running_loop_mut().take_tools()?;
        let (calls, after_step) = step.into_parts();
        // What a call asked of the course is the step's, read from its calls (`collected`): the
        // message holds what the model is given, and the record of it.
        let results = calls.iter().filter_map(ToolCallState::result);
        let tool_results: Vec<_> =
            results.map(|result| ToolCallResult { steering: None, ..result.clone() }).collect();
        let sender_name = self.agent_name.to_string();
        let work = &mut self.current_mut().work;
        // The model sees the results from here on (issue 168).
        for result in &tool_results {
            work.see(&result.classification);
        }
        let message = Message {
            id: MessageId::new(),
            sender_id: work.event_context.sender_id,
            sender_name,
            role: MessageRole::Tool,
            tool_results,
            content: None,
            internal,
            turn_id: Some(work.turn_id),
            ..Message::new(work.label())
        };
        self.say(message, telling);
        let thread = self.thread;
        self.agent_channel_state.write_after_step(thread, after_step);
        Some(calls)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::actor::{ActorId, EventContext};
    use caelumora_domain::agent::{AgentChannelState, AgentId};
    use caelumora_domain::approval::{ApprovalDecision, ApprovalStatus, ToolMatcher};
    use caelumora_domain::channel::{ChannelId, ThreadId};
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::question::testing::make_questions;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::tool::testing::{make_named_call, make_tool_description};
    use caelumora_domain::tool::ToolResultStatus;
    use caelumora_domain::user::UserId;
    use caelumora_domain::work::Work;
    use chrono::Utc;

    /// A turn begun on `state`, of the agent its context is sent by, which has seen nothing but
    /// what is public, below its channel (`Work::new`).
    fn a_turn(state: &mut AgentChannelState) -> TurnUnderWay<'_> {
        let agent = AgentId::default();
        let context =
            EventContext::new(SessionId::new(), ChannelId::new(), ActorId::Agent(agent), "agent");
        let work = Work::new(context, None, Classification::CHANNEL_DEFAULT, Default::default());
        state.begin_turn(ThreadId::default(), work);
        TurnUnderWay::under_way(agent, state)
    }

    /// The message `turn` said last, as its model is given it.
    fn said_last(turn: &TurnUnderWay<'_>) -> Message {
        let messages = turn.agent_channel_state().transcript.messages(ThreadId::default());
        messages.last().cloned().expect("a message said")
    }

    #[tokio::test]
    async fn a_steps_calls_are_answered_run_and_given_back_to_the_model_in_one_message() {
        let mut state = AgentChannelState::default();
        let mut turn = a_turn(&mut state);

        // Registering asks for the approvals still to be given.
        let requests = turn
            .register_calls(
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
            )
            .expect("it answers");
        let [ActorEvent::ApprovalRequested { request, .. }] = requests.as_slice() else {
            panic!("one approval asked for: {requests:?}")
        };
        assert_eq!(request.tool_call.function_name, "ask");

        // Waiting for one of them, there is no tool message yet.
        let to_run = turn.tool_step().map(ToolStep::to_run).unwrap_or_default();
        let [(index, run, _)] = to_run.as_slice() else { panic!("one to run: {to_run:?}") };
        let ran = ToolCallResult::of(
            run,
            ToolResultStatus::Ok,
            "ran".to_string(),
            Classification::CHANNEL_DEFAULT,
        );
        turn.tool_step_mut().expect("in its step").record(*index, ran);
        let mut telling = Telling::default();
        assert!(turn.collect_step(&mut telling).is_none(), "one call still waits");
        assert_eq!(telling.events().count(), 0, "and nothing is said");

        // A denial answers the other without running it, as the turn words and labels it.
        let unrun = turn.unrun_results();
        let step = turn.tool_step_mut().expect("in its step");
        step.decide(request.id, ApprovalStatus::Denied, Vec::new(), &unrun).expect("it waited");
        turn.collect_step(&mut telling).expect("every call has its result");
        let message = said_last(&turn);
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
        let told = telling.events().filter_map(|event| match event {
            ActorEvent::CompleteMessageGenerated(told) => Some(told.id),
            _ => None,
        });
        assert_eq!(told.collect::<Vec<_>>(), [message.id], "said as the turn says a message");
        assert!(turn.collect_step(&mut telling).is_none(), "nothing is left to give");
    }

    /// An approved call that asks questions is asked by the turn, under the id the step gave
    /// them, as a resumed turn asks them again.
    #[tokio::test]
    async fn an_approved_call_asks_its_questions_as_the_turn_asks_them() {
        let alice = ActorId::User(UserId::new());
        let mut state = AgentChannelState::default();
        let mut turn = a_turn(&mut state);
        let requests = turn
            .register_calls(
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
            )
            .expect("it answers");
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
        let unrun = turn.unrun_results();
        let step = turn.tool_step_mut().expect("in its step");
        let decided = step.decide(approval.id, ApprovalStatus::Approved, vec![approved_by], &unrun);
        let asks = decided.and_then(ToolCallState::question_id).expect("it asks now");
        assert_ne!(asks, asked.id, "under an id of their own");
        let Some(ActorEvent::QuestionRequested(asked_after)) = turn.question_request(asks) else {
            panic!("the turn asks them")
        };
        assert_eq!(asked_after.tool_call.function_name, "approved");
        assert_eq!(turn.requests().len(), 2, "both ask now, as a resumed turn would ask again");
        assert!(turn.question_request(QuestionId::new()).is_none(), "no call waits for those");
    }

    /// Issue 668: what a call asked of the course stays with the step's calls, for the course, and
    /// is no part of the tool message, which holds what the model is given and its record.
    #[tokio::test]
    async fn what_a_call_asks_of_the_course_is_no_part_of_the_tool_message() {
        use caelumora_domain::course::{Landing, Steering};
        let mut state = AgentChannelState::default();
        let mut turn = a_turn(&mut state);
        let call = make_named_call("ending");
        let result = ToolCallResult {
            steering: Some(Steering::End { then: Landing::Awake }),
            ..ToolCallResult::of(&call, ToolResultStatus::Ok, String::new(), Default::default())
        };
        turn.register_calls(MessageId::new(), vec![ToolCallState::answered(call, result)])
            .expect("it answers");
        let calls = turn.collect_step(&mut Telling::default()).expect("every call has its result");
        assert!(said_last(&turn).tool_results[0].steering.is_none(), "not in the message");
        assert!(calls[0].result().is_some_and(|r| r.steering.is_some()), "the step's");
    }
}
