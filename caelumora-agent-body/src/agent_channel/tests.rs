//! The tests of the rules an agent's part of a channel is kept by (`AgentChannel`, issue 653).

use crate::agent_channel::*;
use crate::testing::catalogue;
use caelumora_domain::actor::{ActorState, EventContext};
use caelumora_domain::agent::testing::{asked_in, requested_operation};
use caelumora_domain::agent::{BatchTaken, Taking};
use caelumora_domain::approval::Approval;
use caelumora_domain::confidentiality::Confidentiality;
use caelumora_domain::context::{
    ContextItem, ContextRef, FrameRef, ModelProfile, PromptRef, ReasoningHistory,
};
use caelumora_domain::course::testing::in_tools;
use caelumora_domain::digest;
use caelumora_domain::digest::prompt;
use caelumora_domain::message::testing::{id, make_message};
use caelumora_domain::message::CallMeasures;
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::store::state::{Part, State};
use caelumora_domain::tool::testing::{make_tool_call, make_tool_description};
use caelumora_domain::tool::{ToolCall, ToolCallState};
use caelumora_domain::tool::{ToolCallResult, ToolResultStatus};
use caelumora_domain::user::UserId;
use caelumora_domain::workspace::{Workspace, WorkspaceId};
use std::slice;
use std::sync::OnceLock;

/// The prompt catalogue with the kernel's texts and the agents', made once for the tests.
fn kernel_catalogue() -> &'static Arc<PromptCatalogue> {
    static CATALOGUE: OnceLock<Arc<PromptCatalogue>> = OnceLock::new();
    CATALOGUE.get_or_init(catalogue)
}

/// Issue 75: the agent goes on with a turn stored under way that goes on by itself - not one
/// that waits for a person -, none while it sleeps.
#[test]
fn it_resumes_in_the_thread_of_a_turn_that_goes_on_unless_it_sleeps() {
    let mut agent_channel = AgentChannel::default();
    let there = ThreadId::new();
    let work =
        || Work::new(EventContext::default(), None, Classification::PUBLIC, Default::default());
    agent_channel.begin_turn(there, work());
    let waits = ToolCallState::pending(make_tool_call("ask"), Approval::default(), None);
    agent_channel.turn_mut(there).unwrap().course = in_tools(vec![waits]);
    assert_eq!(agent_channel.resumes_in(), None, "a turn that waits for a person waits");
    let line = ThreadId::default();
    agent_channel.begin_turn(line, work());
    assert_eq!(agent_channel.resumes_in(), Some(line), "one that goes on goes on");
    agent_channel.sleep();
    assert_eq!(agent_channel.resumes_in(), None, "asleep, it takes no turn up");
}

/// Issue 659: a part belongs to the membership the join it took in began; one of another, or
/// of none it knows, is stale, with the membership there now - none where it takes part no
/// longer.
#[test]
fn a_part_of_another_membership_is_stale() {
    let (same, again) = (ThreadId::new(), ThreadId::new());
    let (gone, unknown) = (ThreadId::new(), ThreadId::new());
    let mut agent_channel = AgentChannel::default();
    for (thread, joined) in [(same, 1), (again, 2), (gone, 3)] {
        agent_channel.join_thread(thread, None, Some(Position::new(joined)));
    }
    agent_channel.thread_mut(unknown);
    let now = BTreeMap::from([
        (same, Position::new(1)),
        (again, Position::new(5)),
        (unknown, Position::new(6)),
    ]);
    let mut stale = agent_channel.stale_threads(&now);
    stale.sort();
    let mut expected =
        vec![(again, Some(Position::new(5))), (gone, None), (unknown, Some(Position::new(6)))];
    expected.sort();
    assert_eq!(stale, expected, "all but the part of the same membership");
}

/// The turn under way in the thread the tests run in, `ThreadId::default()`, to change it.
fn turn_slot(agent_channel: &mut AgentChannel) -> &mut Option<TurnState> {
    &mut agent_channel.thread_mut(ThreadId::default()).turn
}

/// The tool step of the turn under way in `ThreadId::default()`, to change it.
fn step_slot(agent_channel: &mut AgentChannel) -> &mut ToolStep {
    turn_slot(agent_channel).as_mut().and_then(TurnState::tool_step_mut).expect("in a tool step")
}

/// Records `results`, by their places, in the tool step of the turn under way in
/// `ThreadId::default()`, and takes the step out as its agent collects it once every call has
/// its result, the loop asking the model next: what was put aside during it, to be written
/// after its tool message (`write_after_step`).
fn take_step(agent_channel: &mut AgentChannel, results: &[ToolCallResult]) -> Vec<AfterStep> {
    for (index, result) in results.iter().enumerate() {
        step_slot(agent_channel).record(index, result.clone());
    }
    let course = turn_slot(agent_channel).as_mut().map(|turn| &mut turn.course).expect("a turn");
    let step = course.take_tools().expect("every call has its result");
    let (_, after_step) = step.into_parts();
    after_step
}

/// Leaves `agent_channel` as a store does once it put it: what it keeps apart from its document
/// marked stored, and what its turns under way do not name let go
/// (`AgentChannelState::keep_window`).
fn stored(agent_channel: &mut AgentChannel) {
    agent_channel.reload_with(|state| {
        for part in state.parts() {
            match part {
                Part::Chain { mut chain, .. } => chain.mark_stored(),
                Part::Kept { kept, .. } => kept.mark_stored(),
            }
        }
        state.keep_window();
    });
}

/// A state whose part of `thread` holds `turn`.
fn in_thread(thread: ThreadId, turn: Option<TurnState>) -> AgentChannel {
    let part = AgentThreadState { turn, ..Default::default() };
    AgentChannel::new(AgentChannelState {
        threads: BTreeMap::from([(thread, part)]),
        ..AgentChannelState::default()
    })
}

/// Issue 602: a change of a message reaches every branch that holds it - at once, but on the
/// branch of a turn whose step's calls wait for their results only after the step.
#[test]
fn a_change_of_a_message_waits_on_a_branch_for_its_turns_step() {
    let (line, there) = (ThreadId::default(), ThreadId::new());
    let mut agent_channel = AgentChannel::default();
    let heard = Message { content: Some("heard".to_string()), ..make_message(id(1)) };
    agent_channel.record_heard(line, vec![heard.clone()]);
    agent_channel.join_thread(there, None, None);
    agent_channel.record_heard(there, vec![heard]);
    let call = ToolCallState::approved(make_tool_call("write_note"));
    let turn = TurnState { course: in_tools(vec![call]), ..TurnState::default() };
    agent_channel.thread_mut(there).turn = Some(turn);

    let revoked = TranscriptEntry::Revoked { message: id(1), at: Utc::now() };
    assert!(agent_channel.record_change(revoked));
    assert!(
        agent_channel.state().record.transcript.messages(line).is_empty(),
        "taken back on the line at once"
    );
    assert_eq!(
        agent_channel.state().record.transcript.messages(there).len(),
        1,
        "not yet where the turn waits"
    );
    let put_aside = agent_channel
        .state()
        .turn(there)
        .and_then(TurnState::tool_step)
        .map(|s| s.after_step().len());
    assert_eq!(put_aside, Some(1), "but after its step");
}

#[test]
fn every_thread_is_made_fit_to_run_from() {
    let executing = || {
        let call = ToolCallState::approved(make_tool_call("write_note"));
        let turn = TurnState { course: in_tools(vec![call]), ..TurnState::default() };
        AgentThreadState { turn: Some(turn), ..Default::default() }
    };
    let (one, other) = (ThreadId::default(), ThreadId::new());
    let mut state = AgentChannelState::default();
    state.threads.insert(one, executing());
    state.threads.insert(other, executing());
    let mut agent_channel = AgentChannel::new(state);
    // Each told as its own turn says, in the variant it was begun with.
    let told = |turn: &TurnState| format!("not executed in turn {}", turn.work.turn_id);
    let unrun = |turn: &TurnState| {
        let text = told(turn);
        UnrunResults::new(Default::default(), move |_| text.clone())
    };
    assert_eq!(agent_channel.prepare_resume(unrun), 2, "a call answered in each thread");
    for thread in [one, other] {
        let turn = agent_channel.state().turn(thread).expect("a turn");
        let calls = &turn.tool_step().expect("in its tool step").calls();
        let answered = calls[0].result().expect("answered");
        assert_eq!(answered.content, told(turn), "as its own turn says");
    }
}

/// Holds in `state` a request to respond in `thread`, as a person's request of an operation
/// that ended its batch leaves it (issue 645).
fn hold_asked_in(agent_channel: &mut AgentChannel, thread: ThreadId) {
    let command = Some(requested_operation(EventContext::default(), ActorId::None));
    let taken = BatchTaken { asked: asked_in(thread), command };
    let taking = agent_channel.take_asked(taken, &BTreeSet::new());
    assert!(matches!(taking, Taking::Command(_)), "the request handed out at once");
}

/// Issue 602: a thread the agent is taken into begins forked as its branch of the thread it
/// hangs at stood at its message, or empty without a branch there, and one it holds already is
/// not forked again; a thread it is let go from goes, its part and its branch, and what it was
/// asked there and is yet to answer (issue 645).
#[test]
fn it_joins_and_leaves_threads() {
    let line = ThreadId::default();
    let (side, fresh, left) = (ThreadId::new(), ThreadId::new(), ThreadId::new());
    let mut agent_channel = in_thread(left, None);
    agent_channel.record_heard(line, vec![make_message(id(1))]);
    agent_channel.record_heard(left, vec![make_message(id(2))]);
    hold_asked_in(&mut agent_channel, left);
    hold_asked_in(&mut agent_channel, line);
    let at_the_line = Some(ThreadOrigin { thread: line, message: id(1) });
    agent_channel.join_thread(side, at_the_line, None);
    agent_channel.join_thread(fresh, None, None);
    assert_eq!(
        agent_channel.state().record.transcript.digest(side),
        agent_channel.state().record.transcript.digest(line),
        "forked"
    );
    assert_eq!(agent_channel.state().record.transcript.digest(fresh), None, "begun empty");
    agent_channel.leave_thread(left);
    assert!(agent_channel.state().thread(left).is_none(), "its part of the thread it left gone");
    assert_eq!(agent_channel.state().record.transcript.digest(left), None, "and its branch");
    assert_eq!(agent_channel.threads_held(), BTreeSet::from([line, side]), "what it holds");
    let Taking::Whole(asked) = agent_channel.take_asked(BatchTaken::default(), &BTreeSet::new())
    else {
        panic!("nothing ended it");
    };
    assert_eq!(asked.thread(), Some(line), "what it was asked there gone, not elsewhere");
    assert!(agent_channel.state().batch.is_empty());

    agent_channel.record_heard(side, vec![make_message(id(3))]);
    let before = agent_channel.state().record.transcript.digest(side);
    agent_channel.join_thread(side, at_the_line, None);
    assert_eq!(
        agent_channel.state().record.transcript.digest(side),
        before,
        "a thread it holds is not forked again"
    );
}

#[test]
fn a_turn_under_way_is_stored_with_the_state_and_none_between_turns() {
    let idle = AgentChannel::default();
    let json = serde_json::to_string(idle.state()).unwrap();
    let decoded = AgentChannel::new(serde_json::from_str(&json).unwrap());
    assert!(decoded.state().threads.is_empty(), "no turn, nor any part of a thread");

    let thread = ThreadId::default();
    let asking = ToolCallState::pending(make_tool_call("ask"), Approval::default(), None);
    let turn = TurnState { course: in_tools(vec![asking]), ..TurnState::default() };
    let mut waiting = in_thread(thread, Some(turn));
    waiting.said(thread, Message::new(Classification::CHANNEL_DEFAULT));
    let json = serde_json::to_string(waiting.state()).unwrap();
    let mut decoded = AgentChannel::new(serde_json::from_str(&json).unwrap());
    assert!(
        decoded.state().record.transcript.digest(thread).is_none(),
        "the transcript is a store's to keep apart (issue 380)"
    );
    let transcript = waiting.state().record.transcript.clone();
    decoded.reload_with(|state| state.record.transcript = transcript);
    assert_eq!(
        decoded.state().turn(thread).map(TurnState::standing),
        Some(ActorState::WaitingForUser),
        "where it stood"
    );
    let turn_id = decoded
        .state()
        .turn(ThreadId::default())
        .map(|t| t.work.turn_id)
        .expect("the turn is resumed from what was stored");
    assert_eq!(
        decoded.state().record.transcript.messages(thread).len(),
        1,
        "with what it said, in the transcript (issue 260)"
    );
    assert_eq!(
        decoded.state().turn(ThreadId::default()).map(|t| t.work.context.transcript),
        Some(decoded.state().record.transcript.digest(thread)),
        "its context names the transcript's head"
    );
    let context = decoded
        .state()
        .turn(ThreadId::default())
        .map(|t| t.work.context.clone())
        .unwrap_or_default();
    assert!(
        ContextResolver::of(&decoded.state().record, thread, kernel_catalogue())
            .resolve(&context, turn_id, ActorId::default())
            .unwrap()
            .is_some(),
        "so a resumed turn's next call resolves"
    );
    assert_eq!(
        decoded.state().turn(ThreadId::default()).map(|t| t.work.turn_id),
        waiting.state().turn(ThreadId::default()).map(|t| t.work.turn_id),
        "as the same turn"
    );
}

fn said(content: &str, classification: Classification) -> Message {
    Message { content: Some(content.to_string()), classification, ..make_message(MessageId::new()) }
}

/// What is given to the agent - a part, something given to read, a summary -, saying
/// `content`: a system message, as the agent stores every gift.
fn given(content: &str, classification: Classification) -> Message {
    Message { role: MessageRole::System, ..said(content, classification) }
}

fn a_state_that_heard(content: &str, classification: Classification) -> AgentChannel {
    let mut agent_channel = AgentChannel::default();
    let message = said(content, classification);
    agent_channel.record_heard(ThreadId::default(), vec![message]);
    agent_channel
}

/// Begins a turn offering `tools` as one set, or none.
fn begin(agent_channel: &mut AgentChannel, tools: Vec<OperationDescription>) {
    let sets = if tools.is_empty() {
        Vec::new()
    } else {
        vec![ToolSet::new("tools", "some tools", tools)]
    };
    agent_channel.begin_turn(
        ThreadId::default(),
        Work::new(
            EventContext::default(),
            None,
            Classification::CHANNEL_DEFAULT,
            Default::default(),
        ),
    );
    agent_channel.offer_tools(ThreadId::default(), sets);
}

/// That the agent read `source`, classified `classification` - a skill it loaded, say.
fn knowledge(source: KnowledgeSource, classification: Option<Classification>) -> KnowledgeRef {
    KnowledgeRef {
        channel: Default::default(),
        session: Default::default(),
        source,
        classification,
        private: false,
    }
}

/// A workspace the agent read, unclassified: knowledge where no more of it matters.
fn a_workspace_read() -> KnowledgeRef {
    knowledge(KnowledgeSource::entity::<Workspace>(WorkspaceId::new(), None), None)
}

/// Lets the turn under way of `state` call the tools `names` in one step, approved and running,
/// so that what is given or noted meanwhile is put aside (`ToolStep::after_step`): the calls,
/// for their results.
fn a_step_calling(agent_channel: &mut AgentChannel, names: &[&str]) -> Vec<ToolCall> {
    let calls: Vec<ToolCall> = names
        .iter()
        .enumerate()
        .map(|(at, name)| ToolCall {
            id: Some((at + 1).to_string()),
            arguments: serde_json::json!({}),
            ..make_tool_call(name)
        })
        .collect();
    agent_channel.said(
        ThreadId::default(),
        Message {
            role: MessageRole::Assistant,
            tool_calls: calls.clone(),
            ..said("", Classification::PUBLIC)
        },
    );
    let approved = calls.iter().cloned().map(ToolCallState::approved).collect();
    turn_slot(agent_channel).as_mut().unwrap().course = in_tools(approved);
    calls
}

#[test]
fn a_turn_begun_has_seen_the_transcript_and_offers_its_tools_kept_once() {
    let internal = Classification::general(Confidentiality::Internal);
    let mut agent_channel = a_state_that_heard("hello", internal.clone());
    let tool = OperationDescription {
        instructions: Some("calculates".to_string()),
        ..make_tool_description("calc")
    };
    begin(&mut agent_channel, vec![tool.clone()]);
    begin(&mut agent_channel, vec![tool]);
    let turn = agent_channel.state().turn(ThreadId::default()).expect("a turn was begun");
    assert_eq!(turn.work.label(), internal, "it has seen the transcript");
    assert_eq!(
        turn.work.context.transcript,
        agent_channel.state().record.transcript.digest(ThreadId::default()),
        "it continues the transcript"
    );
    assert!(
        turn.work.context.frame.tools.is_some()
            && agent_channel.state().record.offered_tools().len() == 1,
        "the set offered is kept once"
    );
    let offered = turn.work.context.frame.tools;
    agent_channel
        .offer_tools(ThreadId::default(), vec![ToolSet::new("more", "more tools", Vec::new())]);
    assert_eq!(
        agent_channel.state().turn(ThreadId::default()).and_then(|t| t.work.context.frame.tools),
        offered,
        "a turn offered tools keeps them"
    );

    begin(&mut agent_channel, Vec::new());
    assert!(
        agent_channel.state().turn(ThreadId::default()).is_some_and(|t| t
            .work
            .context
            .frame
            .tools
            .is_none()),
        "no tools, no set"
    );
}

#[test]
fn a_turn_says_into_the_transcript_and_its_answer_and_ends_finished() {
    let mut agent_channel = a_state_that_heard("add 1 and 2", Classification::CHANNEL_DEFAULT);
    begin(&mut agent_channel, Vec::new());
    let turn_id =
        agent_channel.state().turn(ThreadId::default()).expect("a turn was begun").work.turn_id;
    let step = agent_channel.said(
        ThreadId::default(),
        Message {
            internal: true,
            role: MessageRole::Assistant,
            ..said("thinking", Classification::CHANNEL_DEFAULT)
        },
    );
    let produced_from =
        agent_channel.state().turn(ThreadId::default()).unwrap().work.context.clone();
    let answer =
        Message { role: MessageRole::Assistant, ..said("3", Classification::CHANNEL_DEFAULT) };
    assert!(answer.turn_id.is_none(), "built without it");
    let sent = agent_channel.said(ThreadId::default(), answer.clone());
    assert_eq!(
        produced_from.transcript,
        agent_channel
            .state()
            .record
            .transcript
            .entries(ThreadId::default())
            .nth(1)
            .map(|n| n.digest),
        "said after the step, from the transcript with it"
    );
    assert_eq!(
        agent_channel.state().turn(ThreadId::default()).unwrap().work.context.transcript,
        agent_channel.state().record.transcript.digest(ThreadId::default()),
        "the context moved on to the head"
    );
    assert_eq!(
        (sent.turn_id, agent_channel.state().context_of(&sent)),
        (Some(turn_id), Some(produced_from)),
        "sent as the turn's, with what it was produced from (issue 417)"
    );
    assert!(step.produced_from().is_some(), "a step too");
    assert_eq!(
        agent_channel.state().record.frames().len(),
        1,
        "the frame they share kept once (issue 426)"
    );
    assert!(
        agent_channel
            .state()
            .record
            .transcript
            .messages(ThreadId::default())
            .iter()
            .all(|m| m.produced_from().is_none()),
        "kept without it: the transcript is what the model is given"
    );
    assert_eq!(
        agent_channel
            .state()
            .turn(ThreadId::default())
            .unwrap()
            .answer
            .iter()
            .map(|m| m.content.clone().unwrap_or_default())
            .collect::<Vec<_>>(),
        ["3"],
        "its answer, without the step"
    );
    agent_channel.finish_turn(ThreadId::default());
    assert_eq!(
        agent_channel.state().record.transcript.entries(ThreadId::default()).count(),
        4,
        "the turn's messages, followed by its end"
    );
    assert!(matches!(
        agent_channel.state().record.transcript.last(ThreadId::default()).map(|n| &n.entry),
        Some(TranscriptEntry::TurnFinished { turn_id: t, .. }) if *t == turn_id
    ));
    let turns: Vec<_> = agent_channel
        .state()
        .record
        .transcript
        .messages(ThreadId::default())
        .iter()
        .map(|m| m.turn_id)
        .collect();
    assert_eq!(
        turns,
        [None, Some(turn_id), Some(turn_id)],
        "what the turn keeps is the turn's, what was heard no turn's"
    );
    assert_eq!(agent_channel.state().last_message, Some(answer.id), "where its changes were made");
}

/// Issue 537: the parts of prompt components stand in the transcript as given where they
/// changed, and what no longer holds is taken back.
#[test]
fn a_part_is_given_where_it_changed_and_taken_back_where_it_no_longer_holds() {
    let part = |text: &str| given(text, Classification::PUBLIC);
    let standing = |agent_channel: &AgentChannel| -> Vec<(String, String)> {
        parts_as_given(agent_channel.state().record.transcript.entries(ThreadId::default()))
            .into_iter()
            .filter_map(|(node, message)| {
                Some((node.entry.part_of()?.to_string(), message.content.unwrap_or_default()))
            })
            .collect()
    };
    let mut agent_channel = a_state_that_heard("hello", Classification::PUBLIC);
    begin(&mut agent_channel, Vec::new());
    let turn_id = agent_channel.state().turn(ThreadId::default()).unwrap().work.turn_id;
    agent_channel.give_parts(
        ThreadId::default(),
        vec![
            ("roster".to_string(), part("[Roster]\nalice")),
            ("language".to_string(), part("[Language]\nde")),
        ],
    );
    let pair = |component: &str, text: &str| (component.to_string(), text.to_string());
    assert_eq!(
        standing(&agent_channel),
        [pair("roster", "[Roster]\nalice"), pair("language", "[Language]\nde")],
        "given after what was heard"
    );
    assert_eq!(
        agent_channel
            .state()
            .record
            .transcript
            .messages(ThreadId::default())
            .last()
            .map(|m| m.turn_id),
        Some(Some(turn_id)),
        "the turn's"
    );
    assert_eq!(agent_channel.take_told().len(), 2, "each told the channel as given");
    agent_channel.finish_turn(ThreadId::default());

    let before = agent_channel.state().record.transcript.end();
    agent_channel.record_heard(ThreadId::default(), vec![said("again", Classification::PUBLIC)]);
    begin(&mut agent_channel, Vec::new());
    agent_channel.give_parts(
        ThreadId::default(),
        vec![
            ("roster".to_string(), part("[Roster]\nalice")),
            ("language".to_string(), part("[Language]\nde")),
        ],
    );
    assert_eq!(
        agent_channel.state().record.transcript.end(),
        before.after(1),
        "nothing given again unchanged"
    );

    let stood: Vec<MessageId> =
        parts_as_given(agent_channel.state().record.transcript.entries(ThreadId::default()))
            .into_iter()
            .map(|(_, m)| m.id)
            .collect();
    agent_channel.give_parts(
        ThreadId::default(),
        vec![("roster".to_string(), part("[Roster]\nalice, bob"))],
    );
    assert_eq!(
        standing(&agent_channel),
        [pair("roster", "[Roster]\nalice, bob")],
        "what changed given anew, what holds nothing any more taken back"
    );
    let told = agent_channel.take_told();
    assert!(
        told.iter().all(|(thread, _)| *thread == ThreadId::default()),
        "in the thread of the branch given (issue 602)"
    );
    let withdrawn: Vec<MessageId> = told
        .into_iter()
        .filter_map(|told| match told {
            (_, ActorEvent::MessageWithdrawn { message, .. }) => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(withdrawn, stood, "each taken back told the channel as withdrawn");
    let given: Vec<_> = agent_channel
        .state()
        .record
        .transcript
        .messages(ThreadId::default())
        .iter()
        .filter_map(|m| m.content.clone())
        .collect();
    assert_eq!(
        given,
        ["hello", "again", "[Roster]\nalice, bob"],
        "the model is not given what no longer holds"
    );
}

/// Issue 537: a part given in a turn given up as `Lowered` is hidden from the model as that
/// turn's messages are, so it does not stand: the next turn gives it again.
#[test]
fn a_part_of_a_turn_given_up_as_lowered_is_given_again() {
    let rules = || ("rules".to_string(), given("[Rules]\nBe brief.", Classification::PUBLIC));
    let mut agent_channel = a_state_that_heard("hello", Classification::PUBLIC);
    begin(&mut agent_channel, Vec::new());
    agent_channel.give_parts(ThreadId::default(), vec![rules()]);
    agent_channel.give_up_turn(
        ThreadId::default(),
        GivenUpReason::Lowered { channel: Classification::PUBLIC },
    );

    begin(&mut agent_channel, Vec::new());
    agent_channel.give_parts(ThreadId::default(), vec![rules()]);
    let given: Vec<_> =
        parts_as_given(agent_channel.state().record.transcript.entries(ThreadId::default()))
            .into_iter()
            .map(|(_, message)| message.turn_id)
            .collect();
    assert_eq!(
        given,
        [Some(agent_channel.state().turn(ThreadId::default()).unwrap().work.turn_id)],
        "given again, in the turn after"
    );
}

/// Issue 541: knowledge given in a turn given up as `Lowered` is hidden from the model as that
/// turn's messages are, so it does not stand: the next turn gives it again.
#[test]
fn knowledge_given_in_a_turn_given_up_as_lowered_is_given_again() {
    let mut agent_channel = a_state_that_heard("hello", Classification::PUBLIC);
    begin(&mut agent_channel, Vec::new());
    let skill = a_workspace_read();
    let text = || given("Collect.", Classification::PUBLIC);
    assert!(agent_channel.given(ThreadId::default(), text(), Some(skill.clone())));
    agent_channel.give_up_turn(
        ThreadId::default(),
        GivenUpReason::Lowered { channel: Classification::PUBLIC },
    );

    begin(&mut agent_channel, Vec::new());
    assert!(
        agent_channel.given(ThreadId::default(), text(), Some(skill)),
        "given again, in the turn after"
    );
}

#[test]
fn a_message_given_in_a_turn_is_read_not_said() {
    let mut agent_channel = a_state_that_heard("hello", Classification::PUBLIC);
    begin(&mut agent_channel, Vec::new());
    let turn_id = agent_channel.state().turn(ThreadId::default()).unwrap().work.turn_id;
    let skill = given("Collect, group, write.", Classification::PUBLIC);
    let source = KnowledgeSource::entity::<Workspace>(
        WorkspaceId::new(),
        Some(digest::prompt("Collect, group, write.")),
    );
    let knowledge = knowledge(source.clone(), Some(Classification::CHANNEL_DEFAULT));

    agent_channel.given(ThreadId::default(), skill.clone(), Some(knowledge.clone()));
    assert_eq!(
        agent_channel
            .state()
            .record
            .transcript
            .messages(ThreadId::default())
            .last()
            .map(|m| (m.id, m.turn_id)),
        Some((skill.id, Some(turn_id))),
        "into the transcript, the turn's"
    );
    assert!(
        agent_channel
            .state()
            .record
            .transcript
            .last(ThreadId::default())
            .and_then(|n| n.entry.knowledge())
            == Some(&source),
        "as what it was given (issue 16)"
    );
    let work = &agent_channel.state().turn(ThreadId::default()).unwrap().work;
    assert_eq!(work.context.frame.knowledge, [knowledge], "the knowledge recorded with the turn");
    assert_eq!(work.label(), Classification::CHANNEL_DEFAULT, "which has seen it");
    assert_eq!(
        agent_channel.state().turn(ThreadId::default()).unwrap().work.context.transcript,
        agent_channel.state().record.transcript.digest(ThreadId::default()),
        "what the turn says next is produced from it"
    );
    assert!(
        matches!(
            agent_channel.take_told().as_slice(),
            [(thread, ActorEvent::MessageGiven { message })]
                if *thread == ThreadId::default()
                    && message.id == skill.id
                    && message.produced_from().is_none()
        ),
        "its channel is to be told, as what it was given (issue 417), in its thread (issue 602)"
    );
    assert!(agent_channel.take_told().is_empty(), "once");
}

#[test]
fn what_is_given_while_the_calls_of_a_step_run_follows_their_results() {
    let mut agent_channel = a_state_that_heard("hello", Classification::PUBLIC);
    begin(&mut agent_channel, Vec::new());
    let calls = a_step_calling(&mut agent_channel, &["load_skill"]);
    let skill = given("Collect, group, write.", Classification::PUBLIC);
    let summary = given("what was given without being knowledge", Classification::PUBLIC);
    let brief = said("a brief delegated meanwhile", Classification::PUBLIC);

    agent_channel.given(ThreadId::default(), skill.clone(), Some(a_workspace_read()));
    agent_channel.given(ThreadId::default(), summary.clone(), None);
    agent_channel.given_brief(ThreadId::default(), brief.clone());
    assert_eq!(
        agent_channel.state().record.transcript.messages(ThreadId::default()).len(),
        2,
        "nothing between the calls and their results"
    );
    assert!(agent_channel.to_tell.is_empty(), "nor told yet");

    let result = ToolCallResult::of(
        &calls[0],
        ToolResultStatus::Ok,
        "loaded".to_string(),
        Classification::PUBLIC,
    );
    let after_step = take_step(&mut agent_channel, slice::from_ref(&result));
    let results = Message {
        role: MessageRole::Tool,
        tool_results: vec![result],
        ..said("", Classification::PUBLIC)
    };
    agent_channel.said(ThreadId::default(), results.clone());
    agent_channel.write_after_step(ThreadId::default(), after_step);
    let order: Vec<_> = agent_channel
        .state()
        .record
        .transcript
        .messages(ThreadId::default())
        .iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(
        order[2..],
        [results.id, skill.id, summary.id, brief.id],
        "after the results, in the order given"
    );
    let sources: Vec<_> = agent_channel
        .state()
        .record
        .transcript
        .entries(ThreadId::default())
        .skip(3)
        .map(|n| match &n.entry {
            TranscriptEntry::Given { source: Some(GivenSource::Knowledge(_)), .. } => "known",
            TranscriptEntry::Given { source: Some(GivenSource::Brief), .. } => "brief",
            TranscriptEntry::Given { source: None, .. } => "text",
            _ => "other",
        })
        .collect();
    assert_eq!(sources, ["known", "text", "brief"], "each as it was given");
    assert!(agent_channel.state().turn(ThreadId::default()).unwrap().tool_step().is_none());
    assert_eq!(
        agent_channel.state().turn(ThreadId::default()).unwrap().work.context.transcript,
        agent_channel.state().record.transcript.digest(ThreadId::default()),
        "what the turn says next is produced from it"
    );
    let told: Vec<_> = agent_channel
        .take_told()
        .into_iter()
        .filter_map(|told| match told {
            (_, ActorEvent::MessageGiven { message }) => Some(message.id),
            _ => None,
        })
        .collect();
    assert_eq!(told, [skill.id, summary.id, brief.id], "and its channel is to be told so");
}

/// Issue 541: knowledge that stands given - with the same text and classification - is not
/// given again, though recorded with the turn that would give it; changed, classified
/// otherwise or taken back, it is given. What is no knowledge is always given.
#[test]
fn knowledge_that_stands_given_is_not_given_again() {
    let mut agent_channel = a_state_that_heard("hello", Classification::PUBLIC);
    begin(&mut agent_channel, Vec::new());
    let skill = a_workspace_read();
    let public = |content| given(content, Classification::PUBLIC);
    let first = public("Collect.");
    assert!(agent_channel.given(ThreadId::default(), first.clone(), Some(skill.clone())), "given");
    agent_channel.finish_turn(ThreadId::default());
    begin(&mut agent_channel, Vec::new());
    agent_channel.take_told();

    assert!(
        !agent_channel.given(ThreadId::default(), public("Collect."), Some(skill.clone())),
        "not given again"
    );
    assert_eq!(
        agent_channel.state().record.transcript.messages(ThreadId::default()).len(),
        2,
        "it stands once"
    );
    assert!(agent_channel.take_told().is_empty(), "nothing to tell");
    assert_eq!(
        agent_channel.state().turn(ThreadId::default()).unwrap().work.context.frame.knowledge,
        vec![skill.clone()],
        "recorded with the turn all the same"
    );

    let internal = given("Collect.", Classification::general(Confidentiality::Internal));
    assert!(
        agent_channel.given(ThreadId::default(), internal, Some(skill.clone())),
        "classified otherwise"
    );
    assert!(
        agent_channel.given(ThreadId::default(), public("Collect, group."), Some(skill.clone())),
        "changed"
    );
    assert!(
        agent_channel.record_change(TranscriptEntry::Revoked { message: first.id, at: Utc::now() })
    );
    assert!(
        agent_channel.given(ThreadId::default(), public("Collect."), Some(skill)),
        "taken back"
    );
    assert!(
        agent_channel.given(ThreadId::default(), public("a summary"), None)
            && agent_channel.given(ThreadId::default(), public("a summary"), None),
        "what is no knowledge always"
    );
}

/// Issue 541: knowledge put aside twice while the calls of a step run is given once, after
/// their results.
#[test]
fn knowledge_put_aside_twice_in_a_step_is_given_once() {
    let mut agent_channel = a_state_that_heard("hello", Classification::PUBLIC);
    begin(&mut agent_channel, Vec::new());
    let calls = a_step_calling(&mut agent_channel, &["load_skill", "load_skill"]);
    let skill = a_workspace_read();
    let text = given("Collect.", Classification::PUBLIC);

    assert!(
        agent_channel.given(ThreadId::default(), text.clone(), Some(skill.clone())),
        "the first given"
    );
    assert!(!agent_channel.given(ThreadId::default(), text.clone(), Some(skill)), "the second not");
    let results: Vec<_> = calls
        .iter()
        .map(|call| {
            let loaded = "loaded".to_string();
            ToolCallResult::of(call, ToolResultStatus::Ok, loaded, Classification::PUBLIC)
        })
        .collect();
    let after_step = take_step(&mut agent_channel, &results);
    agent_channel.said(
        ThreadId::default(),
        Message {
            role: MessageRole::Tool,
            tool_results: results,
            ..said("", Classification::PUBLIC)
        },
    );
    agent_channel.write_after_step(ThreadId::default(), after_step);
    let given = agent_channel
        .state()
        .record
        .transcript
        .messages(ThreadId::default())
        .iter()
        .filter(|m| m.content == text.content)
        .count();
    assert_eq!(given, 1, "once, after the results");
}

/// Issue 538: what the agent last knew of a place within an entity - by the last tool result or
/// gift that holds its content, on the path as the model sees it, then in the step under way
/// and what is put aside for after it -; of a place it never knew the content of, nothing.
#[test]
fn what_the_agent_last_knew_of_a_place_is_its_last_knowledge_of_it() {
    let mut agent_channel = a_state_that_heard("hello", Classification::PUBLIC);
    begin(&mut agent_channel, Vec::new());
    let workspace = WorkspaceId::new();
    let digest = |text: &str| Some(digest::content(text.as_bytes()));
    let knowing = |place: &str, of: Option<Digest>| {
        knowledge(KnowledgeSource::within::<Workspace>(workspace, place.to_string(), of), None)
    };
    let result = |call: &ToolCall, place: &str, of: Option<Digest>| ToolCallResult {
        knowledge: vec![knowing(place, of)],
        ..ToolCallResult::of(call, ToolResultStatus::Ok, String::new(), Classification::PUBLIC)
    };
    let last_known = |agent_channel: &AgentChannel, workspace, place: &str| {
        let thread = ThreadId::default();
        agent_channel.known(thread).last_known::<Workspace>(
            agent_channel.state().turn(thread),
            workspace,
            place,
        )
    };
    let last =
        |agent_channel: &AgentChannel, place: &str| last_known(agent_channel, workspace, place);
    assert_eq!(last(&agent_channel, "a.txt"), None, "nothing known");

    let calls = a_step_calling(&mut agent_channel, &["read_file"]);
    let read = vec![result(&calls[0], "a.txt", digest("one"))];
    take_step(&mut agent_channel, &read);
    let read = agent_channel.said(
        ThreadId::default(),
        Message { role: MessageRole::Tool, tool_results: read, ..said("", Classification::PUBLIC) },
    );
    assert_eq!(last(&agent_channel, "a.txt"), digest("one"), "as a result on the path holds it");
    assert_eq!(last(&agent_channel, "b.txt"), None, "of that place alone");
    assert_eq!(last_known(&agent_channel, WorkspaceId::new(), "a.txt"), None);

    let calls = a_step_calling(&mut agent_channel, &["write_file", "grep_files"]);
    step_slot(&mut agent_channel).record(0, result(&calls[0], "a.txt", digest("two")));
    assert_eq!(last(&agent_channel, "a.txt"), digest("two"), "as the step under way wrote it");
    step_slot(&mut agent_channel).record(1, result(&calls[1], "a.txt", None));
    assert_eq!(last(&agent_channel, "a.txt"), digest("two"), "a search holds no content");
    agent_channel.given(
        ThreadId::default(),
        given("[File: a.txt]", Classification::PUBLIC),
        Some(knowing("a.txt", digest("given"))),
    );
    assert_eq!(
        last(&agent_channel, "a.txt"),
        digest("given"),
        "as put aside to be given after the step"
    );

    take_step(&mut agent_channel, &[]);
    assert!(
        agent_channel.record_change(TranscriptEntry::Revoked { message: read.id, at: Utc::now() })
    );
    assert_eq!(
        last(&agent_channel, "a.txt"),
        None,
        "taken back, as the model is no longer given it"
    );

    let calls = a_step_calling(&mut agent_channel, &["read_file"]);
    let read = vec![result(&calls[0], "a.txt", digest("three"))];
    take_step(&mut agent_channel, &read);
    agent_channel.said(
        ThreadId::default(),
        Message { role: MessageRole::Tool, tool_results: read, ..said("", Classification::PUBLIC) },
    );
    assert_eq!(last(&agent_channel, "a.txt"), digest("three"));
    agent_channel.give_up_turn(
        ThreadId::default(),
        GivenUpReason::Lowered { channel: Classification::PUBLIC },
    );
    assert_eq!(last(&agent_channel, "a.txt"), None, "hidden with a turn given up as `Lowered`");
}

#[test]
fn who_left_while_the_calls_of_a_step_run_is_noted_after_their_results() {
    let mut agent_channel = a_state_that_heard("hello", Classification::PUBLIC);
    begin(&mut agent_channel, Vec::new());
    let calls = a_step_calling(&mut agent_channel, &["ask_user"]);
    let alice = ActorId::User(UserId::new());
    let left = Envelope::new(
        EventContext { sender_id: alice, sender_name: "alice".to_string(), ..Default::default() },
        ActorEvent::ParticipantLeft {
            participant: alice,
            name: "alice".to_string(),
            until: Position::new(1),
            out_of_channel: false,
        },
    );

    agent_channel.note_announced(&left);
    assert!(
        !agent_channel
            .state()
            .record
            .transcript
            .entries(ThreadId::default())
            .any(|n| matches!(n.entry, TranscriptEntry::ParticipantLeft { .. })),
        "nothing between the calls and their results"
    );

    let result = ToolCallResult::of(
        &calls[0],
        ToolResultStatus::NotExecuted,
        "unanswered".to_string(),
        Classification::PUBLIC,
    );
    let after_step = take_step(&mut agent_channel, slice::from_ref(&result));
    agent_channel.said(
        ThreadId::default(),
        Message {
            role: MessageRole::Tool,
            tool_results: vec![result],
            ..said("", Classification::PUBLIC)
        },
    );
    agent_channel.write_after_step(ThreadId::default(), after_step);
    assert!(
        matches!(
            agent_channel.state().record.transcript.last(ThreadId::default()).map(|n| &n.entry),
            Some(TranscriptEntry::ParticipantLeft { participant, .. }) if *participant == alice
        ),
        "after the results"
    );
    assert!(agent_channel.state().turn(ThreadId::default()).unwrap().tool_step().is_none());
    assert_eq!(
        agent_channel.state().turn(ThreadId::default()).unwrap().work.context.transcript,
        agent_channel.state().record.transcript.digest(ThreadId::default()),
        "what the turn says next is produced from it"
    );
}

#[test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
fn a_compaction_moves_the_turn_to_the_new_branch_and_keeps_what_was_recorded_resolvable() {
    let agent = ActorId::Agent(AgentId::new());
    let mut agent_channel = a_state_that_heard("hello", Classification::PUBLIC);
    begin(&mut agent_channel, Vec::new());
    let answer = Message {
        sender_id: agent,
        role: MessageRole::Assistant,
        measures: Some(CallMeasures {
            prompt_tokens: Some(100),
            completion_tokens: Some(10),
            ..CallMeasures::default()
        }),
        ..said("hi", Classification::PUBLIC)
    };
    let sent = agent_channel.said(ThreadId::default(), answer.clone());
    let first = agent_channel.finish_turn(ThreadId::default()).unwrap().work.turn_id;
    let answered = agent_channel
        .state()
        .record
        .transcript
        .entries(ThreadId::default())
        .find(|n| n.entry.message().is_some_and(|m| m.id == answer.id))
        .unwrap()
        .digest;
    let recorded = agent_channel.state().context_of(&sent).expect("sent with the answer");
    let turn = first;
    let resolve = |agent_channel: &AgentChannel| {
        ContextResolver::of(&agent_channel.state().record, ThreadId::default(), kernel_catalogue())
            .resolve(&recorded, turn, agent)
            .unwrap()
            .map(|r| r.items.len())
    };
    let before = resolve(&agent_channel);
    agent_channel.record_heard(ThreadId::default(), vec![said("again", Classification::PUBLIC)]);
    let head = agent_channel.state().record.transcript.digest(ThreadId::default());
    agent_channel.take_told();

    assert_eq!(
        agent_channel.compact(
            ThreadId::default(),
            agent,
            BranchReplacement {
                messages: vec![(given("summary", Classification::PUBLIC), None)],
                further_calls: Vec::new(),
                keep_from: None
            },
            kernel_catalogue(),
        ),
        None,
        "not between turns"
    );
    begin(&mut agent_channel, Vec::new());
    let summary = Message {
        sender_id: agent,
        measures: Some(CallMeasures { prompt_tokens: Some(50), ..CallMeasures::default() }),
        ..given("[Summary] they greeted", Classification::PUBLIC)
    };
    assert_eq!(
        agent_channel.compact(
            ThreadId::default(),
            agent,
            BranchReplacement {
                messages: vec![(summary.clone(), None)],
                further_calls: Vec::new(),
                keep_from: Some(digest::content(b"elsewhere"))
            },
            kernel_catalogue(),
        ),
        None,
        "nor if the transcript is not compacted"
    );
    assert_eq!(
        agent_channel.state().record.transcript.digest(ThreadId::default()),
        head,
        "nothing changed"
    );
    assert!(
        agent_channel.take_told().is_empty()
            && agent_channel.state().turn(ThreadId::default()).unwrap().work.context.transcript
                == head,
        "nothing told, the turn where it was"
    );

    let source =
        KnowledgeSource::entity::<Workspace>(WorkspaceId::new(), Some(digest::prompt("steps")));
    let knowledge = knowledge(source, Some(Classification::CHANNEL_DEFAULT));
    let skill = given("[Skill: steps]", Classification::PUBLIC);
    let (from, to) = agent_channel
        .compact(
            ThreadId::default(),
            agent,
            BranchReplacement {
                messages: vec![(summary.clone(), None), (skill.clone(), Some(knowledge.clone()))],
                further_calls: Vec::new(),
                keep_from: Some(answered),
            },
            kernel_catalogue(),
        )
        .expect("compacted");

    assert_eq!(Some(from), head, "from what stood");
    assert_eq!(agent_channel.state().record.transcript.digest(ThreadId::default()), Some(to));
    let turn_under_way = &agent_channel.state().turn(ThreadId::default()).unwrap().work;
    assert_eq!(
        turn_under_way.context.transcript,
        Some(to),
        "what the turn says next is produced from the new branch"
    );
    assert_eq!(
        turn_under_way.context.frame.knowledge,
        [knowledge],
        "the skill given again is knowledge of the turn"
    );
    assert!(
        agent_channel
            .state()
            .record
            .transcript
            .messages(ThreadId::default())
            .iter()
            .take(2)
            .all(|m| m.turn_id.is_none()),
        "the replacement is whose its caller says (issue 284)"
    );
    assert_eq!(agent_channel.state().last_message, Some(skill.id), "the last it took in");

    assert_eq!(resolve(&agent_channel), before, "what was recorded before resolves to what it did");
    let told = agent_channel.take_told();
    assert!(
        matches!(
            told.first(),
            Some((_, ActorEvent::ContextCompacted { from: f, to: t, .. }))
                if *f == from && *t == to
        ),
        "its channel is to be told of the compaction (issue 417)"
    );
    assert!(
        told.iter().all(|(thread, _)| *thread == ThreadId::default()),
        "in the thread of the branch compacted (issue 602)"
    );
    let followed: Vec<_> = told[1..]
        .iter()
        .filter_map(|told| match told {
            (_, ActorEvent::MessageGiven { message }) => Some(message.id),
            _ => None,
        })
        .collect();
    assert_eq!(
        followed,
        [summary.id, skill.id],
        "then of what replaced the older messages, as given"
    );
    let usage = agent_channel
        .state()
        .thread(ThreadId::default())
        .and_then(|part| part.used)
        .expect("calls were made");
    assert_eq!((usage.calls, usage.prompt_tokens), (2, 150), "the answer kept counts once");
}

/// Issue 514: the calls that wrote the replacement are counted - the one whose measures its
/// message carries, and the further ones -, and the context is then the new branch as
/// estimated.
#[test]
fn a_compaction_counts_its_calls_and_the_context_is_the_new_branch_as_estimated_then() {
    let agent = ActorId::Agent(AgentId::new());
    let mut agent_channel = a_state_that_heard("hello", Classification::PUBLIC);
    begin(&mut agent_channel, Vec::new());
    let first = Message {
        sender_id: agent,
        role: MessageRole::Assistant,
        measures: Some(CallMeasures {
            prompt_tokens: Some(100),
            completion_tokens: Some(10),
            ..CallMeasures::default()
        }),
        ..said("call", Classification::PUBLIC)
    };
    agent_channel.said(ThreadId::default(), first.clone());
    let kept_from = agent_channel
        .state()
        .record
        .transcript
        .entries(ThreadId::default())
        .find(|n| n.entry.message().is_some_and(|m| m.id == first.id))
        .map(|n| n.digest);
    let summary = Message {
        sender_id: agent,
        measures: Some(CallMeasures {
            prompt_tokens: Some(500),
            completion_tokens: Some(8),
            ..CallMeasures::default()
        }),
        ..given("summary", Classification::PUBLIC)
    };
    let question = CallMeasures {
        prompt_tokens: Some(600),
        completion_tokens: Some(4),
        ..CallMeasures::default()
    };
    agent_channel
        .compact(
            ThreadId::default(),
            agent,
            BranchReplacement {
                messages: vec![(summary, None)],
                further_calls: vec![question],
                keep_from: kept_from,
            },
            kernel_catalogue(),
        )
        .expect("compacted");
    let used = agent_channel.state().thread(ThreadId::default()).and_then(|part| part.used);
    assert_eq!(
        used.map(|u| (u.calls, u.prompt_tokens, u.completion_tokens)),
        Some((3, 100 + 500 + 600, 10 + 8 + 4)),
        "the call before, the summary's and the question after it"
    );
    assert_eq!(
        used.map(|u| u.context_tokens),
        Some(2 + 1),
        "the new branch as estimated, not the compaction's calls over the old one"
    );

    agent_channel.finish_turn(ThreadId::default()).expect("a turn under way");
    assert_eq!(
        agent_channel
            .state()
            .thread(ThreadId::default())
            .and_then(|part| part.used)
            .map(|u| u.context_tokens),
        Some(3),
        "kept, between turns as well (issue 390)"
    );
}

#[test]
fn a_compaction_carries_the_prompt_parts_of_the_turn_over() {
    let agent = ActorId::Agent(AgentId::new());
    let mut agent_channel = a_state_that_heard("older", Classification::PUBLIC);
    let older = agent_channel.state().record.transcript.digest(ThreadId::default());
    let kept = said("kept", Classification::PUBLIC);
    let changed = said("changed", Classification::PUBLIC);
    agent_channel.record_heard(ThreadId::default(), vec![kept.clone(), changed.clone()]);
    let kept_at = agent_channel
        .state()
        .record
        .transcript
        .entries(ThreadId::default())
        .find(|n| n.entry.message().is_some_and(|m| m.id == kept.id))
        .map(|n| n.digest);
    let changed_now = Message { content: Some("changed!".to_string()), ..changed.clone() };
    agent_channel.record_change(TranscriptEntry::Modified { message: changed_now });
    let change_at = agent_channel.state().record.transcript.digest(ThreadId::default());
    begin(&mut agent_channel, Vec::new());
    let parts = [
        ("first", PromptAt::Start),
        ("on the replaced", PromptAt::after(older)),
        ("on the kept", PromptAt::after(kept_at)),
        ("on a change", PromptAt::after(change_at)),
        ("at the end", PromptAt::End),
    ]
    .map(|(text, at)| agent_channel.keep_prompt(MessageRole::System, text.to_string(), at, None));
    turn_slot(&mut agent_channel).as_mut().unwrap().work.context.frame.prompts = parts.to_vec();

    agent_channel
        .compact(
            ThreadId::default(),
            agent,
            BranchReplacement {
                messages: vec![(given("summary", Classification::PUBLIC), None)],
                further_calls: Vec::new(),
                keep_from: kept_at,
            },
            kernel_catalogue(),
        )
        .expect("compacted");

    let on_new: Vec<Option<String>> = agent_channel
        .state()
        .record
        .transcript
        .entries(ThreadId::default())
        .map(|n| n.entry.message().and_then(|m| m.content.clone()))
        .collect();
    let anchor = |prompt: &PromptRef| match prompt.at {
        PromptAt::After(after) => Some(
            agent_channel
                .state()
                .record
                .transcript
                .entries(ThreadId::default())
                .position(|n| n.digest == after)
                .map(|at| on_new[at].clone()),
        ),
        PromptAt::Start | PromptAt::End => None,
    };
    let anchors: Vec<_> = agent_channel
        .state()
        .turn(ThreadId::default())
        .unwrap()
        .work
        .context
        .frame
        .prompts
        .iter()
        .map(anchor)
        .collect();
    assert_eq!(anchors, [
        None,
        Some(Some(Some("summary".to_string()))),
        Some(Some(Some("kept".to_string()))),
        Some(Some(Some("changed!".to_string()))),
        None,
    ], "before everything as it was, after the replacement for what it replaced, after the copy for what was kept - a change's after its message");
    assert_eq!(
        agent_channel.state().turn(ThreadId::default()).unwrap().work.context.frame.prompts[4].at,
        PromptAt::End,
        "at the end as it was (issue 537)"
    );
    let context = agent_channel.state().turn(ThreadId::default()).unwrap().work.context.clone();
    assert!(
        ContextResolver::of(&agent_channel.state().record, ThreadId::default(), kernel_catalogue())
            .resolve(&context, TurnId::new(), agent)
            .unwrap()
            .is_some(),
        "every part is placed on the new branch"
    );
}

#[test]
fn a_turn_given_up_keeps_what_it_said_and_ends_given_up() {
    let mut agent_channel = a_state_that_heard("mail bob", Classification::CHANNEL_DEFAULT);
    begin(&mut agent_channel, Vec::new());
    let mailing = Message {
        role: MessageRole::Assistant,
        ..said("mailing", Classification::CHANNEL_DEFAULT)
    };
    agent_channel.said(ThreadId::default(), mailing);

    let turn_id = agent_channel
        .give_up_turn(ThreadId::default(), GivenUpReason::Left)
        .expect("a turn was begun")
        .work
        .turn_id;
    let contents = |messages: Vec<Message>| {
        messages.iter().map(|m| m.content.clone().unwrap_or_default()).collect::<Vec<_>>()
    };
    assert_eq!(
        contents(agent_channel.state().record.transcript.messages(ThreadId::default())),
        ["mail bob", "mailing"],
        "what it said is not unsaid"
    );
    assert_eq!(
        agent_channel
            .state()
            .record
            .transcript
            .changes()
            .map_or(0, |changes| changes.entries.len()),
        agent_channel.state().record.transcript.entries(ThreadId::default()).count(),
        "nothing branches"
    );
    assert!(matches!(
        agent_channel.state().record.transcript.last(ThreadId::default()).map(|n| &n.entry),
        Some(TranscriptEntry::TurnGivenUp { turn_id: t, reason: GivenUpReason::Left, .. })
            if *t == turn_id
    ));

    begin(&mut agent_channel, Vec::new());
    let silent = agent_channel
        .give_up_turn(ThreadId::default(), GivenUpReason::Left)
        .expect("a turn was begun")
        .work
        .turn_id;
    assert!(
        matches!(
            agent_channel.state().record.transcript.last(ThreadId::default()).map(|n| &n.entry),
            Some(TranscriptEntry::TurnGivenUp { turn_id: t, .. }) if *t == silent
        ),
        "a turn that said nothing leaves its end too"
    );
}

#[test]
fn an_agent_answers_anew_after_its_last_turn_given_up_for_a_failure_or_a_lowering() {
    let given_up = |reason: GivenUpReason| {
        let mut agent_channel = a_state_that_heard("hello", Classification::CHANNEL_DEFAULT);
        begin(&mut agent_channel, Vec::new());
        let turn = agent_channel
            .give_up_turn(ThreadId::default(), reason)
            .expect("a turn was begun")
            .work
            .turn_id;
        (agent_channel, turn)
    };
    let (agent_channel, turn) = given_up(GivenUpReason::Failed { message: "boom".to_string() });
    assert_eq!(
        agent_channel.answers_again_after(ThreadId::default(), turn),
        Ok(()),
        "a turn that failed, though it said nothing"
    );
    assert_eq!(
        agent_channel.answers_again_after(ThreadId::default(), TurnId::new()),
        Err(RetryRefused::NotItsAnswer),
        "no turn of its own"
    );
    let lowered = given_up(GivenUpReason::Lowered { channel: Classification::PUBLIC });
    assert_eq!(lowered.0.answers_again_after(ThreadId::default(), lowered.1), Ok(()));
    for reason in [GivenUpReason::Left, GivenUpReason::Retried] {
        let (agent_channel, turn) = given_up(reason.clone());
        assert_eq!(
            agent_channel.answers_again_after(ThreadId::default(), turn),
            Err(RetryRefused::Ended),
            "{reason:?}"
        );
    }

    let (mut agent_channel, turn) = given_up(GivenUpReason::Failed { message: "boom".to_string() });
    let later = said("are you there?", Classification::CHANNEL_DEFAULT);
    agent_channel.record_heard(ThreadId::default(), vec![later]);
    assert_eq!(
        agent_channel.answers_again_after(ThreadId::default(), turn),
        Err(RetryRefused::NotLast),
        "something followed it"
    );

    let mut agent_channel = a_state_that_heard("hello", Classification::CHANNEL_DEFAULT);
    begin(&mut agent_channel, Vec::new());
    let turn =
        agent_channel.finish_turn(ThreadId::default()).expect("a turn was begun").work.turn_id;
    assert_eq!(
        agent_channel.answers_again_after(ThreadId::default(), turn),
        Err(RetryRefused::Ended),
        "taken over, not given up"
    );
}

/// Issue 417: what a turn said is its answer, kept with the turn -
/// also once a compaction in the middle of it left nothing of it in the
/// transcript the agent holds.
#[test]
fn a_turns_answer_is_kept_with_it_whatever_a_compaction_left() {
    let agent = ActorId::Agent(AgentId::new());
    let mut agent_channel = a_state_that_heard("hello", Classification::CHANNEL_DEFAULT);
    begin(&mut agent_channel, Vec::new());
    agent_channel.said(
        ThreadId::default(),
        Message {
            sender_id: agent,
            role: MessageRole::Assistant,
            ..said("first part", Classification::CHANNEL_DEFAULT)
        },
    );
    agent_channel
        .compact(
            ThreadId::default(),
            agent,
            BranchReplacement {
                messages: vec![(given("[Summary]", Classification::CHANNEL_DEFAULT), None)],
                further_calls: Vec::new(),
                keep_from: None,
            },
            kernel_catalogue(),
        )
        .expect("compacted");
    agent_channel.reload_with(|state| {
        state.record.transcript.mark_stored();
        state.keep_window();
    });
    assert!(
        agent_channel
            .state()
            .record
            .transcript
            .messages(ThreadId::default())
            .iter()
            .all(|m| m.content.as_deref() != Some("first part")),
        "not in the transcript held"
    );
    agent_channel.said(
        ThreadId::default(),
        Message {
            sender_id: agent,
            role: MessageRole::Assistant,
            ..said("second part", Classification::CHANNEL_DEFAULT)
        },
    );
    let answer: Vec<_> = agent_channel
        .state()
        .turn(ThreadId::default())
        .unwrap()
        .answer
        .iter()
        .map(|m| m.content.clone().unwrap_or_default())
        .collect();
    assert_eq!(answer, ["first part", "second part"], "the whole answer");
    let stored = AgentChannel::new(
        serde_json::from_value(serde_json::to_value(agent_channel.state()).unwrap()).unwrap(),
    );
    assert_eq!(
        stored.state().turn(ThreadId::default()).map(|t| t.answer.len()),
        Some(2),
        "stored with the turn"
    );
}

#[test]
fn an_agent_keeps_the_texts_and_tools_its_turn_under_way_names() {
    let mut agent_channel = AgentChannel::default();
    let earlier = agent_channel.keep_prompt(
        MessageRole::System,
        "earlier".to_string(),
        PromptAt::Start,
        None,
    );
    let sets = vec![ToolSet::new("calc", "calculates", Vec::new())];
    agent_channel.begin_turn(
        ThreadId::default(),
        Work::new(
            EventContext::default(),
            None,
            Classification::CHANNEL_DEFAULT,
            Default::default(),
        ),
    );
    agent_channel.offer_tools(ThreadId::default(), sets);
    let system =
        agent_channel.keep_prompt(MessageRole::System, "system".to_string(), PromptAt::Start, None);
    turn_slot(&mut agent_channel).as_mut().unwrap().work.context.frame.prompts.push(system.clone());
    let offer = agent_channel
        .state()
        .turn(ThreadId::default())
        .unwrap()
        .work
        .context
        .frame
        .tools
        .expect("an offer");
    let context = agent_channel.state().turn(ThreadId::default()).unwrap().work.context.clone();
    let mut frame = None;
    agent_channel.reload_with(|state| {
        frame = Some(state.record.keep_frame(&context.frame));
        state.keep_window();
    });
    let frame = frame.expect("a frame");
    assert_eq!(
        (
            agent_channel.state().record.prompts().len(),
            agent_channel.state().record.offered_tools().len(),
            agent_channel.state().record.frames().len()
        ),
        (2, 1, 1),
        "nothing goes before it is stored"
    );

    stored(&mut agent_channel);
    assert!(
        agent_channel.state().record.prompts().get(&earlier.text).is_none(),
        "what no turn under way names is the store's"
    );
    assert!(
        agent_channel.state().record.prompts().get(&system.text).is_some()
            && agent_channel.state().record.offered_tools().get(&offer).is_some(),
        "what it names stays"
    );
    assert!(
        agent_channel.state().record.frames().get(&frame).is_none(),
        "a frame is the store's at once: the turn holds its own (issue 426)"
    );

    *turn_slot(&mut agent_channel) = None;
    agent_channel.reload_with(AgentChannelState::keep_window);
    assert!(
        agent_channel.state().record.prompts().is_empty()
            && agent_channel.state().record.offered_tools().is_empty(),
        "between turns, nothing"
    );
}

#[test]
fn turns_in_two_threads_are_begun_and_ended_each_on_its_own() {
    let work = || {
        Work::new(
            EventContext::default(),
            None,
            Classification::CHANNEL_DEFAULT,
            Default::default(),
        )
    };
    let (one, other) = (ThreadId::default(), ThreadId::new());
    let mut agent_channel = AgentChannel::default();
    let first = agent_channel.begin_turn(one, work());
    let second = agent_channel.begin_turn(other, work());
    let turn_in = |agent_channel: &AgentChannel, thread| {
        agent_channel.state().turn(thread).map(|t| t.work.turn_id)
    };
    assert_eq!(
        (turn_in(&agent_channel, one), turn_in(&agent_channel, other)),
        (Some(first), Some(second)),
        "each thread has its own"
    );

    agent_channel.give_up_turn(other, GivenUpReason::Retried);
    assert_eq!(turn_in(&agent_channel, other), None, "the one given up is gone");
    assert_eq!(turn_in(&agent_channel, one), Some(first), "giving up one leaves the other");
    assert!(
        agent_channel
            .state()
            .record
            .transcript
            .entries(one)
            .all(|node| node.entry.ended_turn().is_none()),
        "nor is its end recorded on the other branch"
    );
}

/// Issue 653: a turn taken over or given up is taken out of its thread, its end recorded on the
/// thread's branch, and handed back; without a turn there, nothing is taken, nothing recorded.
#[test]
fn a_turn_ended_is_taken_out_of_its_thread_and_its_end_recorded() {
    let work =
        || Work::new(EventContext::default(), None, Classification::PUBLIC, Default::default());
    let (one, other) = (ThreadId::default(), ThreadId::new());
    let mut agent_channel = AgentChannel::default();
    let first = agent_channel.begin_turn(one, work());
    let second = agent_channel.begin_turn(other, work());
    let ended = |agent_channel: &AgentChannel, thread| {
        let transcript = &agent_channel.state().record.transcript;
        transcript.last(thread).and_then(|node| node.entry.ended_turn())
    };

    let finished = agent_channel.finish_turn(one).map(|turn| turn.work.turn_id);
    assert_eq!(finished, Some(first), "the turn handed back");
    assert!(agent_channel.state().turn(one).is_none(), "taken out of its thread");
    assert_eq!(ended(&agent_channel, one), Some(first), "its end recorded");
    let given_up = agent_channel.give_up_turn(other, GivenUpReason::Left);
    assert_eq!(given_up.map(|turn| turn.work.turn_id), Some(second));
    assert!(agent_channel.state().turn(other).is_none());
    assert_eq!(ended(&agent_channel, other), Some(second));

    let before = agent_channel.state().record.transcript.end();
    assert!(agent_channel.finish_turn(one).is_none(), "no turn there, none to take over");
    assert!(agent_channel.give_up_turn(other, GivenUpReason::Left).is_none());
    assert_eq!(agent_channel.state().record.transcript.end(), before, "nothing recorded");
}

/// Issue 653: the thread of a turn under way is found by the turn's id - none once it ended.
#[test]
fn the_thread_of_a_turn_is_found_by_its_id() {
    let work =
        || Work::new(EventContext::default(), None, Classification::PUBLIC, Default::default());
    let (one, other) = (ThreadId::default(), ThreadId::new());
    let mut agent_channel = AgentChannel::default();
    let first = agent_channel.begin_turn(one, work());
    let second = agent_channel.begin_turn(other, work());
    assert_eq!(agent_channel.thread_of(first), Some(one));
    assert_eq!(agent_channel.thread_of(second), Some(other));
    assert_eq!(agent_channel.thread_of(TurnId::new()), None, "a turn it has not");
    agent_channel.finish_turn(other);
    assert_eq!(agent_channel.thread_of(second), None, "nor one that ended");
}

/// Issues 235, 602, 645: a turn begun has the agent awake - but one carrying out a person's call,
/// which it carries out asleep -; woken, it answers whether it slept; leaving its channel, it
/// sleeps no more and answers nothing it was asked.
#[test]
fn it_sleeps_and_wakes_by_its_rules() {
    let work =
        || Work::new(EventContext::default(), None, Classification::PUBLIC, Default::default());
    let mut agent_channel = AgentChannel::default();
    assert!(!agent_channel.wake(), "awake, it did not sleep");
    agent_channel.sleep();
    assert!(agent_channel.state().asleep);
    assert!(agent_channel.wake(), "it slept");
    assert!(!agent_channel.state().asleep, "and is awake");

    agent_channel.sleep();
    agent_channel.begin_call_turn(ThreadId::new(), work());
    assert!(agent_channel.state().asleep, "a person's call is carried out asleep");
    agent_channel.begin_turn(ThreadId::default(), work());
    assert!(!agent_channel.state().asleep, "a turn begun wakes it");

    agent_channel.sleep();
    hold_asked_in(&mut agent_channel, ThreadId::default());
    assert!(!agent_channel.state().batch.is_empty(), "asked something");
    agent_channel.left();
    assert!(!agent_channel.state().asleep, "gone, it sleeps no more");
    assert!(agent_channel.state().batch.is_empty(), "and answers nothing it was asked");
}

#[test]
fn what_the_turns_of_every_thread_name_is_kept() {
    let offer_in = |agent_channel: &mut AgentChannel, thread, name: &str| {
        let work = Work::new(
            EventContext::default(),
            None,
            Classification::CHANNEL_DEFAULT,
            Default::default(),
        );
        agent_channel.begin_turn(thread, work);
        agent_channel.offer_tools(thread, vec![ToolSet::new(name, name, Vec::new())]);
        let turn = agent_channel.state().turn(thread);
        turn.and_then(|t| t.work.context.frame.tools).expect("an offer")
    };
    let mut agent_channel = AgentChannel::default();
    let one = offer_in(&mut agent_channel, ThreadId::default(), "one");
    let other = offer_in(&mut agent_channel, ThreadId::new(), "other");
    stored(&mut agent_channel);
    assert!(
        agent_channel.state().record.offered_tools().get(&one).is_some()
            && agent_channel.state().record.offered_tools().get(&other).is_some(),
        "what either turn names stays"
    );
}

#[test]
fn what_is_perceived_is_seen_by_a_turn_under_way() {
    let mut agent_channel = AgentChannel::default();
    agent_channel.record_heard(ThreadId::default(), vec![make_message(id(1))]);
    assert_eq!(
        agent_channel
            .state()
            .record
            .transcript
            .messages(ThreadId::default())
            .iter()
            .map(|m| m.id)
            .collect::<Vec<_>>(),
        [id(1)],
        "what was perceived"
    );

    let channel = Classification::general(Confidentiality::Confidential);
    *turn_slot(&mut agent_channel) = Some(TurnState {
        work: Work::new(Default::default(), None, channel.clone(), Default::default()),
        ..TurnState::default()
    });
    let confidential = Message { classification: channel.clone(), ..make_message(id(3)) };
    agent_channel.record_heard(ThreadId::default(), vec![confidential]);
    assert_eq!(
        agent_channel.state().turn(ThreadId::default()).map(|t| t.work.label()),
        Some(channel),
        "the turn has seen it"
    );
    assert_eq!(
        agent_channel.state().turn(ThreadId::default()).map(|t| t.work.context.transcript),
        Some(agent_channel.state().record.transcript.digest(ThreadId::default())),
        "and its next message follows it (issue 260)"
    );
}

#[test]
fn a_turn_in_one_thread_is_not_moved_by_what_happens_in_another() {
    let mut agent_channel = AgentChannel::default();
    begin(&mut agent_channel, Vec::new());
    let before = agent_channel.state().turn(ThreadId::default()).map(|t| t.work.context.clone());
    let other = ThreadId::new();
    agent_channel.record_heard(other, vec![make_message(id(1))]);
    agent_channel.give_parts(other, vec![("part".to_string(), make_message(id(2)))]);
    agent_channel.said(other, make_message(id(3)));
    assert_eq!(
        agent_channel.state().turn(ThreadId::default()).map(|t| t.work.context.clone()),
        before,
        "the turn's context stays where it was"
    );
    assert!(
        agent_channel.state().turn(ThreadId::default()).is_some_and(|t| t.answer.is_empty()),
        "nor is what was said there its answer"
    );
    assert_eq!(
        agent_channel
            .state()
            .record
            .transcript
            .messages(other)
            .iter()
            .map(|m| m.id)
            .collect::<Vec<_>>(),
        [id(1), id(2), id(3)],
        "it is all on the other thread's branch"
    );
}

#[test]
fn the_attachments_of_its_transcript_are_numbered_on_its_copy_alone() {
    use caelumora_domain::content::testing::make_content_ref;
    let a = make_content_ref("a.png", b"a");
    let b = make_content_ref("b.png", b"b");
    let c = make_content_ref("c.png", b"c");
    let mut agent_channel = AgentChannel::default();
    let heard = Message { attachments: vec![a.clone()], ..make_message(id(1)) };
    agent_channel.record_heard(ThreadId::default(), vec![heard.clone()]);
    *turn_slot(&mut agent_channel) = Some(TurnState::default());
    let sent = agent_channel
        .said(ThreadId::default(), Message { attachments: vec![b], ..make_message(id(2)) });
    assert_eq!(sent.attachments[0].number, None, "the copy it sends is the channel's, unnumbered");
    assert!(agent_channel.modify(Message { attachments: vec![c, a], ..heard }));
    let numbers = |messages: Vec<Message>| {
        messages
            .iter()
            .map(|m| m.attachments.iter().filter_map(|a| a.reference()).collect::<Vec<_>>())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        numbers(agent_channel.state().record.transcript.messages(ThreadId::default())),
        [vec!["a3", "a1"], vec!["a2"]],
        "heard, said, then one a modification added - one it kept keeps its number"
    );
    assert!(
        !agent_channel.modify(Message {
            attachments: vec![make_content_ref("d.png", b"d")],
            ..make_message(id(9))
        }),
        "of no message it holds"
    );
    agent_channel.record_heard(
        ThreadId::default(),
        vec![Message { attachments: vec![make_content_ref("e.png", b"e")], ..make_message(id(4)) }],
    );
    assert_eq!(
        numbers(agent_channel.state().record.transcript.messages(ThreadId::default()))[2],
        ["a4"],
        "what it did not take was given no number"
    );
}

#[test]
fn the_classifications_given_to_a_remote_agent_are_kept_across_its_calls() {
    let classified = |n, level| Message {
        classification: Classification::general(level),
        ..make_message(id(n))
    };
    let mut state = AgentChannelState::default();
    state.record.transcript.extend(
        ThreadId::default(),
        vec![
            classified(1, Confidentiality::Confidential),
            classified(2, Confidentiality::Internal),
        ],
    );
    let mut agent_channel = AgentChannel::new(state);
    assert_eq!(
        agent_channel.classifications_given(ThreadId::default()).len(),
        2,
        "what it is given now"
    );
    // The call is made: the transcript starts anew.
    agent_channel.start_anew(ThreadId::default());
    agent_channel.record_heard(ThreadId::default(), vec![classified(3, Confidentiality::Internal)]);
    agent_channel.record_change(TranscriptEntry::Reclassified {
        message: id(3),
        classification: Classification::PUBLIC,
    });

    let given = agent_channel.classifications_given(ThreadId::default()).to_vec();
    let expected = [
        Classification::general(Confidentiality::Confidential),
        Classification::general(Confidentiality::Internal),
        Classification::PUBLIC,
    ];
    assert_eq!(given, expected, "of the call before as well, each once, and of a change");
    assert_eq!(
        agent_channel.classifications_given(ThreadId::default()).len(),
        3,
        "asked again, nothing added"
    );
}

#[test]
fn a_turn_begun_after_a_release_is_labelled_by_the_message_as_it_stands() {
    let mut agent_channel = a_state_that_heard("the numbers", Classification::CHANNEL_DEFAULT);
    let heard = agent_channel.state().record.transcript.messages(ThreadId::default())[0].id;
    assert!(agent_channel.record_change(TranscriptEntry::Reclassified {
        message: heard,
        classification: Classification::PUBLIC
    }));

    begin(&mut agent_channel, Vec::new());
    assert_eq!(
        agent_channel.state().turn(ThreadId::default()).unwrap().work.label(),
        Classification::PUBLIC,
        "released, it no longer raises the label"
    );

    let agent = ActorId::Agent(AgentId::new());
    let answer = Message {
        sender_id: agent,
        role: MessageRole::Assistant,
        turn_id: Some(TurnId::new()),
        ..said("hi", Classification::CHANNEL_DEFAULT)
    };
    agent_channel.said(ThreadId::default(), answer.clone());
    agent_channel.record_change(TranscriptEntry::Reclassified {
        message: answer.id,
        classification: Classification::PUBLIC,
    });
    assert_eq!(
        agent_channel.retried(ThreadId::default(), answer.id, agent),
        Ok(vec![answer.id]),
        "a change, not something said"
    );
}

#[test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
fn only_an_agents_last_answer_is_answered_again() {
    use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolResultStatus};
    let agent = ActorId::Agent(AgentId::new());
    let turn = TurnId::new();
    let answer = |content: &str| Message {
        sender_id: agent,
        role: MessageRole::Assistant,
        turn_id: Some(turn),
        ..said(content, Classification::CHANNEL_DEFAULT)
    };
    let mut agent_channel = a_state_that_heard("hello", Classification::CHANNEL_DEFAULT);
    let question = agent_channel.state().record.transcript.messages(ThreadId::default())[0].clone();
    let first = answer("hi");
    agent_channel.said(ThreadId::default(), first.clone());

    assert_eq!(
        agent_channel.retried(ThreadId::default(), first.id, agent),
        Ok(vec![first.id]),
        "its last answer"
    );
    assert_eq!(
        agent_channel.retried(ThreadId::default(), question.id, agent),
        Err(RetryRefused::NotItsAnswer),
        "not its own"
    );
    assert_eq!(
        agent_channel.retried(ThreadId::default(), first.id, ActorId::Agent(AgentId::new())),
        Err(RetryRefused::NotItsAnswer),
        "another agent's"
    );

    // The user corrects the question: a change, not something said.
    let corrected = Message { content: Some("hello there".to_string()), ..question.clone() };
    agent_channel.record_change(TranscriptEntry::Modified { message: corrected });
    assert_eq!(
        agent_channel.retried(ThreadId::default(), first.id, agent),
        Ok(vec![first.id]),
        "still its last answer"
    );

    // Its turn ended: taken over, it is still its last answer; given up,
    // what it said stands and nothing is taken back.
    let mut finished = agent_channel.clone();
    finished.reload_with(|state| {
        let finished = TranscriptEntry::TurnFinished { turn_id: turn, at: Utc::now() };
        state.record.transcript.record(ThreadId::default(), finished);
    });
    assert_eq!(
        finished.retried(ThreadId::default(), first.id, agent),
        Ok(vec![first.id]),
        "its own turn's end"
    );
    let mut given_up = agent_channel.clone();
    given_up.reload_with(|state| {
        let reason = GivenUpReason::Left;
        let given_up = TranscriptEntry::TurnGivenUp { turn_id: turn, reason, at: Utc::now() };
        state.record.transcript.record(ThreadId::default(), given_up);
    });
    assert_eq!(
        given_up.retried(ThreadId::default(), first.id, agent),
        Err(RetryRefused::NotLast),
        "a turn given up"
    );
    let mut compacted = agent_channel.clone();
    compacted.reload_with(|state| {
        let compacted = TranscriptEntry::Compacted { at: Utc::now() };
        state.record.transcript.record(ThreadId::default(), compacted);
    });
    assert_eq!(
        compacted.retried(ThreadId::default(), first.id, agent),
        Err(RetryRefused::NotLast),
        "a compaction since, which may have summarised it (issue 387)"
    );

    // What its turn did after it is taken back with it - not a step of
    // a later turn, nor a call that ran.
    let later_turn = Message { internal: true, turn_id: Some(TurnId::new()), ..answer("later") };
    let mut later = agent_channel.clone();
    later.said(ThreadId::default(), later_turn);
    assert_eq!(
        later.retried(ThreadId::default(), first.id, agent),
        Err(RetryRefused::NotLast),
        "a later turn followed"
    );
    let call = ToolCall {
        id: Some("1".to_string()),
        arguments: serde_json::json!({}),
        ..make_tool_call("f")
    };
    let mut result = ToolCallResult::of(
        &call,
        ToolResultStatus::Ok,
        "done".to_string(),
        Classification::CHANNEL_DEFAULT,
    );
    let step = Message { internal: true, ..answer("thinking") };
    agent_channel.said(ThreadId::default(), step.clone());
    assert_eq!(
        agent_channel.retried(ThreadId::default(), first.id, agent),
        Ok(vec![first.id, step.id])
    );
    result.started_at = Some(Utc::now());
    agent_channel.said(
        ThreadId::default(),
        Message {
            internal: true,
            role: MessageRole::Tool,
            tool_results: vec![result],
            ..answer("")
        },
    );
    assert_eq!(
        agent_channel.retried(ThreadId::default(), first.id, agent),
        Err(RetryRefused::CallsRan)
    );

    let mut agent_channel = a_state_that_heard("hello", Classification::CHANNEL_DEFAULT);
    agent_channel.said(ThreadId::default(), first.clone());
    let later = said("and now?", Classification::CHANNEL_DEFAULT);
    agent_channel.record_heard(ThreadId::default(), vec![later]);
    assert_eq!(
        agent_channel.retried(ThreadId::default(), first.id, agent),
        Err(RetryRefused::NotLast),
        "something was said since"
    );

    let mut agent_channel = a_state_that_heard("hello", Classification::CHANNEL_DEFAULT);
    agent_channel.said(ThreadId::default(), first.clone());
    agent_channel.record_change(TranscriptEntry::Revoked { message: first.id, at: Utc::now() });
    assert_eq!(
        agent_channel.retried(ThreadId::default(), first.id, agent),
        Err(RetryRefused::NotItsAnswer),
        "taken back already"
    );
    assert_eq!(
        serde_json::to_value(RetryRefused::NotLast).unwrap(),
        serde_json::json!("not_last"),
        "as a user interface reads it"
    );
}

// What a context resolves to from what the rules recorded (issue 653): a compacted branch measured,
// what was said resolved as it was produced from.

/// The items of a context as text: a prompt part by its text, a message by its content.
fn contents(items: &[ContextItem]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            ContextItem::Prompt { text, .. } => format!("prompt:{text}"),
            ContextItem::Conversation { message } => message.content.clone().unwrap_or_default(),
        })
        .collect()
}

/// A message saying `content`.
fn text(content: &str) -> Message {
    Message { content: Some(content.to_string()), ..make_message(MessageId::new()) }
}

/// Issue 390: a branch compacted is estimated as the model is given it - neither the call of its
/// summary nor the copy of what it kept measures it -, until a call on it measures it.
#[test]
fn a_compacted_branch_is_estimated_until_a_call_on_it_measures_it() {
    let agent = ActorId::Agent(AgentId::new());
    let measure = |agent_channel: &AgentChannel| {
        let turn = agent_channel.state().turn(ThreadId::default()).unwrap();
        ContextResolver::of(&agent_channel.state().record, ThreadId::default(), kernel_catalogue())
            .token_positions(&turn.work.context, turn.work.turn_id, agent)
            .unwrap()
            .unwrap()
    };
    // Its reasoning: 100 tokens, as many as it produced in all.
    let call = |prompt: u64, content: &str| Message {
        sender_id: agent,
        role: MessageRole::Assistant,
        measures: Some(CallMeasures {
            prompt_tokens: Some(prompt),
            completion_tokens: Some(101),
            ..CallMeasures::default()
        }),
        reasoning: Some("r".repeat(400)),
        ..text(content)
    };
    let mut state = AgentChannelState::default();
    state.record.transcript.push(ThreadId::default(), text("hello"));
    let mut agent_channel = AgentChannel::new(state);
    begin_as(
        &mut agent_channel,
        ModelProfile {
            reasoning_history: ReasoningHistory::CurrentTurn,
            ..ModelProfile::default()
        },
    );
    let first = call(100, "call");
    agent_channel.said(ThreadId::default(), first.clone());
    agent_channel.said(
        ThreadId::default(),
        Message { sender_id: agent, role: MessageRole::Tool, ..text(&"x".repeat(40)) },
    );
    assert!(measure(&agent_channel).1, "measured by the call");

    let kept_from = agent_channel
        .state()
        .record
        .transcript
        .entries(ThreadId::default())
        .find(|n| n.entry.message().is_some_and(|m| m.id == first.id))
        .map(|n| n.digest);
    let summary = Message {
        sender_id: agent,
        measures: Some(CallMeasures {
            prompt_tokens: Some(500),
            completion_tokens: Some(8),
            ..CallMeasures::default()
        }),
        ..text("summary")
    };
    agent_channel
        .compact(
            ThreadId::default(),
            agent,
            BranchReplacement {
                messages: vec![(summary, None)],
                further_calls: Vec::new(),
                keep_from: kept_from,
            },
            kernel_catalogue(),
        )
        .expect("compacted");
    assert_eq!(measure(&agent_channel), (vec![0, 2, 103, 113, 113], false), "neither the summary's call nor the copy measure the new branch, and where the compaction's part ends gives nothing");

    agent_channel.said(ThreadId::default(), call(60, "done"));
    let (positions, measured) = measure(&agent_channel);
    assert!(measured, "a call on the new branch measures it");
    assert_eq!(
        positions[4..],
        [60, 161],
        "before it as it measured, then it as the model is given it"
    );
}

/// A turn of `agent_channel` begun on its transcript as it stands, its model given its context as
/// `profile` says.
fn begin_as(agent_channel: &mut AgentChannel, profile: ModelProfile) {
    let context = ContextRef {
        transcript: agent_channel.state().record.transcript.digest(ThreadId::default()),
        frame: FrameRef { profile, ..FrameRef::default() },
    };
    let work = Work { turn_id: TurnId::new(), context, ..Default::default() };
    agent_channel.thread_mut(ThreadId::default()).turn =
        Some(TurnState { work, ..TurnState::default() });
}

/// A prompt part `text` in `role` after the end of `agent_channel`'s turn so far, its text kept.
fn place(agent_channel: &mut AgentChannel, role: MessageRole, text: &str) {
    agent_channel.keep_prompt(role, text.to_string(), PromptAt::Start, None);
    let turn = agent_channel.thread_mut(ThreadId::default()).turn.as_mut().unwrap();
    turn.work.context.frame.prompts.push(PromptRef {
        text: prompt(text),
        role,
        at: PromptAt::after(turn.work.context.transcript),
        classification: None,
    });
}

#[test]
fn what_a_turn_says_moves_it_on_and_is_sent_with_what_it_was_produced_from() {
    let agent = ActorId::Agent(AgentId::new());
    let own = |content: &str| Message { sender_id: agent, ..text(content) };
    let mut state = AgentChannelState::default();
    state.record.transcript.push(ThreadId::default(), own("earlier"));
    state.record.transcript.push(ThreadId::default(), text("question"));
    let mut agent_channel = AgentChannel::new(state);

    begin_as(&mut agent_channel, ModelProfile::default());
    // Instructions of the kernel among the turn's messages: one before them, one after the
    // first.
    place(&mut agent_channel, MessageRole::User, "step 1");
    let first = agent_channel.said(ThreadId::default(), own("first"));
    place(&mut agent_channel, MessageRole::User, "step 2");
    let second = agent_channel.said(ThreadId::default(), own("second"));

    let (next, turn_id) = agent_channel
        .state()
        .turn(ThreadId::default())
        .map(|t| (t.work.context.clone(), t.work.turn_id))
        .unwrap();
    // What each message was produced from, sent with it as it was said
    // (issues 260, 417), resolves to what the model was given for it -
    // while the turn is under way and once it ended.
    let seen = |agent_channel: &AgentChannel, message: &Message| {
        let context =
            agent_channel.state().context_of(message).expect("sent with what it was produced from");
        contents(
            &ContextResolver::of(
                &agent_channel.state().record,
                ThreadId::default(),
                kernel_catalogue(),
            )
            .resolve(&context, turn_id, agent)
            .unwrap()
            .expect("everything it names is here")
            .items,
        )
    };
    assert_eq!(
        seen(&agent_channel, &second),
        ["earlier", "question", "prompt:step 1", "first", "prompt:step 2"]
    );
    assert_eq!(
        agent_channel.state().record.transcript.digest(ThreadId::default()),
        next.transcript,
        "the turn's context names the transcript's head"
    );
    agent_channel.thread_mut(ThreadId::default()).turn = None;
    assert_eq!(seen(&agent_channel, &first), ["earlier", "question", "prompt:step 1"]);
    assert_eq!(
        seen(&agent_channel, &second),
        ["earlier", "question", "prompt:step 1", "first", "prompt:step 2"]
    );
}

#[test]
fn usage_sums_the_agent_s_own_calls_on_every_branch_and_in_its_turn() {
    let agent = ActorId::Agent(AgentId::new());
    let call = |sender: ActorId, prompt: u64, completion: u64, size: Option<u64>| Message {
        sender_id: sender,
        measures: Some(CallMeasures {
            prompt_tokens: Some(prompt),
            completion_tokens: Some(completion),
            context_size: size,
            ..CallMeasures::default()
        }),
        ..text("answer")
    };
    let mut agent_channel = AgentChannel::default();
    assert_eq!(
        agent_channel.state().thread(ThreadId::default()).and_then(|part| part.used),
        None,
        "no call yet"
    );

    begin_as(&mut agent_channel, ModelProfile::default());
    agent_channel.said(ThreadId::default(), call(agent, 100, 10, Some(4096)));
    // Heard: it carries its sender's tokens.
    let heard = call(ActorId::Agent(AgentId::new()), 5000, 500, Some(8192));
    agent_channel.record_heard(ThreadId::default(), vec![heard]);
    agent_channel.said(ThreadId::default(), call(agent, 200, 20, Some(4096)));
    agent_channel.give_up_turn(ThreadId::default(), GivenUpReason::Left);
    // A branch no longer active - as an external agent's earlier calls
    // are (`start_anew`) - counts as well.
    agent_channel.start_anew(ThreadId::default());
    begin_as(&mut agent_channel, ModelProfile::default());
    agent_channel.said(ThreadId::default(), call(agent, 300, 30, None));

    let used = agent_channel.state().thread(ThreadId::default()).and_then(|part| part.used);
    let expected = TokenUsage {
        calls: 3,
        prompt_tokens: 600,
        completion_tokens: 60,
        context_size: None,
        context_tokens: 330,
    };
    assert_eq!(
        used,
        Some(expected),
        "not the other agent's call; the turn given up and the one under way count, the context as \
         the last call measured it, its answer included"
    );
}

/// Issue 236: a notice telling the remote agent of a change of a message changes a notice of the
/// same message not given to it yet, keeping its id, and goes onto the branch where there is none -
/// so also after a call, whose branch begins anew.
#[test]
fn a_notice_changes_one_of_the_same_message_not_given_yet() {
    let thread = ThreadId::default();
    let (one, other) = (MessageId::new(), MessageId::new());
    let notice = |of: MessageId, content: &str| Message {
        notice_of: Some(of),
        ..said(content, Classification::PUBLIC)
    };
    let contents = |agent_channel: &AgentChannel| {
        let messages = agent_channel.state().record.transcript.messages(thread);
        messages.into_iter().map(|m| m.content.unwrap_or_default()).collect::<Vec<_>>()
    };
    let mut agent_channel = AgentChannel::default();
    agent_channel.give_notice(thread, notice(one, "changed"));
    agent_channel.give_notice(thread, notice(other, "taken back"));
    let pending = agent_channel.state().record.transcript.messages(thread)[0].id;

    agent_channel.give_notice(thread, notice(one, "changed again"));
    assert_eq!(
        contents(&agent_channel),
        ["changed again", "taken back"],
        "the one of the same message"
    );
    assert_eq!(
        agent_channel.state().record.transcript.messages(thread)[0].id,
        pending,
        "keeping its id"
    );

    agent_channel.start_anew(thread);
    agent_channel.give_notice(thread, notice(one, "after the call"));
    assert_eq!(contents(&agent_channel), ["after the call"], "given with the call, one of its own");
}
