//! The `store_directories` component (issue 577): tells the agent where the program keeps its data
//! on its host - everything, its session's and its channel's -, so that an agent asked how
//! something was kept can look there with a shell that reaches it.
//!
//! What it tells it reads from the kernel's `StoreDirectoriesReader`, bound where a backend beside
//! the stores tells where they keep what lies in a scope - `home` has one -; elsewhere the part is
//! empty. Below the data directory lies every session, user and channel of the program, so the
//! part comes only where a personality wires the kind, and says so. It never changes: in the system
//! prompt by default (parameter `position`). It names the channel's directory, and is classified as
//! the channel.

use crate::prompt::{
    texts_of, writing_for_the_model, ContextError, PositionParams, Prompt, PromptPosition,
    PromptProvider,
};
use crate::situation::Situation;
use async_trait::async_trait;
use caelumora_api::component::{ComponentFacets, ComponentKind, LibraryComponents};
use caelumora_api::directories::StoreDirectoriesReader;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use std::sync::Arc;

pub const STORE_DIRECTORIES_KIND: &str = "store_directories";

/// Its text in the prompt catalogue.
const TEXT: &str = "agent_body.store_directories";

#[derive(Debug)]
pub struct StoreDirectoriesComponent {
    position: PromptPosition,
    prompts: PromptTexts,
}

impl StoreDirectoriesComponent {
    /// Where the program keeps its data, at `position`.
    pub(crate) fn new(position: PromptPosition, prompts: PromptTexts) -> Self {
        Self { position, prompts }
    }
}

#[async_trait]
impl PromptProvider for StoreDirectoriesComponent {
    fn position(&self) -> PromptPosition {
        self.position
    }

    async fn get_prompt(&self, situation: &Situation<'_>) -> Result<Prompt, ContextError> {
        let Some(directories) = situation.reader::<dyn StoreDirectoriesReader>().await else {
            return Ok(Prompt::classified(String::new(), Classification::PUBLIC));
        };
        // It names the channel's directory: classified as the channel.
        Ok(render(&self.prompts, directories.as_ref())?.into())
    }
}

/// The part of `prompts` telling where `directories` lie.
fn render(
    prompts: &PromptTexts,
    directories: &dyn StoreDirectoriesReader,
) -> Result<String, PromptError> {
    prompts.render(
        TEXT,
        context! {
            data_dir => directories.data_dir().display().to_string(),
            session_dir => directories.session_dir().display().to_string(),
            channel_dir => directories.channel_dir().display().to_string(),
        },
    )
}

pub fn register(registry: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
    registry.register_async(
        writing_for_the_model(
            ComponentKind::new(STORE_DIRECTORIES_KIND)
                .params::<PositionParams>()
                .provides::<dyn PromptProvider>()
                .reads::<dyn StoreDirectoriesReader>(),
        ),
        |descriptor, context| async move {
            let prompts = texts_of(&context).await?;
            let position = PositionParams::position_of(&descriptor.params, PromptPosition::Start)?;
            let provider = StoreDirectoriesComponent::new(position, prompts);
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
    use crate::testing;
    use crate::testing::TurnWork;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::testing::make_channel;
    use caelumora_domain::channel::Participant;
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::session::Session;
    use caelumora_domain::user::testing::make_user;
    use caelumora_kernel::testing::{Script, ScriptedAgents, TestKernel};
    use caelumora_security::SecurityContext;
    use caelumora_store::testing::{record_users, stored_agent};

    /// Where the stores keep their data in files on the host - those of the world, as a store over
    /// files would -, the part names the data directory and those of the session and the channel of
    /// the work, says that more lies there than the work's, and is classified as the channel.
    #[tokio::test]
    async fn the_directories_are_named_where_the_stores_keep_files() {
        let world = testing::world().await;
        let personality = world.personality("plain", None, &[]).await;
        let jonathan = world.agent("Jonathan", world.alice, &personality).await;
        let session = world.shared_session(&[jonathan], &[]).await;
        let channel = session.channels()[0].id();
        let provider = StoreDirectoriesComponent::new(PromptPosition::Start, testing::prompts());

        let mut agent_channel = AgentChannel::default();
        let turn = testing::turn_work(&session, jonathan, world.alice, &mut agent_channel);
        let prompt = provider.get_prompt(&turn.situation()).await.unwrap();
        let session_dir = format!("/data/sessions/{}", session.id());
        assert!(
            prompt.text.contains("below the directory /data:")
                && prompt.text.contains("every session, user and channel")
                && prompt.text.contains(&format!("this session lies in {session_dir},"))
                && prompt.text.contains(&format!("{session_dir}/channels/{channel}.")),
            "the directories: {}",
            prompt.text
        );
        assert_eq!(prompt.classification, None, "as the channel");
    }

    /// No directory is told to a work that reaches no session, nor to one that may not read the
    /// channel it would be told of: the part is empty.
    #[tokio::test]
    async fn nothing_is_told_where_the_work_reads_no_channel() {
        let provider = StoreDirectoriesComponent::new(PromptPosition::Start, testing::prompts());
        let mut agent_channel = AgentChannel::default();
        let turn = TurnWork::begun(AgentId::new(), &mut agent_channel);
        let prompt = provider.get_prompt(&turn.situation()).await.unwrap();
        assert_eq!(prompt.text, "", "no session reached");

        let world = testing::world().await;
        let personality = world.personality("plain", None, &[]).await;
        let jonathan = world.agent("Jonathan", world.alice, &personality).await;
        let sassy = world.agent("Sassy", world.alice, &personality).await;
        let session = world.shared_session(&[jonathan], &[]).await;
        let mut agent_channel = AgentChannel::default();
        let turn = testing::turn_work(&session, sassy, world.alice, &mut agent_channel);
        let prompt = provider.get_prompt(&turn.situation()).await.unwrap();
        assert_eq!(prompt.text, "", "an agent that takes no part in the channel");
    }

    /// Where no backend beside the stores tells directories - beside the stores in memory -, the
    /// part is empty, in a channel the work reads.
    #[tokio::test]
    async fn nothing_is_told_where_the_stores_tell_no_places() {
        let kernel = TestKernel {
            libraries: vec![Arc::new(AgentBodyLibrary), Arc::new(ScriptedAgents(Script::Hangs))],
            ..Default::default()
        }
        .build();
        let owner = make_user("owner");
        record_users(kernel.entity_stores(), &[&owner]).await;
        let owned_by = ActorId::User(owner.id);
        let agent =
            stored_agent(kernel.entity_stores(), "Jonathan", make_personality("plain"), owned_by)
                .await;
        let session = make_session("s", owner.id);
        let mut channel = make_channel(session.id, "main");
        channel.participants = vec![Participant::Agent(agent.id)];
        let session = Session {
            participants: channel.participants.clone(),
            channels: vec![channel.id],
            ..session
        };
        let as_owner = SecurityContext::new(owned_by);
        let session_loop = kernel.create_session(&as_owner, session, vec![channel]).await.unwrap();

        let provider = StoreDirectoriesComponent::new(PromptPosition::Start, testing::prompts());
        let mut agent_channel = AgentChannel::default();
        let turn = testing::turn_work(&session_loop, agent.id, owner.id, &mut agent_channel);
        assert!(turn.situation().channel().await.unwrap().is_some(), "it reads its channel");
        let prompt = provider.get_prompt(&turn.situation()).await.unwrap();
        assert_eq!(prompt.text, "");
    }
}
