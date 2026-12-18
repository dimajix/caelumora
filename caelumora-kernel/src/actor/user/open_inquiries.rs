//! The inquiries shown to a user that are open, as their actor keeps them (issues 165, 594, 603,
//! 648): what waits for them, and what they may answer and in which thread.

use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::inquiry::{Inquiry, InquiryId};
use caelumora_domain::question::{QuestionError, Response};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The inquiries shown to a user that are open, in the order they were first put, until who decides
/// them ends them - the approver the approvals it asks of the users, the agents their questions -,
/// each with the thread it was put in and whether the user answered it (`OpenInquiry`). Put anew -
/// by an agent that resumed its turn, or of the user as they joined (issue 603) -, one is kept
/// once.
#[derive(Debug)]
pub(super) struct OpenInquiries {
    /// The user, as an actor of the channel.
    user: ActorId,
    open: Mutex<Vec<OpenInquiry>>,
}

/// An inquiry shown to a user that is open: the thread it was put in (issue 602), where the user
/// answers it, and whether they did - by their hand or their rule -, after which it waits for them
/// no more and is answered no more; questions a message of theirs declined wait until the agent
/// that asked closes them (issue 690). Put anew, an approval stays answered, for the approver keeps
/// the answer; questions are open again, for the agent that asks them anew has none (issue 580).
#[derive(Debug)]
struct OpenInquiry {
    inquiry: Inquiry,
    thread: ThreadId,
    answered: bool,
}

impl OpenInquiry {
    /// Whether it waits for `user`: put to them, and not answered by them.
    fn waits_for(&self, user: ActorId) -> bool {
        !self.answered && self.inquiry.is_asked(user)
    }
}

impl OpenInquiries {
    /// None yet, of `user`.
    pub(super) fn new(user: ActorId) -> Self {
        Self { user, open: Mutex::new(Vec::new()) }
    }

    /// The inquiries waiting for the user - put to them, and not answered by them -, the oldest
    /// first.
    pub(super) fn to_answer(&self) -> Vec<Inquiry> {
        let open = self.lock();
        let to_answer = open.iter().filter(|open| open.waits_for(self.user));
        to_answer.map(|open| open.inquiry.clone()).collect()
    }

    /// How many inquiries wait for the user, as `to_answer` gives them.
    pub(super) fn waiting(&self) -> usize {
        self.lock().iter().filter(|open| open.waits_for(self.user)).count()
    }

    /// Keeps `inquiry`, put by `by` in `thread`, among the open ones - an approval only as the
    /// approver asks it of the users -, and answers whether the user answered it already: once for
    /// an approval put anew, never for questions, which are open again.
    pub(super) fn put(&self, inquiry: &Inquiry, by: ActorId, thread: ThreadId) -> bool {
        let questions = matches!(inquiry, Inquiry::Questions(_));
        if !questions && !matches!(by, ActorId::Approver(_)) {
            return false;
        }
        let mut open = self.lock();
        let put = OpenInquiry { inquiry: inquiry.clone(), thread, answered: false };
        match open.iter_mut().find(|open| open.inquiry.id() == inquiry.id()) {
            Some(known) if questions => *known = put,
            Some(known) => return known.answered,
            None => open.push(put),
        }
        false
    }

    /// Ends the approval `id`: the approver decided it.
    pub(super) fn decided(&self, id: InquiryId) {
        self.lock().retain(|open| open.inquiry.id() != id);
    }

    /// Ends the inquiry `id` that `by` closed, where it is theirs to end: an approval the approver
    /// alone, which decides it; questions their agent.
    pub(super) fn closed(&self, id: InquiryId, by: ActorId) {
        let ends = |inquiry: &Inquiry| match inquiry {
            Inquiry::Approval(_) => matches!(by, ActorId::Approver(_)),
            Inquiry::Questions(_) => true,
        };
        self.lock().retain(|open| open.inquiry.id() != id || !ends(&open.inquiry));
    }

    /// Marks the approval `id` answered by the user, and answers the thread it was put in; `None`
    /// for an approval it does not keep.
    pub(super) fn answered_approval(&self, id: InquiryId) -> Option<ThreadId> {
        let mut open = self.lock();
        let approval = open
            .iter_mut()
            .find(|open| matches!(open.inquiry, Inquiry::Approval(_)) && open.inquiry.id() == id)?;
        approval.answered = true;
        Some(approval.thread)
    }

    /// Marks the questions `id` answered by the user, with `responses` or declined with `None`, and
    /// answers the agent that asked them and the thread they were put in; why not, where they are
    /// not open to the user, not put to them, or not answered as they ask.
    pub(super) fn answered_questions(
        &self,
        id: InquiryId,
        responses: Option<&[Response]>,
    ) -> Result<(AgentId, ThreadId), QuestionError> {
        let mut open = self.lock();
        let found = open.iter_mut().find(|open| !open.answered && open.inquiry.id() == id);
        let Some(OpenInquiry { inquiry: Inquiry::Questions(asked), thread, answered }) = found
        else {
            return Err(QuestionError::NotOpen);
        };
        if !asked.asks.is_asked(self.user) {
            return Err(QuestionError::NotAsked);
        }
        if let Some(responses) = responses {
            asked.asks.check_responses(responses)?;
        }
        *answered = true;
        Ok((asked.agent_id, *thread))
    }

    /// The questions shown to the user that wait for their answers in `thread` - put to them, open
    /// and not answered by them -, the oldest first: those a message of theirs said there declines
    /// instead of answering them (`Message::declines`, issues 165, 690). Only as the actor knows
    /// them, so that a message said before they were put declines none of them; and never
    /// sensitive questions, which are shown to whom they are put to alone: their id never goes
    /// onto a message everyone reading the thread sees (the agent declines none of them by a
    /// message either, `ToolStep::declined_by`).
    pub(super) fn shown_in(&self, thread: ThreadId) -> Vec<InquiryId> {
        let open = self.lock();
        let questions = open.iter().filter(|open| {
            open.thread == thread
                && open.waits_for(self.user)
                && matches!(&open.inquiry, Inquiry::Questions(asked) if !asked.asks.sensitive)
        });
        questions.map(|open| open.inquiry.id()).collect()
    }

    /// The open inquiries, to read or change.
    fn lock(&self) -> MutexGuard<'_, Vec<OpenInquiry>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::OpenInquiries;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::approval::ApproverId;
    use caelumora_domain::channel::{ChannelId, ThreadId};
    use caelumora_domain::inquiry::testing::{make_asked_approval, make_asked_questions};
    use caelumora_domain::inquiry::{Inquiry, InquiryId};
    use caelumora_domain::question::{QuestionError, Response};
    use caelumora_domain::session::SessionId;
    use caelumora_domain::user::UserId;

    /// The register of a user, with an approval and questions to them, and questions to another.
    struct Kept {
        open: OpenInquiries,
        approval: Inquiry,
        mine: Inquiry,
        theirs: Inquiry,
        approver: ActorId,
        agent: ActorId,
    }

    fn kept() -> Kept {
        let user = ActorId::User(UserId::new());
        let (session, channel, agent_id) = (SessionId::new(), ChannelId::new(), AgentId::new());
        let approval = Inquiry::Approval(make_asked_approval(session, channel, agent_id));
        let mine = Inquiry::Questions(make_asked_questions(session, channel, agent_id, user));
        let other = ActorId::User(UserId::new());
        let theirs = Inquiry::Questions(make_asked_questions(session, channel, agent_id, other));
        let (approver, agent) = (ActorId::Approver(ApproverId::new()), ActorId::Agent(agent_id));
        let open = OpenInquiries::new(user);
        let line = ThreadId::line(channel);
        open.put(&approval, approver, line);
        open.put(&mine, agent, line);
        open.put(&theirs, agent, line);
        Kept { open, approval, mine, theirs, approver, agent }
    }

    fn ids(open: &OpenInquiries) -> Vec<InquiryId> {
        open.to_answer().iter().map(Inquiry::id).collect()
    }

    /// Issue 690: a message of the user's names as declined the questions waiting for them in its
    /// thread - not an approval, not questions put to another, nor those asked in another thread,
    /// nor sensitive ones, nor those they answered.
    #[test]
    fn a_message_declines_the_questions_waiting_for_the_user_in_its_thread() {
        let Kept { open, mine, agent, .. } = kept();
        let Inquiry::Questions(asked) = &mine else { unreachable!("questions") };
        let line = ThreadId::line(asked.channel_id);
        let elsewhere = ThreadId::new();
        let questions =
            || make_asked_questions(asked.session_id, asked.channel_id, asked.agent_id, open.user);
        let there = Inquiry::Questions(questions());
        open.put(&there, agent, elsewhere);
        let mut sensitive = questions();
        sensitive.asks.sensitive = true;
        open.put(&Inquiry::Questions(sensitive), agent, line);
        assert_eq!(open.shown_in(line), [mine.id()], "hers, of the line");
        assert_eq!(open.shown_in(elsewhere), [there.id()], "hers, of the other thread");
        open.answered_questions(mine.id(), None).expect("declined by hand");
        assert!(open.shown_in(line).is_empty(), "nothing once answered");
    }

    #[test]
    fn what_waits_is_what_was_put_to_the_user_and_not_answered_the_oldest_first() {
        let Kept { open, approval, mine, theirs, agent, .. } = kept();
        assert_eq!(ids(&open), [approval.id(), mine.id()], "not what was put to another");
        assert_eq!(open.waiting(), 2);
        let unasked = Inquiry::Approval(make_asked_approval(
            SessionId::new(),
            ChannelId::new(),
            AgentId::new(),
        ));
        assert!(!open.put(&unasked, agent, ThreadId::default()), "an approval its agent puts");
        assert_eq!(open.waiting(), 2, "is the approver's to ask");
        open.closed(theirs.id(), agent);
        assert_eq!(ids(&open), [approval.id(), mine.id()]);
    }

    #[test]
    fn an_approval_answered_stays_answered_as_it_is_put_anew_and_questions_are_open_again() {
        let Kept { open, approval, mine, approver, agent, .. } = kept();
        let thread = ThreadId::new();
        assert!(open.answered_approval(approval.id()).is_some(), "answered");
        assert!(open.answered_questions(mine.id(), None).is_ok(), "declined");
        assert_eq!(open.waiting(), 0);
        assert!(open.put(&approval, approver, thread), "answered still: the approver keeps it");
        assert!(!open.put(&mine, agent, thread), "open again: the agent has no answer");
        assert_eq!(ids(&open), [mine.id()], "in its first place");
        let (_, asked_in) = open.answered_questions(mine.id(), None).expect("open again");
        assert_eq!(asked_in, thread, "answered where they were put anew");
    }

    #[test]
    fn an_approval_is_ended_by_the_approver_and_questions_by_any_closing() {
        let Kept { open, approval, mine, approver, agent, .. } = kept();
        open.closed(approval.id(), agent);
        assert_eq!(ids(&open), [approval.id(), mine.id()], "not by its agent");
        open.closed(approval.id(), approver);
        open.closed(mine.id(), agent);
        assert!(open.to_answer().is_empty(), "ended");
        let Kept { open, approval, .. } = kept();
        open.decided(approval.id());
        assert_eq!(open.waiting(), 1, "decided");
    }

    #[test]
    fn questions_are_answered_once_by_whom_they_are_put_to_as_they_ask() {
        let Kept { open, mine, theirs, approval, .. } = kept();
        assert_eq!(open.answered_questions(theirs.id(), None), Err(QuestionError::NotAsked));
        assert!(
            open.answered_questions(approval.id(), None).is_err(),
            "an approval is no question"
        );
        let none: &[Response] = &[];
        assert_eq!(
            open.answered_questions(mine.id(), Some(none)),
            Err(QuestionError::ResponseCount(1)),
            "one response per question"
        );
        let text = [Response::Text { text: "Kaya".to_string() }];
        assert!(open.answered_questions(mine.id(), Some(&text)).is_ok());
        assert_eq!(open.answered_questions(mine.id(), None), Err(QuestionError::NotOpen), "once");
        assert_eq!(open.answered_approval(InquiryId::new()), None, "an approval it does not keep");
    }
}
