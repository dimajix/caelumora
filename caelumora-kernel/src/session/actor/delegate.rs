//! The delegate of a thread (issue 557): the kernel's internal actor that carries what is
//! delegated into a thread - each brief given its recipient to read, one at a time - and brings
//! what came of it back to its giver, given to read where the thread was opened.

use anyhow::Result;
use async_trait::async_trait;
use caelumora_api::actor::{Actor, Answering};
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{ActorEvent, ActorId, Envelope, EventContext};
use caelumora_domain::channel::{
    Brief, BriefStage, ChannelId, Delegation, GivenBack, Outcome, ThreadId,
};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::history::Heard;
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::prompt_catalogue::{context, PromptCatalogue};
use caelumora_domain::session::SessionId;
use caelumora_domain::text::shortened;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::TurnId;
use serde::Serialize;
use std::collections::HashMap;
use std::sync;
use std::sync::Arc;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

/// The delegate of a thread (issue 557): built by the channel from what its state holds of the
/// thread's delegation, and kept in step with it as the channel changes it (`sync`) - the channel
/// alone moves a brief on, as it records or refuses what the delegate gives. It gives the open
/// brief to the recipient, in the thread, in the delegating chain's name; takes the recipient's
/// first turn that ends after the brief was given as the one answering it; and gives what came of
/// it to the giver where the thread was opened: the turn's answer alone (`answer`), that the turn
/// ended without one, that it was given up and why, that the recipient could not be asked - the
/// brief refused -, or that it left. A turn whose answer is deferred (issue 591) answers nothing
/// yet: once the channel took the brief as deferred, the giver is given back that the answer
/// follows, and the recipient's next turn end answers the brief - in a closed circle, where the
/// delegate alone asks the recipient anything, that of the turn deferred.
/// It hears what goes to the users of its thread (`Recipients::reaches`): after a restart it reads
/// on from where its open brief was given (`heard`), so that an answer recorded meanwhile is not
/// lost.
#[derive(Debug)]
pub(crate) struct DelegateActor {
    thread: ThreadId,
    /// Where the thread was opened: where what came of a brief is given back.
    origin: ThreadId,
    session_id: SessionId,
    channel_id: ChannelId,
    /// What the recipient is called, which what is given back of it carries.
    recipient_name: String,
    prompts: Arc<PromptCatalogue>,
    /// The delegation as the channel's state holds it (`sync`).
    delegation: sync::Mutex<Delegation>,
    /// Woken as the delegation changes.
    changed: Notify,
    /// Cancelled by `stop` and `end`: its run ends.
    ended: CancellationToken,
}

/// The most of an answer a delegate gives back, in characters (issue 619): what goes beyond is cut,
/// with a notice. About 4 000 tokens.
const MAX_ANSWER: usize = 16_000;

/// Where a delegate stands in its run: what it gave and waits for the channel to follow.
#[derive(Debug, Default)]
struct Carrying {
    /// The brief it gave last, until the channel records it given.
    briefed: Option<MessageId>,
    /// The brief it gave back what came of, until the channel takes the brief as answered.
    answered: Option<MessageId>,
    /// The brief whose answer was deferred, of which it told the giver that it follows, until the
    /// channel takes the giver as told (issue 591).
    told: Option<MessageId>,
    /// What the recipient said last in each of its turns not ended yet: the answer, if it is one,
    /// once the turn that answers the brief ends. Taken from what it says, not from the end of the
    /// turn, whose messages the history does not keep for a delegate reading on after a restart.
    said: HashMap<TurnId, Message>,
    /// Whether the recipient left the thread: what is open is given back as such.
    gone: bool,
}

impl DelegateActor {
    /// The delegate of `thread` of the channel `channel_id` of session `session_id`, opened at
    /// `origin`, carrying `delegation` to its recipient, called `recipient_name`, telling what came
    /// of a brief by `prompts`.
    pub(crate) fn new(
        thread: ThreadId,
        origin: ThreadId,
        session_id: SessionId,
        channel_id: ChannelId,
        delegation: Delegation,
        recipient_name: String,
        prompts: Arc<PromptCatalogue>,
    ) -> Self {
        Self {
            thread,
            origin,
            session_id,
            channel_id,
            recipient_name,
            prompts,
            delegation: sync::Mutex::new(delegation),
            changed: Notify::new(),
            ended: CancellationToken::new(),
        }
    }

    /// Takes `delegation` as the channel's state holds it now: briefs delegated, given, deferred -
    /// the giver told so -, answered or dropped since.
    pub(crate) fn sync(&self, delegation: Delegation) {
        *self.delegation() = delegation;
        self.changed.notify_one();
    }

    fn delegation(&self) -> sync::MutexGuard<'_, Delegation> {
        self.delegation.lock().unwrap_or_else(sync::PoisonError::into_inner)
    }

    /// The open brief, if one is.
    fn open(&self) -> Option<Brief> {
        self.delegation().briefs.front().cloned()
    }

    /// The context it gives in, in `thread`: its own, the delegating chain's initiator as the
    /// initiator - both directions answer the chain that delegated.
    fn context(&self, thread: ThreadId) -> EventContext {
        let id = ActorId::Delegate(self.thread);
        let own = Answering::own(self.session_id, self.channel_id, thread, id, self.name());
        EventContext { initiator_id: self.delegation().initiator, ..own.event_context }
    }

    /// Does what the open brief waits for of it: gives it to the recipient, once, in the thread -
    /// or, if the recipient left, gives back that it did. Of a brief whose answer was deferred, it
    /// first tells the giver that the answer follows, once (issue 591): the channel takes what is
    /// given back next as that, also from a recipient that left meanwhile.
    async fn carry(&self, carrying: &mut Carrying, tx: &dyn EventSender) {
        let Some(open) = self.open() else { return };
        if carrying.answered == Some(open.message.id) {
            return;
        }
        if let BriefStage::Deferred { told: false, .. } = open.stage {
            let to_tell = carrying.told != Some(open.message.id);
            if let Some(text) = self.told(Outcome::Deferred, context! {}).filter(|_| to_tell) {
                if self.send_back(&open, Outcome::Deferred, text, None, tx).await {
                    carrying.told = Some(open.message.id);
                }
            }
            return;
        }
        if carrying.gone {
            if let Some(text) = self.told(Outcome::Left, context! {}) {
                self.give_back(carrying, &open, Outcome::Left, text, None, tx).await;
            }
            return;
        }
        if open.stage != BriefStage::Waiting || carrying.briefed == Some(open.message.id) {
            return;
        }
        let recipient = self.delegation().recipient;
        let given =
            ActorEvent::GivenToRead { recipient, message: open.message.clone(), back: None };
        match tx.send(Envelope::new(self.context(self.thread), given)).await {
            Ok(()) => carrying.briefed = Some(open.message.id),
            Err(e) => warn!("Delegate of thread {} could not give a brief: {:#}", self.thread, e),
        }
    }

    /// Gives `text`, telling that `outcome` came of `open`, back to the giver where the thread was
    /// opened (`send_back`), once: the channel takes the brief as answered as it records it, or
    /// drops it if it refuses.
    async fn give_back(
        &self,
        carrying: &mut Carrying,
        open: &Brief,
        outcome: Outcome,
        text: String,
        classification: Option<Classification>,
        tx: &dyn EventSender,
    ) {
        if self.send_back(open, outcome, text, classification, tx).await {
            carrying.answered = Some(open.message.id);
        }
    }

    /// Sends `text`, telling that `outcome` came of `open`, back to the giver where the thread was
    /// opened - of the recipient, classified `classification`, else as the brief -, naming the
    /// brief by the message carrying its call (`GivenBack`, issue 690). Whether it was sent.
    async fn send_back(
        &self,
        open: &Brief,
        outcome: Outcome,
        text: String,
        classification: Option<Classification>,
        tx: &dyn EventSender,
    ) -> bool {
        let (giver, recipient) = {
            let delegation = self.delegation();
            (delegation.giver, delegation.recipient)
        };
        let classification = classification.unwrap_or_else(|| open.message.classification.clone());
        let message = Message {
            id: MessageId::new(),
            sender_id: recipient,
            sender_name: self.recipient_name.clone(),
            role: MessageRole::User,
            content: Some(text),
            ..Message::new(classification)
        };
        let back = Some(GivenBack { calling_message: open.calling_message, outcome });
        let given = ActorEvent::GivenToRead { recipient: giver, message, back };
        match tx.send(Envelope::new(self.context(self.origin), given)).await {
            Ok(()) => true,
            Err(e) => {
                warn!("Delegate of thread {} could not give back: {:#}", self.thread, e);
                false
            }
        }
    }

    /// The kernel's text telling that `outcome` came of a brief, with `values`
    /// (`Outcome::told_key`); none for an answer, which is told by its own words.
    fn told(&self, outcome: Outcome, values: impl Serialize) -> Option<String> {
        outcome.told_key().map(|key| self.text(&key, values))
    }

    /// The text of the kernel's `key`, with `values`.
    fn text(&self, key: &str, values: impl Serialize) -> String {
        self.prompts.render(key, values).unwrap_or_else(|e| {
            warn!("Delegate of thread {} cannot render {}: {}", self.thread, key, e);
            String::new()
        })
    }

    /// Takes in `envelope`: what the recipient says, the end of its turn that answers the open
    /// brief - not one whose answer is deferred (issue 591) -, its leave, and a brief refused.
    async fn take_in(&self, envelope: Envelope, carrying: &mut Carrying, tx: &dyn EventSender) {
        let recipient = self.delegation().recipient;
        let open = self.open().filter(|open| carrying.answered != Some(open.message.id));
        // The end of a turn after the open brief was given: its answer.
        let answers = open.as_ref().and_then(Brief::given_at).is_some_and(|given_at| {
            envelope.context.position.is_some_and(|position| position > given_at)
        });
        match envelope.event {
            ActorEvent::EventRejected { message: Some(refused), reason, .. } => {
                warn!("Delegate of thread {} was refused a brief: {:?}", self.thread, reason);
                let refused = open.filter(|open| open.message.id == refused);
                if let (Some(open), Some(text)) =
                    (refused, self.told(Outcome::NotAsked, context! {}))
                {
                    self.give_back(carrying, &open, Outcome::NotAsked, text, None, tx).await;
                }
            }
            // Announced in the name of whoever let it go.
            ActorEvent::ParticipantLeft { participant, .. } if participant == recipient => {
                carrying.gone = true;
                info!("Delegate of thread {}: its recipient left", self.thread);
            }
            _ if envelope.context.sender_id != recipient => {}
            // A step of a plan (`Message::internal`) is no part of its answer.
            ActorEvent::CompleteMessageGenerated(message) if !message.internal => {
                if let Some(turn) = message.turn_id {
                    carrying.said.insert(turn, message);
                }
            }
            // Its answer follows, as its next turn end: the channel takes the brief as deferred.
            ActorEvent::TurnFinished { deferred: true, .. } => {}
            ActorEvent::TurnFinished { turn_id, .. } => {
                let last = carrying.said.remove(&turn_id);
                if let (Some(open), Some((outcome, text, classification))) =
                    (open.filter(|_| answers), self.answer(last))
                {
                    self.give_back(carrying, &open, outcome, text, classification, tx).await;
                }
            }
            ActorEvent::TurnGivenUp { turn_id, reason } => {
                carrying.said.remove(&turn_id);
                let cause = reason.cause();
                if let (Some(open), Some(text)) =
                    (open.filter(|_| answers), self.told(Outcome::GivenUp, context! { cause }))
                {
                    self.give_back(carrying, &open, Outcome::GivenUp, text, None, tx).await;
                }
            }
            _ => {}
        }
    }

    /// What came of the open brief, of what the turn answering it said `last` (issue 619), and
    /// how it is told: its words if it is the turn's answer (`Message::is_answer`), bounded
    /// (`bounded`) and classified as they are; else that the turn ended without one - its remarks
    /// before tool calls are steps of its work, not what came of it -, classified as the brief. A
    /// remark whose calls only its sender sees - private notes, the agent's memory - is published
    /// without them (`Message::published`), and looks like an answer where the turn ends after
    /// them without words, or is cancelled before it says any.
    fn answer(&self, last: Option<Message>) -> Option<(Outcome, String, Option<Classification>)> {
        match last.filter(Message::is_answer) {
            Some(Message { content: Some(text), classification, .. }) if !text.is_empty() => {
                Some((Outcome::Answered, self.bounded(&text), Some(classification)))
            }
            _ => {
                let told = self.told(Outcome::Unanswered, context! {});
                told.map(|text| (Outcome::Unanswered, text, None))
            }
        }
    }

    /// `text` cut after `MAX_ANSWER` characters, with a notice that it was, if it is longer - the
    /// notice rendered whether or not it is needed.
    fn bounded(&self, text: &str) -> String {
        let notice = self.text("kernel.delegation_cut", context! { limit => MAX_ANSWER });
        shortened(text, MAX_ANSWER, &format!("\n\n{notice}"))
    }
}

#[async_trait]
impl Actor for DelegateActor {
    fn id(&self) -> ActorId {
        ActorId::Delegate(self.thread)
    }

    fn name(&self) -> Name {
        ActorId::delegate_name()
    }

    /// What it waits for of its thread: what the recipient says, the end of its turn, its leave,
    /// and what of its own was not let in.
    fn event_filter(&self) -> fn(&Envelope) -> bool {
        |envelope| {
            matches!(
                envelope.event,
                ActorEvent::CompleteMessageGenerated(_)
                    | ActorEvent::TurnFinished { .. }
                    | ActorEvent::TurnGivenUp { .. }
                    | ActorEvent::ParticipantLeft { .. }
                    | ActorEvent::EventRejected { .. }
            )
        }
    }

    async fn run(&self, mut rx: Box<dyn EventReceiver>, tx: Box<dyn EventSender>) -> Result<()> {
        info!("Delegate of thread {} started", self.thread);
        let mut carrying = Carrying::default();
        loop {
            self.carry(&mut carrying, &*tx).await;
            tokio::select! {
                () = self.ended.cancelled() => break,
                () = self.changed.notified() => {}
                received = rx.recv() => match received {
                    Some(envelope) => self.take_in(envelope, &mut carrying, &*tx).await,
                    None => break,
                },
            }
        }
        info!("Delegate of thread {} ended", self.thread);
        Ok(())
    }

    /// Where its open brief was given, if it was: what it reads on from as it starts again, so
    /// that the answer to it is not lost however long it did not run.
    async fn heard(&self) -> Option<Heard> {
        self.open().as_ref().and_then(Brief::given_at).map(Heard::at)
    }

    fn stop(&self) {
        self.ended.cancel();
    }

    fn end(&self) {
        self.ended.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::transport::{InMemoryEventReceiver, InMemoryEventSender};
    use caelumora_domain::actor::Rejection;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::chain::Position;
    use caelumora_domain::channel::Word;
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::prompt_catalogue::{KERNEL, KERNEL_PROMPTS};
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCallResult, ToolResultStatus};
    use caelumora_domain::turn::GivenUpReason;
    use caelumora_domain::user::UserId;
    use std::collections::VecDeque;
    use std::time::Duration;
    use tokio::sync::mpsc;
    use tokio::task::JoinHandle;
    use tokio::time;

    /// A delegate of a thread opened at the line, delegated into by a user to an agent, running -
    /// with what the channel's state holds of its delegation, which the test moves on as the
    /// channel would (`sync`).
    struct Running {
        delegate: Arc<DelegateActor>,
        delegation: Delegation,
        to_it: mpsc::Sender<Envelope>,
        given: mpsc::Receiver<Envelope>,
        run: JoinHandle<Result<()>>,
        thread: ThreadId,
        line: ThreadId,
        /// What each message it gave tells of a brief (issue 690), by the message's id.
        backs: HashMap<MessageId, Option<GivenBack>>,
    }

    fn brief(giver: ActorId, text: &str, stage: BriefStage) -> Brief {
        let message = Message {
            sender_id: giver,
            content: Some(text.to_string()),
            ..make_message(MessageId::new())
        };
        Brief { message, calling_message: MessageId::new(), stage }
    }

    fn running(briefs: impl FnOnce(ActorId) -> Vec<Brief>) -> Running {
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let (thread, line) = (ThreadId::new(), ThreadId::line(channel));
        let giver = ActorId::User(UserId::new());
        let recipient = ActorId::Agent(AgentId::new());
        let briefs = VecDeque::from(briefs(giver));
        let delegation = Delegation {
            giver,
            recipient,
            initiator: giver,
            briefs,
            word: Word::NotDue,
            briefed_in: None,
        };
        let mut prompts = PromptCatalogue::new();
        prompts.add(KERNEL, KERNEL_PROMPTS).expect("the kernel's texts");
        let delegate = Arc::new(DelegateActor::new(
            thread,
            line,
            session,
            channel,
            delegation.clone(),
            "helper".to_string(),
            Arc::new(prompts),
        ));
        let (to_it, rx) = mpsc::channel(16);
        let (tx, given) = mpsc::channel(16);
        let run = tokio::spawn({
            let delegate = Arc::clone(&delegate);
            async move {
                let rx = Box::new(InMemoryEventReceiver::new(rx));
                delegate.run(rx, Box::new(InMemoryEventSender::new(tx))).await
            }
        });
        Running { delegate, delegation, to_it, given, run, thread, line, backs: HashMap::new() }
    }

    impl Running {
        /// What it gives next: in which thread, to whom, what, in which chain.
        async fn gives(&mut self) -> (ThreadId, ActorId, Message, ActorId) {
            let envelope = time::timeout(Duration::from_secs(5), self.given.recv())
                .await
                .expect("given in time")
                .expect("running");
            let ActorEvent::GivenToRead { recipient, message, back } = envelope.event else {
                panic!("gave something else: {:?}", envelope.event);
            };
            self.backs.insert(message.id, back);
            (envelope.context.thread_id, recipient, message, envelope.context.initiator_id)
        }

        /// What `message`, which it gave, tells of a brief (issue 690).
        fn back_of(&self, message: &Message) -> Option<GivenBack> {
            self.backs.get(&message.id).copied().flatten()
        }

        /// Whether it gives nothing for a while.
        async fn gives_nothing(&mut self) -> bool {
            time::timeout(Duration::from_millis(100), self.given.recv()).await.is_err()
        }

        /// The channel recording what it gave, `recipient` given `message`, at `at`.
        fn recorded(&mut self, recipient: ActorId, message: &Message, at: u64) {
            let back = self.back_of(message);
            self.delegation.follow(recipient, message, back.as_ref(), Position::new(at));
            self.delegate.sync(self.delegation.clone());
        }

        /// The channel recording the recipient's turn ending with its answer deferred, after the
        /// open brief was given at `given`.
        fn deferred(&mut self, given: Position) {
            self.delegation.briefs[0].stage = BriefStage::Deferred { at: given, told: false };
            self.delegate.sync(self.delegation.clone());
        }

        /// `event` of `sender` in the thread, at `at`.
        async fn hears(&self, sender: ActorId, at: u64, event: ActorEvent) {
            let context = EventContext {
                sender_id: sender,
                thread_id: self.thread,
                position: Some(Position::new(at)),
                ..EventContext::default()
            };
            self.to_it.send(Envelope::new(context, event)).await.expect("running");
        }

        /// The recipient saying `messages` in its turn `turn`, which then ends, from `at` on - its
        /// end carrying no messages, as read from the history after a restart.
        async fn says(&self, turn: TurnId, messages: Vec<Message>, mut at: u64) {
            let recipient = self.delegation.recipient;
            for message in messages {
                let message = Message { sender_id: recipient, turn_id: Some(turn), ..message };
                self.hears(recipient, at, ActorEvent::CompleteMessageGenerated(message)).await;
                at += 1;
            }
            let finished =
                ActorEvent::TurnFinished { turn_id: turn, messages: Vec::new(), deferred: false };
            self.hears(recipient, at, finished).await;
        }

        /// The recipient answering `text` in its turn `turn` after a tool's message with the result
        /// of its work, from `at` on.
        async fn answers(&self, turn: TurnId, text: &str, at: u64) {
            let call = make_tool_call("look");
            let results = Message {
                role: MessageRole::Tool,
                content: None,
                tool_results: vec![ToolCallResult::of(
                    &call,
                    ToolResultStatus::Ok,
                    text.to_string(),
                    Default::default(),
                )],
                ..make_message(MessageId::new())
            };
            self.says(turn, vec![results, said(MessageRole::Assistant, text)], at).await;
        }

        /// What it gives back of the next brief, given and answered by `messages` from `at` on, the
        /// channel following both.
        async fn gives_back(&mut self, messages: Vec<Message>, at: u64) -> Message {
            let (_, _, brief, _) = self.gives().await;
            self.recorded(self.delegation.recipient, &brief, at);
            self.says(TurnId::new(), messages, at + 1).await;
            let (_, _, back, _) = self.gives().await;
            self.recorded(self.delegation.giver, &back, at + 50);
            back
        }
    }

    /// A message of `role` saying `text`, of nobody yet, in no turn.
    fn said(role: MessageRole, text: &str) -> Message {
        Message { role, content: Some(text.to_string()), ..make_message(MessageId::new()) }
    }

    /// Issue 557: a delegate gives its open brief to the recipient, in its thread, in the
    /// delegating chain's name, once; it takes the recipient's first turn that ends after the
    /// channel recorded the brief given and gives its answer back to the giver where the thread
    /// was opened, once; then the next brief, once the channel took the first as
    /// answered, whose turn it brings back as given up.
    #[tokio::test]
    async fn a_delegate_gives_its_briefs_and_brings_back_the_turns_that_answer_them() {
        let mut delegate = running(|giver| {
            vec![
                brief(giver, "look it up", BriefStage::Waiting),
                brief(giver, "and this", BriefStage::Waiting),
            ]
        });
        let (giver, recipient) = (delegate.delegation.giver, delegate.delegation.recipient);
        let calls: Vec<_> = delegate.delegation.briefs.iter().map(|b| b.calling_message).collect();
        let (thread, to, first, chain) = delegate.gives().await;
        assert_eq!((thread, to, chain), (delegate.thread, recipient, giver), "in its thread");
        assert_eq!(delegate.back_of(&first), None, "a brief tells of no brief");
        assert!(delegate.gives_nothing().await, "once");

        delegate.answers(TurnId::new(), "before", 2).await;
        delegate.recorded(recipient, &first, 5);
        assert!(delegate.gives_nothing().await, "a turn ended before the brief was given is none");
        delegate.answers(TurnId::new(), "found it", 6).await;
        let (thread, to, answer, chain) = delegate.gives().await;
        assert_eq!((thread, to, answer.sender_id, chain), (delegate.line, giver, recipient, giver));
        assert_eq!(answer.content.as_deref(), Some("found it"), "the turn's answer");
        let answered = GivenBack { calling_message: calls[0], outcome: Outcome::Answered };
        assert_eq!(delegate.back_of(&answer), Some(answered), "of the first brief, answered");
        assert!(delegate.gives_nothing().await, "given back once, until the channel follows");

        delegate.recorded(giver, &answer, 9);
        let (_, _, second, _) = delegate.gives().await;
        assert_eq!(second.content.as_deref(), Some("and this"), "the next brief");
        delegate.recorded(recipient, &second, 10);
        let given_up =
            ActorEvent::TurnGivenUp { turn_id: TurnId::new(), reason: GivenUpReason::Retried };
        delegate.hears(recipient, 11, given_up).await;
        let (_, _, message, _) = delegate.gives().await;
        assert!(
            message.content.as_deref().is_some_and(|text| text.contains("given up")),
            "that it was given up: {:?}",
            message.content
        );
        let given_up = GivenBack { calling_message: calls[1], outcome: Outcome::GivenUp };
        assert_eq!(delegate.back_of(&message), Some(given_up), "of the second, given up");
        delegate.run.abort();
    }

    /// Issue 619: of the turn answering a brief only its answer is given back - not the remarks
    /// before its tool calls, nor a step of its plan (`Message::internal`, issue 650) -, classified
    /// as it is, cut after `MAX_ANSWER` characters with a notice; a turn whose last message is no
    /// answer ended without one, classified as the brief. What the channel publishes of a remark
    /// whose calls only its sender sees - the remark without them - is taken for the answer where
    /// nothing follows it.
    #[tokio::test]
    async fn a_delegate_gives_back_the_turns_answer_alone_and_bounded() {
        let mut delegate = running(|giver| {
            let briefs = ["look it up", "and this", "and that", "and more", "and last"];
            briefs.into_iter().map(|text| brief(giver, text, BriefStage::Waiting)).collect()
        });
        let remark = Message {
            tool_calls: vec![make_tool_call("search")],
            ..said(MessageRole::Assistant, "First I look.")
        };
        let found = ToolCallResult::of(
            &remark.tool_calls[0],
            ToolResultStatus::Ok,
            "what it found".to_string(),
            Classification::CHANNEL_DEFAULT,
        );
        let result =
            Message { content: None, tool_results: vec![found], ..said(MessageRole::Tool, "") };

        let confidential = Classification::general(Confidentiality::Confidential);
        let answer = Message {
            classification: confidential.clone(),
            ..said(MessageRole::Assistant, "Found it.")
        };
        let answered = vec![remark.clone(), result.clone(), answer];
        let back = delegate.gives_back(answered, 100).await;
        assert_eq!(back.content.as_deref(), Some("Found it."), "the answer alone");
        let told = delegate.back_of(&back).map(|back| back.outcome);
        assert_eq!(told, Some(Outcome::Answered), "told as answered");
        assert_eq!(back.classification, confidential, "classified as the answer");

        let unanswered = vec![remark.clone(), result];
        let back = delegate.gives_back(unanswered, 200).await;
        let ended = Some("It ended its turn without an answer.");
        assert_eq!(back.content.as_deref(), ended, "ending on a tool's message");
        let told = delegate.back_of(&back).map(|back| back.outcome);
        assert_eq!(told, Some(Outcome::Unanswered), "told as unanswered");
        assert_eq!(back.classification, Classification::CHANNEL_DEFAULT, "as the brief");

        let long = "ä".repeat(MAX_ANSWER + 1);
        let back = delegate.gives_back(vec![said(MessageRole::Assistant, &long)], 300).await;
        let text = back.content.unwrap_or_default();
        let (kept, notice) = text.split_once("\n\n").expect("cut with a notice");
        assert_eq!(kept, "ä".repeat(MAX_ANSWER), "cut at a character's boundary");
        assert_eq!(notice, "[Cut here: the answer was longer than 16000 characters.]");

        // Documented, not wanted: what is published of a remark whose calls are hidden.
        let published = Message { tool_calls: Vec::new(), ..remark };
        let back = delegate.gives_back(vec![published], 400).await;
        assert_eq!(back.content.as_deref(), Some("First I look."), "taken for the answer");

        let step = Message { internal: true, ..said(MessageRole::Assistant, "Next I plan.") };
        let back =
            delegate.gives_back(vec![said(MessageRole::Assistant, "Done."), step], 500).await;
        assert_eq!(back.content.as_deref(), Some("Done."), "a step of a plan is no part of it");
        delegate.run.abort();
    }

    /// Issue 591: the end of a turn whose answer is deferred answers nothing; once the channel
    /// took the brief as deferred, the giver is given back that the answer follows, once, and the
    /// turn's later end - of the same turn - answers the brief.
    #[tokio::test]
    async fn a_delegate_tells_that_a_deferred_answer_follows_and_gives_it_back_later() {
        let mut delegate = running(|giver| vec![brief(giver, "look it up", BriefStage::Waiting)]);
        let (giver, recipient) = (delegate.delegation.giver, delegate.delegation.recipient);
        let call = delegate.delegation.briefs[0].calling_message;
        let (_, _, first, _) = delegate.gives().await;
        delegate.recorded(recipient, &first, 5);
        let turn = TurnId::new();
        let deferred =
            ActorEvent::TurnFinished { turn_id: turn, messages: Vec::new(), deferred: true };
        delegate.hears(recipient, 6, deferred).await;
        assert!(delegate.gives_nothing().await, "a deferred end answers nothing");

        delegate.deferred(Position::new(5));
        let (thread, to, told, _) = delegate.gives().await;
        assert_eq!((thread, to, told.sender_id), (delegate.line, giver, recipient), "to the giver");
        let follows =
            Some("It is still working on it; its answer is given to you once it is done.");
        assert_eq!(told.content.as_deref(), follows, "that the answer follows");
        let deferred = GivenBack { calling_message: call, outcome: Outcome::Deferred };
        assert_eq!(delegate.back_of(&told), Some(deferred), "told as deferred");
        assert!(delegate.gives_nothing().await, "once");
        delegate.recorded(giver, &told, 7);
        assert!(delegate.gives_nothing().await, "and not again once the giver was told");

        delegate.answers(turn, "found it", 8).await;
        let (_, to, answer, _) = delegate.gives().await;
        assert_eq!((to, answer.content.as_deref()), (giver, Some("found it")), "the answer");
        let answered = GivenBack { calling_message: call, outcome: Outcome::Answered };
        assert_eq!(delegate.back_of(&answer), Some(answered), "then answered, of the same brief");
        delegate.run.abort();
    }

    /// Issue 591: a delegate started again with a brief deferred tells the giver that the answer
    /// follows only if it was not told yet, and reads on from where the brief was given; a
    /// recipient that left while the giver was not told yet is told so after that.
    #[tokio::test]
    async fn a_delegate_started_again_tells_a_deferred_answer_once_and_what_its_recipient_left() {
        let at = Position::new(7);
        let told = BriefStage::Deferred { at, told: true };
        let mut delegate = running(|giver| vec![brief(giver, "look it up", told)]);
        let heard = delegate.delegate.heard().await.map(|heard| heard.next());
        assert_eq!(heard, Some(at), "where its brief was given");
        assert!(delegate.gives_nothing().await, "the giver was told");
        delegate.answers(TurnId::new(), "found it", 9).await;
        let (_, _, answer, _) = delegate.gives().await;
        assert_eq!(answer.content.as_deref(), Some("found it"), "the answer");
        delegate.run.abort();

        let not_told = BriefStage::Deferred { at, told: false };
        let mut delegate = running(|giver| vec![brief(giver, "look it up", not_told)]);
        let (giver, recipient) = (delegate.delegation.giver, delegate.delegation.recipient);
        let left = ActorEvent::ParticipantLeft {
            participant: recipient,
            name: "helper".to_string(),
            until: Position::new(9),
            out_of_channel: false,
        };
        delegate.hears(giver, 9, left).await;
        let (_, _, first, _) = delegate.gives().await;
        assert!(first.content.as_deref().is_some_and(|text| text.contains("still working")));
        assert!(delegate.gives_nothing().await, "nothing more before the giver was told");
        delegate.recorded(giver, &first, 10);
        let (_, _, then, _) = delegate.gives().await;
        assert_eq!(then.content.as_deref(), Some("It left before it answered."), "then its leave");
        let told = delegate.back_of(&then).map(|back| back.outcome);
        assert_eq!(told, Some(Outcome::Left), "told as left");
        delegate.run.abort();
    }

    /// Issue 557: a brief the channel refuses - its recipient gone before it was given - is given
    /// back as one its recipient could not be asked.
    #[tokio::test]
    async fn a_brief_refused_comes_back_as_not_asked() {
        let mut delegate = running(|giver| vec![brief(giver, "look it up", BriefStage::Waiting)]);
        let (_, _, first, _) = delegate.gives().await;
        let refused = ActorEvent::EventRejected {
            rejected: "GivenToRead".to_string(),
            message: Some(first.id),
            reason: Rejection::Invalid,
        };
        delegate.hears(ActorId::System, 3, refused).await;
        let (thread, to, message, _) = delegate.gives().await;
        assert_eq!((thread, to), (delegate.line, delegate.delegation.giver), "back to the giver");
        assert_eq!(message.content.as_deref(), Some("It could not be asked."));
        let call = delegate.delegation.briefs[0].calling_message;
        let not_asked = GivenBack { calling_message: call, outcome: Outcome::NotAsked };
        assert_eq!(delegate.back_of(&message), Some(not_asked), "told as not asked");
        delegate.run.abort();
    }

    /// Issue 557: a delegate built again with a brief given reads on from where it was given and
    /// gives it not again; once its recipient left - announced in the name of whoever let it go -,
    /// it gives back that it did, for the open brief and for each that waited behind it.
    #[tokio::test]
    async fn a_delegate_started_again_reads_on_and_gives_back_what_its_recipient_left() {
        let at = Position::new(7);
        let mut delegate = running(|giver| {
            vec![
                brief(giver, "look it up", BriefStage::Given { at }),
                brief(giver, "and this", BriefStage::Waiting),
            ]
        });
        assert_eq!(
            delegate.delegate.heard().await.map(|heard| heard.next()),
            Some(at),
            "where its open brief was given"
        );
        assert!(delegate.gives_nothing().await, "given once");
        let (giver, recipient) = (delegate.delegation.giver, delegate.delegation.recipient);
        let left = ActorEvent::ParticipantLeft {
            participant: recipient,
            name: "helper".to_string(),
            until: Position::new(9),
            out_of_channel: false,
        };
        delegate.hears(giver, 9, left).await;
        for brief in ["look it up", "and this"] {
            let call = delegate.delegation.briefs[0].calling_message;
            let (thread, to, message, _) = delegate.gives().await;
            assert_eq!((thread, to), (delegate.line, giver), "back to the giver, for {brief}");
            assert_eq!(message.content.as_deref(), Some("It left before it answered."));
            let left = GivenBack { calling_message: call, outcome: Outcome::Left };
            assert_eq!(delegate.back_of(&message), Some(left), "of each brief, for {brief}");
            delegate.recorded(giver, &message, 10);
        }
        assert!(delegate.gives_nothing().await, "and nothing more to one gone");
        delegate.run.abort();
    }
}
