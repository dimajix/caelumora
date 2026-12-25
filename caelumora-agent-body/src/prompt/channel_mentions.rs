//! The `channel_mentions` component (issue 442): reminds an
//! agent, late in what it is given, when to write an @handle and when a
//! name - an @handle only for an answer or an action needed from that
//! participant now, never to greet, thank, praise, agree with or refer to
//! someone. The roster says as much (`channel_participants`),
//! but in the system prompt, read before everything said since: there it
//! changed little, and agents kept mentioning each other in every greeting,
//! each mention asking the next one to answer. Read last, it does what the
//! roster alone does not (`work/quiet_agents/MENTIONS.md`, findings 1-3).
//!
//! It is given only where another agent is in the channel: a mention of a
//! person asks no agent, and an agent alone has nobody to ask. The same in
//! every turn, so it is not stored with the turn's context; it goes before
//! the turn's input by default, or at the end of every call (parameter
//! `position`).

use crate::prompt::channel_participants::participants;
use crate::prompt::{
    texts_of, writing_for_the_model, ContextError, PositionParams, Prompt, PromptPosition,
    PromptProvider,
};
use crate::situation::Situation;
use async_trait::async_trait;
use caelumora_api::component::{ComponentFacets, ComponentKind, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::prompt_catalogue::PromptTexts;
use std::sync::Arc;

pub const CHANNEL_MENTIONS_KIND: &str = "channel_mentions";

/// Its text in the prompt catalogue, as the experiments worded it
/// (`MENTIONS.md`, `test_names_turn`).
const TEXT: &str = "agent_body.channel_mentions";

#[derive(Debug)]
pub struct ChannelMentionsComponent {
    position: PromptPosition,
    prompts: PromptTexts,
}

#[async_trait]
impl PromptProvider for ChannelMentionsComponent {
    fn position(&self) -> PromptPosition {
        self.position
    }

    /// The rule, where another agent is in the channel; nothing otherwise.
    async fn get_prompt(&self, situation: &Situation<'_>) -> Result<Prompt, ContextError> {
        let others = participants(situation).await?.map(|(_, others)| others).unwrap_or_default();
        let text = if others.iter().any(|participant| !participant.is_person()) {
            self.prompts.render(TEXT, ())?
        } else {
            String::new()
        };
        // A rule of the agents', no secret of anything.
        Ok(Prompt::classified(text, Classification::PUBLIC))
    }
}

pub fn register(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    kinds.register_async(
        writing_for_the_model(
            ComponentKind::new(CHANNEL_MENTIONS_KIND)
                .params::<PositionParams>()
                .provides::<dyn PromptProvider>(),
        ),
        |descriptor, context| async move {
            let prompts = texts_of(&context).await?;
            let position =
                PositionParams::position_of(&descriptor.params, PromptPosition::BeforeTurnInput)?;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn PromptProvider>(Arc::new(ChannelMentionsComponent {
                position,
                prompts,
            }));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_channel::AgentChannel;
    use crate::testing;

    #[tokio::test]
    async fn an_agent_is_reminded_only_where_another_agent_could_be_asked() {
        let world = testing::world().await;
        let personality = world.personality("plain", None, &[]).await;
        let jonathan = world.agent("Jonathan", world.alice, &personality).await;
        let sassy = world.agent("Sassy", world.alice, &personality).await;
        let provider = ChannelMentionsComponent {
            position: PromptPosition::BeforeTurnInput,
            prompts: testing::prompts(),
        };

        let with_sassy = world.shared_session(&[jonathan, sassy], &[]).await;
        let mut agent_channel = AgentChannel::default();
        let prompt = provider
            .get_prompt(
                &testing::turn_work(&with_sassy, jonathan, world.alice, &mut agent_channel)
                    .situation(),
            )
            .await
            .unwrap();
        assert_eq!(prompt.text, "[Before you write]\nOnly use an @handle if you require an answer or an action from that participant now. \
                                 Do NOT use one to greet, thank, praise, agree with or refer to someone - write their name.\n");
        assert_eq!(prompt.classification, Some(Classification::PUBLIC));

        let among_people = world.shared_session(&[jonathan], &[sassy]).await;
        let mut agent_channel = AgentChannel::default();
        let prompt = provider
            .get_prompt(
                &testing::turn_work(&among_people, jonathan, world.alice, &mut agent_channel)
                    .situation(),
            )
            .await
            .unwrap();
        assert_eq!(
            prompt.text,
            "",
            "a mention of a person asks no agent; an agent waiting outside the channel is not in it"
        );
    }
}
