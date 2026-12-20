//! The door of a running channel: whether what an actor sends may enter it, and as what (issues
//! 304, 516, 567, 658) - the one way what an actor sends reaches a moderator (`Admitted`).

use super::invocations::AdmittedInvocation;
use super::thread::Thread;
use super::{ChannelError, ChannelLoop};
use caelumora_api::command::read_arguments;
use caelumora_domain::actor::{
    ActorEvent, ActorId, Envelope, EventContext, Rejection, RetryTarget,
};
use caelumora_domain::channel::{Channel, ChannelState, Circle, GivenBack, ThreadId};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::inquiry::Answer;
use caelumora_domain::message::Message;
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::store::Stored;
use caelumora_security::confidentiality::ConfidentialityQuestions;
use caelumora_security::{
    ActionType, Enforcement, SecurityContext, Verb, ANSWER, RECLASSIFY, RETRY,
};
use std::iter;
use std::sync::Arc;

/// An event an actor sent into the channel, as the channel admitted it (`ChannelLoop::admit`): the
/// envelope, its mentions resolved, the context of its sender the channel built to admit it, and
/// whether its sender has turns of its own. Made by the door alone, and what a moderator is asked
/// of (`ChannelLoop::record_and_route`): so that what the channel says itself never reaches one
/// (issue 658).
#[derive(Debug)]
pub(crate) struct Admitted {
    envelope: Envelope,
    context: SecurityContext,
    has_turns: bool,
}

impl Admitted {
    /// The event as admitted.
    pub(crate) fn envelope(&self) -> &Envelope {
        &self.envelope
    }

    /// The context of its sender, as the channel admitted it.
    pub(crate) fn context(&self) -> &SecurityContext {
        &self.context
    }

    /// Whether its sender has turns of its own (`RunningActors::has_turns`): what it says counts as
    /// a hop of a chain between such actors.
    pub(crate) fn has_turns(&self) -> bool {
        self.has_turns
    }

    /// What everybody may see of it (`Envelope::published`), admitted as it was; `None` where
    /// nothing of it is published.
    pub(super) fn published(&self) -> Option<Admitted> {
        let envelope = self.envelope.published()?;
        Some(Admitted { envelope, context: self.context.clone(), has_turns: self.has_turns })
    }

    /// The event as admitted, taken out to be recorded and delivered.
    pub(super) fn into_envelope(self) -> Envelope {
        self.envelope
    }
}

/// How the tests of a moderator have an event admitted, past the door.
#[cfg(test)]
impl Admitted {
    /// `envelope`, admitted in `context`, its sender having turns of its own if `has_turns`.
    pub(crate) fn new(envelope: Envelope, context: SecurityContext, has_turns: bool) -> Self {
        Self { envelope, context, has_turns }
    }
}

impl ChannelLoop {
    /// `event` admitted, its mentions resolved (`resolve_mentions`) - or, with it, why it may not
    /// enter the channel (issue 304): the channel's one decision of what enters it, made here, in
    /// order, against the channel as it is when the event is taken in, so that nothing changed
    /// between a check and the entry. Actors ask nothing for what they send - but a person's, which
    /// asks ahead whether they may say anything in the thread before their word acts on others
    /// (`require_may_say`), asked again here; who sent what is not let in is told
    /// (`EventRejected`). Whether whoever sends it may act so is asked before the
    /// flow of what it carries. In order: its thread; its sender, as the event says who may send it
    /// (`ActorEvent::sent_by`, issue 658); the message it is about, if any; the action it asks of
    /// the access policy (`action`); what it needs of the channel as it stands (`precondition`);
    /// its parts; its attachments. Whether its sender has turns of its own is the actor's to tell,
    /// as its task started (`has_turns`, `RunningActors::has_turns`). Decided:
    ///
    /// - first, it happens in a thread the channel has (issue 557), else it does not fit the
    ///   channel as it is (`Rejection::Invalid`);
    /// - a message, in a thread whose circle is closed by one taking part there alone (issue 602,
    ///   `Rejection::ClosedCircle`); by the actor that is acting - only who acts puts something
    ///   into the channel -, each part of it, the message, its attachments, its tool results and
    ///   what they gave and showed, as it is classified (`ConfidentialityPolicy::may_publish`,
    ///   issue 133): its sender misclassified what does not flow in; what a result gave or showed
    ///   lies in the channel's key space (issues 282, 512);
    /// - a change of a message (issue 234): the message is in its history, its author - the sender
    ///   the history names - may change it, and it can be changed so as it stands
    ///   (`Message::modify`, `Message::revoke`); a reclassification (issue 239) by its author or
    ///   the channel's owner (`ReclassifyMessage`), never above the channel;
    /// - a request to answer again (`RetryChannel`): of a message, not taken back, or of a turn, of
    ///   an actor with turns of its own - an agent's - taking part in the thread it is made in
    ///   (issues 362, 602), that can be answered again - under way, or its last turn given up with
    ///   nothing after it, in that thread (`retryable_turn`, issue 567);
    /// - an answer to an inquiry (`InquiryAnswered`) comes from a user (issue 649): to an agent's
    ///   questions (`AnswerChannel`, issue 165) - whether its sender was asked is the agent's to
    ///   check -, as does a message that declines some (`Message::declines`, issue 690); to an
    ///   approval, with their part alone - which agent asked, and whether they may approve its
    ///   calls (`ApproveAgent`, issues 14, 312), the approver asks, which holds the approval
    ///   (issue 567); a decision comes from an approver alone;
    /// - what an actor did not take (`EventRefused`, issue 567), from that actor in its own name,
    ///   to someone else in the channel;
    /// - an operation asked of an agent (issues 269, 645) comes from a user, names an agent taking
    ///   part in the thread it is sent in (issue 602) that offers it, and is one the invoker may
    ///   invoke (`InvokeOperation`, `admit_command`, issue 516); a nudge (issue 278) comes from
    ///   anyone in the channel (issue 649) and names someone else taking part in the thread it is
    ///   sent in; what a command of the session said to everyone comes from the user who carried
    ///   it out;
    /// - something given to read (issue 557) comes from the delegate of a thread opened and gives
    ///   what its delegation says - the open brief into the thread, what came of it back where the
    ///   thread was opened -, in the delegating chain's name, to whom runs there; a text alone, as
    ///   it is classified (`admit_given`);
    /// - what the channel records of a turn besides its messages - where a step of its plan began,
    ///   an activity it carried out, how it ended -, the start of an activity and the end of a step
    ///   come from an actor that has turns of its own, in its own name (issue 284); so do what an
    ///   agent was given to read and a compaction of its context (issue 417), what it was given
    ///   classified so that it may flow in;
    /// - who joined or left, a thread opened, closed or delegated, the history fitted into the
    ///   channel's classification (issue 650), what came of a routing - a chain cut off, a
    ///   responder undecided, one not drawn in, a request to respond - and a rejection are the
    ///   channel's own word (`SentBy::Channel`, issues 408, 658), never an actor's; what an
    ///   agent told of a command it carried out, to its issuer or to everyone, is a record of old
    ///   that nobody sends any more (`SentBy::Nobody`, issue 645);
    /// - last, once everything else is admitted, a message said or changed claims its attachments
    ///   (`AttachmentManager::claim`, issue 282): it carries what it carried before or what the
    ///   actor acting uploaded for the channel, never what lies elsewhere nor another's upload. A
    ///   message streamed, or repeated as its turn ends, claims nothing - it is not what the
    ///   history keeps.
    ///
    /// The event refused comes back with why, boxed: refusing is rare, and an envelope is large.
    pub(super) async fn admit(
        &self,
        event: Envelope,
        has_turns: bool,
    ) -> Result<Admitted, Box<(Envelope, Rejection)>> {
        let context = self.admitted_in(&event);
        match self.require_entry(&event, &context, has_turns).await {
            Ok(()) => {
                let envelope = self.resolve_mentions(event).await;
                Ok(Admitted { envelope, context, has_turns })
            }
            Err(reason) => Err(Box::new((event, reason))),
        }
    }

    /// Nothing if `event`, sent in `context` by a sender that has turns of its own if `has_turns`,
    /// may enter the channel; why not otherwise - in the order `admit` names.
    async fn require_entry(
        &self,
        event: &Envelope,
        context: &SecurityContext,
        has_turns: bool,
    ) -> Result<(), Rejection> {
        // In a thread of the channel, and one still open (issue 557).
        let there = self.thread_open(event.context.thread_id).await?;
        // The channel as it is as the event is taken in, read once.
        let channel = self.security_attributes();
        let classification = self.classification();
        if !event.event.sent_by().admits(event.context.sender_id, has_turns) {
            return Err(Rejection::Invalid);
        }
        let about = self.about(&event.event).await?;
        if let Some(action) = action(&event.event, &channel, about.as_ref())? {
            let policy = self.policies.access_policy();
            policy.require(context, action, |_| Rejection::Forbidden).await?;
        }
        // What a message changed carried before: what it may claim again.
        let kept = about.as_ref().map(|message| message.attachments.clone()).unwrap_or_default();
        self.precondition(event, &there, about, context, &classification).await?;
        for message in event.event.messages() {
            self.require_parts(context, message, &classification)?;
        }
        // The message said or changed, with what it carried before: what claims attachments.
        let said = match &event.event {
            ActorEvent::CompleteMessageGenerated(message) => Some((message, Vec::new())),
            ActorEvent::MessageModified(modified) => Some((modified, kept)),
            _ => None,
        };
        match said {
            Some((message, kept)) => self
                .attachments
                .claim(context.caller_id, self.id, &message.attachments, &kept)
                .then_some(())
                .ok_or(Rejection::Invalid),
            None => Ok(()),
        }
    }

    /// Whether `context` may answer questions in the channel (`answering_questions`), asked ahead
    /// by a person's actor before their message names the questions it declines
    /// (`UserActor::send_message`, issue 690) - what the door asks again as the message comes, so
    /// that a message whose writer may not answer names none.
    pub(crate) async fn may_answer_questions(&self, context: &SecurityContext) -> bool {
        let channel = self.security_attributes();
        self.policies.access_policy().check(context, answering_questions(&channel)).await
    }

    /// The open thread `thread` (issue 557).
    ///
    /// # Errors
    /// `Rejection::ThreadClosed` for one closed, `Invalid` for one the channel does not have.
    async fn thread_open(&self, thread: ThreadId) -> Result<Arc<Thread>, Rejection> {
        if let Some(there) = self.thread(thread) {
            return Ok(there);
        }
        let closed = |state: &ChannelState| state.threads.get(&thread).is_some_and(|t| t.closed);
        let closed = self.state.read(closed).await;
        Err(if closed { Rejection::ThreadClosed } else { Rejection::Invalid })
    }

    /// Requires that `sender` is within the circle of `thread`, `there`, to say something there
    /// (issues 262, 602): a thread whose circle is open, or one `sender` takes part in - one
    /// outside a closed circle, whose actor runs and takes no part there, says nothing in it; one
    /// leaving still says what it says until its task has ended. Asked by the door of every message
    /// (`precondition`), and ahead by whoever sends one on a person's word before acting on it
    /// (`require_may_say`).
    ///
    /// # Errors
    /// `Rejection::ClosedCircle`.
    fn require_in_circle(
        &self,
        sender: ActorId,
        thread: ThreadId,
        there: &Thread,
    ) -> Result<(), Rejection> {
        let outside = self.actors.get(sender).is_some_and(|actor| !actor.takes_part_in(thread));
        (there.circle() == Circle::Open || !outside).then_some(()).ok_or(Rejection::ClosedCircle)
    }

    /// Requires, ahead, that `sender` may say something in `thread` as the channel stands (issue
    /// 690): the thread open (`require_thread_open`), and its circle theirs to speak in
    /// (`require_in_circle`) - what the door asks again as the message comes, of the channel as it
    /// is then. Asked by whatever a person's word sends before it acts on others: a message of
    /// theirs before it wakes anyone (`UserActor::send_message`), a command of theirs before it is
    /// looked for (`UserActor::execute_command`) - said in its thread, as a message is.
    /// Answered in the frontends' terms, as what a person asked for fails.
    ///
    /// # Errors
    /// `ChannelError::ThreadNotOpen` for a thread closed or not the channel's, `ClosedCircle` for
    /// one whose circle is closed to `sender`.
    pub(crate) fn require_may_say(
        &self,
        sender: ActorId,
        thread: ThreadId,
    ) -> Result<(), ChannelError> {
        let there = self.require_thread_open(thread)?;
        let channel = self.id;
        self.require_in_circle(sender, thread, &there)
            .map_err(|_| ChannelError::ClosedCircle { thread, channel })
    }

    /// The message `event` changes or asks to be answered again, as the history holds it; `None`
    /// for an event about no message.
    ///
    /// # Errors
    /// `Rejection::MessageNotFound` for a message the channel's history does not hold.
    async fn about(&self, event: &ActorEvent) -> Result<Option<Message>, Rejection> {
        let id = match event {
            ActorEvent::MessageModified(modified) => modified.id,
            ActorEvent::MessageRevoked { message, .. }
            | ActorEvent::MessageReclassified { message, .. }
            | ActorEvent::RetryRequested { target: RetryTarget::Message(message), .. } => *message,
            _ => return Ok(None),
        };
        self.message(id).await.map(Some).ok_or(Rejection::MessageNotFound)
    }

    /// Nothing if what `event`, sent in `context`, needs of the channel as it stands holds - in
    /// `there`, its thread, about `about`, the message it is about, in a channel classified
    /// `classification`; why not otherwise (the points of `admit` but its sender, its action, its
    /// parts and its attachments).
    async fn precondition(
        &self,
        event: &Envelope,
        there: &Thread,
        about: Option<Message>,
        context: &SecurityContext,
        classification: &Classification,
    ) -> Result<(), Rejection> {
        let (sender, thread) = (event.context.sender_id, event.context.thread_id);
        let about = move || about.ok_or(Rejection::MessageNotFound);
        let given = |holds: bool| holds.then_some(()).ok_or(Rejection::Invalid);
        let changed = |holds: bool| holds.then_some(()).ok_or(Rejection::MessageUnchangeable);
        match &event.event {
            ActorEvent::CompleteMessageGenerated(_) => {
                self.require_in_circle(sender, thread, there)
            }
            ActorEvent::MessageModified(modified) => changed(about()?.modify(modified)),
            ActorEvent::MessageRevoked { at, .. } => changed(about()?.revoke(*at)),
            ActorEvent::MessageReclassified { classification: new, .. } => {
                self.policies.confidentiality().require_publish(
                    context,
                    new,
                    classification,
                    || Rejection::ClassificationRefused,
                )?;
                changed(about()?.reclassify(new))
            }
            ActorEvent::RetryRequested { target: RetryTarget::Message(_), author } => {
                let message = about()?;
                if message.revoked.is_some() {
                    return Err(Rejection::MessageUnchangeable);
                }
                let there = self.runs_in(*author, thread);
                given(message.sender_id == *author && self.has_turns(*author) && there)
            }
            // Whether the turn can be answered again is asked here (issue 567); whether it is still
            // under way as the request is delivered, where the turn is ended (`enter`). Where the
            // turn runs or ran, which the request names (issue 602).
            ActorEvent::RetryRequested { target: RetryTarget::Turn(turn), author } => {
                let ran_there = self.retryable_turn(*author, *turn).await == Some(thread);
                let in_its_thread = ran_there && self.runs_in(*author, thread);
                given(self.has_turns(*author) && in_its_thread)
            }
            // A person's answer says their part alone (issue 419): who decided is the approver's to
            // say, from their answers - and which agent asked, and whether they may approve its
            // calls, which the approver asks, holding the request (issue 567).
            ActorEvent::InquiryAnswered { answer: Answer::Approval { decision, .. }, .. } => {
                given(decision.by == sender)
            }
            // What an actor did not take it tells whom it was of, someone else in the channel.
            ActorEvent::EventRefused { to, .. } => given(*to != sender && self.runs(*to)),
            // Of an agent that takes part in the thread it is issued in (issue 602).
            ActorEvent::CommandRequested { agent, command, args } => {
                self.admit_command(context, &event.context, *agent, command, args).await?;
                given(self.runs_in(*agent, thread))
            }
            // It asks nothing of the policy beyond what a message does - an `@`-mention asks the
            // same -, of someone who takes part in the thread it names (issue 602), whose
            // moderator routes it.
            ActorEvent::NudgeRequested { participant } => {
                given(*participant != sender && self.runs_in(*participant, thread))
            }
            ActorEvent::GivenToRead { recipient, message, back } => {
                let given = (*recipient, message, back.as_ref());
                self.admit_given(event, given, context, classification).await
            }
            ActorEvent::MessageGiven { message } => self
                .policies
                .confidentiality()
                .require_publish(context, &message.classification, classification, || {
                    Rejection::ClassificationRefused
                }),
            _ => Ok(()),
        }
    }

    /// The context `event` is admitted in: its sender's, as the channel knows it now, for the
    /// initiator the event names (`security_context_of`).
    pub(super) fn admitted_in(&self, event: &Envelope) -> SecurityContext {
        self.security_context_of(event.context.sender_id, event.context.initiator_id)
    }

    /// Nothing if `issuer` may ask the agent `agent` of this channel for its command `command`
    /// (issue 516), by the request of `request`; why not otherwise. The agent takes part and
    /// carries the command out, and the issuer may invoke it (`InvokeOperation`, issue 645) -
    /// asked here, at the door, with the attributes of the agent and of the channel, never by the
    /// agent. A command the issuer may not invoke does not fit the channel as they see it, as one
    /// the agent does not carry out: what they may not invoke they are not offered either.
    ///
    /// Admitted, a person's request is kept with the arguments its parameters read of `line`, the
    /// rest of their line (`AdmittedInvocations`), which the call the agent makes of it is checked
    /// against (`take_invocation`, issue 645): who invoked a call, and with what, is not the agent
    /// side's word. A line the parameters cannot read is kept as nothing: the agent answers it
    /// without a call.
    pub(super) async fn admit_command(
        &self,
        issuer: &SecurityContext,
        request: &EventContext,
        agent: ActorId,
        command: &str,
        line: &str,
    ) -> Result<(), Rejection> {
        let (commands, attributes) = self.commands_held(agent).await.ok_or(Rejection::Invalid)?;
        let command =
            commands.into_iter().find(|c| c.name.as_str() == command).ok_or(Rejection::Invalid)?;
        let channel = self.security_attributes();
        let invoke = ActionType::InvokeOperation {
            operation: &command,
            agent: &attributes,
            channel: &channel,
        };
        self.policies.access_policy().require(issuer, invoke, |_| Rejection::Invalid).await?;
        if let (ActorId::User(by), Ok(arguments)) =
            (request.sender_id, read_arguments(&command, line))
        {
            let request = request.event_id;
            let admitted = AdmittedInvocation { request, by, agent, operation: command, arguments };
            self.invocations.admit(admitted);
        }
        Ok(())
    }

    /// Nothing if `event`, sent in `context`, may give `recipient` `message` to read, telling of a
    /// brief as `back` says (issue 557); why not otherwise. It comes from the delegate of a thread
    /// opened - no thread delegates into the line - and gives what that thread's delegation says
    /// (`Delegation`): into the thread, the open brief to the recipient, telling of no brief
    /// (`Delegation::gives_brief`), unless the thread is quiet; back into the thread it was opened
    /// at, what came of the open brief - answered, refused, its recipient gone -, of the recipient
    /// to the giver, naming that brief (`Delegation::gives_back`, issue 690); in the name of the
    /// chain that delegated (its initiator), to whom runs there; and the message is a text - no
    /// attachment, which only a message said claims, no tool call or result -, classified so that
    /// it may enter the channel (`require_parts`).
    async fn admit_given(
        &self,
        event: &Envelope,
        (recipient, message, back): (ActorId, &Message, Option<&GivenBack>),
        context: &SecurityContext,
        classification: &Classification,
    ) -> Result<(), Rejection> {
        let thread = event.context.thread_id;
        let ActorId::Delegate(delegated) = event.context.sender_id else {
            return Err(Rejection::Invalid);
        };
        let Some(origin) = self.origin_of(delegated) else {
            return Err(Rejection::Invalid);
        };
        let as_delegated = |state: &ChannelState| {
            let held = state.threads.get(&delegated).and_then(|held| held.delegation.as_ref());
            held.is_some_and(|delegation| {
                // A brief into a quiet thread would ask no agent, not even once it is woken:
                // refused, its delegate gives back that the recipient could not be asked (issue
                // 557).
                // What it claims to be - a brief, or what is given back - is what it tells of: a
                // brief of no brief, what is given back of the brief it is of (issue 690).
                let gives = match (event.is_brief(), back) {
                    (true, None) => {
                        delegation.gives_brief(recipient, message) && !self.is_quiet(thread)
                    }
                    (false, Some(back)) => {
                        thread == origin.thread && delegation.gives_back(recipient, message, back)
                    }
                    _ => false,
                };
                gives && event.context.initiator_id == delegation.initiator
            })
        };
        let as_delegated = self.state.read(as_delegated).await;
        let running_there = self.runs_in(recipient, thread);
        let text = message.attachments.is_empty()
            && message.tool_calls.is_empty()
            && message.tool_results.is_empty();
        if !(as_delegated && running_there && text) {
            return Err(Rejection::Invalid);
        }
        self.require_parts(context, message, classification)
    }

    /// Nothing if every part of `message` - the message, its attachments, its tool results and what
    /// they gave and showed - may enter the channel, classified `classification`, in `context`
    /// (issue 133); why not otherwise. What a result showed its model is one of the channel's
    /// attachments (issue 282), what it gave was kept for the channel (issue 512): both lie in its
    /// key space.
    fn require_parts(
        &self,
        context: &SecurityContext,
        message: &Message,
        classification: &Classification,
    ) -> Result<(), Rejection> {
        let mut seen =
            message.tool_results.iter().flat_map(|result| result.files.iter().chain(&result.shown));
        if !seen.all(|content| self.attachments.lies_in(self.id, content)) {
            return Err(Rejection::Invalid);
        }
        let carried = message.carried().map(|content| &content.classification);
        let parts = iter::once(&message.classification)
            .chain(carried)
            .chain(message.tool_results.iter().map(|r| &r.classification));
        for part in parts {
            self.policies.confidentiality().require_publish(
                context,
                part,
                classification,
                || Rejection::ClassificationRefused,
            )?;
        }
        Ok(())
    }

    /// Resolves the `@`-mentions in every complete message carried by `event` and stores them
    /// with it (`Message::resolve_mentions`): whom it mentions by name, and whom it addresses - a
    /// group handle those taking part in the thread it is said in (`taking_part_in`, issue 594):
    /// the event's, and of a modification, which happens in the whole channel, the thread the
    /// message was said in. Done here, once, as the message enters the channel, so that every
    /// frontend, the history, the moderator and the thread it draws into all see the same
    /// resolution (issues 29, 602).
    async fn resolve_mentions(&self, mut event: Envelope) -> Envelope {
        let directory = self.mentions();
        let thread = event.context.thread_id;
        match &mut event.event {
            ActorEvent::CompleteMessageGenerated(m) => {
                m.resolve_mentions(&directory, &self.taking_part_in(thread));
            }
            ActorEvent::MessageModified(m) => {
                let said_in = self.said_in(m.id).await.map(|(_, thread)| thread);
                let present = said_in.map(|thread| self.taking_part_in(thread));
                m.resolve_mentions(&directory, &present.unwrap_or_default());
            }
            ActorEvent::TurnFinished { messages, .. } => {
                let present = self.taking_part_in(thread);
                messages.iter_mut().for_each(|m| m.resolve_mentions(&directory, &present));
            }
            _ => {}
        }
        event
    }
}

/// The action `event` asks of the access policy in `channel`, as the channel admits it (issue 658):
/// of a change of a message, or a request to answer it again, about `about`, the message - by its
/// author, the sender its history names -; `None` for an event that asks none at the door. A
/// command asked of an agent asks whether its invoker may invoke it (`InvokeOperation`,
/// `ChannelLoop::admit_command`).
///
/// # Errors
/// `Rejection::MessageNotFound` for a change of a message without the message: no action is
/// asked of what is not there.
fn action<'a>(
    event: &ActorEvent,
    channel: &'a SecurityAttributes,
    about: Option<&Message>,
) -> Result<Option<ActionType<'a>>, Rejection> {
    let authored = |verb| {
        let author = about.map(|message| message.sender_id).ok_or(Rejection::MessageNotFound)?;
        Ok(Some(ActionType::Authored { what: "message", verb, author, holder: channel }))
    };
    Ok(match event {
        ActorEvent::MessageModified(_) => authored(Verb::Update)?,
        ActorEvent::MessageRevoked { .. } => authored(Verb::Delete)?,
        ActorEvent::MessageReclassified { .. } => authored(Verb::Custom(&RECLASSIFY))?,
        ActorEvent::RetryRequested { .. } => {
            Some(ActionType::custom(Channel::KIND, &RETRY, channel))
        }
        ActorEvent::InquiryAnswered { answer, .. } if answer.asker().is_some() => {
            Some(answering_questions(channel))
        }
        ActorEvent::CompleteMessageGenerated(message) if !message.declines.is_empty() => {
            Some(answering_questions(channel))
        }
        _ => None,
    })
}

/// What answering questions in the channel of `channel` asks (`AnswerChannel`, issue 165): of an
/// answer to an agent's questions, and of a message that declines some (`Message::declines`, issue
/// 690) - declining is answering. Asked by the door of both, and ahead by a person's actor before
/// its message names what it declines (`ChannelLoop::may_answer_questions`).
fn answering_questions(channel: &SecurityAttributes) -> ActionType<'_> {
    ActionType::custom(Channel::KIND, &ANSWER, channel)
}

/// What the tests do with the channel's door past its own API: let an event in as admitted,
/// asking nothing, and ask whether one is admitted.
#[cfg(test)]
impl ChannelLoop {
    /// `event` as the channel admits it - in the context it builds for its sender, its mentions
    /// resolved, its sender having turns of its own if `has_turns` -, without asking whether it may
    /// enter.
    pub(super) async fn admitted_unchecked(&self, event: Envelope, has_turns: bool) -> Admitted {
        let context = self.admitted_in(&event);
        Admitted { envelope: self.resolve_mentions(event).await, context, has_turns }
    }

    /// Whether `event` is admitted, as it is live (`admit`), or why not - its sender having turns
    /// of its own as its actor taken in says, whether a task of it runs or not.
    pub(super) async fn try_admit(&self, event: &Envelope) -> Result<(), Rejection> {
        let has_turns = self.has_turns(event.context.sender_id);
        self.admit(event.clone(), has_turns).await.map(drop).map_err(|refused| refused.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::channel::tests::*;
    use crate::session::channel::ResolvedParticipant;
    use crate::testing::StandIn;
    use crate::testing::{file, shown, World};
    use bytes::Bytes;
    use caelumora_api::error::AttachmentError;
    use caelumora_domain::actor::{ActorState, EventContext};
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::chain::Position;
    use caelumora_domain::channel::{BriefStage, ChannelId, Outcome, ThreadId};
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::content::ContentRef;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{MessageId, MessageRole};
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolContent};
    use caelumora_domain::turn::GivenUpReason;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::work::TurnId;
    use caelumora_security::AllowAllPolicy;
    use chrono::Utc;
    use std::collections::BTreeSet;
    use std::slice;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time;

    /// Issue 690: declining is answering - a message that names questions it declines is asked
    /// `AnswerChannel` as an answer is, and where that is refused rejected whole (`Forbidden`),
    /// never let in without what it names; one naming none asks nothing of it.
    #[tokio::test]
    async fn a_message_that_declines_questions_is_rejected_whole_where_its_writer_may_not_answer() {
        use crate::session::channel::testing::Policy;
        use caelumora_domain::inquiry::InquiryId;
        let refuse_answering = Policy(|action| {
            !matches!(
                action,
                ActionType::Entity { verb: Verb::Custom(verb), .. } if *verb == ANSWER
            )
        });
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(refuse_answering)).await;
        let her = ActorId::User(alice.id);
        let said = |declines: Vec<InquiryId>| {
            let message = Message { sender_id: her, declines, ..make_message(MessageId::new()) };
            let context = EventContext { sender_id: her, ..channel.event_context() };
            Envelope::new(context, ActorEvent::CompleteMessageGenerated(message))
        };
        assert_eq!(
            channel.try_admit(&said(vec![InquiryId::new()])).await,
            Err(Rejection::Forbidden),
            "naming what she may not decline"
        );
        assert_eq!(channel.try_admit(&said(Vec::new())).await, Ok(()), "naming nothing");
    }

    /// What the channel records of a turn besides its messages comes from an actor that answers in
    /// turns of its own, as it tells (`Actor::turns`): not from a user, nor from an actor that has
    /// none, whatever its id.
    #[tokio::test]
    async fn what_an_agent_says_of_its_turns_and_commands_comes_from_it_alone() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let (agent, without) = (ActorId::Agent(AgentId::new()), ActorId::Agent(AgentId::new()));
        let her = ActorId::User(alice.id);
        let line = ThreadId::line(channel.id);
        let participant = || ResolvedParticipant::approver(channel.session_id, channel.id);
        let with_turns = Arc::new(StandIn::new(agent, "agent", ActorState::Idle));
        channel.adopt(with_turns, participant(), in_thread_alone(line), None, None).await;
        let no_turns = Arc::new(StandIn::without_turns(without, "without"));
        channel.adopt(no_turns, participant(), in_thread_alone(line), None, None).await;
        let sent = |sender: ActorId, event: ActorEvent| {
            Envelope::new(EventContext { sender_id: sender, ..channel.event_context() }, event)
        };
        let turn_id = TurnId::new();
        let activity = "compacting its context".to_string();
        let of_a_turn = [
            ActorEvent::PlanStepStarted {
                turn_id,
                step_index: 0,
                total_steps: 1,
                description: "first".to_string(),
            },
            ActorEvent::PlanStepFinished {
                turn_id,
                step_index: 0,
                total_steps: 1,
                description: "first".to_string(),
            },
            ActorEvent::ActivityStarted { turn_id, activity: activity.clone() },
            ActorEvent::ActivityFinished { turn_id, activity, output: "done".to_string() },
            ActorEvent::TurnFinished { turn_id, messages: Vec::new(), deferred: false },
            ActorEvent::TurnGivenUp { turn_id, reason: GivenUpReason::Left },
            // A prompt part its turn no longer gives (issue 537).
            ActorEvent::MessageWithdrawn { message: MessageId::new(), at: Utc::now() },
        ];
        for event in of_a_turn {
            let kind = event.kind();
            assert_eq!(
                channel.try_admit(&sent(agent, event.clone())).await,
                Ok(()),
                "{kind} of an agent's turn, in its own name"
            );
            assert_eq!(
                channel.try_admit(&sent(without, event.clone())).await,
                Err(Rejection::Invalid),
                "{kind}: not of an actor without turns of its own"
            );
            assert_eq!(
                channel.try_admit(&sent(her, event)).await,
                Err(Rejection::Invalid),
                "{kind}: no user's to say"
            );
        }
        let of_the_session = ActorEvent::CommandExecuted {
            command: "agent wakeup".to_string(),
            args: String::new(),
            output: "Woke.".to_string(),
            to: None,
            turn_id: None,
        };
        assert_eq!(
            channel.try_admit(&sent(her, of_the_session.clone())).await,
            Ok(()),
            "a command of the session is run by a user, in no turn"
        );
        assert_eq!(
            channel.try_admit(&sent(agent, of_the_session)).await,
            Err(Rejection::Invalid),
            "an agent runs no command of the session"
        );
        // What an agent once told of a command it carried out - to everyone in its turn, or to its
        // issuer alone - is a record of old, read back from the history: nobody sends it any more
        // (issue 645), neither an agent nor a person.
        let of_old = [
            ActorEvent::CommandExecuted {
                command: "agent wakeup".to_string(),
                args: String::new(),
                output: "Woke.".to_string(),
                to: Some(her),
                turn_id: None,
            },
            ActorEvent::CommandExecuted {
                command: "compact".to_string(),
                args: String::new(),
                output: "done".to_string(),
                to: None,
                turn_id: Some(turn_id),
            },
            ActorEvent::CommandFailed {
                command: "compact".to_string(),
                reason: "it failed".to_string(),
                to: her,
                turn_id: None,
            },
        ];
        for event in of_old {
            let kind = event.kind();
            for sender in [agent, her] {
                let refused = channel.try_admit(&sent(sender, event.clone())).await;
                assert_eq!(refused, Err(Rejection::Invalid), "{kind} from {sender}");
            }
        }
    }

    /// Issue 649: anyone in the channel nudges someone else there - an agent as a user does, and
    /// an actor without turns of its own -, never itself, nor one who takes no part.
    #[tokio::test]
    async fn a_nudge_comes_from_anyone_in_the_channel_for_someone_else() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let (agent, without) = (ActorId::Agent(AgentId::new()), ActorId::Agent(AgentId::new()));
        let her = ActorId::User(alice.id);
        let line = ThreadId::line(channel.id);
        let participant = || ResolvedParticipant::approver(channel.session_id, channel.id);
        let with_turns = Arc::new(StandIn::new(agent, "agent", ActorState::Idle));
        channel.adopt(with_turns, participant(), in_thread_alone(line), None, None).await;
        let no_turns = Arc::new(StandIn::without_turns(without, "without"));
        channel.adopt(no_turns, participant(), in_thread_alone(line), None, None).await;
        let nudge = |sender: ActorId, participant: ActorId| {
            let context = EventContext { sender_id: sender, ..channel.event_context() };
            Envelope::new(context, ActorEvent::NudgeRequested { participant })
        };

        for (sender, nudged) in [(agent, without), (without, agent), (her, agent)] {
            assert_eq!(
                channel.try_admit(&nudge(sender, nudged)).await,
                Ok(()),
                "{sender} nudges {nudged}"
            );
        }
        let stranger = ActorId::Agent(AgentId::new());
        for (sender, nudged) in [(agent, agent), (agent, stranger)] {
            assert_eq!(
                channel.try_admit(&nudge(sender, nudged)).await,
                Err(Rejection::Invalid),
                "{sender} does not nudge {nudged}"
            );
        }
    }

    /// A request to answer again names one with turns of its own (`Actor::turns`), whose turn
    /// answers anew: of a message of one without turns, it is refused, whatever its id.
    #[tokio::test]
    async fn a_request_to_answer_again_names_one_with_turns_of_its_own() {
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let (her, line) = (ActorId::User(alice.id), ThreadId::line(channel.id));
        let (with, without) = (ActorId::Agent(AgentId::new()), ActorId::Agent(AgentId::new()));
        let participant = || ResolvedParticipant::approver(channel.session_id, channel.id);
        let with_turns = Arc::new(StandIn::new(with, "with", ActorState::Idle));
        channel.adopt(with_turns, participant(), in_thread_alone(line), None, None).await;
        let no_turns = Arc::new(StandIn::without_turns(without, "without"));
        channel.adopt(no_turns, participant(), in_thread_alone(line), None, None).await;
        let said_by = |sender| Message { sender_id: sender, ..make_message(MessageId::new()) };
        let (its, theirs) = (said_by(with), said_by(without));
        channel.record_said(vec![its.clone(), theirs.clone()]).await;
        let retry = |message: &Message| {
            let target = RetryTarget::Message(message.id);
            let asked = ActorEvent::RetryRequested { target, author: message.sender_id };
            Envelope::new(EventContext { sender_id: her, ..channel.event_context() }, asked)
        };

        assert_eq!(channel.try_admit(&retry(&its)).await, Ok(()), "of one with turns");
        assert_eq!(
            channel.try_admit(&retry(&theirs)).await,
            Err(Rejection::Invalid),
            "not of one without turns"
        );
    }

    /// Issue 557: what a delegate gives is admitted as its thread's delegation says - what came of
    /// a brief given, back where the thread was opened, of its recipient to its giver, in the
    /// delegating chain's name, naming that brief (issue 690) -, from the delegate of a thread
    /// opened alone, to whom runs there, as a text of a classification the channel may hold.
    #[tokio::test]
    async fn a_delegate_gives_what_its_delegation_says_alone() {
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let stage = BriefStage::Given { at: Position::START };
        let (channel, thread) = with_a_delegate(&alice, &bob, stage).await;
        let answered = told_of_open(&channel, thread, Outcome::Answered).await;
        let hers = ActorId::User(alice.id);
        let his = ActorId::User(bob.id);
        let line = ThreadId::line(channel.id);
        let delegate = ActorId::Delegate(thread);
        let fits = Classification::CHANNEL_DEFAULT;
        // Back where the thread was opened, telling of a brief as `back` says.
        let telling = |back| given(&channel, delegate, line, his, hers, fits.clone(), back);
        let given = |sender, thread_id, recipient, giver, classification| {
            let told = Some(answered);
            given(&channel, sender, thread_id, recipient, giver, classification, told)
        };
        let back = given(delegate, line, his, hers, fits.clone());
        assert_eq!(channel.try_admit(&back).await, Ok(()), "back where the thread was opened");
        let another = GivenBack { calling_message: MessageId::new(), ..answered };
        let follows = GivenBack { outcome: Outcome::Deferred, ..answered };
        let refused = [
            (telling(None), "back without telling of the brief it is of"),
            (telling(Some(another)), "back telling of another brief"),
            (telling(Some(follows)), "back telling that an answer follows not deferred"),
            (given(hers, line, his, hers, fits.clone()), "from one who is no delegate"),
            (
                given(ActorId::Delegate(ThreadId::new()), line, his, hers, fits.clone()),
                "from the delegate of a thread not opened at it",
            ),
            (given(ActorId::Delegate(line), line, his, hers, fits.clone()), "from the line's"),
            (given(delegate, thread, his, hers, fits.clone()), "into its thread but the brief"),
            (given(delegate, thread, delegate, hers, fits.clone()), "to itself"),
            (given(delegate, line, hers, hers, fits.clone()), "back to another than its giver"),
            (
                given(delegate, line, his, ActorId::Agent(AgentId::new()), fits.clone()),
                "of another than its recipient",
            ),
            (
                Envelope {
                    context: EventContext { initiator_id: his, ..back.context.clone() },
                    ..back.clone()
                },
                "in another chain than the one that delegated",
            ),
            (
                Envelope {
                    event: ActorEvent::GivenToRead {
                        recipient: his,
                        message: Message {
                            sender_id: hers,
                            tool_calls: vec![make_tool_call("calculator")],
                            classification: fits.clone(),
                            ..make_message(MessageId::new())
                        },
                        back: Some(answered),
                    },
                    ..back.clone()
                },
                "but a text",
            ),
        ];
        for (envelope, why) in refused {
            assert_eq!(channel.try_admit(&envelope).await, Err(Rejection::Invalid), "not {why}");
        }
        let above = Classification::general(Confidentiality::StrictlyConfidential);
        assert_eq!(
            channel.try_admit(&given(delegate, line, his, hers, above)).await,
            Err(Rejection::ClassificationRefused),
            "nor what may not flow in"
        );
    }

    /// Issue 690: a brief tells of no brief - the open brief, given to its recipient in the thread
    /// delegated into, is refused with what is given back of one, as it is admitted without.
    #[tokio::test]
    async fn a_brief_telling_of_a_brief_is_refused() {
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let (channel, thread) = with_a_delegate(&alice, &bob, BriefStage::Waiting).await;
        let delegation = channel.delegation(thread).await.expect("delegated");
        let open = delegation.briefs.front().expect("a brief open").message.clone();
        let context = EventContext {
            sender_id: ActorId::Delegate(thread),
            initiator_id: delegation.initiator,
            thread_id: thread,
            ..channel.event_context()
        };
        let recipient = delegation.recipient;
        // Taking part in the thread delegated into, as a sub-agent founds it.
        let running = channel.actors.get(recipient).expect("its recipient runs");
        running.threads.rcu(|threads| {
            let mut threads = BTreeSet::clone(threads);
            threads.insert(thread);
            threads
        });
        let briefing = |back| {
            let given = ActorEvent::GivenToRead { recipient, message: open.clone(), back };
            Envelope::new(context.clone(), given)
        };
        assert_eq!(channel.try_admit(&briefing(None)).await, Ok(()), "the open brief");
        let told = told_of_open(&channel, thread, Outcome::Answered).await;
        assert_eq!(
            channel.try_admit(&briefing(Some(told))).await,
            Err(Rejection::Invalid),
            "not telling of a brief"
        );
    }

    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    async fn a_message_carries_only_what_its_sender_uploaded_for_the_channel() {
        let world = World::new().await;
        let session = world.shared_session(&[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let channel = main.channel();
        let hers = World::as_user(world.alice);
        let attachments = world.kernel.attachment_manager();
        let upload = || attachments.create(&hers, &channel, "a.txt", None, (1, file("a")));
        let (alice, bob) = (ActorId::User(world.alice), ActorId::User(world.bob));
        let sent = |sender: ActorId, event: ActorEvent| {
            Envelope::new(EventContext { sender_id: sender, ..main.event_context() }, event)
        };
        let said = |sender: ActorId, attachments: Vec<ContentRef>| {
            sent(
                sender,
                ActorEvent::CompleteMessageGenerated(Message {
                    sender_id: sender,
                    attachments,
                    content: None,
                    classification: main.classification(),
                    ..make_message(MessageId::new())
                }),
            )
        };

        let hers = upload().await.unwrap();
        assert_eq!(
            main.try_admit(&said(bob, vec![hers.clone()])).await,
            Err(Rejection::Invalid),
            "not his"
        );
        let in_her_name = sent(
            bob,
            ActorEvent::CompleteMessageGenerated(Message {
                sender_id: alice,
                attachments: vec![hers.clone()],
                content: None,
                classification: main.classification(),
                ..make_message(MessageId::new())
            }),
        );
        assert_eq!(
            main.try_admit(&in_her_name).await,
            Err(Rejection::Invalid),
            "not his for a message naming her"
        );
        let call = ToolCall { id: None, arguments: serde_json::json!({}), ..make_tool_call("f") };
        let giving = |file: ContentRef| {
            let result = ToolCallResult {
                files: vec![file],
                ..ToolCallResult::of(
                    &call,
                    Default::default(),
                    "done".to_string(),
                    main.classification(),
                )
            };
            sent(
                alice,
                ActorEvent::CompleteMessageGenerated(Message {
                    sender_id: alice,
                    role: MessageRole::Tool,
                    tool_results: vec![result],
                    content: None,
                    classification: main.classification(),
                    ..make_message(MessageId::new())
                }),
            )
        };
        let png = ToolContent {
            name: "d.png".to_string(),
            bytes: Bytes::from_static(b"\x89PNG\r\n\x1a\ndrawn"),
        };
        let drawn = attachments
            .create_content(
                &World::as_user(world.alice),
                &channel,
                main.classification(),
                vec![png],
            )
            .await
            .unwrap()
            .remove(0);
        assert_eq!(
            main.try_admit(&giving(drawn.clone())).await,
            Ok(()),
            "what a tool gave (issue 512): kept for the channel"
        );
        assert_eq!(
            main.try_admit(&giving(drawn.clone())).await,
            Ok(()),
            "and waiting for no message, so claimed by none"
        );
        let drawn_elsewhere = ContentRef {
            key: format!("attachments/{}/{}", ChannelId::new(), drawn.id),
            ..drawn.clone()
        };
        assert_eq!(
            main.try_admit(&giving(drawn_elsewhere)).await,
            Err(Rejection::Invalid),
            "not another channel's"
        );
        let drawn_above = ContentRef {
            classification: Classification::general(Confidentiality::StrictlyConfidential),
            ..drawn
        };
        assert_eq!(
            main.try_admit(&giving(drawn_above)).await,
            Err(Rejection::ClassificationRefused),
            "nor what may not flow in"
        );
        let elsewhere = ContentRef {
            key: format!("attachments/{}/{}", ChannelId::new(), hers.id),
            ..hers.clone()
        };
        let showing = |shown: ContentRef| {
            sent(
                alice,
                ActorEvent::CompleteMessageGenerated(Message {
                    sender_id: alice,
                    role: MessageRole::Tool,
                    tool_results: vec![ToolCallResult {
                        shown: vec![shown],
                        ..ToolCallResult::of(
                            &call,
                            Default::default(),
                            "shown".to_string(),
                            main.classification(),
                        )
                    }],
                    content: None,
                    classification: main.classification(),
                    ..make_message(MessageId::new())
                }),
            )
        };
        assert_eq!(
            main.try_admit(&showing(hers.clone())).await,
            Ok(()),
            "what a result showed: one of the channel's"
        );
        assert_eq!(
            main.try_admit(&showing(elsewhere.clone())).await,
            Err(Rejection::Invalid),
            "not another channel's"
        );
        let above = ContentRef {
            classification: Classification::general(Confidentiality::StrictlyConfidential),
            ..hers.clone()
        };
        assert_eq!(
            main.try_admit(&showing(above)).await,
            Err(Rejection::ClassificationRefused),
            "nor what may not flow in"
        );
        assert_eq!(
            main.try_admit(&said(alice, vec![elsewhere])).await,
            Err(Rejection::Invalid),
            "only as it was uploaded"
        );
        let mut many = Vec::new();
        for _ in 0..11 {
            many.push(upload().await.unwrap());
        }
        assert_eq!(
            main.try_admit(&said(alice, many.clone())).await,
            Err(Rejection::Invalid),
            "more than a message carries"
        );
        assert_eq!(
            main.try_admit(&said(alice, many[..10].to_vec())).await,
            Ok(()),
            "and claimed so"
        );
        assert_eq!(
            main.try_admit(&said(alice, many[..1].to_vec())).await,
            Err(Rejection::Invalid),
            "by one message only"
        );

        let actor = main.user_actor(world.alice).unwrap();
        let mut watch = actor.watch();
        actor
            .send_message(None, None, None, vec![hers.id])
            .await
            .expect("an attachment alone is a message");
        let ActorEvent::CompleteMessageGenerated(message) =
            shown(&mut watch, "CompleteMessageGenerated").await
        else {
            unreachable!()
        };
        assert_eq!(message.attachments, slice::from_ref(&hers));
        assert_eq!(
            main.try_admit(&said(alice, vec![hers.clone()])).await,
            Err(Rejection::Invalid),
            "claimed by the message said"
        );

        let modified = |attachments: Vec<ContentRef>| {
            sent(alice, ActorEvent::MessageModified(Message { attachments, ..message.clone() }))
        };
        let added = upload().await.unwrap();
        assert_eq!(
            main.try_admit(&modified(vec![hers.clone(), added.clone()])).await,
            Ok(()),
            "what it carries, and what she uploaded"
        );
        let his = attachments
            .create(&World::as_user(world.bob), &channel, "b.txt", None, (1, file("b")))
            .await
            .unwrap();
        assert_eq!(
            main.try_admit(&modified(vec![hers.clone(), his])).await,
            Err(Rejection::Invalid),
            "never another's upload"
        );

        // Taken back, it carries nothing any more: of what it carried her actor finds none to make
        // a modification of, and refuses at once; one naming none the channel rejects (issue 567).
        actor.revoke_message(message.id).await.expect("hers to take back");
        time::timeout(Duration::from_secs(5), async {
            while main.message(message.id).await.is_none_or(|m| m.revoked.is_none()) {
                time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("taken back");
        let refused = actor
            .modify_message(message.id, None, None, vec![hers.id])
            .await
            .expect_err("nothing it carried is found")
            .downcast::<AttachmentError>()
            .expect("an attachment's error");
        assert!(matches!(refused, AttachmentError::NotFound(id) if id == hers.id));
        actor
            .modify_message(message.id, Some("again".to_string()), None, Vec::new())
            .await
            .expect("for the channel to reject");
    }

    /// Issue 658: what the channel makes of a routing - a notice, a request to respond - and its
    /// rejections are its own word, which no actor may send, as who joined or left is not.
    #[tokio::test]
    async fn what_the_channel_makes_of_a_routing_is_its_word_alone() {
        use caelumora_domain::actor::RequestReason;
        let alice = make_user("alice");
        let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
        let her = ActorId::User(alice.id);
        let context = EventContext { sender_id: her, ..channel.event_context() };
        let said = Envelope::new(
            context.clone(),
            ActorEvent::CompleteMessageGenerated(make_message(MessageId::new())),
        );
        let words = [
            ActorEvent::NotDrawnIn { message: MessageId::new(), mentioned: vec![her] },
            ActorEvent::ChainCutOff {
                message: MessageId::new(),
                max_agent_hops: 0,
                not_asked: vec![],
            },
            ActorEvent::ResponderUndecided { message: MessageId::new() },
            ActorEvent::ResponseRequested { reason: RequestReason::Mentioned },
            said.rejection(Rejection::Invalid),
        ];
        for word in words {
            let kind = word.kind();
            let sent = Envelope::new(context.clone(), word);
            assert_eq!(channel.try_admit(&sent).await, Err(Rejection::Invalid), "{kind}");
        }
    }
}
