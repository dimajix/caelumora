//! The `channel_briefing` component (issue 245): tells the agent where it works - its session and
//! its channel by their names (issue 575) and their ids (issue 577), and what they are for, their
//! summaries and briefings as whoever may change them wrote them -, so that it need not be told
//! again in every request.
//!
//! Both are read afresh at the start of every turn through the agent's views, so that a change -
//! a new name too - reaches it with its next turn; the session's come first. Each part names its
//! place and gives its purpose as written by its owner - not by whoever the agent talks
//! with -, and comes where the personality wires the component in, after its own instructions. In
//! the system prompt by default (parameter `position`): it changes rarely.
//!
//! The ids are what the program's log carries and what a session is resumed by, so that an agent
//! can look for them there. A session's name, id and purpose are public; a channel's purpose is
//! part of the channel, so the part is classified as the channel is.

use crate::prompt::{
    texts_of, writing_for_the_model, ContextError, PositionParams, Prompt, PromptPosition,
    PromptProvider,
};
use crate::situation::Situation;
use async_trait::async_trait;
use caelumora_api::component::{ComponentFacets, ComponentKind, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use caelumora_domain::value::name::Name;
use caelumora_domain::value::text::{Briefing, Summary};
use std::sync::Arc;
use uuid::Uuid;

pub const CHANNEL_BRIEFING_KIND: &str = "channel_briefing";

/// Its text in the prompt catalogue.
const TEXT: &str = "agent_body.channel_briefing";

#[derive(Debug)]
pub struct ChannelBriefingComponent {
    position: PromptPosition,
    prompts: PromptTexts,
}

impl ChannelBriefingComponent {
    /// The names and purposes of the session and the channel, at `position`.
    pub(crate) fn new(position: PromptPosition, prompts: PromptTexts) -> Self {
        Self { position, prompts }
    }
}

#[async_trait]
impl PromptProvider for ChannelBriefingComponent {
    fn position(&self) -> PromptPosition {
        self.position
    }

    async fn get_prompt(&self, situation: &Situation<'_>) -> Result<Prompt, ContextError> {
        // Work that reaches no session (`Situation::channel`) has no place to describe.
        let Some(channel) = situation.channel().await? else {
            return Ok(Prompt::classified(String::new(), Classification::PUBLIC));
        };
        let session = channel.session();
        let places = [
            PlaceTold {
                kind: "session",
                id: session.id().into(),
                name: session.name(),
                summary: session.summary(),
                briefing: session.briefing(),
            },
            PlaceTold {
                kind: "channel",
                id: channel.id().into(),
                name: channel.name(),
                summary: channel.summary(),
                briefing: channel.briefing(),
            },
        ];
        let text = render(&self.prompts, &places)?;
        // A session's name and purpose are public; a channel's is the channel's.
        Ok(Prompt::classified(text, channel.classification().clone()))
    }
}

/// A place the agent works in, as it is told of it.
struct PlaceTold<'a> {
    /// "session" or "channel".
    kind: &'a str,
    id: Uuid,
    name: &'a Name,
    summary: Option<&'a Summary>,
    briefing: Option<&'a Briefing>,
}

/// The parts of `prompts` naming each of `places`, with its id, and describing it by its summary
/// and briefing, where it has them.
fn render(prompts: &PromptTexts, places: &[PlaceTold<'_>]) -> Result<String, PromptError> {
    let places: Vec<_> = places
        .iter()
        .map(|place| {
            context! {
                kind => place.kind,
                id => place.id.to_string(),
                name => place.name.as_str(),
                summary => place.summary.map(Summary::as_str),
                briefing => place.briefing.map(Briefing::as_str),
            }
        })
        .collect();
    prompts.render(TEXT, context! { places })
}

pub fn register(registry: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
    registry.register_async(
        writing_for_the_model(
            ComponentKind::new(CHANNEL_BRIEFING_KIND)
                .params::<PositionParams>()
                .provides::<dyn PromptProvider>(),
        ),
        |descriptor, context| async move {
            let prompts = texts_of(&context).await?;
            let position = PositionParams::position_of(&descriptor.params, PromptPosition::Start)?;
            let provider = ChannelBriefingComponent::new(position, prompts);
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn PromptProvider>(Arc::new(provider));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_channel::AgentChannel;
    use crate::library::body::AgentBodyLibrary;
    use crate::testing::TurnWork;
    use crate::testing::{self, agent_runtime};
    use caelumora_domain::actor::{ActorId, EventContext};
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::channel::{Channel, Participant};
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::session::Session;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_domain::work::Work;
    use caelumora_kernel::session::testing::participant_runtime_in;
    use caelumora_kernel::session::SessionLoop;
    use caelumora_kernel::testing::{Script, ScriptedAgents, TestKernel};
    use caelumora_security::SecurityContext;
    use caelumora_store::testing::record_users;
    use caelumora_store::testing::stored_agent;

    #[test]
    fn a_place_is_named_and_described_by_its_summary_and_briefing() {
        let prompts = testing::prompts();
        let release = Name::new("release").unwrap();
        let main = Name::new("main").unwrap();
        let planning = Summary::new("Planning the release.").unwrap();
        let utc = Briefing::new("Dates are in UTC.\nBe brief.").unwrap();
        let session_id = Uuid::from_u128(1);
        let channel_id = Uuid::from_u128(2);
        let session = |summary| PlaceTold {
            kind: "session",
            id: session_id,
            name: &release,
            summary,
            briefing: None,
        };
        let channel = |briefing| PlaceTold {
            kind: "channel",
            id: channel_id,
            name: &main,
            summary: None,
            briefing,
        };

        let ours = format!("This session is called \"release\" and has the id {session_id}.\n");
        let its = format!("This channel is called \"main\" and has the id {channel_id}.\n");

        let described = PlaceTold { summary: Some(&planning), ..channel(Some(&utc)) };
        assert_eq!(
            render(&prompts, &[described]).unwrap(),
            format!(
                "[About this channel]\n{its}\
                 What this channel is for, as its owner describes it.\n\
                 In short: Planning the release.\n\nDates are in UTC.\nBe brief.\n"
            ),
            "a place named, with its id, and described"
        );
        assert_eq!(
            render(&prompts, &[session(Some(&planning))]).unwrap(),
            format!(
                "[About this session]\n{ours}\
                 What this session is for, as its owner describes it.\n\
                 In short: Planning the release.\n"
            ),
            "a place described in short alone"
        );
        assert_eq!(
            render(&prompts, &[session(None)]).unwrap(),
            format!("[About this session]\n{ours}"),
            "a place that says nothing of itself is named all the same"
        );
        assert_eq!(
            render(&prompts, &[session(None), channel(Some(&utc))]).unwrap(),
            format!(
                "[About this session]\n{ours}\n[About this channel]\n{its}\
                 What this channel is for, as its owner describes it.\n\n\
                 Dates are in UTC.\nBe brief.\n"
            ),
            "the parts a line apart"
        );
    }

    #[tokio::test]
    async fn the_places_are_read_at_every_turn_and_classified_as_the_channel() {
        let kernel = TestKernel {
            libraries: vec![Arc::new(AgentBodyLibrary), Arc::new(ScriptedAgents(Script::Hangs))],
            ..Default::default()
        }
        .build();
        let system = SecurityContext::system();

        let agent = stored_agent(
            kernel.entity_stores(),
            "Jonathan",
            make_personality("plain"),
            ActorId::User(UserId::new()),
        )
        .await;
        let owner = make_user("owner");
        record_users(kernel.entity_stores(), &[&owner]).await;
        let as_owner = SecurityContext::new(ActorId::User(owner.id));
        let session = make_session("s", owner.id);
        let confidential = Classification::general(Confidentiality::Confidential);
        let mut channel = Channel::build(
            ChannelId::new(),
            session.id,
            ActorId::User(owner.id),
            Name::new("main").unwrap(),
            Default::default(),
            confidential.clone(),
            None,
        );
        channel.participants = vec![Participant::Agent(agent.id)];
        let session = Session {
            summary: Some(Summary::new("Release 2.0").unwrap()),
            participants: channel.participants.clone(),
            channels: vec![channel.id],
            ..session
        };
        let session_loop =
            kernel.create_session(&as_owner, session.clone(), vec![channel.clone()]).await.unwrap();
        let mut agent_channel = AgentChannel::default();
        agent_channel.begin_turn(
            ThreadId::line(channel.id),
            Work::new(
                EventContext::new(session.id, channel.id, ActorId::None, String::new()),
                None,
                channel.classification.clone(),
                Default::default(),
            ),
        );
        let provider = ChannelBriefingComponent::new(PromptPosition::Start, testing::prompts());
        let prompt = told(&provider, agent.id, &session_loop, &mut agent_channel).await;
        assert!(
            prompt.text.contains(&format!("called \"s\" and has the id {}.", session.id))
                && prompt.text.contains("In short: Release 2.0")
                && prompt.text.contains(&format!("called \"main\" and has the id {}.", channel.id)),
            "both named, with their ids, the session described: {}",
            prompt.text
        );
        assert_eq!(
            prompt.classification,
            Some(confidential.clone()),
            "the channel's name is classified as the channel"
        );

        let running = session_loop.channel(channel.id).expect("the channel runs");
        running
            .controller()
            .set_purpose(&system, Some("Planning"), Some("Dates are in UTC."))
            .await
            .unwrap();
        running.controller().set_name(&system, "planning").await.unwrap();
        let prompt = told(&provider, agent.id, &session_loop, &mut agent_channel).await;
        let ours = prompt.text.find("[About this session]").unwrap();
        let its = prompt.text.find("[About this channel]").unwrap();
        assert!(ours < its, "the session's first: {}", prompt.text);
        assert!(
            prompt.text.contains("This channel is called \"planning\" and has the id")
                && prompt.text.contains("Dates are in UTC."),
            "the channel as it is now: {}",
            prompt.text
        );

        session_loop.controller().set_purpose(&system, None, None).await.unwrap();
        session_loop.controller().set_name(&system, "release").await.unwrap();
        let prompt = told(&provider, agent.id, &session_loop, &mut agent_channel).await;
        assert!(
            prompt.text.contains("This session is called \"release\" and has the id")
                && !prompt.text.contains("In short: Release 2.0"),
            "a session that says nothing of itself any more, by its name now: {}",
            prompt.text
        );
    }

    /// What `provider` tells agent `agent` in the turn begun in `agent_channel`.
    async fn told(
        provider: &ChannelBriefingComponent,
        agent: AgentId,
        session_loop: &Arc<SessionLoop>,
        agent_channel: &mut AgentChannel,
    ) -> Prompt {
        let turn = TurnWork::of(
            agent_channel,
            ThreadId::line(session_loop.channels()[0].id()),
            agent_runtime(participant_runtime_in(
                &session_loop.channels()[0],
                ActorId::Agent(agent),
            )),
        )
        .expect("a turn was begun");
        provider.get_prompt(&turn.situation()).await.unwrap()
    }
}
