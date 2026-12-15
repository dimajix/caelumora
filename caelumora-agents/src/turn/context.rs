//! What the model of a turn is given (issues 47, 49, 63, 136, 137): the
//! transcript, which holds the turn's messages (issue 260), the prompt
//! parts placed in it - each kept once by digest - and the tools the turn
//! offers, resolved the way a recorded message's context is.

use super::view::{message_of_agent, messages_of};
use super::TurnUnderWay;
use anyhow::{Context, Result};
use caelumora_domain::actor::ActorId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{
    ContextResolver, KnowledgeRef, Placement, PromptAt, PromptPart, PromptRef,
};
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::tool::ToolSet;

/// What a call of the turn's model is given (`TurnUnderWay::model_request`): its messages - the
/// attachments given along without their content yet - and the tools it is offered.
#[derive(Debug)]
pub(crate) struct ModelRequest {
    pub(crate) messages: Vec<Message>,
    pub(crate) tools: Vec<OperationDescription>,
}

impl TurnUnderWay<'_> {
    /// What the model is given for the next step - its messages and the
    /// tools it is offered: the transcript, continued
    /// by the messages the turn produced so far, with the prompt parts where
    /// they were placed - each as the model's profile gives it (issue 63),
    /// every prompt part as a message of the agent in its role - and the
    /// tools the turn offers (issue 137). Resolved from the turn's context the
    /// way a recorded message's context is (`ContextResolver`, issue 136),
    /// so the two cannot diverge. Resolved from the agent's state, as the move that starts the call
    /// holds it: the content of the attachments given along the call's step loads
    /// (`Turn::load_attachments`), and the turn sees them with the model's answer (issue 667).
    ///
    /// # Errors
    /// If the context names what the agent's state does not hold.
    pub(crate) fn model_request(&self) -> Result<ModelRequest> {
        let thread = self.thread;
        let resolved =
            ContextResolver::of(&self.agent_channel.state().record, thread, self.runtime.prompts())
                .resolve(
                    &self.current().work.context,
                    self.turn_id(),
                    ActorId::Agent(self.agent_id),
                )?
                .context("the context of the turn names what the agent's state does not hold")?;
        let work = &self.current().work;
        let messages = messages_of(resolved.items, work, self.agent_id, &self.agent_name);
        // The backends are given the tools natively, which knows no sets.
        let tools = resolved.tool_sets.into_iter().flat_map(|set| set.tools).collect();
        Ok(ModelRequest { messages, tools })
    }

    /// Offers the turn the tools in `tool_sets` - its model, or the person whose call it carries
    /// out - once (`AgentChannel::offer_tools`, issues 290, 645): a model's turn at its start,
    /// before its context is set; a person's call turn as their call is made. What the agent's tool
    /// providers offer for the turn's work.
    pub(crate) fn offer_tools(&mut self, tool_sets: Vec<ToolSet>) {
        let thread = self.thread;
        self.agent_channel.offer_tools(thread, tool_sets);
    }

    /// Sets what the `ContextProvider` assembled for the turn - once, at its
    /// start (issue 285): the `knowledge` its prompt parts hold, recorded,
    /// and the `parts` the model is given besides the transcript, where the
    /// provider placed them, all of them seen (`Work::take_in_context`).
    /// A part placed into the frame replaces what was placed there before,
    /// its text kept once by digest, so that what the agent saw can be told
    /// later (issues 06, 47); the parts given into the transcript become what
    /// stands of their components' parts there (`AgentChannel::give_parts`,
    /// issue 537), each a message of the agent, given to the model as what is given to read
    /// (issue 539).
    pub(crate) fn set_context(&mut self, parts: Vec<PromptPart>, knowledge: Vec<KnowledgeRef>) {
        self.current_mut().work.take_in_context(&parts, knowledge);
        let mut prompts = Vec::new();
        let mut given = Vec::new();
        for PromptPart { text, placement, classification } in parts {
            match placement {
                Placement::Frame { at, role, .. } => {
                    prompts.push(self.agent_channel.state_mut().record.keep_prompt(
                        role,
                        text,
                        at,
                        classification,
                    ))
                }
                Placement::Given { component } => {
                    let classification = classification
                        .unwrap_or_else(|| self.current().work.classification.clone());
                    // A message of its own, which a change of the part takes back. Stored as a
                    // system message, as every gift is; the model is given it as what is given to
                    // read, whatever its role (`ModelProfile::given_to_read`, issue 539).
                    let (agent, name) = (self.agent_id, &self.agent_name);
                    let message = Message {
                        id: MessageId::new(),
                        ..message_of_agent(MessageRole::System, text, classification, agent, name)
                    };
                    given.push((component, message));
                }
            }
        }
        self.current_mut().work.context.frame.prompts = prompts;
        let thread = self.thread;
        self.agent_channel.give_parts(thread, given);
    }

    /// Keeps the text of a prompt part once by digest, and returns the
    /// reference to it, given in `role` at `at`, its text classified
    /// `classification`. The model is given it: the turn has seen it (issue
    /// 168).
    pub(super) fn keep_prompt(
        &mut self,
        role: MessageRole,
        text: String,
        at: PromptAt,
        classification: Option<Classification>,
    ) -> PromptRef {
        self.current_mut().work.see_classified(classification.as_ref());
        self.agent_channel.state_mut().record.keep_prompt(role, text, at, classification)
    }

    /// Places `text`, given in `role`, after the messages the turn has
    /// produced so far (issue 49): an instruction of the turn to the
    /// model, such as the next step of a plan. A prompt part, not a message:
    /// it is kept once by digest like the others, never goes into the
    /// transcript, and is given as the model's profile says a message in
    /// `role` there is to be given. It counts for the messages produced
    /// from now on.
    pub(crate) fn place_turn_prompt(&mut self, role: MessageRole, text: String) {
        let at = PromptAt::after(self.current().work.context.transcript);
        // Written by the turn from what it produced: as the turn.
        let prompt = self.keep_prompt(role, text, at, Some(self.situation().label()));
        self.current_mut().work.context.frame.prompts.push(prompt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_channel::AgentChannel;
    use crate::telling::Telling;
    use crate::testing::{self, agent_runtime};
    use crate::turn::testing::seen;
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::context::{ContextItem, KnowledgeRef, KnowledgeSource, ModelProfile};
    use caelumora_domain::digest::Digest;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::tool::testing::make_tool_description;
    use caelumora_domain::work::Work;

    /// The contents of the attachments of the first of `messages`, as its model is given them:
    /// `None` for each it is given without.
    fn contents(messages: &[Message]) -> Vec<Option<Vec<u8>>> {
        messages[0].attachments.iter().map(|a| a.content.as_deref().map(<[u8]>::to_vec)).collect()
    }

    /// Issue 282: the model is given along what its profile says - an image, to a model that
    /// sees -, with its content, classified as what the turn sees with the answer; one whose bytes
    /// are not what its message says fails the call.
    #[tokio::test]
    async fn the_model_is_given_along_what_its_profile_says_classified_as_it_is() {
        use crate::library::AgentsLibrary;
        use caelumora_domain::channel::testing::bare_channel;
        use caelumora_domain::confidentiality::Confidentiality;
        use caelumora_domain::config::{AppConfig, BackendConfig, ContentConfig};
        use caelumora_domain::content::testing::make_content_ref;
        use caelumora_domain::content::{self, ContentId, ContentRef};
        use caelumora_domain::digest;
        use caelumora_domain::session::testing::bare_session;
        use caelumora_domain::session::SessionId;
        use caelumora_kernel::session::testing::detached_participant_in;
        use caelumora_kernel::testing::TestKernel;
        use std::fs;
        use std::sync::Arc;
        let files = tempfile::tempdir().unwrap();
        let content = ContentConfig {
            storage: [(
                "kept".to_string(),
                BackendConfig::new("local", serde_json::json!({ "root": files.path() })),
            )]
            .into(),
        };
        let kernel = TestKernel {
            config: AppConfig { content, ..Default::default() },
            libraries: vec![&AgentsLibrary],
            ..Default::default()
        }
        .build();
        let session = bare_session(SessionId::new());
        let channel = bare_channel(session.id);
        let kept = |name: &str, bytes: &[u8], classification: &Classification| {
            let id = ContentId::new();
            let key = format!("attachments/{}/{id}", channel.id);
            fs::create_dir_all(files.path().join(format!("attachments/{}", channel.id))).unwrap();
            fs::write(files.path().join(&key), bytes).unwrap();
            ContentRef {
                id,
                media_type: content::media_type(bytes).to_string(),
                classification: classification.clone(),
                key,
                ..make_content_ref(name, bytes)
            }
        };
        let confidential = Classification::general(Confidentiality::Confidential);
        let png: &[u8] = b"\x89PNG\r\n\x1a\nthe rest";
        let image = kept("chart.png", png, &confidential);
        let notes = kept("notes.txt", b"notes", &Classification::PUBLIC);

        let given = |max_images: u32, attachments: Vec<ContentRef>| {
            let runtime = detached_participant_in(
                Arc::clone(&kernel),
                session.clone(),
                channel.clone(),
                ActorId::Agent(AgentId::new()),
            );
            let channel_classification = confidential.clone();
            async move {
                let line = ThreadId::line(channel.id);
                let mut agent_channel = AgentChannel::default();
                agent_channel.perceive(
                    line,
                    vec![Message {
                        attachments,
                        content: None,
                        classification: Classification::PUBLIC,
                        ..make_message(MessageId::new())
                    }],
                );
                let profile = ModelProfile { max_images, ..ModelProfile::default() };
                agent_channel.begin_turn(
                    line,
                    Work::new(Default::default(), None, channel_classification, Default::default())
                        .given_as(profile),
                );
                let turn =
                    TurnUnderWay::of(&mut agent_channel, line, agent_runtime(runtime)).unwrap();
                let mut messages = turn.model_request().unwrap().messages;
                let seen = turn.view().load_attachments(&mut messages).await;
                let label = turn.situation().label_having_seen(seen.as_deref().unwrap_or_default());
                (seen.map(|_| messages), label)
            }
        };
        let (seeing, label) = given(4, vec![image.clone(), notes.clone()]).await;
        assert_eq!(
            contents(&seeing.unwrap()),
            [Some(png.to_vec()), None],
            "the image alone, with its content"
        );
        assert_eq!(label, confidential, "seen as it is given");
        let newer = kept("newer.png", png, &Classification::PUBLIC);
        let (bound, label) = given(1, vec![image.clone(), newer]).await;
        assert_eq!(contents(&bound.unwrap()), [None, Some(png.to_vec())], "the newest alone");
        assert_eq!(label, Classification::PUBLIC, "what is left out is not seen (issue 465)");
        let (blind, label) = given(0, vec![image.clone()]).await;
        assert_eq!(contents(&blind.unwrap()), [None], "nothing to a model that does not see");
        assert_eq!(label, Classification::PUBLIC, "and not seen, though heard");
        let changed = ContentRef { digest: digest::content(b"another"), ..image.clone() };
        let (failed, _) = given(4, vec![changed]).await;
        assert!(failed.is_err(), "not what its message says: the call fails");
    }

    #[tokio::test]
    async fn the_model_is_given_reasoning_as_its_rule_says_and_that_is_recorded() {
        use caelumora_domain::context::ReasoningHistory;

        let agent = AgentId::new();
        let thought = |sender: ActorId, content: &str| Message {
            sender_id: sender,
            role: if sender == ActorId::Agent(agent) {
                MessageRole::Assistant
            } else {
                MessageRole::User
            },
            content: Some(content.to_string()),
            reasoning: Some(format!("why {content}")),
            ..make_message(MessageId::new())
        };
        let other = ActorId::Agent(AgentId::new());
        let mut agent_channel = AgentChannel::default();
        // An answer of an earlier turn, and another agent's message.
        let earlier = thought(ActorId::Agent(agent), "earlier");
        let theirs = thought(other, "theirs");
        agent_channel.state_mut().record.transcript.push(ThreadId::default(), earlier.clone());
        agent_channel.state_mut().record.transcript.push(ThreadId::default(), theirs.clone());

        let profile =
            |reasoning_history| ModelProfile { reasoning_history, ..ModelProfile::default() };
        let first = thought(ActorId::Agent(agent), "first");
        let second = thought(ActorId::Agent(agent), "second");
        let reasoning_of = |messages: &[Message]| {
            messages.iter().map(|m| m.reasoning.is_some()).collect::<Vec<_>>()
        };
        let (first, second) = {
            agent_channel.begin_turn(
                ThreadId::default(),
                Work::new(
                    EventContext::default(),
                    None,
                    Classification::default(),
                    Default::default(),
                )
                .given_as(profile(ReasoningHistory::CurrentTurn)),
            );
            let mut turn = TurnUnderWay::under_way(agent, &mut agent_channel);
            turn.set_context(Vec::new(), Vec::new());
            let first = turn.push_message(first.clone());
            assert_eq!(
                reasoning_of(&turn.model_request().unwrap().messages),
                [false, false, true],
                "only the turn's own reasoning"
            );
            let second = turn.push_message(second.clone());
            turn.commit(false, &mut Telling::default());
            (first, second)
        };

        // What was recorded says what the model was given - not what the
        // transcript holds.
        let reasoning_seen = |agent_channel: &AgentChannel, said: &Message| {
            seen(agent_channel, agent, said)
                .expect("the agent produced it")
                .iter()
                .map(|item| match item {
                    ContextItem::Conversation { message } => message.reasoning.is_some(),
                    ContextItem::Prompt { .. } => false,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(reasoning_seen(&agent_channel, &first), [false, false]);
        assert_eq!(
            reasoning_seen(&agent_channel, &second),
            [false, false, true],
            "the first answer's reasoning, from the same turn"
        );
        assert!(
            agent_channel
                .state()
                .record
                .transcript
                .messages(ThreadId::default())
                .iter()
                .all(|m| m.reasoning.is_some()),
            "stored reasoning is untouched"
        );

        // Under `Always`, the agent's own reasoning of earlier turns too -
        // still not another agent's.
        let third = thought(ActorId::Agent(agent), "third");
        agent_channel.begin_turn(
            ThreadId::default(),
            Work::new(EventContext::default(), None, Classification::default(), Default::default())
                .given_as(profile(ReasoningHistory::Always)),
        );
        let mut turn = TurnUnderWay::under_way(agent, &mut agent_channel);
        turn.set_context(Vec::new(), Vec::new());
        turn.push_message(third);
        assert_eq!(
            reasoning_of(&turn.model_request().unwrap().messages),
            [true, false, true, true, true]
        );
    }

    #[tokio::test]
    async fn what_the_agent_saw_can_be_told_for_each_message_it_produced() {
        let agent = AgentId::new();
        let text = |role: MessageRole, content: &str| Message {
            role,
            content: Some(content.to_string()),
            ..make_message(MessageId::new())
        };
        let mut agent_channel = AgentChannel::default();
        let question = text(MessageRole::User, "What is 2+2?");
        agent_channel.state_mut().record.transcript.push(ThreadId::default(), question.clone());

        let first = text(MessageRole::Assistant, "Let me think.");
        let second = text(MessageRole::Assistant, "4");
        let system = || PromptPart {
            text: "You are good at sums.".to_string(),
            placement: Placement::Frame {
                at: PromptAt::Start,
                role: MessageRole::System,
                component: None,
            },
            classification: None,
        };
        let order = |items: &[ContextItem]| {
            items
                .iter()
                .map(|item| match item {
                    ContextItem::Prompt { text, role, .. } => format!("{role:?}:{text}"),
                    ContextItem::Conversation { message } => {
                        message.content.clone().unwrap_or_default()
                    }
                })
                .collect::<Vec<_>>()
        };
        let (first, second) = {
            let mut turn = TurnUnderWay::begun(agent, &mut agent_channel);
            turn.set_context(vec![system()], Vec::new());
            let given = turn.model_request().unwrap().messages;
            assert_eq!(given.len(), 2, "the prompt is given to the model as a message");
            assert_eq!(given[0].role, MessageRole::System);
            let first = turn.push_message(first.clone());
            let second = turn.push_message(second.clone());
            turn.commit(false, &mut Telling::default());
            (first, second)
        };

        assert_eq!(
            order(&seen(&agent_channel, agent, &first).expect("the agent produced it")),
            ["System:You are good at sums.", "What is 2+2?"],
            "the first answer saw exactly what the turn gave the model"
        );
        assert_eq!(
            order(&seen(&agent_channel, agent, &second).expect("the agent produced it")),
            ["System:You are good at sums.", "What is 2+2?", "Let me think."],
            "everything before it, its own earlier message included"
        );
        assert!(seen(&agent_channel, agent, &question).is_none(), "not produced by the agent");

        // Knowledge read in a turn counts for the messages after it.
        let before = text(MessageRole::Assistant, "Let me look.");
        let after = text(MessageRole::Assistant, "Found it.");
        let read = KnowledgeRef {
            channel: Default::default(),
            session: Default::default(),
            source: KnowledgeSource::History { digest: None, from: None },
            classification: None,
            private: false,
        };
        let (before, after) = {
            let mut turn = TurnUnderWay::begun(agent, &mut agent_channel);
            let before = turn.push_message(before.clone());
            turn.record_knowledge(read.clone());
            turn.record_knowledge(read.clone());
            let after = turn.push_message(after.clone());
            turn.commit(false, &mut Telling::default());
            (before, after)
        };
        let knowledge_of = |said: &Message| {
            agent_channel
                .state()
                .context_of(said)
                .expect("sent with what it was produced from")
                .frame
                .knowledge
        };
        assert!(knowledge_of(&before).is_empty(), "produced before the read");
        assert_eq!(knowledge_of(&after), vec![read], "produced after it, recorded once");

        // The same prompt in another turn is kept once.
        {
            let mut turn = TurnUnderWay::begun(agent, &mut agent_channel);
            turn.set_context(vec![system()], Vec::new());
        }
        assert_eq!(agent_channel.state().record.prompts().len(), 1);
    }

    #[tokio::test]
    async fn the_tools_a_turn_began_with_are_offered_and_recorded_for_each_message() {
        let agent = AgentId::new();
        let tool = |name: &str, requires_approval| OperationDescription {
            requires_approval,
            ..make_tool_description(name)
        };
        let answer = |content: &str| Message {
            role: MessageRole::Assistant,
            content: Some(content.to_string()),
            ..make_message(MessageId::new())
        };
        let mut agent_channel = AgentChannel::default();
        let first = answer("first");
        let second = answer("second");
        let third = answer("third");
        let fourth = answer("fourth");
        let take_turn = |agent_channel: &mut AgentChannel,
                         tools: Vec<OperationDescription>,
                         messages: &[&Message]| {
            let sets = if tools.is_empty() {
                Vec::new()
            } else {
                vec![ToolSet::new("tools", "some tools", tools.clone())]
            };
            agent_channel.begin_turn(
                ThreadId::default(),
                Work::new(Default::default(), None, Default::default(), Default::default()),
            );
            agent_channel.offer_tools(ThreadId::default(), sets);
            let mut turn = TurnUnderWay::under_way(agent, agent_channel);
            let offered = turn.model_request().unwrap().tools;
            assert_eq!(offered, tools, "the model is offered what the turn began with");
            let sent: Vec<Message> =
                messages.iter().map(|message| turn.push_message((*message).clone())).collect();
            turn.commit(false, &mut Telling::default());
            sent
        };
        let firsts = take_turn(
            &mut agent_channel,
            vec![tool("echo", false), tool("notes", true)],
            &[&first, &second],
        );
        let thirds = take_turn(&mut agent_channel, Vec::new(), &[&third]);
        // The same tools, treated otherwise: offered so then.
        let fourths = take_turn(
            &mut agent_channel,
            vec![tool("echo", true), tool("notes", false)],
            &[&fourth],
        );

        let catalogue = testing::catalogue();
        let offered = |said: &Message| {
            ContextResolver::of(&agent_channel.state().record, ThreadId::default(), &catalogue)
                .resolve(
                    &agent_channel.state().context_of(said).expect("sent with it"),
                    said.turn_id.expect("a turn's"),
                    ActorId::Agent(agent),
                )
                .expect("worded")
                .expect("everything it names is here")
                .tool_sets
                .into_iter()
                .flat_map(|set| set.tools)
                .map(|t| (t.tool_name(), t.requires_approval))
                .collect::<Vec<_>>()
        };
        let named = |offer: Vec<(String, bool)>| {
            offer
                .into_iter()
                .map(|(name, asks)| format!("{name}{}", if asks { "?" } else { "" }))
                .collect::<Vec<_>>()
        };
        assert_eq!(named(offered(&firsts[0])), ["echo", "notes?"]);
        assert_eq!(
            named(offered(&firsts[1])),
            ["echo", "notes?"],
            "the whole turn offers the same tools"
        );
        assert!(offered(&thirds[0]).is_empty(), "none were offered");
        assert_eq!(
            named(offered(&fourths[0])),
            ["echo?", "notes"],
            "as they were treated when they were offered"
        );
        assert_eq!(agent_channel.state().record.offered_tools().len(), 2, "each offer kept once");
    }

    /// A message heard from someone, saying `content`.
    fn heard(content: &str) -> Message {
        Message { content: Some(content.to_string()), ..make_message(MessageId::new()) }
    }

    /// The parts of a turn: the time placed in the frame, and `rules` given into the transcript.
    fn time_and_rules(rules: &str) -> Vec<PromptPart> {
        vec![
            PromptPart {
                text: "[Time]\nnow".to_string(),
                placement: Placement::Frame {
                    at: PromptAt::Start,
                    role: MessageRole::User,
                    component: None,
                },
                classification: None,
            },
            PromptPart {
                text: rules.to_string(),
                placement: Placement::Given { component: "rules".to_string() },
                classification: Some(Classification::PUBLIC),
            },
        ]
    }

    /// The role and the text of each of `messages`.
    fn roles_and_texts(messages: &[Message]) -> Vec<(MessageRole, String)> {
        messages.iter().map(|m| (m.role, m.content.clone().unwrap_or_default())).collect()
    }

    /// Issue 537: a part placed `Given` goes into the transcript after the turn's input, and is
    /// given to the model there as what is given to read (issue 539); a later turn whose part
    /// is the same gives nothing again, one whose part changed is given the new one alone.
    #[tokio::test]
    async fn a_part_given_into_the_transcript_follows_the_input_and_stands_where_it_changed() {
        let agent = AgentId::new();
        let mut agent_channel = AgentChannel::default();
        agent_channel.perceive(ThreadId::default(), vec![heard("hello")]);
        {
            let mut turn = TurnUnderWay::begun(agent, &mut agent_channel);
            turn.set_context(time_and_rules("[Rules]\nBe brief."), Vec::new());
            let messages = turn.model_request().unwrap().messages;
            assert_eq!(
                roles_and_texts(&messages),
                [
                    (MessageRole::User, "[Time]\nnow".to_string()),
                    (MessageRole::User, "hello".to_string()),
                    (MessageRole::User, "[Rules]\nBe brief.".to_string()),
                ],
                "the frame where it was placed, the part after the input - as a user message, since \
                 the default profile keeps no system message after the start"
            );
            turn.commit(false, &mut Telling::default());
        }

        agent_channel.perceive(ThreadId::default(), vec![heard("again")]);
        let mut turn = TurnUnderWay::begun(agent, &mut agent_channel);
        turn.set_context(time_and_rules("[Rules]\nBe brief."), Vec::new());
        let messages = turn.model_request().unwrap().messages;
        assert_eq!(
            roles_and_texts(&messages)[1..],
            [
                (MessageRole::User, "hello".to_string()),
                (MessageRole::User, "[Rules]\nBe brief.".to_string()),
                (MessageRole::User, "again".to_string()),
            ],
            "unchanged, it stays where it was"
        );
        drop(turn);
        agent_channel.thread_mut(ThreadId::default()).turn = None;

        agent_channel.perceive(ThreadId::default(), vec![heard("once more")]);
        let mut turn = TurnUnderWay::begun(agent, &mut agent_channel);
        turn.set_context(time_and_rules("[Rules]\nBe very brief."), Vec::new());
        let messages = turn.model_request().unwrap().messages;
        assert_eq!(
            roles_and_texts(&messages)[1..],
            [
                (MessageRole::User, "hello".to_string()),
                (MessageRole::User, "again".to_string()),
                (MessageRole::User, "once more".to_string()),
                (MessageRole::User, "[Rules]\nBe very brief.".to_string()),
            ],
            "changed, the new one after the input, the old one taken back"
        );
    }

    /// What a summary of the branch of `turn` up to `last` is written of, as a compaction gives
    /// it its model (`Branch::conversation_until`, `Turn::messages_of`).
    async fn conversation_until(turn: &TurnUnderWay<'_>, last: Digest) -> Vec<Message> {
        let items = turn.branch().conversation_until(last).unwrap().expect("an entry of it");
        let mut messages = turn.view().messages_of(items);
        turn.view().load_attachments(&mut messages).await.unwrap();
        messages
    }

    /// Issue 537: what a summary is written of (`Branch::conversation_until`) holds no part, given
    /// or placed - also one taken back only after where it ends, which a compaction neither
    /// carries over nor keeps.
    #[tokio::test]
    async fn what_a_summary_is_written_of_holds_no_part() {
        let agent = AgentId::new();
        let mut agent_channel = AgentChannel::default();
        agent_channel.perceive(ThreadId::default(), vec![heard("hello")]);
        {
            let mut turn = TurnUnderWay::begun(agent, &mut agent_channel);
            turn.set_context(time_and_rules("[Rules]\nBe brief."), Vec::new());
            turn.commit(false, &mut Telling::default());
        }
        agent_channel.perceive(ThreadId::default(), vec![heard("again")]);
        let mut turn = TurnUnderWay::begun(agent, &mut agent_channel);
        turn.set_context(time_and_rules("[Rules]\nBe very brief."), Vec::new());
        let transcript = &turn.agent_channel().state().record.transcript;
        let head = transcript.digest(ThreadId::default()).unwrap();
        let again = transcript
            .entries(ThreadId::default())
            .find(|node| node.entry.message().and_then(|m| m.content.as_deref()) == Some("again"))
            .map(|node| node.digest)
            .unwrap();
        let expected =
            [(MessageRole::User, "hello".to_string()), (MessageRole::User, "again".to_string())];
        let summarised = conversation_until(&turn, head).await;
        assert_eq!(roles_and_texts(&summarised), expected, "no part, given or placed");
        let summarised = conversation_until(&turn, again).await;
        assert_eq!(
            roles_and_texts(&summarised),
            expected,
            "nor the part taken back only after the input - not carried over, replaced all the same"
        );
    }

    /// Issue 622: what a summary is written of (`Branch::conversation_until`) holds the brief a
    /// turn answered, but not the brief under way, which a compaction carries over.
    #[tokio::test]
    async fn what_a_summary_is_written_of_holds_no_brief_under_way() {
        let agent = AgentId::new();
        let mut agent_channel = AgentChannel::default();
        agent_channel.given_brief(ThreadId::default(), heard("Find the bug."));
        TurnUnderWay::begun(agent, &mut agent_channel).commit(false, &mut Telling::default());
        agent_channel.given_brief(ThreadId::default(), heard("Fix it."));
        let mut turn = TurnUnderWay::begun(agent, &mut agent_channel);
        turn.set_context(Vec::new(), Vec::new());
        let head =
            turn.agent_channel().state().record.transcript.digest(ThreadId::default()).unwrap();

        let summarised = conversation_until(&turn, head).await;

        let texts: Vec<_> = roles_and_texts(&summarised).into_iter().map(|(_, t)| t).collect();
        assert!(texts.iter().any(|t| t.contains("Find the bug.")), "the brief answered: {texts:?}");
        assert!(!texts.iter().any(|t| t.contains("Fix it.")), "the brief under way: {texts:?}");
    }
}
