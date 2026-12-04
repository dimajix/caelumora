//! What the kernel runs of a library's actor (see CHANNELS.md): the `Actor` trait, and the context
//! an actor answers in (`Answering`).

use crate::runtime::ActorRuntime;
use crate::transport::{EventReceiver, EventSender};
use anyhow::{Context, Result};
use async_trait::async_trait;
use caelumora_domain::actor::{
    ActorDescription, ActorEvent, ActorId, ActorState, Envelope, EventContext, EventId,
};
use caelumora_domain::channel::{ChannelId, ThreadId};
use caelumora_domain::command::CommandDescription;
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::history::Heard;
use caelumora_domain::session::SessionId;
use caelumora_domain::tool::ToolSet;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::{TurnId, Work};
use futures::future::BoxFuture;
use std::any::Any;
use std::fmt::Debug;
use std::future::Future;
use std::sync::Arc;
use tracing::warn;

/// In how many threads of its channel an agent of a kind can take part (issue 602), as the kind is
/// registered (`LibraryBuilder::register_agent_kind`): known of the kind, so that it is asked of a
/// participant whose actor does not run as well (issue 659).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Threads {
    /// In any number of them.
    Several,
    /// In one: it keeps one state in its channel, as an external agent keeps one remote one.
    One,
}

/// What builds the actor of an agent of one kind: from its runtime alone (issue 516), which
/// holds the agent, its personality and the channel it takes part in.
pub type AgentFactory =
    Box<dyn Fn(Arc<dyn ActorRuntime>) -> BoxFuture<'static, Result<Box<dyn Actor>>> + Send + Sync>;

/// The factory of `build`, which builds the actor of an agent from its runtime.
pub fn agent_factory<F, Fut>(build: F) -> AgentFactory
where
    F: Fn(Arc<dyn ActorRuntime>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Box<dyn Actor>>> + Send + 'static,
{
    Box::new(move |runtime| Box::pin(build(runtime)))
}

/// An actor of a channel as the channel runs it: a participant's, or one of the channel's internal
/// actors, which are no participants (see CHANNELS.md). The kernel's own are the user's, the
/// approver's and a thread's delegate; an agent's is built by its kind (`AgentKinds`, issue 370).
/// Public, so that a kind of agent can be built in a crate of its own; its control methods - `run`,
/// `wakeup`, `cancel`, `interrupt_tool_call`, `retry_turn`, `stop` - check nothing and are called
/// by the channel alone, as the consequence of an act that was checked (SECURITY.md).
#[async_trait]
pub trait Actor: Any + Debug + Send + Sync {
    fn id(&self) -> ActorId;
    fn name(&self) -> Name;

    /// What of it is public to everyone in its channel, as it is now
    /// (issue 403): by default its id and name, without an introduction.
    fn describe(&self) -> ActorDescription {
        ActorDescription { id: self.id(), name: self.name(), introduction: None }
    }

    /// What it takes of what its channel delivers: its inbox drops the rest,
    /// live and read from the history alike (issue 223).
    fn event_filter(&self) -> fn(&Envelope) -> bool;

    async fn run(&self, rx: Box<dyn EventReceiver>, tx: Box<dyn EventSender>) -> Result<()>;

    /// Where it stands in its channel's history, as its state stores it
    /// (issue 223, `EventReceiver::heard`): where its inbox opens when it
    /// runs again, and when it joins again with what it kept. `None` for an
    /// actor that keeps nothing - a user, an approver -: its inbox opens at
    /// the history's end.
    async fn heard(&self) -> Option<Heard> {
        None
    }

    /// Where the actor stands now, as a whole (issue 602): an agent's turn that runs at its step,
    /// else waiting for a person while a turn of it waits for one, else idle or asleep.
    fn state(&self) -> ActorState;

    /// The tools it has now, in their tool sets (issue 194), as it would
    /// offer them at the start of its next turn. None for an actor that has
    /// no tools here - a user, an approver, an external agent, whose tools
    /// are its remote side's.
    async fn tool_sets(&self) -> Vec<ToolSet> {
        Vec::new()
    }

    /// What it was built from, the component bundles it includes resolved
    /// (issue 270). None for an actor that is built from no components - a user,
    /// an approver.
    fn components(&self) -> ComponentConfig {
        ComponentConfig::default()
    }

    /// The commands it carries out itself (issue 269), all of them, sorted
    /// by name: who may see which is the channel's to decide
    /// (`ShowAgentCommand`, issue 516). None for an actor that carries out
    /// none - a user, an approver, an agent whose personality provides none.
    fn commands(&self) -> Vec<CommandDescription> {
        Vec::new()
    }

    /// Wakes the actor from `Sleeping`. Synchronous and infallible on
    /// purpose: it is called from other tasks and must take effect at once.
    fn wakeup(&self) {}

    /// Ends the actor's turns under way in `thread` - in every thread if `None` (issue 602) - and
    /// returns whether there was one (issue 611). Synchronous and infallible on purpose: a cancel
    /// comes from another task and must reach a running model call without waiting for anything.
    /// An actor without turns of its own keeps the default: it had none.
    fn cancel(&self, _thread: Option<ThreadId>) -> bool {
        false
    }

    /// Interrupts its tool call `call` of the turn `turn` alone (issue 276),
    /// on behalf of `by`, called so, if that call runs or waits to run in
    /// the turn under way, and returns whether it did: the call is answered
    /// as interrupted and the turn goes on. Synchronous like `cancel`, and
    /// like it the consequence of an act that was checked. An actor without
    /// tool calls of its own keeps the default: it had no such call.
    fn interrupt_tool_call(&self, _turn: TurnId, _call: &str, _by: String) -> bool {
        false
    }

    /// Its turn under way in `thread` that can still be ended (issues 235, 602): the one that runs
    /// there, or one set aside there because it waits for a person. None for an actor without
    /// such turns - a user, an approver, an external agent, whose answers are its remote side's.
    fn turn_under_way(&self, _thread: ThreadId) -> Option<TurnId> {
        None
    }

    /// The thread of the turn it works on now, if it is in one (issue 595): where it answers - not
    /// a thread with a turn set aside there. None for an actor without such turns.
    fn answering_in(&self) -> Option<ThreadId> {
        None
    }

    /// Gives its turn `turn` up because the answer is asked for again
    /// (issue 235), if that is the turn under way, and returns whether it
    /// was: nothing else is ended. Synchronous like `cancel`, and like it
    /// the consequence of an act that was checked - the channel admitted the
    /// request. An actor that cannot answer anew keeps the default: it was
    /// in no such turn.
    fn retry_turn(&self, _turn: TurnId) -> bool {
        false
    }

    /// Ends the actor's task because its channel stops (issue 377) - its
    /// session is stopped, or the process shuts down - to run again when
    /// the channel does: a turn under way is stored at the step it stands
    /// at, to be resumed (issue 75), a tool under way interrupted and
    /// recorded so (issue 161), and what goes on elsewhere on its behalf -
    /// an external agent's remote tasks - is kept. The act that stopped
    /// the session checked its permission; stopping is its consequence, and
    /// like `cancel` and `wakeup` knows no caller.
    /// Synchronous like `cancel`; every actor ends its own task, one with
    /// state once that state is stored consistent. The channel waits for
    /// that and aborts the task only if it does not end by itself in time
    /// (issue 187) - which is why there is no default that does nothing:
    /// an actor that forgot it would be aborted silently.
    fn stop(&self);

    /// Ends the actor for good, because it left the channel (issues 75,
    /// 377) - removed from it, or the channel or its session deleted: a
    /// turn under way is given up, not kept for a resume (issue 145), what
    /// goes on elsewhere on its behalf ended, and the channel told of its
    /// end - a removed actor's events are taken until its task has ended
    /// (issue 262). Otherwise as `stop`: the consequence of a checked act,
    /// synchronous, its task ended by itself or aborted after the grace,
    /// and no default.
    fn end(&self);
}

/// The context an actor speaks in when it answers: that of the request, continued in its name - for
/// an agent's turn the one it began with (`TurnState`), for an external agent's answer that of the
/// request it answers or of the task it speaks of, for the approver that of the call it decides.
/// Every envelope the kernel sends is built here (issue 352), of the event context alone: whose
/// name it carries and what it continues is what the channel checks at the door
/// (`OriginEventSender`), in a context the channel builds for the sender itself (issue 516). Public
/// with what the actors of a kind of agent build their envelopes with (`to`, `continuing`, `own`,
/// `send`, `send_all`), so that they build them here too, wherever they are built (issue 370).
#[derive(Debug, Clone)]
pub struct Answering {
    pub event_context: EventContext,
}

impl Answering {
    /// The context of `request`, continued in the name of the actor `id`, called `name`. The
    /// request's initiator stays the initiator - the root of the chain - and lends nothing (issues
    /// 255, 304, 341): in whose name and with whose rights the actor acts the kernel decides, as it
    /// is asked (issue 516).
    pub fn to(request: &Envelope, id: ActorId, name: impl Into<String>) -> Self {
        Self { event_context: request.context.next(id, name) }
    }

    /// The context `work` was begun in - the request it answers, continued
    /// in the actor's name as `to` continued it then: what comes of it,
    /// later too, is said in it, and stays in the span and the chain of
    /// the request (issue 45).
    pub fn continuing(work: &Work) -> Self {
        Self { event_context: work.event_context.clone() }
    }

    /// The context in which the actor `id`, called `name`, speaks of itself rather than answering -
    /// nobody asked: in the thread `thread_id` (issue 557) of the channel `channel_id` of session
    /// `session_id`, its own initiator.
    pub fn own(
        session_id: SessionId,
        channel_id: ChannelId,
        thread_id: ThreadId,
        id: ActorId,
        name: impl Into<String>,
    ) -> Self {
        let event_context = EventContext::new(session_id, channel_id, id, name);
        Self { event_context: EventContext { thread_id, ..event_context } }
    }

    /// `event` in this context, as it is - what `send` sends, and what a
    /// sender that hands its events on otherwise than through an
    /// `EventSender` builds. Every envelope is an event of its own, with an
    /// `event_id` of its own, however many are sent in the same context - the
    /// events of a turn, which share its span and what it answers (issue 352).
    pub fn envelope(&self, event: ActorEvent) -> Envelope {
        let context = EventContext { event_id: EventId::new(), ..self.event_context.clone() };
        Envelope::new(context, event)
    }

    /// Sends `event` as it is, what only its owner sees included: the
    /// channel records it so, and gives everyone else what they may see of
    /// it (issue 417) - also of an event with nothing left to show them.
    pub async fn send(&self, event: ActorEvent, output: &dyn EventSender) -> Result<()> {
        output
            .send(self.envelope(event))
            .await
            .context(format!("actor {} failed to send an event", self.event_context.sender_id))
    }

    /// Sends `events` in turn: one that cannot be sent is logged, and the
    /// rest are sent still.
    pub async fn send_all(&self, events: Vec<ActorEvent>, output: &dyn EventSender) {
        for event in events {
            if let Err(e) = self.send(event, output).await {
                warn!("{:#}", e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every envelope sent in the same context - the events of a turn - is
    /// an event of its own (issue 352).
    #[test]
    fn every_envelope_is_an_event_of_its_own() {
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let line = ThreadId::line(channel);
        let request = Answering::own(session, channel, line, ActorId::System, "user")
            .envelope(ActorEvent::WakeupRequested);
        let turn = Answering::to(&request, ActorId::System, "agent");

        let first = turn.envelope(ActorEvent::WakeupRequested);
        let second = turn.envelope(ActorEvent::WakeupRequested);

        assert_ne!(first.context.event_id, second.context.event_id, "two events, two event ids");
        assert_eq!(first.context.span_id, second.context.span_id, "in the span of the request");
        assert_eq!(first.context.correlation_id, request.context.event_id, "answering it");
        assert_eq!(second.context.correlation_id, request.context.event_id, "both of them");
    }
}
