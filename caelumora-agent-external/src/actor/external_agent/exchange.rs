//! An external agent's answer under way to a request (issue 179): the exchange with its remote
//! agent (`Exchange`) and what came back so far (`Answer`) - its counterpart of a turn under way.
//! What writes the agent's state here awaits nothing: sending to the remote agent, and following
//! what it sends, is its actor's.

use crate::external::{ExternalAgentError, ExternalEvent, OutboundMessage, Said};
use anyhow::Result;
use caelumora_agent_body::actor::body::AgentBody;
use caelumora_agent_body::agent_channel::AgentChannel;
use caelumora_agent_body::error::failure_message_with;
use caelumora_agent_body::telling::Telling;
use caelumora_api::actor::Answering;
use caelumora_api::runtime::WorkRuntime;
use caelumora_domain::actor::{ActorEvent, Envelope};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{ContextResolver, KnowledgeRef, Placement, PromptAt, PromptPart};
use caelumora_domain::digest;
use caelumora_domain::external_agent::{OpenTaskState, TaskId};
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::turn::GivenUpReason;
use caelumora_domain::work::{TurnId, Work};
use std::error::Error;
use std::mem;
use std::sync::Arc;
use tracing::{info, trace};

/// How an exchange with the remote agent ended.
pub(super) enum Ending {
    /// It answered - with nothing, if it had nothing to say or was
    /// cancelled before it said anything.
    Answered(Option<Box<Message>>),
    /// The answer broke off before its task ended (issues 195, 591): the task goes on, what came
    /// of it so far kept with it, and the answer is deferred - said with the rest, on its own, when
    /// the task ends.
    Deferred,
    /// It failed or refused the task, for the reason given.
    Failed(String),
    /// The channel was lowered to this classification since it began: it
    /// is given up, nothing of it is published (issue 212).
    Lowered(Classification),
    /// The actor left the channel meanwhile: the answer is given up,
    /// nothing of it published, and the channel told (issue 262).
    Left,
    /// The channel stopped meanwhile (issue 377): the remote task goes on,
    /// what came of it so far kept with it, and the answer is said when it
    /// ends - followed again when the channel runs again. Nothing is said
    /// now.
    Stopped,
}

/// What an exchange asks the remote agent (`Exchange::ask`).
pub(super) enum Asked {
    /// Nothing: what the remote agent brings may not be published here, for the reason given.
    Refused(String),
    /// What to ask it.
    Asking(Asking),
}

/// What an exchange asks the remote agent, before its prompt parts are gathered: what was said
/// since it was last asked, and the task that asked back, which this answers.
pub(super) struct Asking {
    /// The task that asked back before its channel was lowered, closed instead of taken up - for
    /// the caller to cancel remotely, in the authority of whoever began it.
    pub(super) cancel: Option<(Arc<dyn WorkRuntime>, TaskId)>,
    said: Vec<Said>,
    answers: Option<TaskId>,
}

impl Asking {
    /// Whether there is nothing to ask: nothing new was said, and no task asked back.
    pub(super) fn is_empty(&self) -> bool {
        self.said.is_empty() && self.answers.is_none()
    }
}

/// What an event of the remote agent comes to in an exchange (`Exchange::take`).
pub(super) enum Taken {
    /// Nothing more than taken in.
    On,
    /// A task began, or the task answered was taken up again: to be stored at once, so that a
    /// crash while it works leaves it to be followed after the restart.
    Begun,
    /// The task ended or asks back: the answer is complete.
    Ended,
    /// The task failed or was refused, for the reason given.
    Failed(String),
}

/// An answer under way to a request (issue 179): its work, the task it is done in once the remote
/// agent took it on, and what came back so far - the external agent's counterpart of a turn.
pub(super) struct Exchange {
    answering: Answering,
    work: Work,
    /// The work as the kernel serves it (`ActorRuntime::work`, issue 644), bound as it begins.
    work_runtime: Arc<dyn WorkRuntime>,
    /// The one thread the agent keeps to, whose branch of its transcript it gives.
    thread: ThreadId,
    task: Option<TaskId>,
    answer: Answer,
}

impl Exchange {
    /// Begins answering `request` in `thread` as `body` does its work - bound by the channel as it
    /// is now (issue 212), how the remote agent is given what was said recorded with the context
    /// of what comes of it (issue 135) -, telling `ResponseStarted`.
    pub(super) fn begin(
        body: &AgentBody,
        request: &Envelope,
        thread: ThreadId,
        telling: &mut Telling,
    ) -> Self {
        let (answering, work) = body.work_for(request);
        let work = work.given_as(body.profile);
        let work_runtime = body.runtime.work(&work);
        telling.tell(&answering, ActorEvent::ResponseStarted { turn_id: work.turn_id });
        let answer = Answer::default();
        Self { answering, work, work_runtime, thread, task: None, answer }
    }

    /// The work it is done as.
    pub(super) fn work(&self) -> &Work {
        &self.work
    }

    /// The work it is done as, as the kernel serves it: in whose name it asks the remote agent.
    pub(super) fn work_runtime(&self) -> &Arc<dyn WorkRuntime> {
        &self.work_runtime
    }

    /// What it asks the remote agent, which brings what is classified `brings`: refused if that
    /// may not be published, else what was said since and the task that asked back - one asked
    /// back before its channel was lowered closed instead, for the caller to cancel remotely.
    /// The work is written as what it has seen: what the remote agent brings in itself, and all
    /// it was given in this channel (issue 212) - every message, and every change of one, as it
    /// may have used either version (issue 236).
    ///
    /// # Errors
    /// If what was said cannot be resolved.
    pub(super) fn ask(
        &mut self,
        body: &AgentBody,
        agent_channel: &mut AgentChannel,
        brings: Classification,
    ) -> Result<Asked> {
        let work = &mut self.work;
        if !self.work_runtime.may_publish(&brings, &work.classification) {
            return Ok(Asked::Refused(format!("its answers are classified {brings}, which may not be published in this channel ({})", work.classification)));
        }
        work.see(&brings);
        agent_channel.classifications_given(self.thread).iter().for_each(|c| work.see(c));
        let given =
            ContextResolver::of(&agent_channel.state().record, self.thread, body.runtime.prompts())
                .given_messages(
                    &work.context.frame.profile,
                    body.id(),
                    work.context.frame.time_zone,
                )?;
        // A task that asked back before the channel was lowered is not taken up: it is cancelled,
        // and the request begins a new one.
        let mut cancel = None;
        if let Some(asking) = agent_channel.state().remote.asking().cloned() {
            if let Some(begun) = agent_channel.state().remote.work_of(&asking) {
                if body.lowered(&begun).is_some() {
                    info!("External agent {} does not take up the task that asked back: the channel was lowered since", body.id());
                    agent_channel.remote_mut().close(&asking);
                    cancel = Some((body.runtime.work(&begun), asking));
                }
            }
        }
        let answers = agent_channel.state().remote.asking().cloned();
        let said = given
            .into_iter()
            .map(|m| Said { sender: m.sender_name, text: m.content.unwrap_or_default() })
            .collect();
        Ok(Asked::Asking(Asking { cancel, said, answers }))
    }

    /// Takes in the prompt parts `parts` its context provider assembled, with the `knowledge` they
    /// hold, which the work has seen, given now or before: the remote agent knows them. Returns the
    /// parts the remote agent has not been given yet (issues 204, 214) - each that is not what it
    /// was given last of it (`RemoteState::given_prompts`), and each that a send which failed did
    /// not give and its component still gives, kept in `pending`, in the order they came.
    pub(super) fn take_in_prompts(
        &mut self,
        agent_channel: &AgentChannel,
        parts: Vec<PromptPart>,
        knowledge: Vec<KnowledgeRef>,
        pending: &mut Vec<(String, PromptPart)>,
    ) -> Vec<(String, PromptPart)> {
        self.work.take_in_context(&parts, knowledge);
        // A part whose component gives none now is not given: what it said no longer holds.
        let keys: Vec<String> =
            parts.iter().enumerate().map(|(index, part)| part_key(part, index)).collect();
        pending.retain(|(key, _)| keys.contains(key));
        for (index, part) in parts.into_iter().enumerate() {
            let key = part_key(&part, index);
            let due = !agent_channel.state().remote.has_given(&key, &digest::prompt(&part.text));
            match pending.iter().position(|(k, _)| *k == key) {
                Some(at) if due => pending[at].1 = part,
                Some(at) => {
                    pending.remove(at);
                }
                None if due => pending.push((key, part)),
                None => {}
            }
        }
        pending.clone()
    }

    /// The message for the remote agent: `asking` with `prompts`, each part of the context of what
    /// comes of this call, where its provider placed it - one given into a turn's transcript before
    /// everything, as the remote agent is given every part; seen already. The task asked back is
    /// the one it answers from now on.
    pub(super) fn outbound(
        &mut self,
        agent_channel: &mut AgentChannel,
        asking: Asking,
        prompts: &[(String, PromptPart)],
    ) -> OutboundMessage {
        let mut parts = Vec::with_capacity(prompts.len());
        for (_, part) in prompts {
            let (at, role) = match part.placement {
                Placement::Frame { at, role, .. } => (at, role),
                // As what is given to read is (issue 539).
                Placement::Given { .. } => (PromptAt::Start, MessageRole::System),
            };
            let reference =
                agent_channel.keep_prompt(role, part.text.clone(), at, part.classification.clone());
            self.work.context.frame.prompts.push(reference);
            parts.push(part.text.clone());
        }
        self.task.clone_from(&asking.answers);
        OutboundMessage { prompts: parts, said: asking.said, answers: asking.answers }
    }

    /// Sent, the remote agent has heard it, whatever comes back: its prompt parts `prompts` are
    /// given, the transcript starts anew, and what was given is the context of what comes of this
    /// call (issue 205); the task that asked back is taken up by it, whether or not the remote
    /// agent tells it as begun again (issue 213) - whether to store at once.
    pub(super) fn sent(
        &mut self,
        agent_channel: &mut AgentChannel,
        prompts: Vec<(String, PromptPart)>,
    ) -> bool {
        for (key, part) in prompts {
            agent_channel.remote_mut().give(key, digest::prompt(&part.text));
        }
        self.work.context.transcript = agent_channel.start_anew(self.thread);
        let Some(asked) = &self.task else { return false };
        agent_channel.remote_mut().begin(asked, &self.work);
        true
    }

    /// Takes `event` of the remote agent: what it says into the answer, a piece told to whoever
    /// waits for the answer, a task it begins recorded as done as this work from now on.
    pub(super) fn take(
        &mut self,
        body: &AgentBody,
        agent_channel: &mut AgentChannel,
        event: ExternalEvent,
        telling: &mut Telling,
    ) -> Taken {
        match self.answer.take(agent_channel, self.task.as_ref(), event) {
            Step::Continue => Taken::On,
            Step::Started(started) => {
                agent_channel.remote_mut().begin(&started, &self.work);
                self.task = Some(started);
                Taken::Begun
            }
            Step::Partial(piece) => {
                let partial =
                    message(body, Some(piece), self.work.label(), Some(self.work.turn_id));
                telling.tell(&self.answering, ActorEvent::PartialMessageGenerated(partial));
                Taken::On
            }
            Step::Ended => Taken::Ended,
            Step::Failed(reason) => Taken::Failed(reason),
        }
    }

    /// The remote agent's stream broke off, or ended before its task did: the remote side owes an
    /// end, and without one the task is left open, as far as anyone knows, and followed again -
    /// what came so far kept with it and said with the rest when it ends, not now, cut off, and
    /// then again (issue 195); the answer is deferred until then (issue 591). `None` without a task
    /// to follow: what came is all there is.
    pub(super) fn broke(&mut self, agent_channel: &mut AgentChannel) -> Option<Ending> {
        let open = self.task.as_ref()?;
        agent_channel.remote_mut().set_unsaid(open, mem::take(&mut self.answer).finish());
        Some(Ending::Deferred)
    }

    /// Broken off as its channel stops (issue 377): the remote task is left to work on, what came
    /// of it so far kept with it, as when the answer breaks off (issue 195); without a task it ends
    /// as a cancel does.
    pub(super) fn stopped(&mut self, body: &AgentBody, agent_channel: &mut AgentChannel) -> Ending {
        let Some(open) = &self.task else { return self.answered_so_far(body, agent_channel) };
        agent_channel.remote_mut().set_unsaid(open, mem::take(&mut self.answer).finish());
        Ending::Stopped
    }

    /// Broken off by a cancel, or as the agent left its channel: its task, if any, closed - for
    /// the caller to cancel remotely, as every cancel does, before it asks how the exchange ends:
    /// given up as left, or `cancelled`.
    pub(super) fn close_task(&mut self, agent_channel: &mut AgentChannel) -> Option<TaskId> {
        let task = self.task.clone()?;
        agent_channel.remote_mut().close(&task);
        Some(task)
    }

    /// How it ends, cancelled: given up as lowered - a lowering cancels the channel's actors, and
    /// what came so far is then not published (issue 212) -, else answered with what came.
    pub(super) fn cancelled(
        &mut self,
        body: &AgentBody,
        agent_channel: &mut AgentChannel,
    ) -> Ending {
        if let Some(channel) = body.lowered(&self.work) {
            return Ending::Lowered(channel);
        }
        self.answered_so_far(body, agent_channel)
    }

    /// Answered with what came back so far (`record`).
    pub(super) fn answered_so_far(
        &mut self,
        body: &AgentBody,
        agent_channel: &mut AgentChannel,
    ) -> Ending {
        let answer = mem::take(&mut self.answer);
        let message = record(body, agent_channel, answer, self.work.label(), Some(&self.work));
        Ending::Answered(message.map(Box::new))
    }

    /// Ends it as `ended` says, told as its turn's end: a request is always answered, with nothing
    /// if need be; deferred, its turn ends without its answer, marked so (issue 591); failed,
    /// lowered or left, it is given up; the channel stopping, nothing is said now (issue 377). An
    /// error ends the answer, never the actor.
    pub(super) fn end(self, body: &AgentBody, ended: Result<Ending>, telling: &mut Telling) {
        let turn_id = self.work.turn_id;
        let name = body.name();
        let events = match ended {
            Ok(Ending::Answered(message)) => {
                answered(Some(turn_id), message.map(|message| *message))
            }
            Ok(Ending::Deferred) => {
                vec![ActorEvent::TurnFinished { turn_id, messages: Vec::new(), deferred: true }]
            }
            Ok(Ending::Failed(reason)) => {
                info!("External agent {} {} failed its task: {}", body.id(), name, reason);
                vec![ActorEvent::TurnGivenUp {
                    turn_id,
                    reason: GivenUpReason::Failed {
                        message: format!("{name} could not answer: {reason}"),
                    },
                }]
            }
            Ok(Ending::Lowered(channel)) => {
                info!(
                    "External agent {} {} gives up its answer: the channel was lowered to {}",
                    body.id(),
                    name,
                    channel
                );
                vec![ActorEvent::TurnGivenUp {
                    turn_id,
                    reason: GivenUpReason::Lowered { channel },
                }]
            }
            Ok(Ending::Left) => {
                info!(
                    "External agent {} {} gives up its answer: it left the channel",
                    body.id(),
                    name
                );
                vec![ActorEvent::TurnGivenUp { turn_id, reason: GivenUpReason::Left }]
            }
            Ok(Ending::Stopped) => {
                info!(
                    "External agent {} {} leaves its answer to its remote task: the channel stops",
                    body.id(),
                    name
                );
                Vec::new()
            }
            Err(e) => {
                tracing::error!("External agent {} {} could not answer: {:#}", body.id(), name, e);
                vec![ActorEvent::TurnGivenUp {
                    turn_id,
                    reason: GivenUpReason::Failed { message: failure_message_with(&e, judged) },
                }]
            }
        };
        for event in events {
            telling.tell(&self.answering, event);
        }
    }
}

/// What tells `part`, the `index`th the context provider gave, apart from
/// the others: the component it came from, else its place among them.
fn part_key(part: &PromptPart, index: usize) -> String {
    match &part.placement {
        Placement::Frame { component: Some(component), .. } | Placement::Given { component } => {
            component.clone()
        }
        Placement::Frame { component: None, .. } => format!("#{index}"),
    }
}

/// The message `answer` comes to - `None` if nothing came - classified `classification`, as what
/// came of `work`, if that is known: of its turn (issue 235), with what the remote agent was given
/// in the call it came of (`Work::context`) as what it was produced from, for its channel's
/// history to hold (issue 417) - its frame kept once by digest in `agent_channel` (issue 426).
pub(super) fn record(
    body: &AgentBody,
    agent_channel: &mut AgentChannel,
    answer: Answer,
    classification: Classification,
    work: Option<&Work>,
) -> Option<Message> {
    let message = message(body, Some(answer.finish()?), classification, work.map(|w| w.turn_id));
    let message = match work {
        Some(work) => agent_channel.produced_from(message, &work.context),
        None => message,
    };
    trace!("External agent {} answers {:?}", body.id(), message.content);
    Some(message)
}

/// A message of the agent of `body` with `content`, of the turn `turn_id`.
fn message(
    body: &AgentBody,
    content: Option<String>,
    classification: Classification,
    turn_id: Option<TurnId>,
) -> Message {
    Message {
        role: MessageRole::Assistant,
        content,
        id: MessageId::new(),
        sender_id: body.id(),
        sender_name: body.name().to_string(),
        turn_id,
        ..Message::new(classification)
    }
}

/// The events that publish an answer: the message, if there is one, and -
/// of the work `turn_id` - the end of the turn. What it says unasked is of
/// no turn, and answered by itself (issue 258).
pub(super) fn answered(turn_id: Option<TurnId>, message: Option<Message>) -> Vec<ActorEvent> {
    let complete = message.clone().map(ActorEvent::CompleteMessageGenerated);
    let finished = turn_id.map(|turn_id| ActorEvent::TurnFinished {
        turn_id,
        messages: message.into_iter().collect(),
        deferred: false,
    });
    complete.into_iter().chain(finished).collect()
}

/// What came back so far.
#[derive(Default)]
pub(super) struct Answer {
    /// What came of the task before - while it was asked - and was not said
    /// yet (issue 195).
    unsaid: Option<String>,
    /// The whole messages, in order.
    parts: Vec<String>,
    /// The pieces of the message being written.
    partial: String,
}

/// What an event of the remote agent comes to, once taken in.
pub(super) enum Step {
    /// Nothing more than taken in.
    Continue,
    /// A task began, or the task answered was taken up again.
    Started(TaskId),
    /// A piece of the message being written.
    Partial(String),
    /// The task ended or asks back: the answer is complete.
    Ended,
    /// The task failed or was refused, for the reason given.
    Failed(String),
}

impl Answer {
    /// The answer of a task of which `unsaid` came before.
    pub(super) fn after(unsaid: Option<String>) -> Self {
        Self { unsaid, ..Self::default() }
    }

    /// Takes in `event` of `task` - the one it belongs to, if known - what it
    /// says into the answer, what it tells of the conversation and the task
    /// into `agent_channel`.
    pub(super) fn take(
        &mut self,
        agent_channel: &mut AgentChannel,
        task: Option<&TaskId>,
        event: ExternalEvent,
    ) -> Step {
        match event {
            ExternalEvent::Conversation(conversation) => {
                agent_channel.remote_mut().converse_in(conversation);
                Step::Continue
            }
            ExternalEvent::Started(started) => Step::Started(started),
            ExternalEvent::Partial(piece) => {
                self.partial.push_str(&piece);
                Step::Partial(piece)
            }
            ExternalEvent::Message(text) => {
                self.add(text);
                Step::Continue
            }
            ExternalEvent::InputRequired(question) => {
                self.add(question);
                if let Some(task) = task {
                    agent_channel.remote_mut().open(task, OpenTaskState::InputRequired);
                }
                Step::Ended
            }
            ExternalEvent::Completed | ExternalEvent::Canceled => {
                if let Some(task) = task {
                    agent_channel.remote_mut().close(task);
                }
                Step::Ended
            }
            ExternalEvent::Failed(reason) => {
                if let Some(task) = task {
                    agent_channel.remote_mut().close(task);
                }
                Step::Failed(reason)
            }
        }
    }

    /// Whether nothing came - since the task was followed.
    pub(super) fn is_empty(&self) -> bool {
        self.parts.is_empty() && self.partial.is_empty()
    }

    /// A whole message: it replaces the pieces of it that came before.
    fn add(&mut self, text: String) {
        self.partial.clear();
        if !text.is_empty() {
            self.parts.push(text);
        }
    }

    /// The answer as one text - with what was being written when it ended,
    /// and what came before and was not said yet - or `None` if nothing
    /// came. A remote agent that repeats what came before (A2A's `GetTask`
    /// gives a task's whole result) is not said to repeat it.
    pub(super) fn finish(mut self) -> Option<String> {
        if !self.partial.is_empty() {
            self.parts.push(self.partial);
        }
        let text = (!self.parts.is_empty()).then(|| self.parts.join("\n\n"));
        match (self.unsaid, text) {
            (Some(unsaid), Some(text)) if !text.starts_with(&unsaid) => {
                Some(format!("{unsaid}\n\n{text}"))
            }
            (unsaid, text) => text.or(unsaid),
        }
    }
}

/// What is shown of `e`, if it is an error of the facet an external agent is reached through,
/// which is written to be read.
fn judged(e: &(dyn Error + 'static)) -> Option<String> {
    e.downcast_ref::<ExternalAgentError>().map(ToString::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_remote_agent_sends_is_taken_into_the_answer_and_the_state() {
        let task = TaskId("t-1".to_string());
        let mut agent_channel = AgentChannel::default();
        agent_channel.remote_mut().open(&task, OpenTaskState::Working);
        let mut answer = Answer::default();

        assert!(matches!(
            answer.take(&mut agent_channel, Some(&task), ExternalEvent::Partial("Wh".to_string())),
            Step::Partial(p) if p == "Wh"
        ));
        assert!(matches!(
            answer.take(
                &mut agent_channel,
                Some(&task),
                ExternalEvent::InputRequired("Which city?".to_string())
            ),
            Step::Ended
        ));
        assert_eq!(
            agent_channel.state().remote.open_tasks[0].state,
            OpenTaskState::InputRequired,
            "asking back keeps the task open"
        );
        assert_eq!(
            answer.finish().as_deref(),
            Some("Which city?"),
            "the question replaces its pieces"
        );

        let mut answer = Answer::default();
        assert!(matches!(
            answer.take(&mut agent_channel, Some(&task), ExternalEvent::Failed("no".to_string())),
            Step::Failed(r) if r == "no"
        ));
        assert!(agent_channel.state().remote.open_tasks.is_empty(), "a failed task is forgotten");
    }

    #[test]
    fn an_answer_is_its_whole_messages_and_what_was_being_written() {
        let mut answer = Answer::default();
        answer.partial.push_str("Hel");
        answer.add("Hello.".to_string());
        answer.partial.push_str("How");
        assert_eq!(answer.finish().as_deref(), Some("Hello.\n\nHow"));
        assert_eq!(Answer::default().finish(), None, "nothing came");
    }

    #[test]
    fn what_came_before_is_said_with_the_rest_but_not_twice() {
        let unsaid = || Some("Here it".to_string());
        let mut repeated = Answer::after(unsaid());
        repeated.add("Here it is.".to_string());
        assert_eq!(
            repeated.finish().as_deref(),
            Some("Here it is."),
            "the remote agent repeated it"
        );
        let mut new = Answer::after(unsaid());
        new.add("is.".to_string());
        assert_eq!(
            new.finish().as_deref(),
            Some("Here it\n\nis."),
            "the remote agent only went on"
        );
        assert_eq!(
            Answer::after(unsaid()).finish().as_deref(),
            Some("Here it"),
            "nothing came after it"
        );
    }
}
