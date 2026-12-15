//! How a turn ends: taken over when it completes (`TurnUnderWay::commit`), or
//! given up when it fails or is stopped (`TurnUnderWay::give_up`, issue 145). Either
//! way its messages stay where they were said, followed by its end (issue
//! 258). Both use the turn up, tell what they say (`Telling`), and return what is still needed of
//! it: the context its last events are told in (`Answering`), the tool calls it abandoned, and -
//! taken over - what it staged for system services, which the kernel commits (`StagedCommit`).

use super::TurnUnderWay;
use crate::telling::Telling;
use caelumora_api::actor::Answering;
use caelumora_api::error::describe_chain;
use caelumora_api::runtime::WorkRuntime;
use caelumora_domain::agent::AgentId;
use caelumora_domain::course::TurnEnd;
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::tool::ToolCallState;
use caelumora_domain::turn::TurnState;
use caelumora_domain::turn::{GivenUpReason, StagedChanges};
use std::sync::Arc;
use tracing::warn;

/// What is still needed of a turn once it is taken over (`commit`).
#[derive(Debug)]
pub(crate) struct CommittedTurn {
    /// The messages that are not internal: the turn's answer, for
    /// `TurnFinished`.
    pub(crate) final_messages: Vec<Message>,
    /// What its answer is sent with: the context the turn had (issue 85).
    pub(crate) answering: Answering,
    /// The tool calls that had no result when it ended, answered as not
    /// executed (`TurnUnderWay::abandon_tool_calls`, issue 148): their approval
    /// requests are to be withdrawn.
    pub(crate) abandoned_calls: Vec<ToolCallState>,
    /// What it staged for system services, for the kernel to commit (issue 518).
    pub(crate) staged: StagedCommit,
}

/// What a turn taken over staged for system services - the agent's memory, its notes -, for the
/// kernel to commit in the turn's name, kind by kind, anchored after the last message of the
/// agent's channel it took in (issue 518).
#[derive(Debug)]
pub(crate) struct StagedCommit {
    /// The turn's work as the kernel serves it (`ActorRuntime::work`), in whose name it commits.
    work_runtime: Arc<dyn WorkRuntime>,
    agent: AgentId,
    staged: StagedChanges,
    after: MessageId,
}

impl StagedCommit {
    /// Has the kernel commit what was staged. The turn's answer is out already, so what cannot be
    /// committed costs the turn's changes of that kind, not the turn: it is logged.
    pub(crate) async fn commit(self) {
        let Self { work_runtime, agent, staged, after } = self;
        for kind in staged.kinds() {
            let committed = work_runtime.commit_staged(&staged, kind, after).await;
            if let Err(e) = committed {
                warn!(
                    "Agent {agent}: what its turn staged as '{kind}' is lost: {}",
                    describe_chain(&e)
                );
            }
        }
    }
}

impl TurnUnderWay<'_> {
    /// Takes the completed turn over and ends it (issues 06, 17, 47, 62, 65):
    ///
    /// - its answer is what it said that is not internal, kept with the turn
    ///   as it was said (`TurnState::answer`, issue 417) - not read from the
    ///   transcript, of which a compaction may have summarised a part (issue
    ///   284);
    /// - records its end, `TurnFinished`;
    /// - returns what it staged for system services - the agent's memory - for the kernel to
    ///   commit, kind by kind, in the turn's name (`StagedCommit`, issue 518).
    ///
    /// A step whose calls do not all have their result yet - only a
    /// `cancelled` turn is taken over so - are abandoned first
    /// (`abandon_tool_calls`).
    ///
    /// The turn's working state is gone afterwards, so none of it is stored
    /// with the channel state. What is still needed is returned.
    pub(crate) fn commit(mut self, cancelled: bool, telling: &mut Telling) -> CommittedTurn {
        let abandoned_calls = self.abandon_tool_calls(TurnEnd::Committed { cancelled }, telling);
        let answering = self.answering();
        let work_runtime = Arc::clone(&self.work_runtime);
        let thread = self.thread;
        let turn = self.agent_channel.thread_mut(thread).turn.take().unwrap_or_default();
        let turn_id = turn.work.turn_id;
        // Every part is used up exactly once; what it said is its answer
        // (issue 417), whatever a compaction left of it in the transcript
        // (issue 284).
        let TurnState { staged, answer: final_messages, .. } = turn;
        self.agent_channel.finish_turn(self.thread, turn_id);
        let after = self.agent_channel.state().last_message.unwrap_or_default();
        let agent = self.agent_id;
        let staged = StagedCommit { work_runtime, agent, staged, after };
        CommittedTurn { final_messages, answering, abandoned_calls, staged }
    }

    /// Gives the turn up after it failed or was stopped, for `reason`
    /// (issues 145, 258): what it said stays where it was said - in the
    /// transcript since it said it (issue 260), and in its channel's
    /// history -, followed by its end, `TurnGivenUp`. Nothing it staged is
    /// applied. A step whose calls do not all have their result yet is ended
    /// first (`abandon_tool_calls`).
    ///
    /// What its tools did stays done, and its calls stand in its messages;
    /// the model is told why the turn ended where its end stands, and of a
    /// turn given up as `Lowered` is given only which tools it called
    /// (`ContextResolver`).
    ///
    /// Returns what its last events are sent with, and the calls it
    /// abandoned.
    pub(crate) fn give_up(
        mut self,
        reason: GivenUpReason,
        telling: &mut Telling,
    ) -> (Answering, Vec<ToolCallState>) {
        let abandoned_calls = self.abandon_tool_calls(TurnEnd::GivenUp(&reason), telling);
        let answering = self.answering();
        let thread = self.thread;
        let turn = self.agent_channel.thread_mut(thread).turn.take().unwrap_or_default();
        self.agent_channel.give_up_turn(thread, turn.work.turn_id, reason);
        (answering, abandoned_calls)
    }

    /// Abandons the tool calls of the current step as the turn ends, `end` - why it ends (issue
    /// 148): those without a result are answered as not executed, and the step is collected
    /// (`collect_step`): its tool message said like any other, internal like the step (issue 258),
    /// what came during it written after it. No call of the turn is left unanswered in the
    /// transcript, and the results of those that ran are not lost with the turn's working state.
    /// Returns the calls abandoned.
    fn abandon_tool_calls(
        &mut self,
        end: TurnEnd<'_>,
        telling: &mut Telling,
    ) -> Vec<ToolCallState> {
        let unrun = self.unrun_results();
        let Some(step) = self.tool_step_mut() else { return Vec::new() };
        let abandoned = step.abandon(end, &unrun);
        // The turn ends: what its calls ask of the course is not taken.
        self.collect_step(telling);
        abandoned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_channel::AgentChannel;
    use crate::message::testing::given_up_turns;
    use crate::telling::Telling;
    use crate::turn::testing::message;
    use caelumora_domain::actor::ActorEvent;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::agent::BranchReplacement;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::confidentiality::{Classification, Confidentiality};
    use caelumora_domain::course::ToolStep;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{MessageId, MessageRole};
    use caelumora_domain::tool::testing::{make_tool_call, make_tool_description};
    use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolResultStatus};
    use caelumora_kernel::transport::memory::InMemoryEventSender;
    use chrono::Utc;
    use serde_json::Value;
    use tokio::sync::mpsc;

    /// A turn begun on `agent_channel`, whose model called `tool` with `arguments`;
    /// the call ran if `ran`.
    fn a_turn_that_called<'a>(
        agent_channel: &'a mut AgentChannel,
        tool: &str,
        ran: bool,
    ) -> TurnUnderWay<'a> {
        let mut turn = TurnUnderWay::begun(AgentId::default(), agent_channel);
        let call = ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({ "to": "bob" }),
            ..make_tool_call(tool)
        };
        let mut result = ToolCallResult::of(
            &call,
            ToolResultStatus::Ok,
            "sent".to_string(),
            Classification::CHANNEL_DEFAULT,
        );
        result.started_at = ran.then(Utc::now);
        turn.push_message(Message {
            role: MessageRole::Assistant,
            tool_calls: vec![call],
            content: None,
            ..make_message(MessageId::new())
        });
        turn.push_message(Message {
            role: MessageRole::Tool,
            tool_results: vec![result],
            content: None,
            ..make_message(MessageId::new())
        });
        turn
    }

    fn a_state_with(content: &str) -> AgentChannel {
        let mut agent_channel = AgentChannel::default();
        let message =
            Message { content: Some(content.to_string()), ..make_message(MessageId::new()) };
        agent_channel.state_mut().record.transcript.push(ThreadId::default(), message);
        agent_channel
    }

    #[tokio::test]
    async fn a_turn_given_up_keeps_what_it_said() {
        let mut agent_channel = a_state_with("mail bob");
        let turn = a_turn_that_called(&mut agent_channel, "send_mail", false);
        turn.give_up(GivenUpReason::Left, &mut Telling::default());

        assert!(agent_channel.state().turn(ThreadId::default()).is_none(), "the turn is over");
        assert_eq!(
            agent_channel.state().record.transcript.messages(ThreadId::default()).len(),
            3,
            "what it said is not unsaid (issue 258)"
        );
        assert_eq!(
            agent_channel
                .state()
                .record
                .transcript
                .changes()
                .map_or(0, |changes| changes.entries.len()),
            4,
            "followed by its end, and nothing branches"
        );
        let turns = given_up_turns(agent_channel.state(), ThreadId::default());
        assert_eq!(turns.len(), 1);
        assert_eq!((turns[0].1.clone(), turns[0].2.len()), (GivenUpReason::Left, 2));
    }

    /// What the model of the next turn begun on `agent_channel` is given.
    fn given_next(agent_channel: &mut AgentChannel) -> Vec<Message> {
        let turn = TurnUnderWay::begun(AgentId::default(), agent_channel);
        turn.model_request().expect("resolved").messages
    }

    #[tokio::test]
    async fn the_model_is_told_why_a_turn_was_given_up_and_of_a_lowered_one_only_which_tools_it_called(
    ) {
        let mut agent_channel = a_state_with("mail bob");
        let turn = a_turn_that_called(&mut agent_channel, "send_mail", true);
        turn.give_up(
            GivenUpReason::Failed { message: "boom".to_string() },
            &mut Telling::default(),
        );
        let given = given_next(&mut agent_channel);
        assert_eq!(
            given[1].tool_calls[0].arguments,
            serde_json::json!({ "to": "bob" }),
            "its call in full"
        );
        assert_eq!(given[2].tool_results[0].content, "sent");
        let told = given.last().and_then(|m| m.content.clone()).unwrap_or_default();
        assert!(
            told.contains("because it failed") && !told.contains("boom"),
            "where its end stands, without what its users were told: {told}"
        );

        let mut agent_channel = a_state_with("mail bob");
        let lowered = Classification::general(Confidentiality::Public);
        let turn = a_turn_that_called(&mut agent_channel, "send_mail", true);
        turn.give_up(GivenUpReason::Lowered { channel: lowered.clone() }, &mut Telling::default());
        let given = given_next(&mut agent_channel);
        assert_eq!(
            (given[1].tool_calls[0].function_name.as_str(), &given[1].tool_calls[0].arguments),
            ("send_mail", &Value::Null),
            "only which tool it called"
        );
        assert_eq!(
            given[2].tool_results[0].content,
            ToolResultStatus::Ok.as_content(None),
            "how it ended, nothing of what it returned"
        );
        assert_eq!(given[1].classification, lowered, "as the channel is now");
        let told = given.last().and_then(|m| m.content.clone()).unwrap_or_default();
        assert!(told.contains("withheld"), "{told}");
        assert_eq!(
            agent_channel.state().record.transcript.messages(ThreadId::default())[1].tool_calls[0]
                .arguments,
            serde_json::json!({ "to": "bob" }),
            "the record keeps it all"
        );
    }

    /// A turn begun on `agent_channel`, whose model called `send_mail` and `delete`
    /// in one step: `send_mail` ran, `delete` waits for its approval.
    fn a_turn_with_an_open_step(agent_channel: &mut AgentChannel) -> TurnUnderWay<'_> {
        use caelumora_domain::approval::{Approval, ToolMatcher};
        let mut turn = TurnUnderWay::begun(AgentId::default(), agent_channel);
        let call = |id: &str, name: &str| ToolCall {
            id: Some(id.to_string()),
            arguments: serde_json::json!({ "to": "bob" }),
            ..make_tool_call(name)
        };
        let calls = vec![call("1", "send_mail"), call("2", "delete")];
        turn.push_message(Message {
            role: MessageRole::Assistant,
            tool_calls: calls.clone(),
            content: None,
            ..make_message(MessageId::new())
        });
        let states = vec![
            ToolCallState::approved(calls[0].clone()),
            ToolCallState::pending(
                calls[1].clone(),
                Approval {
                    explicit: false,
                    suggested: Some(ToolMatcher::proposed(
                        &make_tool_description(&calls[1].function_name),
                        &calls[1].arguments,
                    )),
                },
                None,
            ),
        ];
        turn.register_calls(MessageId::new(), states);
        let (id, ran, _) = turn.tool_step().map(ToolStep::to_run).unwrap_or_default().remove(0);
        let mut result = ToolCallResult::of(
            &ran,
            ToolResultStatus::Ok,
            "sent".to_string(),
            Classification::CHANNEL_DEFAULT,
        );
        result.started_at = Some(Utc::now());
        turn.tool_step_mut().expect("in its step").record(id, result);
        turn
    }

    #[tokio::test]
    async fn a_cancelled_turn_is_taken_over_with_every_call_answered() {
        let mut agent_channel = a_state_with("mail bob, then delete");
        let turn = a_turn_with_an_open_step(&mut agent_channel);
        let (tx, mut rx) = mpsc::channel(8);
        let mut told = Telling::default();
        let committed = turn.commit(true, &mut told);
        told.send(&InMemoryEventSender::new(tx)).await.unwrap();

        let messages = agent_channel.state().record.transcript.messages(ThreadId::default());
        let roles: Vec<MessageRole> = messages.iter().map(|m| m.role).collect();
        assert_eq!(
            roles,
            [MessageRole::User, MessageRole::Assistant, MessageRole::Tool],
            "the calls are answered right after they were made"
        );
        let results: Vec<_> =
            messages[2].tool_results.iter().map(|r| (r.tool_name.as_str(), r.status)).collect();
        assert_eq!(
            results,
            [("send_mail", ToolResultStatus::Ok), ("delete", ToolResultStatus::NotExecuted)],
            "what ran is kept"
        );
        assert!(
            messages[2].tool_results[1].content.contains("cancelled"),
            "the model is told why: {}",
            messages[2].tool_results[1].content
        );
        assert!(
            committed.final_messages.iter().any(|m| m.role == MessageRole::Tool),
            "observers learn of it too"
        );
        let said = rx.try_recv().expect("the answers are said as the turn ends (issue 258)");
        let ActorEvent::CompleteMessageGenerated(said) = said.event else {
            panic!("said as a complete message: {said:?}")
        };
        assert_eq!(said.id, messages[2].id, "the message the transcript keeps");
        let abandoned: Vec<_> = committed
            .abandoned_calls
            .iter()
            .map(|c| (c.tool_call.function_name.as_str(), c.approval_id().is_some()))
            .collect();
        assert_eq!(
            abandoned,
            [("delete", true)],
            "only the call without a result, as it stood: waiting for its approval"
        );
    }

    #[tokio::test]
    async fn a_turn_given_up_with_an_open_step_answers_it() {
        let mut agent_channel = a_state_with("mail bob, then delete");
        let turn = a_turn_with_an_open_step(&mut agent_channel);
        turn.give_up(
            GivenUpReason::Failed { message: "boom".to_string() },
            &mut Telling::default(),
        );

        let turns = given_up_turns(agent_channel.state(), ThreadId::default());
        let answered: Vec<_> =
            turns[0].2.last().unwrap().tool_results.iter().map(|r| r.status).collect();
        assert_eq!(
            answered,
            [ToolResultStatus::Ok, ToolResultStatus::NotExecuted],
            "no call is left without a result"
        );
    }

    #[tokio::test]
    async fn a_turn_given_up_before_it_said_anything_leaves_its_end() {
        let mut agent_channel = a_state_with("hello");
        let turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        turn.give_up(GivenUpReason::Left, &mut Telling::default());
        assert_eq!(
            given_up_turns(agent_channel.state(), ThreadId::default()).len(),
            1,
            "one rule for every turn (issue 258)"
        );
        assert!(given_up_turns(agent_channel.state(), ThreadId::default())[0].2.is_empty());
        assert_eq!(agent_channel.state().record.transcript.entries(ThreadId::default()).len(), 2);
    }

    #[tokio::test]
    async fn committing_a_turn_answers_with_its_final_messages_and_clears_its_work() {
        let mut agent_channel = AgentChannel::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);

        let mut internal = message("working on it");
        internal.internal = true;
        let mut final_answer = message("here you go");
        final_answer.internal = false;

        turn.push_message(internal);
        turn.push_message(final_answer.clone());

        let committed = turn.commit(false, &mut Telling::default());
        assert_eq!(committed.final_messages.len(), 1, "internal steps are not part of the answer");
        assert_eq!(committed.final_messages[0].id, final_answer.id);
        assert_eq!(
            agent_channel.state().record.transcript.messages(ThreadId::default()).len(),
            2,
            "but of the transcript"
        );
        assert!(
            agent_channel.state().turn(ThreadId::default()).is_none(),
            "nothing of the turn's work is stored with the state"
        );
    }

    #[tokio::test]
    async fn a_turn_compacted_while_under_way_answers_with_all_it_said_and_nothing_else() {
        let mut agent_channel = AgentChannel::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        let first = message("first");
        let second = message("second");
        turn.push_message(first.clone());
        turn.push_message(second.clone());
        let kept_from = turn.agent_channel().state().record.transcript.digest(ThreadId::default());
        turn.compact(BranchReplacement {
            messages: vec![(message("summary of first"), None)],
            further_calls: Vec::new(),
            keep_from: kept_from,
        })
        .expect("compacted");
        let third = message("third");
        turn.push_message(third.clone());

        let committed = turn.commit(false, &mut Telling::default());
        let answer: Vec<MessageId> = committed.final_messages.iter().map(|m| m.id).collect();
        assert_eq!(
            answer,
            [first.id, second.id, third.id],
            "what it said, the part summarised included, and not the summary (issue 284)"
        );
    }
}
