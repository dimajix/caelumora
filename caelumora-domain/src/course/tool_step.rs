//! The calls of the model's last answer as a step of a turn (`ToolStep`, issue 83), and how each
//! goes from waiting for a person or being ready to its result: decided, answered, declined, left
//! unanswered, started, recorded, skipped, abandoned, or answered as its turn is resumed (issue
//! 687).
//!
//! A call that does not run is answered by a fixed text of its agent's, labelled as its turn
//! (`UnrunResults`): what the model is told, and why (`Unrun`), is the agent's to word, which
//! hands it in. Whether a call may run at all, and whether a person is asked, is decided as the
//! agent admits it (`ToolExecutor::admit`), which gives the step each call in the status admitted.

use crate::actor::{ActorEvent, ActorId, ActorState};
use crate::approval::{ApprovalDecision, ApprovalStatus};
use crate::confidentiality::Classification;
use crate::context::KnowledgeRef;
use crate::inquiry::InquiryId;
use crate::message::{Message, MessageId};
use crate::question::{GivenAnswers, QuestionError, Response};
use crate::tool::{ToolCall, ToolCallResult, ToolCallState, ToolCallStatus, ToolResultStatus};
use crate::transcript::TranscriptEntry;
use crate::turn::GivenUpReason;
use chrono::Utc;
use serde::{Deserialize, Serialize};

/// A tool step (issue 83): the calls of the model's last answer, with their approvals and
/// results, and what came to the turn while they had no results yet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolStep {
    /// Read by `message`.
    pub(crate) message: MessageId,
    /// Changed by its transitions alone (issue 687), read by `calls`.
    pub(crate) calls: Vec<ToolCallState>,
    /// What came to the turn while its calls had no results, in order: written after the step's
    /// tool message, since nothing may stand between calls and their results (issue 389).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) after_step: Vec<AfterStep>,
}

/// What came to a turn while the calls of its step ran, put aside to be written after the step's
/// tool message (`ToolStep::after_step`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AfterStep {
    /// A message it was given to read, with the knowledge it is, if it is
    /// knowledge (`AgentChannel::given`, issue 389).
    Given { message: Message, knowledge: Option<KnowledgeRef> },
    /// A brief it was given (`AgentChannel::given_brief`, issue 619) - none is known to come
    /// during a step, which the delegation's order of briefs rules out.
    Brief { message: Message },
    /// Who joined or left, as the transcript notes it (`AgentChannel::note_announced`, issues
    /// 408, 482), or a change of a message of the whole channel
    /// (`AgentChannel::record_change`, issue 602).
    Noted { entry: TranscriptEntry },
}

/// Why a call of a tool step ends without its tool's result, which decides what its model is told
/// (issues 15, 57).
#[derive(Debug, Clone, Copy)]
pub enum Unrun<'a> {
    /// A person denied it (issue 13).
    Denied,
    /// Nobody could decide on it: its channel has no approver (issue 610), nobody taking part may
    /// approve its agent's calls, or its agent left before anyone decided
    /// (`ApprovalStatus::Unapprovable`, issues 14, 46).
    Unapprovable,
    /// Nobody decided on it in time.
    TimedOut,
    /// A person declined to answer its questions (issue 165).
    Declined,
    /// Nobody asked its questions is left to answer them: they left the channel (issue 482).
    Unanswered,
    /// A user, called `by`, interrupted it before it ran (issue 276).
    Skipped { by: &'a str },
    /// Its turn ended before it ran (issue 148), as `TurnEnd` says.
    Abandoned(TurnEnd<'a>),
    /// It was to run, but had not started when its agent was loaded again (issues 75, 377).
    NotExecuted,
    /// It ran when its agent was cut off (issue 20): it may have taken effect.
    CutOff,
}

/// Why a turn ended with calls that never ran (issue 148), as the model is told it.
#[derive(Debug, Clone, Copy)]
pub enum TurnEnd<'a> {
    /// It was taken over as it stood, cancelled or not.
    Committed { cancelled: bool },
    /// It was given up for its reason.
    GivenUp(&'a GivenUpReason),
}

/// The results of the calls of a step that do not run (issue 687): worded by their agent - what
/// its model is told of why, in the variant its turn was begun with (issue 57) -, labelled as
/// their turn, since a fixed text is written as the turn (issue 168).
pub struct UnrunResults {
    label: Classification,
    words: Box<dyn Fn(&Unrun<'_>) -> String>,
}

impl Unrun<'_> {
    /// The status a call ended so is recorded with.
    pub fn status(&self) -> ToolResultStatus {
        match self {
            Unrun::Denied | Unrun::Unapprovable => ToolResultStatus::Denied,
            Unrun::TimedOut => ToolResultStatus::TimedOut,
            Unrun::Declined => ToolResultStatus::Declined,
            Unrun::Unanswered
            | Unrun::Skipped { .. }
            | Unrun::Abandoned(_)
            | Unrun::NotExecuted => ToolResultStatus::NotExecuted,
            Unrun::CutOff => ToolResultStatus::Interrupted,
        }
    }
}

impl UnrunResults {
    /// Calls answered with what `words` says of why, classified `label`.
    pub fn new(label: Classification, words: impl Fn(&Unrun<'_>) -> String + 'static) -> Self {
        Self { label, words: Box::new(words) }
    }

    /// The result of `call`, which does not run because of `why`.
    fn result(&self, call: &ToolCall, why: Unrun<'_>) -> ToolCallResult {
        ToolCallResult::of(call, why.status(), (self.words)(&why), self.label.clone())
    }
}

impl ToolStep {
    /// The step of `calls`, carried by `message`, with nothing put aside yet.
    pub fn new(message: MessageId, calls: Vec<ToolCallState>) -> Self {
        Self { message, calls, after_step: Vec::new() }
    }

    /// The message of the turn that carries its calls (issue 557): what a call that opens a thread
    /// hangs it at.
    pub fn message(&self) -> MessageId {
        self.message
    }

    /// Its calls, in the order the model made them.
    pub fn calls(&self) -> &[ToolCallState] {
        &self.calls
    }

    /// What came to its turn while its calls ran, put aside to be written after its tool message
    /// (issue 389), in the order it came.
    pub fn after_step(&self) -> &[AfterStep] {
        &self.after_step
    }

    /// Puts `came` aside, which came to its turn while its calls ran, to be written after its tool
    /// message (issue 389): nothing may stand between calls and their results.
    pub fn put_aside(&mut self, came: AfterStep) {
        self.after_step.push(came);
    }

    /// The step taken apart as it is collected (issue 688): its calls, for the course to read, and
    /// what came to its turn while they ran, to be written after its tool message.
    pub fn into_parts(self) -> (Vec<ToolCallState>, Vec<AfterStep>) {
        (self.calls, self.after_step)
    }

    /// Records the decision on the approval `id`, with `decided_by`, whose answers made it (issue
    /// 419), kept with the call into its result: an approved call asks its questions, if it has
    /// any, under an id of their own, or may run; one denied, timed out or unapprovable is answered
    /// so at once, without running it, by `unrun`. Returns the call as decided, `None` if no call
    /// waits for that approval.
    pub fn decide(
        &mut self,
        id: InquiryId,
        decision: ApprovalStatus,
        decided_by: Vec<ApprovalDecision>,
        unrun: &UnrunResults,
    ) -> Option<&ToolCallState> {
        let call = self.calls.iter_mut().find(|c| c.approval_id() == Some(id))?;
        let ToolCallStatus::WaitingApproval { questions, .. } = &mut call.status else {
            return None;
        };
        let questions = questions.take();
        call.decisions = decided_by;
        match (decision, questions) {
            (ApprovalStatus::Approved, Some(questions)) => {
                call.status = ToolCallStatus::WaitingAnswers { id: InquiryId::new(), questions };
            }
            (ApprovalStatus::Approved, None) => {
                call.status = ToolCallStatus::Ready { answers: None }
            }
            (ApprovalStatus::Denied, _) => {
                call.finish(unrun.result(&call.tool_call, Unrun::Denied))
            }
            (ApprovalStatus::Unapprovable, _) => {
                call.finish(unrun.result(&call.tool_call, Unrun::Unapprovable))
            }
            (ApprovalStatus::Timeout, _) => {
                call.finish(unrun.result(&call.tool_call, Unrun::TimedOut));
            }
        }
        Some(call)
    }

    /// Records the `responses` of `by`, called `by_name`, to the questions `id` (issue 165): the
    /// call may run with them. Returns the event that closes the questions for those they were
    /// shown to.
    ///
    /// # Errors
    /// `NotOpen` if no call waits for answers to `id`, `NotAsked` if `by` was not asked, and what
    /// `Questions::check_responses` finds. Nothing is recorded then.
    pub fn answer(
        &mut self,
        id: InquiryId,
        by: ActorId,
        by_name: String,
        responses: Vec<Response>,
    ) -> Result<ActorEvent, QuestionError> {
        let call = self.asking(id, by)?;
        let ToolCallStatus::WaitingAnswers { questions, .. } = &call.status else {
            return Err(QuestionError::NotOpen);
        };
        questions.check_responses(&responses)?;
        let closed = ActorEvent::InquiryClosed { id, shown_to: questions.shown_to() };
        let questions = questions.clone();
        let answers =
            GivenAnswers { questions, answered_by: by, answered_by_name: by_name, responses };
        call.status = ToolCallStatus::Ready { answers: Some(answers) };
        Ok(closed)
    }

    /// Records that `by`, called `by_name`, declined to answer the questions `id` (issue 165): the
    /// call is answered so at once by `unrun`, without running it, with the record of who
    /// declined, and of who approved it before if it needed approval (issue 419). Returns the
    /// event that closes the questions.
    ///
    /// # Errors
    /// `NotOpen` and `NotAsked` as for `answer`.
    pub fn decline(
        &mut self,
        id: InquiryId,
        by: ActorId,
        by_name: String,
        unrun: &UnrunResults,
    ) -> Result<ActorEvent, QuestionError> {
        let call = self.asking(id, by)?;
        decline_call(call, by, by_name, unrun).ok_or(QuestionError::NotOpen)
    }

    /// The questions of the step `named` that `by` declines by saying something in the thread of
    /// its turn instead of answering them (issues 165, 690): those of them open - shown, not those
    /// of a call that still waits for its approval - and put to `by`, in the order of the calls.
    /// A message names what its writer declines as their actor knew it (`Message::declines`), so
    /// that one said before the questions were put, or naming another's or questions closed since,
    /// declines nothing. A message never declines sensitive questions: what is asked in
    /// confidence, a code or an account, is declined by hand alone, not set aside by what is said
    /// in the open. What `spoken` declines.
    pub fn declined_by(&self, by: ActorId, named: &[InquiryId]) -> Vec<InquiryId> {
        let declined = self.calls.iter().filter_map(|call| match &call.status {
            ToolCallStatus::WaitingAnswers { id, questions }
                if named.contains(id) && questions.is_asked(by) && !questions.sensitive =>
            {
                Some(*id)
            }
            _ => None,
        });
        declined.collect()
    }

    /// Declines the questions `named` that `by`, called `by_name`, declines by saying something in
    /// the thread of its turn instead of answering them (`declined_by`, issues 165, 690): each
    /// call that waits for their answers answered so by `unrun`, as `decline` answers it. What `by`
    /// said reaches the agent only as the channel admitted it. Returns the events that close the
    /// questions.
    pub fn spoken(
        &mut self,
        by: ActorId,
        by_name: String,
        named: &[InquiryId],
        unrun: &UnrunResults,
    ) -> Vec<ActorEvent> {
        let declined = self.declined_by(by, named);
        let asking = self
            .calls
            .iter_mut()
            .filter(|call| call.question_id().is_some_and(|id| declined.contains(&id)));
        asking.filter_map(|call| decline_call(call, by, by_name.clone(), unrun)).collect()
    }

    /// Takes `participant`, who left the channel, off the questions of the step (issue 482): a
    /// call whose questions nobody asked is left to answer is answered by `unrun` as unanswered,
    /// without running it - not declined -, also one that still waits for its approval. Returns
    /// the events that withdraw what those calls waited for: the questions closed, the approval
    /// request withdrawn.
    pub fn left(&mut self, participant: ActorId, unrun: &UnrunResults) -> Vec<ActorEvent> {
        let mut events = Vec::new();
        for call in &mut self.calls {
            let questions = match &mut call.status {
                ToolCallStatus::WaitingAnswers { questions, .. }
                | ToolCallStatus::WaitingApproval { questions: Some(questions), .. } => questions,
                _ => continue,
            };
            if !questions.is_asked(participant) || questions.remove_asked(participant) {
                continue;
            }
            events.extend(call.withdrawal());
            call.finish(unrun.result(&call.tool_call, Unrun::Unanswered));
        }
        events
    }

    /// The call that waits for the answers to `id`, if `by` was asked them.
    fn asking(&mut self, id: InquiryId, by: ActorId) -> Result<&mut ToolCallState, QuestionError> {
        let call = self
            .calls
            .iter_mut()
            .find(|c| c.question_id() == Some(id))
            .ok_or(QuestionError::NotOpen)?;
        match &call.status {
            ToolCallStatus::WaitingAnswers { questions, .. } if questions.is_asked(by) => Ok(call),
            _ => Err(QuestionError::NotAsked),
        }
    }

    /// The calls that may run now, in the order the model made them, each with its place in the
    /// step, which `start` and `record` take, and the answers to its questions, if it asked any:
    /// no call runs before an earlier one it conflicts with has ended (`runnable`).
    pub fn to_run(&self) -> Vec<(usize, ToolCall, Option<GivenAnswers>)> {
        self.runnable()
            .filter_map(|(index, c)| match &c.status {
                ToolCallStatus::Ready { answers } => {
                    Some((index, c.tool_call.clone(), answers.clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// The calls that may run now, each with its place in the step, in the order the model made
    /// them: those still to run whose every earlier call they conflict with has ended - neither
    /// running, nor still to run, nor waiting for a person (`ToolCallState::accesses`). What the
    /// model asks for in one answer may count on the order of the calls' effects, so no call runs
    /// before an earlier one it conflicts with; a call of which nothing is known conflicts with
    /// every call (issue 667).
    fn runnable(&self) -> impl Iterator<Item = (usize, &ToolCallState)> {
        let calls = &self.calls;
        let free = move |(at, call): &(usize, &ToolCallState)| {
            let ready = matches!(call.status, ToolCallStatus::Ready { .. });
            let blocked = calls[..*at].iter().any(|earlier| {
                !earlier.is_finished() && earlier.accesses.conflicts(&call.accesses)
            });
            ready && !blocked
        };
        calls.iter().enumerate().filter(free)
    }

    /// The calls that run or are still to run - also behind one that waits for a person -, in the
    /// order the model made them, each with its place: what a user may interrupt alone (issue
    /// 276).
    pub fn interruptible(&self) -> impl Iterator<Item = (usize, &ToolCallState)> {
        let open = |(_, call): &(usize, &ToolCallState)| {
            matches!(call.status, ToolCallStatus::Ready { .. } | ToolCallStatus::Running { .. })
        };
        self.calls.iter().enumerate().filter(open)
    }

    /// The place of the call `id` among those a user may interrupt alone, and whether it runs
    /// (`interruptible`); `None` if it is not among them.
    pub fn interruptible_call(&self, id: &str) -> Option<(usize, bool)> {
        let (index, call) =
            self.interruptible().find(|(_, call)| call.tool_call.id.as_deref() == Some(id))?;
        Some((index, matches!(call.status, ToolCallStatus::Running { .. })))
    }

    /// Marks the call at `index`, which may run, as running since now, with the answers it runs
    /// with (issue 20): stored so before it starts, it is told as having run once it may have, not
    /// as not executed.
    pub fn start(&mut self, index: usize) {
        let Some(call) = self.calls.get_mut(index) else { return };
        if let ToolCallStatus::Ready { answers } = &mut call.status {
            call.status =
                ToolCallStatus::Running { started_at: Utc::now(), answers: answers.take() };
        }
    }

    /// Records `result` as what the call at `index` gave, with the record of the answers it ran
    /// with (`ToolCallState::finish`).
    pub fn record(&mut self, index: usize, result: ToolCallResult) {
        if let Some(call) = self.calls.get_mut(index) {
            call.finish(result);
        }
    }

    /// Answers the call at `index`, which a user, `by`, interrupted before it ran (issue 276), by
    /// `unrun` as not executed, without running it: the turn goes on.
    pub fn skip(&mut self, index: usize, by: &str, unrun: &UnrunResults) {
        if let Some(call) = self.calls.get_mut(index) {
            call.finish(unrun.result(&call.tool_call, Unrun::Skipped { by }));
        }
    }

    /// Answers every call not yet finished by `unrun` as not executed, because its turn ended so -
    /// `end` - (issue 148), so that no call is left unanswered. Returns the calls it abandoned as
    /// they stood before, still waiting, ready or running.
    pub fn abandon(&mut self, end: TurnEnd<'_>, unrun: &UnrunResults) -> Vec<ToolCallState> {
        let mut abandoned = Vec::new();
        for call in self.calls.iter_mut().filter(|c| !c.is_finished()) {
            abandoned.push(call.clone());
            call.finish(unrun.result(&call.tool_call, Unrun::Abandoned(end)));
        }
        abandoned
    }

    /// Answers the calls found ready or running as their turn is resumed after a restart (issue
    /// 75), by `unrun`, without running them: one running as interrupted, since it ran as its
    /// agent was cut off and may have taken effect (issue 20) - with its start -, and one ready to
    /// run as not executed - its answers, never stored, are gone. Results stored stay; a call that
    /// waits for a person keeps waiting. Returns how many calls were answered so.
    pub fn resume(&mut self, unrun: &UnrunResults) -> usize {
        let mut answered = 0;
        for call in &mut self.calls {
            let why = match call.status {
                ToolCallStatus::Ready { .. } => Unrun::NotExecuted,
                ToolCallStatus::Running { .. } => Unrun::CutOff,
                _ => continue,
            };
            call.finish(unrun.result(&call.tool_call, why));
            answered += 1;
        }
        answered
    }

    /// Whether every call of it has its result.
    pub fn finished(&self) -> bool {
        self.calls.iter().all(ToolCallState::is_finished)
    }

    /// Whether it waits for a person (issue 602): no call of it runs, none may run (`runnable`),
    /// and one waits for an approval or for answers.
    pub fn waits(&self) -> bool {
        let runs =
            self.calls.iter().any(|call| matches!(call.status, ToolCallStatus::Running { .. }));
        let asks = |call: &ToolCallState| {
            matches!(
                call.status,
                ToolCallStatus::WaitingApproval { .. } | ToolCallStatus::WaitingAnswers { .. }
            )
        };
        !runs && self.runnable().next().is_none() && self.calls.iter().any(asks)
    }

    /// Where its turn stands while it is the step: waiting for a person (`waits`), or executing.
    pub(super) fn standing(&self) -> ActorState {
        if self.waits() {
            ActorState::WaitingForUser
        } else {
            ActorState::ExecutingTools
        }
    }
}

/// Answers `call`, which waits for the answers of `by`, called `by_name`, as declined by them
/// (issue 165): by `unrun`, without running it, with the record of who declined, and of who
/// approved it before if it needed approval (issue 419). Returns the event that closes its
/// questions; `None` if it waits for no answers.
fn decline_call(
    call: &mut ToolCallState,
    by: ActorId,
    by_name: String,
    unrun: &UnrunResults,
) -> Option<ActorEvent> {
    let ToolCallStatus::WaitingAnswers { id, questions } = &call.status else { return None };
    let closed = ActorEvent::InquiryClosed { id: *id, shown_to: questions.shown_to() };
    let answers = GivenAnswers::declined(questions.clone(), by, by_name).record();
    let result = ToolCallResult { answers, ..unrun.result(&call.tool_call, Unrun::Declined) };
    call.finish(result);
    Some(closed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::{Approval, ToolMatcher};
    use crate::question::testing::make_questions;
    use crate::question::{Addressee, Questions};
    use crate::tool::testing::{
        make_finished_call, make_named_call, make_ready_call, make_running_call,
        make_tool_description, make_waiting_call,
    };
    use crate::user::UserId;

    fn step_of(calls: Vec<ToolCallState>) -> ToolStep {
        ToolStep::new(MessageId::new(), calls)
    }

    /// Results worded by why they were given, labelled `CHANNEL_DEFAULT`.
    fn unrun() -> UnrunResults {
        UnrunResults::new(Classification::CHANNEL_DEFAULT, |why| format!("{why:?}"))
    }

    fn ran(call: &ToolCall) -> ToolCallResult {
        let label = Classification::CHANNEL_DEFAULT;
        ToolCallResult::of(call, ToolResultStatus::Ok, "ran".to_string(), label)
    }

    fn decision_of(by: ActorId, name: &str) -> ApprovalDecision {
        ApprovalDecision { by, name: name.to_string(), by_rule: None, at: Utc::now() }
    }

    /// The call of `step` named `name`.
    fn named<'s>(step: &'s ToolStep, name: &str) -> &'s ToolCallState {
        step.calls().iter().find(|c| c.tool_call.function_name == name).expect("a call of the step")
    }

    fn places(step: &ToolStep) -> Vec<usize> {
        step.to_run().into_iter().map(|(at, ..)| at).collect()
    }

    #[test]
    fn the_calls_that_may_run_are_those_ready_before_the_first_that_waits() {
        let step = step_of(vec![
            make_finished_call("ran"),
            make_ready_call("run"),
            make_waiting_call("ask"),
            make_ready_call("run"),
        ]);
        assert_eq!(places(&step), [1], "none behind the call that waits");
        assert!(!step.waits(), "one may run");

        let step = step_of(vec![
            make_finished_call("ran"),
            make_waiting_call("ask"),
            make_ready_call("run"),
        ]);
        assert!(step.waits(), "nothing may run, and not every call has its result");
        let step = step_of(vec![make_finished_call("ran")]);
        assert!(!step.waits() && step.finished(), "to be collected");
    }

    /// Issue 667: a call may run once every earlier call it conflicts with has ended - one that
    /// reads beside one that reads, one that writes elsewhere beside one that waits for a person.
    #[test]
    fn a_call_may_run_once_every_earlier_call_it_conflicts_with_has_ended() {
        use crate::operation::{Access, Accesses};
        let touching = |call: ToolCallState, accesses: Vec<Access>| {
            call.touching(Accesses::Declared(accesses))
        };
        let (reads, writes) = (Access::read("notes://**"), Access::write("notes://a"));
        let elsewhere = Access::write("workspace://w/a.rs");
        let step = step_of(vec![
            touching(make_ready_call("run"), vec![reads.clone()]),
            touching(make_ready_call("run"), vec![reads.clone()]),
            touching(make_ready_call("run"), vec![writes]),
        ]);
        assert_eq!(places(&step), [0, 1], "reads beside reads, the write after them");

        let step = step_of(vec![
            touching(make_waiting_call("ask"), vec![reads]),
            touching(make_ready_call("run"), vec![elsewhere]),
        ]);
        assert_eq!(places(&step), [1], "elsewhere beside one that waits for a person");
        assert!(!step.waits(), "the turn goes on while one may run");
    }

    /// Issue 276: a user may interrupt alone every call that runs or is still to run, also behind
    /// one that waits for a person - not one that waits, nor one that ended.
    #[test]
    fn what_may_be_interrupted_alone_runs_or_is_still_to_run() {
        let step = step_of(vec![
            make_finished_call("finished"),
            make_running_call("running"),
            make_waiting_call("waiting"),
            make_ready_call("ready"),
        ]);
        let interruptible: Vec<usize> = step.interruptible().map(|(at, _)| at).collect();
        assert_eq!(interruptible, [1, 3]);
        assert_eq!(step.interruptible_call("running"), Some((1, true)), "it runs");
        assert_eq!(step.interruptible_call("ready"), Some((3, false)), "still to run");
        assert_eq!(step.interruptible_call("waiting"), None, "it waits for a person");
    }

    /// A denied, timed-out or unapprovable call is answered at once, without running, with who
    /// decided (issue 419), worded and labelled as handed in; an approved one may run.
    #[test]
    fn a_decision_answers_a_call_or_lets_it_run() {
        let suggesting = |name: &str| Approval {
            explicit: false,
            suggested: Some(ToolMatcher::proposed(
                &make_tool_description(name),
                &make_named_call(name).arguments,
            )),
        };
        let pending =
            |name: &str| ToolCallState::pending(make_named_call(name), suggesting(name), None);
        let mut step = step_of(vec![
            pending("denied"),
            pending("late"),
            pending("approved"),
            pending("unapprovable"),
        ]);
        let id = |step: &ToolStep, name: &str| named(step, name).approval_id().expect("waits");
        let bob = decision_of(ActorId::User(UserId::new()), "bob");
        let unrun = unrun();

        let denied = id(&step, "denied");
        let decided = step.decide(denied, ApprovalStatus::Denied, vec![bob.clone()], &unrun);
        assert!(decided.is_some_and(ToolCallState::is_finished), "answered at once");
        let late = id(&step, "late");
        step.decide(late, ApprovalStatus::Timeout, Vec::new(), &unrun).expect("it waited");
        let unapprovable = id(&step, "unapprovable");
        let decided = step.decide(unapprovable, ApprovalStatus::Unapprovable, Vec::new(), &unrun);
        assert!(decided.is_some_and(ToolCallState::is_finished), "answered at once, too");
        assert!(
            step.decide(InquiryId::new(), ApprovalStatus::Denied, Vec::new(), &unrun).is_none(),
            "no such call"
        );
        assert!(step.to_run().is_empty(), "the approved call still waits");
        let approved = id(&step, "approved");
        step.decide(approved, ApprovalStatus::Approved, Vec::new(), &unrun).expect("it waited");
        assert_eq!(places(&step), [2], "approved, it may run");

        let result = |name: &str| named(&step, name).result().cloned().expect("finished");
        let denied = result("denied");
        assert_eq!(
            (denied.status, denied.content.as_str(), denied.decisions.as_slice()),
            (ToolResultStatus::Denied, "Denied", &[bob][..]),
            "who denied it"
        );
        assert_eq!(denied.classification, Classification::CHANNEL_DEFAULT, "labelled as handed in");
        let late = result("late");
        assert_eq!((late.status, late.content.as_str()), (ToolResultStatus::TimedOut, "TimedOut"));
        let unapprovable = result("unapprovable");
        assert_eq!(
            (unapprovable.status, unapprovable.content.as_str(), unapprovable.decisions.len()),
            (ToolResultStatus::Denied, "Unapprovable", 0),
            "denied by nobody"
        );
    }

    #[test]
    fn a_call_asks_its_questions_once_approved_and_runs_with_the_answers_of_whom_it_asked() {
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let unrun = unrun();
        let mut step = step_of(vec![
            ToolCallState::pending(
                make_named_call("approved"),
                Approval::default(),
                Some(make_questions(alice)),
            ),
            ToolCallState::asking(make_named_call("asking"), make_questions(alice)),
        ]);
        let approval = named(&step, "approved").approval_id().expect("waits for a decision");
        let asked = named(&step, "asking").question_id().expect("asks");

        // Approved, the first asks its questions, under an id of their own.
        let approved_by = decision_of(alice, "alice");
        let decided = step.decide(approval, ApprovalStatus::Approved, vec![approved_by], &unrun);
        let asked_after = decided.and_then(ToolCallState::question_id).expect("it asks now");
        assert_ne!(asked_after, asked);

        // Only whom they were asked of answers, and only as they ask.
        let text = || vec![Response::Text { text: "Kaya".to_string() }];
        let name = |name: &str| name.to_string();
        assert_eq!(
            step.answer(asked, bob, name("bob"), text()).err(),
            Some(QuestionError::NotAsked)
        );
        assert_eq!(
            step.answer(asked, alice, name("alice"), vec![]).err(),
            Some(QuestionError::ResponseCount(1))
        );
        assert_eq!(
            step.answer(InquiryId::new(), alice, name("alice"), text()).err(),
            Some(QuestionError::NotOpen)
        );
        let closed = step.answer(asked, alice, name("alice"), text()).expect("answered");
        assert!(
            matches!(closed, ActorEvent::InquiryClosed { id, shown_to: None } if id == asked),
            "for everyone it was shown to"
        );
        assert_eq!(
            step.answer(asked, alice, name("alice"), text()).err(),
            Some(QuestionError::NotOpen),
            "answered once"
        );
        assert!(step.to_run().is_empty(), "the answered call waits behind the first (issue 667)");

        // Declined, the other is answered so and never runs; the answered call runs.
        assert_eq!(
            step.decline(asked_after, bob, name("bob"), &unrun).err(),
            Some(QuestionError::NotAsked)
        );
        step.decline(asked_after, alice, name("alice"), &unrun).expect("declined");
        let to_run = step.to_run();
        let [(index, run, Some(answers))] = to_run.as_slice() else {
            panic!("only the answered call runs, with its answers: {to_run:?}")
        };
        assert_eq!(
            (run.function_name.as_str(), answers.answered_by, answers.answered_by_name.as_str()),
            ("asking", alice, "alice")
        );
        assert_eq!(answers.questions, make_questions(alice), "with the questions they answer");

        // The result of each keeps the record of its answers.
        step.record(*index, ran(run));
        let result = |name: &str| named(&step, name).result().cloned().expect("finished");
        assert_eq!(result("asking").answers.as_ref(), Some(answers), "what it ran with");
        assert!(result("asking").decisions.is_empty(), "nothing of approval where none was needed");
        let declined = result("approved");
        assert_eq!(
            (declined.status, declined.content.as_str()),
            (ToolResultStatus::Declined, "Declined")
        );
        assert_eq!(
            declined.answers.map(|a| (a.answered_by, a.responses)),
            Some((alice, vec![Response::Declined])),
            "who declined"
        );
        assert_eq!(
            declined.decisions.iter().map(|d| d.by).collect::<Vec<_>>(),
            [alice],
            "and who approved it before (issue 419)"
        );
    }

    #[test]
    fn the_answers_to_sensitive_questions_are_kept_with_no_result() {
        let alice = ActorId::User(UserId::new());
        let sensitive = Questions { sensitive: true, ..make_questions(alice) };
        let mut step = step_of(vec![
            ToolCallState::asking(make_named_call("asking"), sensitive.clone()),
            ToolCallState::asking(make_named_call("other"), sensitive),
        ]);
        let answered = named(&step, "asking").question_id().expect("asks");
        let declined = named(&step, "other").question_id().expect("asks");
        let secret = vec![Response::Text { text: "hunter2".to_string() }];
        step.answer(answered, alice, "alice".to_string(), secret).expect("answered");
        step.decline(declined, alice, "alice".to_string(), &unrun()).expect("declined");
        let to_run = step.to_run();
        let [(index, run, Some(_))] = to_run.as_slice() else {
            panic!("it runs with them: {to_run:?}")
        };
        step.record(*index, ran(run));
        assert!(
            step.calls().iter().all(|c| c.result().is_some_and(|r| r.answers.is_none())),
            "neither the answers nor who declined"
        );
    }

    #[test]
    fn questions_nobody_asked_is_left_to_answer_go_unanswered_and_their_calls_never_run() {
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let both = Questions {
            ask: vec![Addressee::Actor(alice), Addressee::Actor(bob)],
            ..make_questions(alice)
        };
        let unrun = unrun();
        let mut step = step_of(vec![
            ToolCallState::asking(make_named_call("both"), both),
            ToolCallState::asking(make_named_call("alice"), make_questions(alice)),
            ToolCallState::pending(
                make_named_call("approving"),
                Approval::default(),
                Some(make_questions(alice)),
            ),
            ToolCallState::asking(make_named_call("bob"), make_questions(bob)),
        ]);
        let alone = named(&step, "alice").question_id().expect("asks");
        let approval = named(&step, "approving").approval_id().expect("waits for a decision");

        // Alice leaves: what she alone was asked goes unanswered, an approval still awaited is
        // withdrawn.
        let settled = step.left(alice, &unrun);
        let [ActorEvent::InquiryClosed { id, .. }, ActorEvent::InquiryWithdrawn { id: withdrawn }] =
            settled.as_slice()
        else {
            panic!("{settled:?}")
        };
        assert_eq!((*id, *withdrawn), (alone, approval));
        let unanswered = named(&step, "alice").result().cloned().expect("answered without running");
        assert_eq!(
            (unanswered.status, unanswered.content.as_str()),
            (ToolResultStatus::NotExecuted, "Unanswered")
        );
        assert!(unanswered.answers.is_none(), "nobody answered or declined");
        let approving = named(&step, "approving").result().map(|r| r.status);
        assert_eq!(approving, Some(ToolResultStatus::NotExecuted), "nobody is left to answer");
        let ToolCallStatus::WaitingAnswers { questions, .. } = &named(&step, "both").status else {
            panic!("still open")
        };
        assert_eq!(questions.asked(), [bob], "to bob alone");
        assert!(!named(&step, "bob").is_finished(), "not hers");
        assert!(step.left(alice, &unrun).is_empty(), "nothing is left of hers");

        // Bob leaves too: nobody is left to answer.
        assert_eq!(step.left(bob, &unrun).len(), 2);
        assert!(step.finished(), "every call has its result");
    }

    /// Issue 690: what one asked says in the thread instead of answering declines the questions it
    /// names that are open and put to them - not one it does not name, nor one put to another
    /// alone, nor one whose call waits for its approval and asks nothing yet, nor a sensitive one,
    /// nor an id that names none of the step's.
    #[test]
    fn what_one_asked_says_instead_declines_the_open_questions_it_names() {
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let both = Questions {
            ask: vec![Addressee::Actor(alice), Addressee::Actor(bob)],
            ..make_questions(alice)
        };
        let unrun = unrun();
        let mut step = step_of(vec![
            ToolCallState::asking(make_named_call("alice"), make_questions(alice)),
            ToolCallState::asking(make_named_call("both"), both),
            ToolCallState::asking(make_named_call("unnamed"), make_questions(alice)),
            ToolCallState::pending(
                make_named_call("approving"),
                Approval::default(),
                Some(make_questions(alice)),
            ),
            ToolCallState::asking(make_named_call("bob"), make_questions(bob)),
            ToolCallState::asking(
                make_named_call("sensitive"),
                Questions { sensitive: true, ..make_questions(alice) },
            ),
        ]);
        let id = |name: &str| named(&step, name).question_id().expect("asks");
        let (hers, both, unnamed, his) = (id("alice"), id("both"), id("unnamed"), id("bob"));
        let sensitive = id("sensitive");
        let approving = named(&step, "approving").approval_id().expect("waits for a decision");
        let named_by_her = [hers, both, his, approving, sensitive, InquiryId::new()];
        assert_eq!(step.declined_by(alice, &named_by_her), [hers, both], "named, open, put to her");
        assert_eq!(step.declined_by(bob, &named_by_her), [both, his], "named, open, put to him");
        let closed = step.spoken(alice, "alice".to_string(), &named_by_her, &unrun);
        let closed: Vec<_> = closed
            .iter()
            .map(|event| match event {
                ActorEvent::InquiryClosed { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(closed, [Some(hers), Some(both)], "those named, open and put to her");
        let declined = named(&step, "both").result().cloned().expect("answered without running");
        assert_eq!(declined.status, ToolResultStatus::Declined, "as she declined it");
        assert_eq!(declined.answers.map(|a| a.answered_by), Some(alice), "by her");
        assert!(!named(&step, "unnamed").is_finished(), "not named");
        assert!(named(&step, "approving").result().is_none(), "still to be approved");
        assert!(!named(&step, "bob").is_finished(), "his alone");
        assert!(!named(&step, "sensitive").is_finished(), "never a sensitive one by a message");
        assert!(step.declined_by(alice, &[hers, both, unnamed]).contains(&unnamed), "still open");
        assert!(step.spoken(alice, "alice".to_string(), &named_by_her, &unrun).is_empty(), "once");
    }

    #[test]
    fn a_call_started_is_not_run_again_and_its_result_has_its_start() {
        let mut step = step_of(vec![ToolCallState::approved(make_named_call("first"))]);
        let to_run = step.to_run();
        step.start(to_run[0].0);
        let ToolCallStatus::Running { started_at, .. } = *step.calls()[0].status() else {
            panic!("running once started")
        };
        assert!(step.to_run().is_empty(), "a running call is not run again");

        step.record(to_run[0].0, ran(&to_run[0].1));
        let result = step.calls()[0].result().expect("finished");
        assert_eq!(
            result.started_at,
            Some(started_at),
            "as it was started, without one of its own"
        );
    }

    /// Issues 148, 276: a call interrupted alone before it ran is answered as not executed, by
    /// whom; the calls left open as the turn ends are answered so too, and given back as they
    /// stood, while a result is kept.
    #[test]
    fn calls_skipped_or_abandoned_are_answered_as_not_executed() {
        let unrun = unrun();
        let mut step = step_of(vec![
            make_ready_call("run"),
            make_finished_call("ran"),
            make_waiting_call("ask"),
            make_running_call("run"),
            make_ready_call("run"),
        ]);
        step.skip(0, "bob", &unrun);
        let skipped = step.calls()[0].result().cloned().expect("answered");
        assert_eq!(
            (skipped.status, skipped.content.as_str()),
            (ToolResultStatus::NotExecuted, r#"Skipped { by: "bob" }"#)
        );

        let abandoned = step.abandon(TurnEnd::Committed { cancelled: true }, &unrun);
        let stood: Vec<_> = abandoned.iter().map(|c| c.is_finished()).collect();
        assert_eq!(stood, [false, false, false], "the three left open, as they stood");
        assert!(matches!(abandoned[1].status(), ToolCallStatus::Running { .. }));
        assert!(step.finished(), "no call is left unanswered");
        let contents: Vec<_> = step.calls()[2..]
            .iter()
            .filter_map(|c| c.result())
            .map(|r| r.content.as_str())
            .collect();
        assert_eq!(contents, ["Abandoned(Committed { cancelled: true })"; 3]);
        assert_eq!(
            step.calls()[1].result().map(|r| r.content.as_str()),
            Some(""),
            "a result stays"
        );
    }

    /// Issues 20, 75: as its turn resumes, a call found running is answered as cut off, with its
    /// start, one ready as not executed; one that waits keeps waiting, a result stays.
    #[test]
    fn calls_found_running_or_ready_as_their_turn_resumes_are_answered_without_running() {
        let approved_by = vec![decision_of(ActorId::User(UserId::new()), "alice")];
        let running =
            ToolCallState { decisions: approved_by.clone(), ..make_running_call("running") };
        let calls = vec![
            running,
            make_ready_call("ready"),
            make_waiting_call("waiting"),
            make_finished_call("finished"),
        ];
        let mut step = step_of(calls);
        assert_eq!(step.resume(&unrun()), 2, "the call running and the one ready");
        let ended = |name: &str| named(&step, name).result().cloned().expect("answered");
        let cut_off = ended("running");
        assert_eq!(
            (cut_off.status, cut_off.content.as_str()),
            (ToolResultStatus::Interrupted, "CutOff")
        );
        let started_at = Some(Default::default());
        assert_eq!(cut_off.started_at, started_at, "it ran: told so to a retry (issue 145)");
        assert_eq!(cut_off.decisions, approved_by, "who approved it is kept (issue 419)");
        let never_ran = ended("ready");
        assert_eq!(
            (never_ran.status, never_ran.content.as_str()),
            (ToolResultStatus::NotExecuted, "NotExecuted")
        );
        assert_eq!(never_ran.started_at, None, "it never ran");
        assert!(!named(&step, "waiting").is_finished(), "it still waits");
        assert_eq!(ended("finished").content, "", "a stored result stays");
    }
}
