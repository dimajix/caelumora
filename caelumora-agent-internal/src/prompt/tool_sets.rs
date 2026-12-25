//! The `tool_sets` component (issues 32, 194): tells the
//! agent's model which of its tool sets are unavailable, and why in general
//! terms. The model is given its tools natively, so it needs no prompt to
//! learn of them - but a source whose tools are missing leaves no trace
//! there, and the model would answer as if it could not do what it normally
//! can.
//!
//! Optional: a personality that does not configure it tells its model
//! nothing of missing tools. It reads the tool sets the turn began with, so
//! that what it says matches what the model is offered; with all of them
//! available it contributes nothing.

use async_trait::async_trait;
use caelumora_agent_body::prompt::{
    texts_of, writing_for_the_model, ContextError, PositionParams, Prompt, PromptPosition,
    PromptProvider,
};
use caelumora_agent_body::situation::Situation;
use caelumora_api::component::{ComponentFacets, ComponentKind, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::prompt_catalogue::{context, PromptTexts};
use caelumora_domain::tool::ToolSet;
use std::sync::Arc;

pub const TOOL_SETS_KIND: &str = "tool_sets";

/// Its text in the prompt catalogue.
const TEXT: &str = "agent_internal.tool_sets";

#[derive(Debug)]
pub struct ToolSetsComponent {
    position: PromptPosition,
    prompts: PromptTexts,
}

#[async_trait]
impl PromptProvider for ToolSetsComponent {
    fn position(&self) -> PromptPosition {
        self.position
    }

    async fn get_prompt(&self, situation: &Situation<'_>) -> Result<Prompt, ContextError> {
        // What the agent is configured with, nothing read from a channel.
        Ok(Prompt::classified(self.render(situation.tool_sets())?, Classification::PUBLIC))
    }
}

impl ToolSetsComponent {
    /// The text naming the unavailable sets among `sets`, empty if there
    /// are none.
    fn render(&self, sets: &[ToolSet]) -> Result<String, ContextError> {
        let unavailable: Vec<_> = sets
            .iter()
            .filter_map(|set| {
                set.unavailable.as_deref().map(|why| {
                    context! {
                        name => &set.name,
                        description => one_line(&set.description),
                        why => one_line(why),
                    }
                })
            })
            .collect();
        if unavailable.is_empty() {
            return Ok(String::new());
        }
        Ok(self.prompts.render(TEXT, context! { unavailable })?)
    }
}

/// `text` on one line, so that it cannot break out of its entry.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn register(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    kinds.register_async(
        writing_for_the_model(
            ComponentKind::new(TOOL_SETS_KIND)
                .params::<PositionParams>()
                .provides::<dyn PromptProvider>(),
        ),
        |descriptor, context| async move {
            let texts = texts_of(&context).await?;
            let position = PositionParams::position_of(&descriptor.params, PromptPosition::Start)?;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn PromptProvider>(Arc::new(ToolSetsComponent {
                position,
                prompts: texts,
            }));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use crate::turn::TurnUnderWay;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::operation::OperationDescription;
    use caelumora_domain::tool::testing::make_tool_description;
    use caelumora_domain::work::Work;

    fn tool(name: &str) -> OperationDescription {
        OperationDescription {
            instructions: Some("does something".to_string()),
            ..make_tool_description(name)
        }
    }

    /// What the provider says in a turn begun with `sets`.
    async fn told(sets: Vec<ToolSet>) -> Prompt {
        let mut agent_channel = AgentChannel::default();
        agent_channel.begin_turn(
            ThreadId::default(),
            Work::new(
                Default::default(),
                None,
                Classification::CHANNEL_DEFAULT,
                Default::default(),
            ),
        );
        agent_channel.offer_tools(ThreadId::default(), sets);
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel);
        let provider =
            ToolSetsComponent { position: PromptPosition::Start, prompts: testing::prompts() };
        provider.get_prompt(&turn.situation()).await.unwrap()
    }

    #[tokio::test]
    async fn the_unavailable_tool_sets_are_named_with_what_they_are_for_and_why() {
        let github = ToolSet {
            unavailable: Some("its server\ncannot be reached".to_string()),
            ..ToolSet::new("github-mcp", "The tools of\nthe issue tracker.", Vec::new())
        };
        let prompt = told(vec![
            ToolSet::new("calculator", "Evaluate expressions.", vec![tool("calculate")]),
            github,
        ])
        .await;
        assert!(
            prompt.text.contains(
                "- github-mcp (The tools of the issue tracker.): its server cannot be reached\n"
            ),
            "{}",
            prompt.text
        );
        assert!(!prompt.text.contains("calculator"), "only the unavailable ones: {}", prompt.text);
        assert_eq!(prompt.classification, Some(Classification::PUBLIC));
    }

    #[tokio::test]
    async fn with_every_tool_set_available_it_says_nothing() {
        assert!(told(vec![ToolSet::new(
            "calculator",
            "Evaluate expressions.",
            vec![tool("calculate")]
        )])
        .await
        .text
        .is_empty());
        assert!(told(Vec::new()).await.text.is_empty(), "nor without tools");
    }
}
