//! The turns of an agent that wait (issue 602), as what comes between turns is judged against
//! them: in which threads one waits, and what declines the questions one waits for answers to
//! (issue 690).

use caelumora_domain::actor::{ActorEvent, Envelope};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::course::ToolStep;
use std::collections::BTreeMap;

/// The turns of an agent that wait, by their threads, each with the tool step it waits at - `None`
/// for one that waits at none, which goes on by itself once taken up.
#[derive(Debug, Default, Clone)]
pub(super) struct Waiting(BTreeMap<ThreadId, Option<ToolStep>>);

impl Waiting {
    /// Whether a turn waits in `thread`.
    pub(super) fn contains(&self, thread: ThreadId) -> bool {
        self.0.contains_key(&thread)
    }

    /// Whether `envelope` declines questions of the turn that waits in its thread (issue 690): a
    /// message that names among what it declines (`Message::declines`) questions of the turn's
    /// step that its sender declines so (`ToolStep::declined_by`) - what `ToolStep::spoken`
    /// declines as the turn takes the message. Only what the channel let in reaches the agent, so
    /// that a message it rejected declines nothing.
    pub(super) fn is_declined_by(&self, envelope: &Envelope) -> bool {
        let ActorEvent::CompleteMessageGenerated(message) = &envelope.event else { return false };
        let Some(Some(step)) = self.0.get(&envelope.context.thread_id) else { return false };
        !step.declined_by(envelope.context.sender_id, &message.declines).is_empty()
    }
}

impl FromIterator<(ThreadId, Option<ToolStep>)> for Waiting {
    fn from_iter<I: IntoIterator<Item = (ThreadId, Option<ToolStep>)>>(turns: I) -> Self {
        Self(turns.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::actor::{ActorId, EventContext};
    use caelumora_domain::inquiry::InquiryId;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{Message, MessageId};
    use caelumora_domain::question::testing::make_questions;
    use caelumora_domain::tool::testing::make_named_call;
    use caelumora_domain::tool::ToolCallState;
    use caelumora_domain::user::UserId;

    /// Issue 690: a message declines questions of the turn that waits in its thread where it names
    /// one of them open and put to its sender - not where it names none, another's, one no longer
    /// open, or where it is said in another thread, or by someone else.
    #[test]
    fn a_message_declines_what_it_names_of_the_open_questions_put_to_its_sender() {
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let (waits, elsewhere) = (ThreadId::new(), ThreadId::new());
        let step = ToolStep::new(
            MessageId::new(),
            vec![
                ToolCallState::asking(make_named_call("hers"), make_questions(alice)),
                ToolCallState::asking(make_named_call("his"), make_questions(bob)),
            ],
        );
        let id = |at: usize| step.calls()[at].question_id().expect("asks");
        let (hers, his, closed) = (id(0), id(1), InquiryId::new());
        let waiting = Waiting::from_iter([(waits, Some(step.clone())), (elsewhere, None)]);
        let said = |by: ActorId, thread: ThreadId, declines: Vec<InquiryId>| {
            let message = Message { declines, ..make_message(MessageId::new()) };
            let context = EventContext { sender_id: by, thread_id: thread, ..Default::default() };
            Envelope::new(context, ActorEvent::CompleteMessageGenerated(message))
        };

        assert!(waiting.is_declined_by(&said(alice, waits, vec![closed, hers])));
        assert!(!waiting.is_declined_by(&said(alice, waits, Vec::new())), "naming none");
        assert!(!waiting.is_declined_by(&said(alice, waits, vec![his])), "his");
        assert!(!waiting.is_declined_by(&said(alice, waits, vec![closed])), "no longer open");
        assert!(!waiting.is_declined_by(&said(alice, elsewhere, vec![hers])), "elsewhere");
        assert!(!waiting.is_declined_by(&said(bob, waits, vec![hers])), "by another");
    }
}
