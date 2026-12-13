//! What an agent was asked and is yet to answer (`Batch`, issues 269, 645): what the batches it
//! took in asked before a person's request of an operation ended them, kept with its state so that
//! a run that ends does not lose it.

use crate::actor::{ActorEvent, Envelope};
use crate::channel::ThreadId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::mem;

/// A batch an agent took in: what it was asked, of one branch, and the person's request of an
/// operation that ended it, if one did. Nothing, if nothing was there to take (`Default`).
#[derive(Debug, Default)]
pub struct BatchTaken {
    pub asked: ToAnswer,
    pub command: Option<Envelope>,
}

/// What one turn is asked to answer (issues 234, 269): the last request to respond and the
/// requests to answer again in the order they came, all of one branch. Nothing, if nothing was
/// asked (`Default`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToAnswer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<Envelope>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retries: Vec<Envelope>,
}

impl ToAnswer {
    /// Whether it asks nothing: no request to respond, and none to answer again.
    pub fn is_empty(&self) -> bool {
        self.request.is_none() && self.retries.is_empty()
    }

    /// The thread it was asked in, if anything was - the branch one turn answers it on.
    pub fn thread(&self) -> Option<ThreadId> {
        self.request.iter().chain(&self.retries).next().map(|asked| asked.context.thread_id)
    }

    /// Takes in `request`, a later request to respond of its branch: the one it answers, in whose
    /// context it acts - for the stronger reason of the two (issue 439), since a mention among
    /// them is a reason to answer though the last request was only a choice.
    pub fn take_request(&mut self, request: Envelope) {
        self.request = answered(self.request.take(), Some(request));
    }

    /// Whether it was asked in a thread of `waiting`.
    fn waits(&self, waiting: &BTreeSet<ThreadId>) -> bool {
        self.thread().is_some_and(|thread| waiting.contains(&thread))
    }

    /// It followed by `next`, of its branch, both answered by one turn: the later request to
    /// respond, and the requests to answer again of both in order.
    fn then(self, next: ToAnswer) -> ToAnswer {
        let mut retries = self.retries;
        retries.extend(next.retries);
        ToAnswer { request: answered(self.request, next.request), retries }
    }
}

/// What the batches taken in asked that is yet to be answered (issues 269, 645): what came before
/// a person's request of an operation - a command, which their call carries out -, each of one
/// branch (`ToAnswer`), held in the order it came. What it hands out keeps these rules:
/// - A command is handed out at once, as the batch it ended is taken in, so that it is carried out
///   where it came (issue 269); what is held is what was asked, never a command.
/// - The oldest held that may be answered now is answered first, and with it everything else held
///   of its branch: one turn answers a branch, for its last request (issue 567). What another
///   branch was asked stays held, in order, for a turn of its own.
/// - What was asked in the thread of a turn that waits for a person - a person's call - waits with
///   it (issue 645), and what comes meanwhile is answered past it.
/// - What was asked in a thread the agent leaves is no longer answered (issue 602): as a leave is
///   taken in (`Threads::leaves`) what is held there is let go (`let_go`), and a batch it took the
///   leave in comes to `take` without what it asked there before the leave (`Intake::take_in`).
///   What is asked there once the agent joined again is answered.
/// - Nothing else held is lost or handed out twice, also across the runs of the agent: it is part
///   of the agent's state in its channel (`AgentChannelState::batch`), stored with where the agent
///   stands in its channel's history (`AgentChannelState::heard`), which is past what it holds. A
///   run that is to end hands out nothing: what a batch asked then is held (`hold`) - stored, so
///   that the next run hands out what this one would have, once; or let go as the agent leaves
///   its channel. Nothing empty is held.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Batch(Vec<ToAnswer>);

/// What to handle of what is held and of a batch taken in (`Batch::take`).
pub enum Taking {
    /// What the oldest branch that may be answered now was asked; nothing, if none may be.
    Whole(Box<ToAnswer>),
    /// The command that ended the batch just taken in, what it asked held.
    Command(Box<Envelope>),
}

impl Batch {
    /// Whether nothing asked is held.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether anything held may be answered now: not asked in a thread of `waiting`, the threads
    /// of the turns that wait (issue 645).
    pub fn is_ready(&self, waiting: &BTreeSet<ThreadId>) -> bool {
        self.0.iter().any(|held| !held.waits(waiting))
    }

    /// Lets go of what was asked in `thread`, which the agent was let go from (issue 602): it no
    /// longer answers it. Asked of the agent's state as it takes in the leave.
    pub(crate) fn let_go(&mut self, thread: ThreadId) {
        self.0.retain(|held| held.thread() != Some(thread));
    }

    /// Holds `asked`, after what is held, unless it asks nothing: what a batch asked of a run that
    /// is to end, which hands out nothing (`Batch`).
    pub fn hold(&mut self, asked: ToAnswer) {
        if !asked.is_empty() {
            self.0.push(asked);
        }
    }

    /// What to handle now of what is held and of `taken` after it, by the rules of `Batch`: the
    /// command that ended `taken`, what it asked held (`hold`); else what the oldest branch held
    /// that may be answered - not asked in a thread of `waiting` - was asked, the rest held in
    /// order; else nothing.
    pub fn take(&mut self, taken: BatchTaken, waiting: &BTreeSet<ThreadId>) -> Taking {
        let BatchTaken { asked, command } = taken;
        self.hold(asked);
        if let Some(command) = command {
            return Taking::Command(Box::new(command));
        }
        let Some(at) = self.0.iter().position(|held| !held.waits(waiting)) else {
            return Taking::Whole(Box::default());
        };
        let oldest = self.0.remove(at);
        let thread = oldest.thread();
        // Nothing of its branch is held before it, which would not wait either: the rest of its
        // branch came after it.
        let (branch, held): (Vec<_>, Vec<_>) =
            mem::take(&mut self.0).into_iter().partition(|held| held.thread() == thread);
        self.0 = held;
        Taking::Whole(Box::new(branch.into_iter().fold(oldest, ToAnswer::then)))
    }
}

/// Which of two requests to respond, `earlier` and `later`, both taken in
/// for one turn, the turn answers: the later, in whose context it acts -
/// for the stronger reason of the two (issue 439), since a mention among
/// them is a reason to answer though the last request was only a choice.
fn answered(earlier: Option<Envelope>, later: Option<Envelope>) -> Option<Envelope> {
    let Some(mut later) = later else {
        return earlier;
    };
    let before = earlier.and_then(|earlier| earlier.event.request_reason());
    if let (Some(before), ActorEvent::ResponseRequested { reason }) = (before, &mut later.event) {
        *reason = (*reason).max(before);
    }
    Some(later)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::{ActorId, EventContext, RequestReason, RetryTarget};
    use crate::agent::testing::requested_operation;
    use crate::message::MessageId;

    /// Batches taken in, written as the traces of what an agent's machine is handed of them
    /// (`Batch::take`): each request to respond, request to answer again and command is named for
    /// its thread and its place - `a1` the first of thread `a` -, so that a trace shows which one a
    /// turn answers.
    struct Trace {
        batch: Batch,
        threads: Vec<(char, ThreadId)>,
    }

    impl Trace {
        fn new() -> Self {
            Self { batch: Batch::default(), threads: Vec::new() }
        }

        fn thread(&mut self, name: char) -> ThreadId {
            if let Some((_, thread)) = self.threads.iter().find(|(n, _)| *n == name) {
                return *thread;
            }
            let thread = ThreadId::new();
            self.threads.push((name, thread));
            thread
        }

        /// The context of what is named `name`, in the thread its first letter names.
        fn context(&mut self, name: &str) -> EventContext {
            let thread = self.thread(name.chars().next().expect("a thread"));
            EventContext { thread_id: thread, sender_name: name.to_string(), ..Default::default() }
        }

        /// The event `event` named `name`, in the thread its first letter names.
        fn event(&mut self, name: &str, event: ActorEvent) -> Envelope {
            Envelope::new(self.context(name), event)
        }

        /// A batch of the request to respond `request`, if any, and the requests to answer again
        /// `retries`, ended by the command `command`, if any.
        fn taken(
            &mut self,
            request: Option<&str>,
            retries: &[&str],
            command: Option<&str>,
        ) -> BatchTaken {
            let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
            let retried = || ActorEvent::RetryRequested {
                target: RetryTarget::Message(MessageId::new()),
                author: ActorId::None,
            };
            let mut taken = BatchTaken {
                asked: ToAnswer {
                    request: request.map(|name| self.event(name, asked)),
                    retries: Vec::new(),
                },
                command: command.map(|name| requested_operation(self.context(name), ActorId::None)),
            };
            for name in retries {
                let retry = self.event(name, retried());
                taken.asked.retries.push(retry);
            }
            taken
        }

        /// What the agent's state does with what was held in the thread `name` as it takes in
        /// that it left it (`AgentChannelState::leave_thread`).
        fn let_go(&mut self, name: char) {
            let thread = self.thread(name);
            self.batch.let_go(thread);
        }

        /// What the machine is handed as it takes in a batch in which it left the thread `name`:
        /// what the batch asked there before the leave let go with it (`take_in`), nothing.
        fn leaves(&mut self, name: char, waiting: &str) -> String {
            self.let_go(name);
            self.next(waiting)
        }

        /// The threads named in `names`, as `waiting` holds them.
        fn waiting(&mut self, names: &str) -> BTreeSet<ThreadId> {
            names.chars().map(|name| self.thread(name)).collect()
        }

        /// Whether a rest is held that may be taken in, the turns in the threads `waiting` waiting.
        fn is_ready(&mut self, waiting: &str) -> bool {
            let waiting = self.waiting(waiting);
            self.batch.is_ready(&waiting)
        }

        /// What the machine is handed of `taken`, the turns in the threads `waiting` waiting.
        fn take(&mut self, taken: BatchTaken, waiting: &str) -> String {
            let waiting = self.waiting(waiting);
            let name = |envelope: &Envelope| envelope.context.sender_name.clone();
            match self.batch.take(taken, &waiting) {
                Taking::Command(command) => format!("carries out {}", name(&command)),
                Taking::Whole(whole) => {
                    let retried =
                        whole.retries.iter().map(|retry| format!("retry {}", name(retry)));
                    let asked: Vec<_> = whole.request.iter().map(name).chain(retried).collect();
                    match asked.is_empty() {
                        true => "answers nothing".to_string(),
                        false => format!("answers {}", asked.join(" + ")),
                    }
                }
            }
        }

        /// What the machine is handed as it takes in a batch of `request` ended by `command`.
        fn takes(&mut self, request: Option<&str>, command: Option<&str>, waiting: &str) -> String {
            self.takes_retrying(request, &[], command, waiting)
        }

        /// The same of a batch that also asks to answer again `retries`.
        fn takes_retrying(
            &mut self,
            request: Option<&str>,
            retries: &[&str],
            command: Option<&str>,
            waiting: &str,
        ) -> String {
            let taken = self.taken(request, retries, command);
            self.take(taken, waiting)
        }

        /// What a run that is to end does with a batch of `request` that asks to answer again
        /// `retries`: it holds it, handing out nothing (`Batch::hold`).
        fn holds(&mut self, request: Option<&str>, retries: &[&str]) {
            let asked = self.taken(request, retries, None).asked;
            self.batch.hold(asked);
        }

        /// What the machine is handed as it takes in with nothing queued: the next of what it
        /// holds, as it does between turns while a rest may be taken in.
        fn next(&mut self, waiting: &str) -> String {
            self.take(BatchTaken::default(), waiting)
        }
    }

    /// Issue 269: a command is carried out where it came; the request before it is answered with
    /// what follows it, once it is carried out.
    #[test]
    fn what_came_before_a_command_is_held_until_what_follows_it() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        assert!(trace.is_ready(""), "the rest held");
        assert_eq!(trace.takes(Some("a3"), None, ""), "answers a3", "one turn, the last request");
        assert!(trace.batch.is_empty());
    }

    /// Issue 645 (the reviews of 5a and 681a96fb): a rest that waits with a person's call in its
    /// thread stays held - its request and its retries -, while a batch in another thread ended by
    /// a command is carried out at once and its rest answered first; the rest that waited is
    /// answered once the call ended.
    #[test]
    fn a_rest_that_waits_keeps_what_comes_meanwhile() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes_retrying(Some("w1"), &["w2"], Some("w3"), ""), "carries out w3");
        assert!(!trace.is_ready("w"), "it waits with the call");
        assert_eq!(trace.takes(Some("x1"), Some("x2"), "w"), "carries out x2", "at once");
        assert!(trace.is_ready("w"), "the rest of x may be taken in");
        assert_eq!(trace.next("w"), "answers x1");
        assert!(!trace.is_ready("w"), "what waits still held");
        assert_eq!(trace.next(""), "answers w1 + retry w2", "once the call ended, retry and all");
        assert!(trace.batch.is_empty());
    }

    /// Issue 645 (the review of 2a02da21): a rest is not folded into a request of another thread -
    /// one turn answers one of them, and the other would be lost -, but answered first.
    #[test]
    fn a_rest_is_not_folded_into_a_request_of_another_thread() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        assert_eq!(trace.takes(Some("b1"), None, ""), "answers a1", "the older rest");
        assert_eq!(trace.next(""), "answers b1", "then the batch held behind it");
        assert!(trace.batch.is_empty());
    }

    /// Issue 645 (the review of da2e628f): rests of several threads, each held by a command that
    /// followed its request, are answered in the order their requests came, every command carried
    /// out where it came.
    #[test]
    fn rests_of_several_threads_are_answered_oldest_first() {
        let mut trace = Trace::new();
        let handed = [
            trace.takes(Some("a1"), Some("a2"), ""),
            trace.takes(Some("b1"), Some("b2"), ""),
            trace.takes(Some("c1"), Some("c2"), ""),
            trace.next(""),
            trace.next(""),
            trace.next(""),
        ];
        let expected = [
            "carries out a2",
            "carries out b2",
            "carries out c2",
            "answers a1",
            "answers b1",
            "answers c1",
        ];
        assert_eq!(handed, expected);
        assert!(trace.batch.is_empty());
    }

    /// Issue 645 (the review of b8d2ed9b): a command taken in while an older rest is held is
    /// carried out at once, where it came - not after the older rest's turn, on a conversation
    /// that holds what followed it.
    #[test]
    fn a_command_behind_an_older_rest_is_carried_out_at_once() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        assert_eq!(trace.takes(Some("b1"), Some("b2"), ""), "carries out b2");
        assert_eq!(trace.next(""), "answers a1");
        assert_eq!(trace.next(""), "answers b1");
        assert!(trace.batch.is_empty());
    }

    /// Issue 645 (the review of b8d2ed9b), issue 567: a branch is answered once, for its last
    /// request, also where a batch of another thread is held between its requests.
    #[test]
    fn a_branch_is_answered_once_past_another_held() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        assert_eq!(trace.takes(Some("b1"), Some("b2"), ""), "carries out b2");
        assert_eq!(trace.takes(Some("c1"), None, ""), "answers a1");
        assert_eq!(trace.takes(Some("b3"), None, ""), "answers b3", "b once, its last request");
        assert_eq!(trace.next(""), "answers c1");
        assert!(trace.batch.is_empty());
    }

    /// The same where the rest of a branch waited with a person's call there: what was asked
    /// there meanwhile is answered with it, in one turn.
    #[test]
    fn a_branch_that_waited_is_answered_once() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("w1"), Some("w2"), ""), "carries out w2");
        assert_eq!(trace.takes(Some("b1"), Some("b2"), "w"), "carries out b2");
        assert_eq!(trace.takes(Some("w3"), None, ""), "answers w3", "w once, its last request");
        assert_eq!(trace.next(""), "answers b1");
        assert!(trace.batch.is_empty());
    }

    /// Issue 645 (the review of b8d2ed9b): an empty batch is never held - with nothing held, nor
    /// with a rest that waits.
    #[test]
    fn an_empty_batch_is_not_held() {
        let mut trace = Trace::new();
        assert_eq!(trace.next(""), "answers nothing");
        assert!(trace.batch.is_empty());
        assert_eq!(trace.takes(Some("w1"), Some("w2"), ""), "carries out w2");
        assert_eq!(trace.next("w"), "answers nothing");
        assert_eq!(trace.next(""), "answers w1");
        assert!(trace.batch.is_empty(), "nothing left");
    }

    /// Issue 645 (question 48): what a run that is to end holds is handed out by the next as if
    /// it had been taken in: the oldest branch first, with everything held of it, each once; an
    /// empty batch is not held.
    #[test]
    fn what_a_run_that_ends_holds_is_handed_out_as_taken_in() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        trace.holds(Some("b1"), &[]);
        trace.holds(None, &[]);
        trace.holds(Some("a3"), &["a4"]);
        assert_eq!(trace.next(""), "answers a3 + retry a4", "the oldest branch, merged");
        assert_eq!(trace.next(""), "answers b1", "then the other");
        assert_eq!(trace.next(""), "answers nothing", "nothing empty was held");
        assert!(trace.batch.is_empty());
    }

    /// Issue 645 (the review of 681a96fb, its first trace): a rest that only asks to answer again
    /// is of the branch it was asked in - not folded into another's turn, past what its own
    /// branch was asked before it, but answered with that, in one turn.
    #[test]
    fn a_retry_is_answered_with_its_branch() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        assert_eq!(trace.takes(Some("b1"), Some("b2"), ""), "carries out b2");
        assert_eq!(trace.takes_retrying(None, &["b3"], Some("b4"), ""), "carries out b4");
        assert_eq!(trace.next(""), "answers a1");
        assert_eq!(trace.next(""), "answers b1 + retry b3");
        assert!(trace.batch.is_empty());
    }

    /// Issue 645 (the review of 681a96fb): a rest of retries alone is held, and where it was asked
    /// in the thread of a person's call that waits, it waits with the call.
    #[test]
    fn a_rest_of_retries_alone_is_held_and_waits_with_its_branch() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes_retrying(None, &["w1"], Some("w2"), ""), "carries out w2");
        assert!(!trace.batch.is_empty(), "the retry held");
        assert_eq!(trace.takes(Some("b3"), None, "w"), "answers b3", "past what waits");
        assert_eq!(trace.next(""), "answers retry w1", "once the call ended");
        assert!(trace.batch.is_empty());
    }

    /// Issue 645 (the review of 681a96fb): the requests to answer again of a branch, held apart by
    /// commands, are answered with its last request, in the order they came.
    #[test]
    fn the_retries_of_a_branch_are_answered_in_order() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes_retrying(None, &["a1"], Some("a2"), ""), "carries out a2");
        assert_eq!(trace.takes_retrying(None, &["a3"], Some("a4"), ""), "carries out a4");
        assert_eq!(
            trace.takes_retrying(Some("a5"), &["a6"], None, ""),
            "answers a5 + retry a1 + retry a3 + retry a6"
        );
        assert!(trace.batch.is_empty());
    }

    /// Issue 602, the reviews of 681a96fb and ee84f42a: what is held in a thread the agent left is
    /// no longer answered - also where a batch of another thread ends at a command, and where a
    /// turn in the thread waits for a person -, while what is held elsewhere is. What a batch asked
    /// there before the leave it does not hold (`Intake::take_in`).
    #[test]
    fn what_is_held_in_a_thread_left_is_let_go() {
        let mut trace = Trace::new();
        assert_eq!(trace.takes(Some("a1"), Some("a2"), ""), "carries out a2");
        assert_eq!(trace.takes(Some("t1"), Some("t2"), ""), "carries out t2");
        assert_eq!(trace.leaves('t', ""), "answers a1");
        assert!(trace.batch.is_empty(), "nothing of t left");

        assert_eq!(trace.takes(Some("t3"), Some("t4"), ""), "carries out t4");
        let taken = trace.taken(Some("b1"), &[], Some("b2"));
        trace.let_go('t');
        assert_eq!(trace.take(taken, ""), "carries out b2");
        assert_eq!(trace.next(""), "answers b1", "nothing of t");
        assert!(trace.batch.is_empty());

        assert_eq!(trace.takes(Some("w1"), Some("w2"), ""), "carries out w2");
        assert_eq!(trace.leaves('w', "w"), "answers nothing", "let go, though it waited");
        assert!(trace.batch.is_empty());
    }
}
