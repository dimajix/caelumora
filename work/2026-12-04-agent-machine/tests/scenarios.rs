//! The scenarios of the prototype: one or more for each rule of an agent's turns that issue 667
//! asks to have exactly one place, and for the courses of issue 668.

use agent_machine::course::{Args, CREATE_PLAN, CallResult, CallStatus, Course, LoopStep, Outcome};
use agent_machine::machine::{
    Act, Activity, Announced, Config, Event, HEARD_WHILE_WORKING, Interruption, Signal, Standing,
};
use agent_machine::shell::{Answer, Shell, World};
use agent_machine::state::{ActorId, AgentState, CallId, Entry, GivenUp, ThreadId, TurnId};

const T1: ThreadId = ThreadId(1);
const T2: ThreadId = ThreadId(2);
const T3: ThreadId = ThreadId(3);
const ALICE: ActorId = ActorId(1);
const BOB: ActorId = ActorId(2);

fn config() -> Config {
    Config { max_model_calls: 8, activities: Vec::new() }
}

fn world(answers: Vec<Answer>) -> World {
    World { answers: answers.into(), approval: vec!["deploy".to_string()], ..World::default() }
}

fn start(answers: Vec<Answer>) -> Shell {
    Shell::start(config(), AgentState::default(), world(answers))
}

fn ask(thread: ThreadId, from: ActorId) -> Event {
    Event::Request { thread, from }
}

fn said(thread: ThreadId, text: &str) -> Event {
    Event::Said { thread, from: BOB, text: text.to_string() }
}

/// The turns taken over, each with whether it was cancelled.
fn finished(shell: &Shell) -> Vec<(TurnId, bool)> {
    let finished = shell.announced().into_iter().filter_map(|announced| match announced {
        Announced::TurnFinished { turn, cancelled } => Some((*turn, *cancelled)),
        _ => None,
    });
    finished.collect()
}

/// The turns given up, each with why.
fn given_up(shell: &Shell) -> Vec<(TurnId, GivenUp)> {
    let given_up = shell.announced().into_iter().filter_map(|announced| match announced {
        Announced::TurnGivenUp { turn, reason } => Some((*turn, reason.clone())),
        _ => None,
    });
    given_up.collect()
}

/// The messages it said, each with whether it was internal.
fn messages(shell: &Shell) -> Vec<(String, bool)> {
    let messages = shell.announced().into_iter().filter_map(|announced| match announced {
        Announced::Message { text, internal, .. } if !text.is_empty() => {
            Some((text.clone(), *internal))
        }
        _ => None,
    });
    messages.collect()
}

/// Where it told last that it stands.
fn standing(shell: &Shell) -> Option<Standing> {
    shell.announced().into_iter().rev().find_map(|announced| match announced {
        Announced::StateChanged(standing) => Some(*standing),
        _ => None,
    })
}

/// Where the first act `which` picks stands among the acts.
fn position(shell: &Shell, which: impl Fn(&Act) -> bool) -> usize {
    shell.acts().iter().position(which).expect("the act is among the acts")
}

/// The state stored last before the act at `at`, with nothing but what is told and the steps
/// started with it between them.
fn stored_before(shell: &Shell, at: usize) -> &AgentState {
    let before = shell.acts()[..at].iter().rev();
    let mut before =
        before.skip_while(|act| matches!(act, Act::Announced(_) | Act::RunCall { .. }));
    match before.next() {
        Some(Act::Stored(stored)) => stored,
        other => panic!("stored right before the act at {at}, not {other:?}"),
    }
}

fn entries(shell: &Shell, thread: ThreadId) -> Vec<Entry> {
    shell.state().entries(thread).cloned().collect()
}

#[test]
fn a_request_is_answered_and_its_turn_taken_over_once_stored_without_it() {
    let mut shell = start(vec![Answer::text("hello")]);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    assert!(shell.runs_step(), "its model is asked");
    shell.run();

    assert_eq!(messages(&shell), [("hello".to_string(), false)]);
    assert_eq!(finished(&shell), [(turn, false)]);
    let end = position(&shell, |act| matches!(act, Act::Announced(Announced::TurnFinished { .. })));
    assert!(stored_before(&shell, end).turn(T1).is_none(), "stored as it left it (issue 65)");
    assert_eq!(standing(&shell), Some(Standing::Idle));
}

#[test]
fn every_step_is_stored_at_the_step_before_it_runs() {
    let mut shell = start(vec![Answer::calling(&["note"]), Answer::text("done")]);
    shell.deliver(ask(T1, ALICE));
    shell.run();

    let mut steps = 0;
    for (at, act) in shell.acts().iter().enumerate() {
        let expected = match act {
            Act::RunModel { .. } => |step: &LoopStep| matches!(step, LoopStep::CallModel),
            Act::RunCall { .. } => |step: &LoopStep| matches!(step, LoopStep::Tools(_)),
            _ => continue,
        };
        let stored = stored_before(&shell, at);
        let course = stored.turn(T1).and_then(|turn| turn.course()).expect("an answer");
        assert!(expected(&course.active().step), "issue 85: stored at the step that runs");
        steps += 1;
    }
    assert_eq!(steps, 3, "two model calls and a tool step");
}

#[test]
fn the_results_of_its_calls_reach_the_model_before_it_answers_and_what_they_staged_is_committed() {
    let mut shell = start(vec![Answer::calling(&["note"]), Answer::text("done")]);
    shell.deliver(ask(T1, ALICE));
    shell.run();

    let entries = entries(&shell, T1);
    assert!(matches!(&entries[0], Entry::Said { calls, .. } if calls.len() == 1));
    assert!(matches!(
        &entries[1],
        Entry::ToolResults { results, .. } if results[0].1.outcome == Outcome::Ok
    ));
    assert!(matches!(&entries[2], Entry::Said { text, .. } if text == "done"));
    assert!(matches!(&entries[3], Entry::TakenOver { cancelled: false, .. }));
    assert!(shell.acts().iter().any(|act| matches!(act,
        Act::Committed { staged, .. } if staged == &["note".to_string()])));
}

#[test]
fn a_turn_waiting_for_a_person_is_set_aside_while_another_thread_is_answered() {
    let answers =
        vec![Answer::calling(&["deploy"]), Answer::text("in t2"), Answer::text("deployed")];
    let mut shell = start(answers);
    shell.deliver(ask(T1, ALICE));
    shell.run();
    let waiting = shell.turn_in(T1).expect("its turn waits");
    assert!(!shell.runs_step());
    assert_eq!(standing(&shell), Some(Standing::WaitingForUser));

    shell.deliver(ask(T2, BOB));
    shell.run();
    assert_eq!(messages(&shell).last(), Some(&("in t2".to_string(), false)));
    assert_eq!(standing(&shell), Some(Standing::WaitingForUser), "t1 still waits");

    let call = shell.calls_in(T1)[0].id;
    shell.deliver(Event::Decided { thread: T1, call, approved: true });
    shell.run();
    assert_eq!(messages(&shell).last(), Some(&("deployed".to_string(), false)));
    assert!(finished(&shell).contains(&(waiting, false)));
    assert_eq!(standing(&shell), Some(Standing::Idle));
}

#[test]
fn what_happens_in_the_thread_of_a_waiting_turn_waits_but_what_settles_it() {
    let answers = vec![Answer::calling(&["deploy"]), Answer::text("deployed"), Answer::text("hm?")];
    let mut shell = start(answers);
    shell.deliver(ask(T1, ALICE));
    shell.run();
    shell.deliver(said(T1, "and?"));
    shell.deliver(ask(T1, BOB));
    assert_eq!(shell.queued(), 2, "issue 602: what is said and asked there waits");

    let call = shell.calls_in(T1)[0].id;
    shell.deliver(Event::Decided { thread: T1, call, approved: true });
    shell.run();
    assert_eq!(shell.queued(), 0);
    let texts: Vec<String> = messages(&shell).into_iter().map(|(text, _)| text).collect();
    assert_eq!(texts, ["deployed", "hm?"], "then heard, and bob answered in a turn of its own");
    assert_eq!(finished(&shell).len(), 2);
}

#[test]
fn a_turn_settled_while_another_runs_goes_on_before_a_new_request() {
    let answers = vec![
        Answer::calling(&["deploy"]),
        Answer::text("t3"),
        Answer::text("t1 done"),
        Answer::text("t2"),
    ];
    let mut shell = start(answers);
    shell.deliver(ask(T1, ALICE));
    shell.run();
    shell.deliver(ask(T3, BOB));
    assert!(shell.runs_step(), "t3's model is asked");
    let call = shell.calls_in(T1)[0].id;
    shell.deliver(Event::Decided { thread: T1, call, approved: true });
    shell.deliver(ask(T2, BOB));

    shell.finish_step();
    assert!(shell.runs_step(), "t1's tools run");
    assert!(matches!(shell.acts().last(), Some(Act::RunCall { thread: T1, .. })));
    assert_eq!(shell.queued(), 1, "the request waits");
    shell.run();
    let texts: Vec<String> = messages(&shell).into_iter().map(|(text, _)| text).collect();
    assert_eq!(texts, ["t3", "t1 done", "t2"]);
}

#[test]
fn a_cancel_breaks_off_the_model_call_and_takes_the_turn_over_cancelled() {
    let mut shell = start(vec![Answer::text("never")]);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    assert!(shell.signal(Signal::Cancel(None)));
    assert!(shell.acts().contains(&Act::Abort(Interruption::TurnEnded)));
    shell.finish_step();

    assert_eq!(finished(&shell), [(turn, true)]);
    assert!(messages(&shell).is_empty());
    assert_eq!(shell.answers_left(), 1, "the call was dropped");
}

#[test]
fn a_cancel_or_a_retry_between_turns_reaches_nothing() {
    let mut shell = start(Vec::new());
    assert!(!shell.signal(Signal::Cancel(None)));
    assert!(!shell.signal(Signal::Cancel(Some(T1))));
    assert!(!shell.signal(Signal::Retry(TurnId(7))));
    assert!(!shell.signal(Signal::Wakeup), "it does not sleep");
}

#[test]
fn a_command_is_carried_out_to_its_end_and_no_cancel_reaches_it() {
    let mut shell = start(Vec::new());
    let command = "mark".to_string();
    shell.deliver(Event::Command { thread: T1, from: ALICE, command: command.clone() });
    assert!(shell.runs_step());
    assert_eq!(standing(&shell), Some(Standing::CarryingOutCommand));
    assert!(!shell.signal(Signal::Cancel(None)));
    shell.finish_step();

    assert!(shell.announced().contains(&&Announced::CommandExecuted { command }));
    assert!(shell.acts().iter().any(|act| matches!(act,
        Act::Committed { staged, .. } if staged == &["command".to_string()])));
    assert_eq!(standing(&shell), Some(Standing::Idle));
}

#[test]
fn a_stop_keeps_the_turn_where_it_stands_and_it_resumes_there() {
    let mut shell = start(vec![Answer::calling(&["note", "note"])]);
    shell.deliver(ask(T1, ALICE));
    shell.finish_step();
    assert!(matches!(shell.acts().last(), Some(Act::RunCall { .. })));
    shell.signal(Signal::Stop);
    assert!(shell.acts().contains(&Act::Abort(Interruption::Stopped)));
    shell.finish_step();
    assert!(shell.has_ended());
    assert!(finished(&shell).is_empty() && given_up(&shell).is_empty(), "issue 377");

    let stored = shell.stored().expect("stored as it ended").clone();
    let mut resumed = Shell::start(config(), stored, world(vec![Answer::text("after")]));
    resumed.run();
    let outcomes = outcomes(&resumed, T1);
    assert_eq!(outcomes, [Outcome::Interrupted, Outcome::NotExecuted], "issues 20, 377");
    assert_eq!(messages(&resumed), [("after".to_string(), false)]);
}

#[test]
fn leaving_gives_up_every_turn_and_withdraws_what_they_asked() {
    let mut shell = start(vec![Answer::calling(&["deploy"]), Answer::text("never")]);
    shell.deliver(ask(T1, ALICE));
    shell.run();
    let waiting = shell.turn_in(T1).expect("t1 waits");
    let call = shell.calls_in(T1)[0].id;
    shell.deliver(ask(T2, BOB));
    let running = shell.turn_in(T2).expect("t2 runs");
    shell.signal(Signal::End);
    shell.finish_step();

    assert!(shell.has_ended());
    let mut gave_up = given_up(&shell);
    gave_up.sort_by_key(|(turn, _)| *turn);
    assert_eq!(gave_up, [(waiting, GivenUp::Left), (running, GivenUp::Left)]);
    let withdrawn = Announced::ApprovalWithdrawn { turn: waiting, call };
    assert!(shell.announced().contains(&&withdrawn), "issue 148");
}

#[test]
fn a_retry_gives_the_running_turn_up_and_the_request_on_its_way_answers_anew() {
    let mut shell = start(vec![Answer::text("anew")]);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    assert!(shell.signal(Signal::Retry(turn)));
    shell.finish_step();
    assert_eq!(given_up(&shell), [(turn, GivenUp::Retried)]);
    assert_eq!(shell.state().threads[&T1].given_up_for, Some(turn));

    shell.deliver(Event::RetryRequested { thread: T1, from: ALICE, turn });
    shell.run();
    assert!(shell.announced().contains(&&Announced::RetryAccepted { turn }));
    assert_eq!(messages(&shell), [("anew".to_string(), false)]);
    assert_eq!(shell.state().threads[&T1].given_up_for, None);
}

#[test]
fn a_retry_of_a_waiting_turn_is_taken_up_once_the_step_that_runs_has_ended() {
    let mut shell = start(vec![Answer::calling(&["deploy"]), Answer::text("t2")]);
    shell.deliver(ask(T1, ALICE));
    shell.run();
    let waiting = shell.turn_in(T1).expect("t1 waits");
    shell.deliver(ask(T2, BOB));
    let running = shell.turn_in(T2).expect("t2 runs");
    assert!(shell.signal(Signal::Retry(waiting)));
    assert!(!shell.acts().iter().any(|act| matches!(act, Act::Abort(_))), "t2 runs on");
    shell.finish_step();

    assert_eq!(given_up(&shell), [(waiting, GivenUp::Retried)]);
    assert_eq!(finished(&shell), [(running, false)]);
}

#[test]
fn of_a_cancel_and_a_retry_the_first_wins() {
    let mut shell = start(vec![Answer::text("never")]);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    assert!(shell.signal(Signal::Cancel(None)));
    assert!(shell.signal(Signal::Retry(turn)), "it was under way all the same");
    shell.finish_step();

    assert_eq!(finished(&shell), [(turn, true)]);
    assert!(given_up(&shell).is_empty());
}

#[test]
fn a_turn_whose_channel_was_lowered_is_given_up_before_its_next_step() {
    let mut shell = start(vec![Answer::calling(&["note"])]);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.lower();
    shell.finish_step();

    assert_eq!(given_up(&shell), [(turn, GivenUp::Lowered)], "issue 141");
    assert!(!shell.acts().iter().any(|act| matches!(act, Act::RunCall { .. })));
}

#[test]
fn a_cancelled_turn_whose_channel_was_lowered_is_given_up_as_lowered() {
    let mut shell = start(vec![Answer::text("never")]);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.signal(Signal::Cancel(None));
    shell.lower();
    shell.finish_step();

    assert_eq!(given_up(&shell), [(turn, GivenUp::Lowered)]);
    assert!(finished(&shell).is_empty(), "nothing of it is taken over");
}

#[test]
fn a_failed_step_gives_up_the_turn_and_not_the_agent() {
    let mut shell = start(Vec::new());
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.finish_step();
    let failed = GivenUp::Failed("the model is unreachable".to_string());
    assert_eq!(given_up(&shell), [(turn, failed)], "issue 02");

    let command = "mark".to_string();
    shell.deliver(Event::Command { thread: T1, from: ALICE, command: command.clone() });
    shell.run();
    assert!(shell.announced().contains(&&Announced::CommandExecuted { command }));
}

#[test]
fn the_model_is_asked_at_most_as_often_as_a_turn_may() {
    let config = Config { max_model_calls: 2, ..config() };
    let answers = vec![Answer::calling(&["note"]), Answer::calling(&["note"]), Answer::text("x")];
    let mut shell = Shell::start(config, AgentState::default(), world(answers));
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.run();

    assert_eq!(given_up(&shell), [(turn, GivenUp::CallLimit)], "issue 411");
    assert_eq!(shell.answers_left(), 1);
}

#[test]
fn each_step_of_a_plan_may_ask_the_model_as_often_as_a_turn() {
    let config = Config { max_model_calls: 2, ..config() };
    let answers = vec![
        Answer::planning(&[&["a", "b"]]),
        Answer::calling(&["note"]),
        Answer::text("a done"),
        Answer::text("b done"),
        Answer::text("final"),
    ];
    let mut shell = Shell::start(config, AgentState::default(), world(answers));
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.run();

    assert!(given_up(&shell).is_empty(), "issue 412: each step counts on its own");
    assert_eq!(finished(&shell), [(turn, false)]);
    let plan: Vec<&Announced> = shell
        .announced()
        .into_iter()
        .filter(|announced| {
            matches!(
                announced,
                Announced::PlanStepStarted { .. } | Announced::PlanStepFinished { .. }
            )
        })
        .collect();
    assert_eq!(
        plan,
        [
            &Announced::PlanStepStarted { turn, index: 0, total: 2 },
            &Announced::PlanStepFinished { turn, index: 0, total: 2 },
            &Announced::PlanStepStarted { turn, index: 1, total: 2 },
            &Announced::PlanStepFinished { turn, index: 1, total: 2 },
        ]
    );
    let expected =
        [("a done".to_string(), true), ("b done".to_string(), true), ("final".to_string(), false)];
    assert_eq!(messages(&shell), expected, "the steps internal, the final answer not");
}

#[test]
fn a_plan_is_adopted_after_the_tool_message_of_its_call() {
    let answers = vec![Answer::planning(&[&["a"]]), Answer::text("a done"), Answer::text("final")];
    let mut shell = start(answers);
    shell.deliver(ask(T1, ALICE));
    shell.run();

    let entries = entries(&shell, T1);
    assert!(matches!(&entries[0], Entry::Said { internal: false, calls, .. } if calls.len() == 1));
    assert!(
        matches!(&entries[1], Entry::ToolResults { internal: false, .. }),
        "the result of create_plan is classified as the message that made it"
    );
    assert!(matches!(&entries[2], Entry::Prompt(text) if text == "work on step 1 of 1: a"));
    assert!(matches!(&entries[3], Entry::Said { text, internal: true, .. } if text == "a done"));
    assert!(matches!(&entries[4], Entry::Prompt(_)), "the instruction to finalize");
    assert!(matches!(&entries[5], Entry::Said { text, internal: false, .. } if text == "final"));
    let results =
        position(&shell, |act| matches!(act, Act::Announced(Announced::ToolResults { .. })));
    let started =
        position(&shell, |act| matches!(act, Act::Announced(Announced::PlanStepStarted { .. })));
    assert!(results < started);
}

#[test]
fn steps_added_to_a_finalizing_plan_are_worked_on() {
    let answers = vec![
        Answer::planning(&[&["a"]]),
        Answer::text("a done"),
        Answer::planning(&[&["more"]]),
        Answer::text("more done"),
        Answer::text("final"),
    ];
    let mut shell = start(answers);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.run();

    let started = Announced::PlanStepStarted { turn, index: 1, total: 2 };
    assert!(shell.announced().contains(&&started));
    assert_eq!(messages(&shell).last(), Some(&("final".to_string(), false)));
}

#[test]
fn plans_of_one_step_count_together_against_the_size_of_a_plan() {
    let fifteen: Vec<String> = (0..15).map(|n| format!("s{n}")).collect();
    let ten: Vec<String> = (0..10).map(|n| format!("t{n}")).collect();
    let fifteen: Vec<&str> = fifteen.iter().map(String::as_str).collect();
    let ten: Vec<&str> = ten.iter().map(String::as_str).collect();
    let mut shell = start(vec![Answer::planning(&[&fifteen, &ten])]);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    for _ in 0..3 {
        shell.finish_step(); // the model, then each call
    }

    assert_eq!(outcomes(&shell, T1), [Outcome::Ok, Outcome::Failed]);
    let started = Announced::PlanStepStarted { turn, index: 0, total: 15 };
    assert!(shell.announced().contains(&&started));
}

#[test]
fn a_tool_that_ends_the_turn_ends_it_without_asking_the_model_again() {
    let mut shell = start(vec![Answer::calling(&["stop"]), Answer::text("awake again")]);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.run();
    assert_eq!(finished(&shell), [(turn, false)]);
    assert_eq!(shell.answers_left(), 1);
    assert_eq!(standing(&shell), Some(Standing::Sleeping));
    assert!(shell.stored().is_some_and(|stored| stored.asleep));

    shell.deliver(ask(T1, BOB));
    assert!(!shell.runs_step(), "asleep, it answers no request");
    assert!(shell.signal(Signal::Wakeup));
    shell.deliver(ask(T1, BOB));
    shell.run();
    assert_eq!(messages(&shell).last(), Some(&("awake again".to_string(), false)));
}

/// A state whose branch of `T1` holds `entries` heard entries.
fn having_heard(entries: usize) -> AgentState {
    let mut state = AgentState::default();
    for n in 0..entries {
        state.transcript.push((T1, Entry::Heard(format!("heard {n}"))));
    }
    state
}

fn compacting() -> Config {
    let compact = Activity { id: "compact".to_string(), due_above: 2 };
    Config { activities: vec![compact], ..config() }
}

#[test]
fn an_activity_due_before_a_call_is_carried_out_first_and_stored_before_it_is_announced() {
    let mut shell = Shell::start(compacting(), having_heard(3), world(vec![Answer::text("ok")]));
    shell.deliver(ask(T1, ALICE));
    assert!(matches!(shell.acts().last(), Some(Act::RunActivity { .. })));
    assert_eq!(standing(&shell), Some(Standing::Busy));
    shell.finish_step();
    assert!(matches!(shell.acts().last(), Some(Act::RunModel { .. })), "then the call");

    let finished =
        position(&shell, |act| matches!(act, Act::Announced(Announced::ActivityFinished { .. })));
    let stored = stored_before(&shell, finished);
    let course: &Course = stored.turn(T1).and_then(|turn| turn.course()).expect("an answer");
    assert_eq!(course.active().activities_tried, ["compact"], "issue 405");
    assert!(matches!(course.active().step, LoopStep::CallModel));
    shell.run();
    assert_eq!(messages(&shell), [("ok".to_string(), false)]);
}

#[test]
fn an_activity_cut_short_by_a_stop_is_carried_out_again_as_the_turn_resumes() {
    let mut shell = Shell::start(compacting(), having_heard(3), world(Vec::new()));
    shell.deliver(ask(T1, ALICE));
    shell.signal(Signal::Stop);
    shell.finish_step();
    assert!(shell.has_ended());

    let stored = shell.stored().expect("stored as it ended").clone();
    let resumed = Shell::start(compacting(), stored, world(Vec::new()));
    assert!(matches!(resumed.acts().last(), Some(Act::RunActivity { .. })));
}

#[test]
fn what_is_said_in_its_thread_during_a_turn_is_heard_before_its_next_model_call() {
    let mut shell = start(vec![Answer::calling(&["note"]), Answer::text("done")]);
    shell.deliver(ask(T1, ALICE));
    shell.finish_step();
    shell.deliver(said(T1, "also this"));
    shell.deliver(said(T2, "elsewhere"));
    assert_eq!(shell.queued(), 2, "nothing is taken while a step runs");
    shell.finish_step();
    assert_eq!(shell.queued(), 1, "what was said elsewhere waits for the turn's end");

    let entries = entries(&shell, T1);
    let heard = entries.iter().position(|entry| entry == &Entry::Heard("also this".to_string()));
    let told =
        entries.iter().position(|entry| entry == &Entry::Prompt(HEARD_WHILE_WORKING.to_string()));
    assert!(heard.is_some() && told == heard.map(|at| at + 1), "issue 431");
    shell.run();
    assert_eq!(shell.queued(), 0);
    assert!(shell.state().entries(T2).any(|entry| entry == &Entry::Heard("elsewhere".to_string())));
}

#[test]
fn what_is_given_during_a_tool_step_is_written_after_its_tool_message() {
    let mut shell = start(vec![Answer::calling(&["read"]), Answer::text("done")]);
    shell.deliver(ask(T1, ALICE));
    shell.run();

    let entries = entries(&shell, T1);
    assert!(matches!(&entries[1], Entry::ToolResults { .. }));
    assert!(matches!(&entries[2], Entry::Noted(_)), "issue 389");
}

#[test]
fn a_request_right_after_a_turn_in_its_authority_is_answered_by_it() {
    let mut shell = start(vec![Answer::text("one"), Answer::text("two")]);
    shell.deliver(ask(T1, ALICE));
    shell.deliver(ask(T1, ALICE));
    shell.run();
    assert_eq!(finished(&shell).len(), 1, "issue 567: dropped");

    shell.deliver(ask(T1, BOB));
    shell.run();
    assert_eq!(finished(&shell).len(), 2, "another's request begins a turn");
}

#[test]
fn resuming_asks_again_for_the_approvals_its_turns_wait_for() {
    let mut shell = start(vec![Answer::calling(&["deploy"])]);
    shell.deliver(ask(T1, ALICE));
    shell.run();
    let turn = shell.turn_in(T1).expect("t1 waits");
    let call = shell.calls_in(T1)[0].id;
    let stored = shell.stored().expect("stored").clone();

    let resumed = Shell::start(config(), stored, world(Vec::new()));
    assert!(resumed.announced().contains(&&Announced::ApprovalRequested { turn, call }));
    assert_eq!(standing(&resumed), Some(Standing::WaitingForUser), "issue 172");
}

#[test]
fn a_user_interrupts_the_call_that_runs_and_the_step_goes_on_without_what_it_did() {
    let mut shell = start(vec![Answer::calling(&["note", "read"]), Answer::text("done")]);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.finish_step();
    let calls = shell.calls_in(T1);
    assert!(!shell.signal(Signal::InterruptCall(TurnId(99), calls[0].id)), "another turn's");
    assert!(!shell.signal(Signal::InterruptCall(turn, CallId(99))), "no such call");
    assert!(shell.signal(Signal::InterruptCall(turn, calls[0].id)));
    assert!(shell.acts().contains(&Act::AbortCall(calls[0].id)));
    shell.run();

    assert_eq!(outcomes(&shell, T1), [Outcome::Interrupted, Outcome::Ok], "issue 276");
    assert_eq!(finished(&shell), [(turn, false)]);
    assert!(
        shell
            .acts()
            .iter()
            .any(|act| matches!(act, Act::Committed { staged, .. } if staged.is_empty())),
        "the note of the call broken off is not kept"
    );
}

#[test]
fn a_user_interrupts_a_call_still_to_run_and_it_is_skipped() {
    let mut shell = start(vec![Answer::calling(&["note", "read"]), Answer::text("done")]);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.finish_step();
    let calls = shell.calls_in(T1);
    assert!(shell.signal(Signal::InterruptCall(turn, calls[1].id)));
    assert!(!shell.acts().iter().any(|act| matches!(act, Act::Abort(_))), "the note runs on");
    shell.run();

    assert_eq!(outcomes(&shell, T1), [Outcome::Ok, Outcome::NotExecuted]);
    assert!(!entries(&shell, T1).iter().any(|entry| matches!(entry, Entry::Noted(_))));
    assert_eq!(finished(&shell), [(turn, false)]);
}

#[test]
fn a_command_turn_stored_under_way_is_dropped_as_it_resumes() {
    let mut shell = start(Vec::new());
    shell.deliver(Event::Command { thread: T1, from: ALICE, command: "mark".to_string() });
    let Some(Act::Stored(stored)) =
        shell.acts().iter().rev().find(|act| matches!(act, Act::Stored(_)))
    else {
        panic!("stored before it is carried out");
    };
    assert!(stored.turn(T1).is_some());

    let resumed = Shell::start(config(), stored.clone(), world(Vec::new()));
    assert!(resumed.state().turn(T1).is_none(), "issue 299: dropped unanswered");
    assert!(!resumed.runs_step());
}

#[test]
fn asleep_it_carries_out_a_command_and_stays_asleep() {
    let mut state = AgentState::default();
    state.asleep = true;
    let mut shell = Shell::start(config(), state, world(Vec::new()));
    shell.deliver(Event::Command { thread: T1, from: ALICE, command: "mark".to_string() });
    assert_eq!(standing(&shell), Some(Standing::Sleeping));
    shell.finish_step();
    assert_eq!(standing(&shell), Some(Standing::Sleeping));
    assert!(shell.stored().is_some_and(|stored| stored.asleep));
}

#[test]
fn a_cancel_of_a_waiting_turn_ends_it_from_where_it_waits_once_the_step_that_runs_has_ended() {
    let mut shell = start(vec![Answer::calling(&["deploy"]), Answer::text("t2")]);
    shell.deliver(ask(T1, ALICE));
    shell.run();
    let waiting = shell.turn_in(T1).expect("t1 waits");
    let call = shell.calls_in(T1)[0].id;
    shell.deliver(ask(T2, BOB));
    let running = shell.turn_in(T2).expect("t2 runs");
    assert!(shell.signal(Signal::Cancel(Some(T1))));
    shell.finish_step();

    // Decided at once, taken over once the agent comes to it: after the turn it works on.
    assert_eq!(finished(&shell), [(running, false), (waiting, true)]);
    let withdrawn = Announced::ApprovalWithdrawn { turn: waiting, call };
    assert!(shell.announced().contains(&&withdrawn));
    let entries = entries(&shell, T1);
    assert!(
        entries.iter().any(|entry| matches!(entry, Entry::ToolResults { results, .. }
            if results[0].1.outcome == Outcome::NotExecuted)),
        "no call stays without its answer"
    );
}

#[test]
fn a_stop_while_nothing_runs_ends_the_run_at_once() {
    let mut shell = start(vec![Answer::calling(&["deploy"])]);
    shell.deliver(ask(T1, ALICE));
    shell.run();
    shell.signal(Signal::Stop);

    assert!(shell.has_ended());
    assert!(given_up(&shell).is_empty() && finished(&shell).is_empty());
    assert!(shell.stored().is_some_and(|stored| stored.turn(T1).is_some()), "kept to resume");
}

/// A world whose steps end as they would have, also when broken off: the abort came as they ended.
fn racing(answers: Vec<Answer>) -> World {
    World { ends_despite_abort: true, ..world(answers) }
}

/// The results of the calls of the turns in `thread`, step by step in the order the calls were
/// made.
fn results(shell: &Shell, thread: ThreadId) -> Vec<CallResult> {
    let results = shell.state().entries(thread).filter_map(|entry| match entry {
        Entry::ToolResults { results, .. } => Some(results.iter().map(|(_, r)| r.clone())),
        _ => None,
    });
    results.flatten().collect()
}

fn outcomes(shell: &Shell, thread: ThreadId) -> Vec<Outcome> {
    results(shell, thread).into_iter().map(|result| result.outcome).collect()
}

#[test]
fn a_cancel_as_the_final_answer_comes_takes_the_turn_over_cancelled() {
    let mut shell = Shell::start(config(), AgentState::default(), racing(vec![Answer::text("x")]));
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    assert!(shell.signal(Signal::Cancel(None)));
    shell.finish_step();

    assert_eq!(messages(&shell), [("x".to_string(), false)], "it was said");
    assert_eq!(finished(&shell), [(turn, true)]);
}

#[test]
fn a_retry_or_leaving_as_the_final_answer_comes_gives_the_turn_up() {
    for (signal, reason) in [(None, GivenUp::Retried), (Some(Signal::End), GivenUp::Left)] {
        let world = racing(vec![Answer::text("x")]);
        let mut shell = Shell::start(config(), AgentState::default(), world);
        shell.deliver(ask(T1, ALICE));
        let turn = shell.turn_in(T1).expect("a turn began");
        shell.signal(signal.unwrap_or(Signal::Retry(turn)));
        shell.finish_step();
        assert_eq!(given_up(&shell), [(turn, reason)]);
        assert!(finished(&shell).is_empty());
    }
}

#[test]
fn a_stop_as_the_final_answer_comes_keeps_its_decided_end_which_resuming_takes_over() {
    let mut shell = Shell::start(config(), AgentState::default(), racing(vec![Answer::text("x")]));
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.signal(Signal::Stop);
    shell.finish_step();
    assert!(shell.has_ended() && finished(&shell).is_empty());
    let stored = shell.stored().expect("stored").clone();
    assert!(stored.turn(T1).and_then(|turn| turn.ending()).is_some(), "its end is decided");

    let resumed = Shell::start(config(), stored, world(Vec::new()));
    assert_eq!(finished(&resumed), [(turn, false)], "issue 85: taken over, not asked again");
}

#[test]
fn a_cancel_as_calls_waiting_for_a_person_come_withdraws_what_they_asked() {
    let world = racing(vec![Answer::calling(&["deploy"])]);
    let mut shell = Shell::start(config(), AgentState::default(), world);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.signal(Signal::Cancel(None));
    shell.finish_step();

    let requested = shell.announced().into_iter().find_map(|announced| match announced {
        Announced::ApprovalRequested { call, .. } => Some(*call),
        _ => None,
    });
    let call = requested.expect("its approval was asked for");
    assert!(shell.announced().contains(&&Announced::ApprovalWithdrawn { turn, call }));
    assert_eq!(finished(&shell), [(turn, true)]);
    assert_eq!(outcomes(&shell, T1), [Outcome::NotExecuted]);
}

#[test]
fn a_cancel_as_a_call_ends_keeps_what_it_did_and_runs_no_further_call() {
    let world = racing(vec![Answer::calling(&["note", "read"])]);
    let mut shell = Shell::start(config(), AgentState::default(), world);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.finish_step();
    shell.signal(Signal::Cancel(None));
    shell.finish_step();

    assert_eq!(finished(&shell), [(turn, true)]);
    assert_eq!(outcomes(&shell, T1), [Outcome::Ok, Outcome::NotExecuted]);
    assert!(shell.acts().iter().any(|act| matches!(act,
        Act::Committed { staged, .. } if staged == &["note".to_string()])));
}

#[test]
fn a_stop_as_an_activity_ends_keeps_what_it_did_and_resuming_calls_the_model() {
    let mut shell = Shell::start(compacting(), having_heard(3), racing(Vec::new()));
    shell.deliver(ask(T1, ALICE));
    shell.signal(Signal::Stop);
    shell.finish_step();
    let stored = shell.stored().expect("stored").clone();

    let resumed = Shell::start(compacting(), stored, world(Vec::new()));
    assert!(matches!(resumed.acts().last(), Some(Act::RunModel { .. })));
}

#[test]
fn a_turn_cancelled_while_it_waits_and_the_agent_sleeps_is_taken_over_at_once() {
    let answers = vec![Answer::calling(&["deploy"]), Answer::calling(&["stop"])];
    let mut shell = start(answers);
    shell.deliver(ask(T1, ALICE));
    shell.run();
    let waiting = shell.turn_in(T1).expect("t1 waits");
    shell.deliver(ask(T2, BOB));
    shell.run();
    assert_eq!(standing(&shell), Some(Standing::Sleeping));

    assert!(shell.signal(Signal::Cancel(Some(T1))));
    assert!(finished(&shell).contains(&(waiting, true)), "no wakeup needed");
    assert_eq!(standing(&shell), Some(Standing::Sleeping));
}

#[test]
fn what_is_said_as_a_turn_gives_its_final_answer_is_heard_after_it_and_answered_anew() {
    let mut shell = start(vec![Answer::text("one"), Answer::text("two")]);
    shell.deliver(ask(T1, ALICE));
    shell.deliver(said(T1, "wait"));
    shell.deliver(ask(T1, ALICE));
    shell.run();

    let texts: Vec<String> = messages(&shell).into_iter().map(|(text, _)| text).collect();
    assert_eq!(texts, ["one", "two"], "what bob said came between: alice is answered anew");
}

#[test]
fn a_wakeup_is_stored() {
    let mut shell = start(vec![Answer::calling(&["stop"])]);
    shell.deliver(ask(T1, ALICE));
    shell.run();
    assert!(shell.signal(Signal::Wakeup));

    assert!(shell.stored().is_some_and(|stored| !stored.asleep));
    assert_eq!(standing(&shell), Some(Standing::Idle));
}

#[test]
fn each_result_is_stored_as_its_call_ends() {
    let mut shell = start(vec![Answer::calling(&["note", "read"]), Answer::text("done")]);
    shell.deliver(ask(T1, ALICE));
    shell.finish_step();
    shell.finish_step();
    assert!(matches!(shell.acts().last(), Some(Act::RunCall { .. })), "the second call runs");

    assert!(outcomes(&shell, T1).is_empty(), "the tool message is written as the step ends");
    let stored = shell.stored().expect("stored before the second call");
    let course = stored.turn(T1).and_then(|turn| turn.course()).expect("an answer");
    let LoopStep::Tools(step) = &course.active().step else { panic!("in its tool step") };
    assert!(step.calls[0].succeeded());
    assert_eq!(step.calls[1].status, CallStatus::Running, "stored as running before it starts");
}

#[test]
fn a_call_cut_off_while_it_runs_may_have_had_its_effect_as_the_turn_resumes() {
    let mut shell = start(vec![Answer::calling(&["note", "read"])]);
    shell.deliver(ask(T1, ALICE));
    shell.finish_step();
    let cut_off = shell.stored().expect("stored before the first call").clone();

    let mut resumed = Shell::start(config(), cut_off, world(vec![Answer::text("after")]));
    resumed.run();
    assert_eq!(outcomes(&resumed, T1), [Outcome::Unknown, Outcome::NotExecuted], "issue 20");
    assert_eq!(messages(&resumed), [("after".to_string(), false)]);
}

#[test]
fn a_later_call_sees_what_an_earlier_one_staged() {
    let answers = vec![Answer::calling(&["note", "count_notes"]), Answer::text("done")];
    let mut shell = start(answers);
    shell.deliver(ask(T1, ALICE));
    shell.run();

    let texts: Vec<String> = results(&shell, T1).into_iter().map(|result| result.text).collect();
    assert_eq!(texts, ["noted", "notes staged: 1"]);
}

#[test]
fn what_a_call_broken_off_would_have_given_is_not_written() {
    let mut shell = start(vec![Answer::calling(&["read"])]);
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.finish_step();
    shell.signal(Signal::Cancel(None));
    shell.finish_step();

    assert_eq!(finished(&shell), [(turn, true)]);
    assert_eq!(outcomes(&shell, T1), [Outcome::Interrupted]);
    assert!(!entries(&shell, T1).iter().any(|entry| matches!(entry, Entry::Noted(_))));
}

/// A world whose tools say what their calls read and write.
fn declaring(answers: Vec<Answer>) -> World {
    World { declares: true, ..world(answers) }
}

fn read_file(path: &str) -> (&'static str, Args) {
    ("read_file", Args::Path(path.to_string()))
}

fn write_file(path: &str) -> (&'static str, Args) {
    ("write_file", Args::Path(path.to_string()))
}

fn plain(tool: &'static str) -> (&'static str, Args) {
    (tool, Args::None)
}

fn started(answers: Vec<Answer>, world: fn(Vec<Answer>) -> World) -> (Shell, Vec<CallId>) {
    let mut shell = Shell::start(config(), AgentState::default(), world(answers));
    shell.deliver(ask(T1, ALICE));
    shell.finish_step();
    let calls = shell.calls_in(T1).iter().map(|call| call.id).collect();
    (shell, calls)
}

#[test]
fn reads_run_together_and_a_write_to_what_they_read_waits_for_them() {
    let calls = vec![read_file("a"), read_file("b"), plain("shell")];
    let (mut shell, c) = started(vec![Answer::making(calls), Answer::text("done")], declaring);
    assert_eq!(shell.running_calls(), [c[0], c[1]], "the shell writes what they read");

    shell.finish_call(c[1]);
    let stored = shell.stored().expect("stored as the second ended");
    let course = stored.turn(T1).and_then(|turn| turn.course()).expect("an answer");
    let LoopStep::Tools(step) = &course.active().step else { panic!("in its tool step") };
    assert_eq!(step.calls[0].status, CallStatus::Running);
    assert!(step.calls[1].succeeded(), "stored while the first still runs");
    assert_eq!(shell.running_calls(), [c[0]]);

    shell.finish_call(c[0]);
    assert_eq!(shell.running_calls(), [c[2]], "then the shell, alone");
    shell.run();
    assert_eq!(outcomes(&shell, T1), [Outcome::Ok, Outcome::Ok, Outcome::Ok], "in call order");
    assert_eq!(messages(&shell), [("done".to_string(), false)]);
}

#[test]
fn a_write_runs_before_the_later_calls_it_conflicts_with() {
    let calls = vec![plain("shell"), read_file("a"), read_file("b")];
    let (mut shell, c) = started(vec![Answer::making(calls)], declaring);
    assert_eq!(shell.running_calls(), [c[0]]);
    shell.finish_step();
    assert_eq!(shell.running_calls(), [c[1], c[2]]);
}

#[test]
fn writes_to_different_files_run_together() {
    let calls = vec![write_file("a"), write_file("b")];
    let (shell, c) = started(vec![Answer::making(calls)], declaring);
    assert_eq!(shell.running_calls(), [c[0], c[1]]);
}

#[test]
fn a_call_runs_past_an_earlier_one_it_does_not_conflict_with() {
    let calls = vec![write_file("a"), read_file("b"), read_file("a")];
    let (mut shell, c) = started(vec![Answer::making(calls)], declaring);
    assert_eq!(shell.running_calls(), [c[0], c[1]], "the read of a waits for its write");
    shell.finish_call(c[0]);
    assert_eq!(shell.running_calls(), [c[1], c[2]], "started while the read of b runs");
}

#[test]
fn a_later_call_does_not_overtake_an_earlier_one_it_conflicts_with_that_waits_for_a_person() {
    let approving =
        |answers| World { approval: vec!["write_file".to_string()], ..declaring(answers) };
    let calls = vec![write_file("a"), read_file("b"), read_file("a")];
    let (mut shell, c) = started(vec![Answer::making(calls), Answer::text("done")], approving);
    assert_eq!(shell.running_calls(), [c[1]], "the read of a waits for the write it follows");
    shell.finish_step();
    assert!(!shell.runs_step());
    assert_eq!(standing(&shell), Some(Standing::WaitingForUser));

    shell.deliver(Event::Decided { thread: T1, call: c[0], approved: true });
    assert_eq!(shell.running_calls(), [c[0]]);
    shell.finish_step();
    assert_eq!(shell.running_calls(), [c[2]]);
    shell.run();
    assert_eq!(outcomes(&shell, T1), [Outcome::Ok, Outcome::Ok, Outcome::Ok]);
}

#[test]
fn a_cancel_breaks_off_every_call_that_runs_and_the_turn_ends_once_all_have_ended() {
    let calls = vec![read_file("a"), read_file("b"), plain("shell")];
    let mut shell =
        Shell::start(config(), AgentState::default(), declaring(vec![Answer::making(calls)]));
    shell.deliver(ask(T1, ALICE));
    let turn = shell.turn_in(T1).expect("a turn began");
    shell.finish_step();
    assert!(shell.signal(Signal::Cancel(None)));
    shell.finish_step();
    assert!(finished(&shell).is_empty(), "one call still runs");
    shell.finish_step();

    assert_eq!(finished(&shell), [(turn, true)]);
    let expected = [Outcome::Interrupted, Outcome::Interrupted, Outcome::NotExecuted];
    assert_eq!(outcomes(&shell, T1), expected, "nothing more starts once its end is decided");
}

#[test]
fn calls_cut_off_while_they_run_together_may_each_have_had_their_effect() {
    let calls = vec![read_file("a"), read_file("b"), plain("shell")];
    let (shell, _) = started(vec![Answer::making(calls)], declaring);
    let cut_off = shell.stored().expect("stored as they started").clone();

    let mut resumed = Shell::start(config(), cut_off, world(vec![Answer::text("after")]));
    resumed.run();
    let expected = [Outcome::Unknown, Outcome::Unknown, Outcome::NotExecuted];
    assert_eq!(outcomes(&resumed, T1), expected, "issue 20");
}

#[test]
fn a_listing_after_a_note_in_one_answer_waits_for_it_and_sees_it() {
    let calls = vec![plain("note"), plain("count_notes"), plain("count_notes")];
    let answers = vec![Answer::making(calls), Answer::text("done")];
    let (mut shell, c) = started(answers, declaring);
    assert_eq!(shell.running_calls(), [c[0]]);
    shell.finish_step();
    assert_eq!(shell.running_calls(), [c[1], c[2]], "two listings run together");
    shell.run();

    let texts: Vec<String> = results(&shell, T1).into_iter().map(|result| result.text).collect();
    assert_eq!(texts, ["noted", "notes staged: 1", "notes staged: 1"]);
}

#[test]
fn plans_of_one_answer_conflict_on_the_turn_s_plan_and_count_together() {
    let fifteen: Vec<String> = (0..15).map(|n| format!("s{n}")).collect();
    let ten: Vec<String> = (0..10).map(|n| format!("t{n}")).collect();
    let answer =
        Answer::making(vec![(CREATE_PLAN, Args::Plan(fifteen)), (CREATE_PLAN, Args::Plan(ten))]);
    let (mut shell, c) = started(vec![answer], declaring);
    assert_eq!(shell.running_calls(), [c[0]]);
    shell.finish_step();
    shell.finish_step();
    assert_eq!(outcomes(&shell, T1), [Outcome::Ok, Outcome::Failed]);
}

#[test]
fn a_user_interrupts_one_of_the_calls_that_run_together_and_the_others_run_on() {
    let calls = vec![read_file("a"), read_file("b")];
    let (mut shell, c) = started(vec![Answer::making(calls), Answer::text("done")], declaring);
    let turn = shell.turn_in(T1).expect("a turn under way");
    assert!(shell.signal(Signal::InterruptCall(turn, c[1])));
    shell.run();

    assert_eq!(outcomes(&shell, T1), [Outcome::Ok, Outcome::Interrupted]);
    assert_eq!(finished(&shell), [(turn, false)]);
}
