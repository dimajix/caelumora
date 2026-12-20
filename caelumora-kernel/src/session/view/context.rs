//! What an agent saw in a channel (issue 41): its state there, as stored,
//! for a viewer who may read its context (`ReadContextAgent`). Agents run
//! here and external agents (issue 179) keep the same state (issue 206) and
//! are read by the same view; what an external agent cannot have - given-up
//! turns - its state holds nothing of, and the context of one of
//! its answers is what the remote agent was given in the call that produced
//! it (issue 205).

use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{AgentChannelState, AgentId};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{ContextResolver, ResolvedContext};
#[cfg(any(test, feature = "test-support"))]
use caelumora_domain::history::History;
use caelumora_domain::history::{HistoryField, HistoryPage, Reader, Takes};
use caelumora_domain::message::MessageId;
use caelumora_domain::prompt_catalogue::{PromptCatalogue, PromptError};
use caelumora_domain::query::Filter;
use caelumora_domain::store::StoreError;
use caelumora_domain::transcript::Transcript;
use caelumora_store::history::HistoryStore;
use caelumora_store::transcript::TranscriptStore;
use std::collections::HashSet;
use std::sync::Arc;

/// The state of an agent in a channel, reached by whom may read what the
/// agent saw: from the store, where it is written after every step - the
/// running loop holds the in-memory state for as long as it runs. What it
/// was offered and said is its channel's history as it saw it, read from
/// the store in pages (issues 379, 417), and what lies on its transcript
/// beyond the branches its heads reach from the store too (issue 380), not from the
/// part of it the state holds.
#[derive(Debug, Clone)]
pub struct AgentContextView {
    agent: AgentId,
    channel: ChannelId,
    state: AgentChannelState,
    histories: Arc<dyn HistoryStore>,
    transcripts: Arc<dyn TranscriptStore>,
    /// The texts what the agent saw is worded with as it is resolved again
    /// (issue 57).
    prompts: Arc<PromptCatalogue>,
}

/// What the tests of the agents' logic build a view with (issue 370).
#[cfg(any(test, feature = "test-support"))]
impl AgentContextView {
    /// The context of `actor`, an agent, as `state` holds it, in `channel`, whose history is
    /// `history` after the agent's join in its line - a participant from its start (issue 417) -,
    /// reached by nobody: for a test that compares what an agent was given with what the view shows
    /// of it. Both are put into a store of their own; what it saw is worded with the kernel's
    /// texts.
    ///
    /// # Panics
    /// If `actor` is no agent.
    #[expect(
        clippy::expect_used,
        reason = "test code: what fails here fails the test that runs it"
    )]
    pub async fn of_state(
        actor: ActorId,
        channel: ChannelId,
        mut state: AgentChannelState,
        history: History,
    ) -> Self {
        use caelumora_domain::actor::testing::context_in;
        use caelumora_domain::actor::{ActorEvent, EventContext};
        use caelumora_domain::channel::ChannelState;
        use caelumora_domain::history::{Audience, Recorded};
        use caelumora_domain::prompt_catalogue::{KERNEL, KERNEL_PROMPTS};
        use caelumora_store::history::Histories;
        use caelumora_store::memory::MemoryStore;
        use caelumora_store::transcript::Transcripts;
        use caelumora_store::StateStore;
        let ActorId::Agent(agent) = actor else { panic!("{actor} is no agent") };
        let store = Arc::new(MemoryStore::new());
        let states: &dyn StateStore = &*store;
        states.put((agent, channel), &mut state).await.expect("a state is kept in memory");
        let joined = ActorEvent::ParticipantJoined {
            participant: actor,
            name: actor.to_string(),
            into_channel: false,
        };
        let by_itself = EventContext {
            sender_id: actor,
            sender_name: actor.to_string(),
            ..context_in(channel)
        };
        let mut since_join = ChannelState::new(channel);
        since_join.enter(Recorded::new(joined, actor, Audience::Everybody, &by_itself));
        for node in history.entries() {
            since_join.enter(node.entry.clone());
        }
        states.put(channel, &mut since_join).await.expect("and a history");
        let mut prompts = PromptCatalogue::new();
        prompts.add(KERNEL, KERNEL_PROMPTS).expect("the kernel's texts are compiled in");
        let histories = Arc::new(Histories::over(Arc::<MemoryStore>::clone(&store)));
        let transcripts = Arc::new(Transcripts::over(store));
        Self::of(agent, channel, state, histories, transcripts, Arc::new(prompts))
    }
}

impl AgentContextView {
    pub(crate) fn of(
        agent: AgentId,
        channel: ChannelId,
        state: AgentChannelState,
        histories: Arc<dyn HistoryStore>,
        transcripts: Arc<dyn TranscriptStore>,
        prompts: Arc<PromptCatalogue>,
    ) -> Self {
        Self { agent, channel, state, histories, transcripts, prompts }
    }

    /// The agent whose state this is.
    pub fn actor(&self) -> ActorId {
        ActorId::Agent(self.agent)
    }

    /// As whom what the agent saw is read (issue 417): as the agent, taking in its threads - its
    /// viewer may read its context, so it is given what the agent was, and what it said in full.
    fn reading_as(&self) -> Reader {
        Reader::participant(self.actor(), Takes::Threads)
    }

    /// What the agent is given of the conversation as its state holds it:
    /// what its model is given next (issue 50); of an external agent, what
    /// the remote agent is given with the next call (issue 205).
    pub fn transcript(&self) -> &Transcript {
        &self.state.record.transcript
    }

    /// What the agent's model saw when it produced the message `message`:
    /// its context and system prompt (issue 06). Of an external agent, the
    /// messages the remote agent was given in the call that produced it,
    /// and nothing else: it keeps what it was given before itself, and its
    /// prompts and tools are its own (issue 205). What it was produced from
    /// is read from the message's item in the agent's history, the frame it
    /// names from the store (issue 426), the path of the transcript it names
    /// from the store, on whichever branch it lies (issue 380), and the
    /// prompt texts and the tool sets it names from the store too (issue
    /// 383).
    ///
    /// # Errors
    /// `NotRecorded` if the agent did not produce the message, or what it
    /// saw is not known here; `Unavailable` if what was recorded cannot be
    /// resolved any more; `Failed` if the history or the transcript cannot
    /// be read.
    pub async fn context_of(
        &self,
        message: MessageId,
    ) -> Result<ResolvedContext, AgentContextError> {
        let said = self
            .histories
            .said(self.channel, &self.reading_as(), message)
            .await
            .map_err(|source| self.failed(message, source))?;
        let (transcript, frame, turn) = said
            .as_ref()
            .and_then(|(_, item)| item.event().produced_from())
            .ok_or(AgentContextError::NotRecorded { actor: self.actor(), message })?;
        let unavailable = || AgentContextError::Unavailable { actor: self.actor(), message };
        let reference = self
            .transcripts
            .context(self.agent, self.channel, transcript, frame)
            .await
            .map_err(|source| self.failed(message, source))?
            .ok_or_else(unavailable)?;
        let path = match reference.transcript {
            Some(digest) => self
                .transcripts
                .path(self.agent, self.channel, digest)
                .await
                .map_err(|source| self.failed(message, source))?
                .ok_or_else(unavailable)?,
            None => Vec::new(),
        };
        let (prompts, offered_tools) = self
            .transcripts
            .named_by(self.agent, self.channel, &[&reference])
            .await
            .map_err(|source| self.failed(message, source))?;
        ContextResolver::on_path(&path, &prompts, &offered_tools, &self.prompts)
            .resolve(&reference, turn, self.actor())
            .map_err(|source| AgentContextError::Unworded { actor: self.actor(), message, source })?
            .ok_or_else(unavailable)
    }

    /// The classification of the message `message` the agent produced, as
    /// its history holds it: the label it was written with (issue 168),
    /// unless it was reclassified since. `None` if the agent's history does
    /// not hold it.
    ///
    /// # Errors
    /// `Failed` if the history cannot be read.
    pub async fn classification_of(
        &self,
        message: MessageId,
    ) -> Result<Option<Classification>, AgentContextError> {
        let said = self
            .histories
            .said(self.channel, &self.reading_as(), message)
            .await
            .map_err(|source| self.failed(message, source))?;
        Ok(said.and_then(|(_, item)| item.event().said().map(|m| m.classification.clone())))
    }

    /// A page of all that was offered to the agent in the channel and what it said itself (issues
    /// 207, 218), as the messages stand now, and how its turns ended (issue 258): the last `limit`
    /// items before the position `before` - the last ones without it - that meet `filter`, if one
    /// is given - the messages carrying attachments, say -, and where the page before it ends. What
    /// of it each of its messages was produced from is that message's context.
    ///
    /// # Errors
    /// `Failed` if the history cannot be read.
    pub async fn history_page_of(
        &self,
        before: Option<Position>,
        limit: usize,
        filter: Option<Filter<HistoryField>>,
    ) -> Result<HistoryPage, AgentContextError> {
        self.histories
            .page(self.channel, &self.reading_as(), Position::START, before, limit, filter.as_ref())
            .await
            .map_err(|source| AgentContextError::Failed {
                actor: self.actor(),
                message: None,
                source,
            })
    }

    /// That the history or the transcript could not be read for `message`.
    fn failed(&self, message: MessageId, source: StoreError) -> AgentContextError {
        AgentContextError::Failed { actor: self.actor(), message: Some(message), source }
    }

    /// Which of the messages `messages` the agent heard were passed on to
    /// its transcript, on whichever branch - not one its perceive processors
    /// dropped (issue 196). One they changed keeps its id and counts as
    /// passed on. Asked of the store once for a page of the history (issue
    /// 380). Whether what the agent saw when it produced a message can be
    /// shown its item says (`ActorEvent::produced_from`).
    ///
    /// # Errors
    /// `Failed` if the transcript cannot be read.
    pub async fn in_transcript(
        &self,
        messages: &[MessageId],
    ) -> Result<HashSet<MessageId>, AgentContextError> {
        self.transcripts.in_transcript(self.agent, self.channel, messages).await.map_err(|source| {
            AgentContextError::Failed { actor: self.actor(), message: None, source }
        })
    }
}

/// Why a message's context cannot be shown. The messages are meant for
/// users (see `crate::error::user_message`).
#[derive(Debug, thiserror::Error)]
pub enum AgentContextError {
    #[error("No context is recorded for message {message} by {actor}")]
    NotRecorded { actor: ActorId, message: MessageId },
    #[error("The context of message {message} by {actor} is no longer available")]
    Unavailable { actor: ActorId, message: MessageId },
    /// The agent's history or transcript could not be read; the cause is in
    /// the log.
    #[error("Reading what {actor} saw failed")]
    Failed {
        actor: ActorId,
        message: Option<MessageId>,
        #[source]
        source: StoreError,
    },
    /// A text the agent's model is given as its context is resolved cannot
    /// be had from the prompt catalogue (issue 57).
    #[error("What {actor} saw for message {message} cannot be worded")]
    Unworded {
        actor: ActorId,
        message: MessageId,
        #[source]
        source: PromptError,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::testing::*;
    use crate::session::view::testing::*;
    use caelumora_domain::actor::testing::context_in;
    use caelumora_domain::actor::{ActorEvent, EventContext};
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::agent::{AgentChannelState, PersonalityKind};
    use caelumora_domain::channel::testing::main_channel;
    use caelumora_domain::channel::{ChannelState, Participant, ThreadId};
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::content::testing::make_content_ref;
    use caelumora_domain::context::{ContextItem, ContextRef, FrameRef, PromptAt, PromptRef};
    use caelumora_domain::digest::{self, prompt};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{Message, MessageRole};
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::snapshot::Detail;
    use caelumora_domain::turn::TurnState;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::work::TurnId;
    use caelumora_domain::work::Work;
    use caelumora_store::testing::record_users;
    use std::collections::HashSet;
    use std::slice;

    /// The events of the agent's history as the view reads them.
    async fn events_of(view: &AgentContextView) -> Vec<ActorEvent> {
        view.history_page_of(None, 1000, None).await.expect("read").events().cloned().collect()
    }

    /// Issue 509: what the agent was offered and said is read by a filter, as a channel's history
    /// is - here the messages carrying attachments.
    #[tokio::test]
    async fn a_page_of_what_the_agent_saw_is_read_by_a_filter() {
        let channel = ChannelId::new();
        let context = context_in(channel);
        let actor = ActorId::Agent(AgentId::new());
        let said = |attachments| Message {
            sender_id: actor,
            attachments,
            ..make_message(MessageId::new())
        };
        let words = said(Vec::new());
        let attached = said(vec![make_content_ref("notes.png", b"png")]);
        let mut history = History::default();
        history.extend(&context, vec![words, attached.clone()]);

        let view =
            AgentContextView::of_state(actor, channel, AgentChannelState::default(), history).await;
        let page =
            view.history_page_of(None, 10, Some(Filter::with_attachments())).await.expect("read");
        let ids: Vec<MessageId> =
            page.events().filter_map(ActorEvent::said).map(|m| m.id).collect();
        assert_eq!(ids, [attached.id], "the message carrying attachments alone");
    }

    #[tokio::test]
    async fn a_turn_under_way_shows_what_it_said_with_what_it_was_produced_from() {
        let channel = ChannelId::new();
        let context = context_in(channel);
        let actor = ActorId::Agent(AgentId::new());
        let mut state = AgentChannelState::default();
        let question =
            Message { content: Some("question".to_string()), ..make_message(MessageId::new()) };
        let thread = ThreadId::default();
        state.record.transcript.push(thread, question.clone());
        let mut work = Work::new(
            Default::default(),
            None,
            Classification::CHANNEL_DEFAULT,
            Default::default(),
        );
        work.context.transcript = state.record.transcript.digest(thread);
        let produced_from = work.context.clone();
        let turn_id = Some(work.turn_id);
        state.threads.entry(thread).or_default().turn =
            Some(TurnState { work, ..TurnState::default() });
        let step = Message {
            sender_id: actor,
            role: MessageRole::Assistant,
            content: Some("thinking".to_string()),
            turn_id,
            ..make_message(MessageId::new())
        };
        // As its agent records what it says: on its branch, sent with what it was produced from.
        state.record.transcript.push(thread, step.clone());
        let frame = state.record.keep_frame(&produced_from.frame);
        let sent = step.clone().produced_from_context(produced_from.transcript, frame);
        // Its channel's history, as it records what was said (issue 417).
        let mut history = History::default();
        history.extend(&context, vec![question.clone(), sent]);

        // Before the turn ended (issue 260).
        let view = AgentContextView::of_state(actor, channel, state, history).await;
        let events = events_of(&view).await;
        assert!(
            events.iter().any(|event| matches!(
                event,
                ActorEvent::CompleteMessageGenerated(message) if message.id == step.id
            )),
            "in its history as it was said"
        );
        assert!(
            events.iter().any(|event| event.said().is_some_and(|m| m.id == step.id)
                && event.produced_from().is_some())
                && view.in_transcript(&[step.id]).await.expect("read").contains(&step.id)
        );
        let seen = view.context_of(step.id).await.expect("what it was produced from is recorded");
        assert!(
            seen.items.iter().any(|item| matches!(
                item,
                ContextItem::Conversation { message } if message.id == question.id
            )),
            "the question it answered"
        );
    }

    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    async fn a_message_context_is_found_only_for_what_the_agent_produced_and_can_still_be_resolved()
    {
        let channel = ChannelId::new();
        let context = context_in(channel);
        let actor = ActorId::Agent(AgentId::new());
        let text =
            |t: &str| Message { content: Some(t.to_string()), ..make_message(MessageId::new()) };
        // What the agent produced, in a turn of its own.
        let produced =
            |t: &str| Message { turn_id: Some(TurnId::new()), sender_id: actor, ..text(t) };
        let mut state = AgentChannelState::default();
        let mut history = History::default();
        let question = text("question");
        state.record.transcript.push(ThreadId::default(), question.clone());
        history.push(&context, question.clone());
        let answer = produced("answer");
        let before = state.record.transcript.push(ThreadId::default(), answer.clone());
        history.push(
            &context,
            answer
                .clone()
                .produced_from_context(before, state.record.keep_frame(&FrameRef::default())),
        );
        let view = AgentContextView::of_state(actor, channel, state.clone(), history.clone()).await;

        let seen = view.context_of(answer.id).await.expect("the agent produced it");
        let ids: Vec<MessageId> = seen
            .items
            .iter()
            .filter_map(|item| match item {
                ContextItem::Conversation { message } => Some(message.id),
                ContextItem::Prompt { .. } => None,
            })
            .collect();
        assert_eq!(ids, vec![question.id]);
        assert!(
            matches!(
                view.context_of(question.id).await,
                Err(AgentContextError::NotRecorded { .. })
            ),
            "someone else wrote it"
        );
        assert_eq!(
            view.classification_of(answer.id).await.unwrap(),
            Some(Classification::CHANNEL_DEFAULT),
            "the label it was written with"
        );
        assert_eq!(view.classification_of(MessageId::new()).await.unwrap(), None);
        let said = |events: Vec<ActorEvent>| {
            events
                .into_iter()
                .filter_map(|event| match event {
                    ActorEvent::CompleteMessageGenerated(message) => Some(message.id),
                    _ => None,
                })
                .collect::<Vec<MessageId>>()
        };
        let events = events_of(&view).await;
        assert_eq!(
            said(events.clone()),
            vec![question.id, answer.id],
            "all it heard and said (issue 207)"
        );
        let has_context = |id| {
            events.iter().any(|event| {
                event.said().is_some_and(|m| m.id == id) && event.produced_from().is_some()
            })
        };
        assert!(has_context(answer.id) && !has_context(question.id));
        assert!(view.in_transcript(&[question.id]).await.expect("read").contains(&question.id));

        // What the perceive processors dropped is in the channel's history
        // only.
        let mut heard_only = history.clone();
        let dropped = text("dropped");
        heard_only.push(&context, dropped.clone());
        let view = AgentContextView::of_state(actor, channel, state.clone(), heard_only).await;
        assert!(said(events_of(&view).await).contains(&dropped.id));
        assert_eq!(
            view.in_transcript(&[dropped.id, answer.id]).await.expect("read"),
            HashSet::from([answer.id]),
            "once for all asked"
        );

        // A prompt part is told with how it was classified (issue 170).
        let confidential = Classification::general(Confidentiality::Confidential);
        let system = state.record.keep_prompt(
            MessageRole::System,
            "system".to_string(),
            PromptAt::Start,
            Some(confidential.clone()),
        );
        let told = produced("told");
        history.push(
            &context,
            told.clone().produced_from_context(
                before,
                state.record.keep_frame(&FrameRef { prompts: vec![system], ..FrameRef::default() }),
            ),
        );
        let seen = AgentContextView::of_state(actor, channel, state.clone(), history.clone())
            .await
            .context_of(told.id)
            .await
            .expect("resolved");
        assert!(matches!(
            &seen.items[0],
            ContextItem::Prompt { classification: Some(c), .. } if *c == confidential
        ));

        // A reference to a prompt that was never kept cannot be resolved.
        let lost = produced("lost");
        let gone = PromptRef {
            text: prompt("gone"),
            role: MessageRole::System,
            at: PromptAt::Start,
            classification: None,
        };
        history.push(
            &context,
            lost.clone().produced_from_context(
                before,
                state.record.keep_frame(&FrameRef { prompts: vec![gone], ..FrameRef::default() }),
            ),
        );
        // Nor one whose frame was never kept (issue 426).
        let unframed = produced("unframed");
        history.push(
            &context,
            unframed.clone().produced_from_context(
                before,
                digest::frame(&FrameRef {
                    tools: Some(prompt("never offered")),
                    ..FrameRef::default()
                }),
            ),
        );
        let view = AgentContextView::of_state(actor, channel, state, history).await;
        assert!(matches!(
            view.context_of(lost.id).await,
            Err(AgentContextError::Unavailable { .. })
        ));
        assert!(matches!(
            view.context_of(unframed.id).await,
            Err(AgentContextError::Unavailable { .. })
        ));
    }

    #[tokio::test]
    async fn the_context_of_a_message_on_a_branch_the_state_does_not_hold_is_read_from_the_store() {
        use caelumora_domain::channel::ChannelState;
        use caelumora_store::history::Histories;
        use caelumora_store::memory::MemoryStore;
        use caelumora_store::transcript::Transcripts;
        use caelumora_store::StateStore;
        let agent = AgentId::new();
        let channel = ChannelId::new();
        let context = context_in(channel);
        let text =
            |t: &str| Message { content: Some(t.to_string()), ..make_message(MessageId::new()) };
        let mut state = AgentChannelState::default();
        let mut history = ChannelState::new(channel);
        let question = text("question");
        state.record.transcript.push(ThreadId::default(), question.clone());
        history.push(&context, question.clone());
        let answer = Message {
            turn_id: Some(TurnId::new()),
            sender_id: ActorId::Agent(agent),
            ..text("answer")
        };
        let before = state.record.transcript.push(ThreadId::default(), answer.clone());
        history.push(
            &context,
            answer
                .clone()
                .produced_from_context(before, state.record.keep_frame(&FrameRef::default())),
        );
        // A branch begun anew, which the state holds alone.
        state.record.transcript.start_anew(ThreadId::default());
        state.record.transcript.push(ThreadId::default(), text("later"));
        let store = Arc::new(MemoryStore::new());
        let states: &dyn StateStore = &*store;
        states.put((agent, channel), &mut state).await.expect("put");
        states.put(channel, &mut history).await.expect("put");
        let held = states.get::<AgentChannelState>((agent, channel)).await.expect("get");
        let held = held.expect("stored");
        assert!(held.record.transcript.prefix(&before.expect("a digest")).is_none(), "not held");

        let view = AgentContextView::of(
            agent,
            channel,
            held,
            Arc::new(Histories::over(Arc::<MemoryStore>::clone(&store))),
            Arc::new(Transcripts::over(store)),
            Arc::new(PromptCatalogue::new()),
        );
        let seen = view.context_of(answer.id).await.expect("read from the store");
        let ids: Vec<MessageId> = seen
            .items
            .iter()
            .filter_map(|item| match item {
                ContextItem::Conversation { message } => Some(message.id),
                ContextItem::Prompt { .. } => None,
            })
            .collect();
        assert_eq!(ids, vec![question.id]);
        assert_eq!(
            view.in_transcript(&[question.id]).await.expect("read"),
            HashSet::from([question.id]),
            "on whichever branch"
        );
    }

    #[tokio::test]
    async fn the_context_of_an_external_agent_is_what_the_remote_agent_was_given() {
        use caelumora_domain::message::{Message, MessageId};

        let kernel = owned_kernel(Default::default());

        let stores = kernel.entity_stores();
        let alice = make_user("alice");
        let remote =
            an_agent_of_kind(stores, ActorId::User(alice.id), PersonalityKind::External).await;
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        session.participants.push(Participant::Agent(remote.id));
        let mut channel = main_channel(&session);
        let session = stored(&kernel, session, slice::from_mut(&mut channel)).await;

        let said =
            |t: &str| Message { content: Some(t.to_string()), ..make_message(MessageId::new()) };
        let question = said("question");
        let answer = Message {
            turn_id: Some(TurnId::new()),
            sender_id: ActorId::Agent(remote.id),
            role: MessageRole::Assistant,
            ..said("answer")
        };
        let mut state = AgentChannelState::default();
        // One call: the question was given, the transcript started anew,
        // and the answer came of it.
        state.record.transcript.extend(ThreadId::default(), vec![question.clone()]);
        let given = ContextRef {
            transcript: state.record.transcript.start_anew(ThreadId::default()),
            ..Default::default()
        };
        let frame = state.record.keep_frame(&given.frame);
        let later = said("later");
        state.record.transcript.extend(ThreadId::default(), vec![later.clone()]);
        kernel.state_store().put((remote.id, channel.id), &mut state).await.unwrap();
        // Its channel's history, as it records what was said (issue 417).
        let mut channel_state =
            kernel.state_store().get::<ChannelState>(channel.id).await.unwrap().unwrap();
        channel_state.extend(
            &EventContext::new(channel.session_id, channel.id, ActorId::None, String::new()),
            vec![
                question.clone(),
                answer.clone().produced_from_context(given.transcript, frame),
                later,
            ],
        );
        kernel.state_store().put(channel.id, &mut channel_state).await.unwrap();

        let for_alice =
            kernel.views(as_user(alice.id)).channel(session.id, channel.id).await.unwrap();
        let participant = for_alice.participant(ActorId::Agent(remote.id)).await.unwrap();
        let seen = participant.context().await.expect("alice made the agent");
        let texts = |messages: Vec<Message>| {
            messages.into_iter().filter_map(|m| m.content).collect::<Vec<_>>()
        };
        assert_eq!(
            texts(seen.transcript().messages(ThreadId::default())),
            ["later"],
            "what it is given next, not what it was given or answered"
        );
        assert!(!seen
            .history_page_of(None, 100, None)
            .await
            .unwrap()
            .events()
            .any(|event| matches!(event, ActorEvent::TurnGivenUp { .. })));
        let context =
            seen.context_of(answer.id).await.expect("what the call was given (issue 205)");
        assert_eq!(context.items.len(), 1, "the messages of the one call, no prompt parts");
        assert!(matches!(
            &context.items[0],
            ContextItem::Conversation { message } if message.id == question.id
        ));
        assert!(context.tool_sets.is_empty(), "and no tools: those are the remote agent's");
        assert_eq!(
            seen.classification_of(answer.id).await.unwrap(),
            Some(Classification::CHANNEL_DEFAULT),
            "its answer is in its history"
        );
        assert!(
            !participant.may_retry().await,
            "it runs elsewhere and does not answer again (issue 242)"
        );
        assert!(!participant.snapshot(Detail::empty()).await.can_retry);
    }
}
