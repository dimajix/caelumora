//! What an agent's model is given (issue 47): the facets that build it - a
//! `ContextProvider` assembles it, `PromptProvider`s contribute prompt parts -,
//! what their components share, and the built-in components that provide
//! them alone, one file per component kind. An agent has exactly one
//! `ContextProvider` and any number of `PromptProvider`s (issue 98). A
//! component that offers a prompt part along with another facet - tools,
//! say - stays with the components of its kind of agent.
//!
//! What the parts say is a namespace of the prompt catalogue
//! (`crate::PROMPTS`): a provider gets the catalogue when it is made and
//! renders its text from it.

pub mod channel_briefing;
pub mod channel_language;
pub mod channel_mentions;
pub mod channel_participants;
pub mod current_time;
pub mod store_directories;
pub mod system_prompt;

use crate::situation::Situation;
use async_trait::async_trait;
use caelumora_api::component::{ComponentContext, ComponentKind, LibraryComponents};
use caelumora_api::component::{ComponentImpl, ComponentResult, Params};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::model::ModelProfileProvider;
use caelumora_api::reader::ViewError;
use caelumora_domain::agent::AgentChannelState;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{KnowledgeRef, PromptPart};
use caelumora_domain::prompt_catalogue::{PromptCatalogue, PromptError, PromptTexts};
use caelumora_domain::store::StoreError;
use serde::Deserialize;
use serde_json::Value;
use std::fmt::Debug;

/// Where a prompt part goes in the context (issue 47).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptPosition {
    /// Before everything, as the system prompt. Many models put it first
    /// and cache what follows it, so it should rarely change.
    #[default]
    Start,
    /// Transiently before the newest message of the turn, never stored in
    /// the context - for what changes often, such as notes. Given as a user
    /// message: some models merge every system message into the system
    /// prompt and move it to the front, where it would invalidate the cache.
    BeforeTurnInput,
    /// Into the transcript as the part of its component, where its text
    /// changed, after the turn's input (issue 537): what the model is given
    /// then grows only at its end, so that a prompt cache keeps the turns
    /// before. What no longer holds is taken back from where it stands - the
    /// cache is lost from there, and only then. For what changes rarely.
    Given,
    /// Transiently after everything the model is given in each call (issue
    /// 537), as a user message: read last, it moves on with every call, so
    /// that a cache of the prompt loses nothing but the part itself - one
    /// that keeps what the model wrote after it loses that too. For what
    /// holds for one turn alone, such as the time.
    End,
}

/// What a prompt provider that takes its position alone is configured
/// with: where its part goes, its kind's default if left out.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PositionParams {
    #[serde(default)]
    position: Option<PromptPosition>,
}

impl Params for PositionParams {}

impl PositionParams {
    /// The position `params` configure, `default` - the kind's - if they
    /// name none.
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` if they are not its parameters.
    pub fn position_of(params: &Value, default: PromptPosition) -> ComponentResult<PromptPosition> {
        let Self { position } = Self::read(params)?;
        Ok(position.unwrap_or(default))
    }
}

/// What a [`PromptProvider`] contributes: the text of its part, the
/// knowledge from other places it contains, recorded with the turn's
/// messages (issue 17), and how what the text holds besides that knowledge
/// is classified (issue 168). The turn has seen both: what it writes is
/// classified at least so.
#[derive(Debug, Clone, Default)]
pub struct Prompt {
    pub text: String,
    pub knowledge: Vec<KnowledgeRef>,
    /// `None`: not known, counted as the channel - a part that does not
    /// say what it holds may hold anything the channel may.
    pub classification: Option<Classification>,
}

impl Prompt {
    /// `text`, which holds nothing but `knowledge` - each entry classified
    /// in its reference.
    pub fn of_knowledge(text: String, knowledge: Vec<KnowledgeRef>) -> Self {
        Self { text, knowledge, classification: Some(Classification::PUBLIC) }
    }

    /// `text`, holding no knowledge from elsewhere, classified
    /// `classification`.
    pub fn classified(text: String, classification: Classification) -> Self {
        Self { text, knowledge: Vec::new(), classification: Some(classification) }
    }
}

/// A text that does not say how it is classified: as the channel.
impl From<String> for Prompt {
    fn from(text: String) -> Self {
        Self { text, knowledge: Vec::new(), classification: None }
    }
}

/// Contributes a prompt part: the system prompt, or other text the model is
/// given besides the conversation. `TurnContextProvider` composes the parts
/// of every one of the agent's providers, by position, in the order of its
/// configuration.
#[async_trait]
pub trait PromptProvider: Send + Sync + Debug {
    fn position(&self) -> PromptPosition {
        PromptPosition::Start
    }
    /// The part for `situation` - a turn about to start, or a request to an
    /// external agent about to be sent (issue 204); empty text for none.
    ///
    /// # Errors
    /// `ContextError` if the part cannot be had.
    async fn get_prompt(&self, situation: &Situation<'_>) -> Result<Prompt, ContextError>;

    /// What an agent that keeps what it was told - an external one (issue 204) - is told once
    /// the part it was told holds nothing any more, so that what it was told no longer holds;
    /// `None`: nothing. It says nothing of what it withdraws, so it is public.
    ///
    /// # Errors
    /// `ContextError` if the text cannot be had.
    fn withdrawn(&self) -> Result<Option<String>, ContextError> {
        Ok(None)
    }
}

/// The part of the prompt provider `provider` for `situation`, as its fail
/// policy says: `None` if it failed and fails open. A function of the
/// prompt module rather than a method of `ComponentImpl`, whose methods are
/// the component registry's alone (issue 370), as `apply_stage_processors`
/// is the message stages'.
///
/// # Errors
/// `ContextError::Component`, naming the component, if it failed and
/// fails closed.
pub async fn prompt_for(
    provider: &ComponentImpl<dyn PromptProvider>,
    situation: &Situation<'_>,
) -> Result<Option<Prompt>, ContextError> {
    judged(provider, provider.get_prompt(situation).await)
}

/// The withdrawal of the prompt provider `provider` (`PromptProvider::withdrawn`), as its fail
/// policy says: `None` if it has none, or failed and fails open.
///
/// # Errors
/// `ContextError::Component`, naming the component, if it failed and fails closed.
pub fn withdrawal_for(
    provider: &ComponentImpl<dyn PromptProvider>,
) -> Result<Option<String>, ContextError> {
    judged(provider, provider.withdrawn()).map(Option::flatten)
}

/// `result`, what `provider` answered, as its fail policy says.
fn judged<T>(
    provider: &ComponentImpl<dyn PromptProvider>,
    result: Result<T, ContextError>,
) -> Result<Option<T>, ContextError> {
    provider.apply_fail_policy(result).map_err(|cause| ContextError::Component {
        component: provider.id.clone(),
        cause: Box::new(cause),
    })
}

/// Assembles what the model of an agent is given besides the conversation,
/// once, at the start of its work (issue 214): the prompt parts, where they
/// go, and the knowledge from other places they hold. It only answers; the
/// caller takes in what it answered, both at once - a turn with
/// `TurnUnderWay::set_context`, an external agent's work with
/// `Work::take_in_context` (issue 285). An agent has exactly one
/// (`ComponentRegistry::single`, issue 98): the component of its
/// personality that provides it, or else the configuration's default
/// (`AppConfig::component_defaults`), or else its kind's.
/// Two would each answer for the whole, so a personality with two is
/// refused.
#[async_trait]
pub trait ContextProvider: Send + Sync + Debug {
    /// The prompt parts for `situation`, each where it goes, and the knowledge they hold - read
    /// from `state`, the agent's in its channel, where it decides where a part goes, or whether
    /// one is withdrawn.
    ///
    /// # Errors
    /// `ContextError` if what the model is to be given cannot be had - a
    /// prompt provider that fails closed.
    async fn current_context(
        &self,
        situation: &Situation<'_>,
        state: &AgentChannelState,
    ) -> Result<(Vec<PromptPart>, Vec<KnowledgeRef>), ContextError>;
}

/// `kind`, declaring what a component of it needs to write for the agent's
/// model (issue 57): the prompt catalogue, and the profile that names the
/// variant of its texts (`texts_of`).
pub fn writing_for_the_model(kind: ComponentKind) -> ComponentKind {
    kind.uses::<PromptCatalogue>().needs::<dyn ModelProfileProvider>()
}

/// The texts a component writes for the agent's model with, as it is
/// built (issue 57): the catalogue, in the variant the profile of the
/// model names. A running agent's profile does not change - its components
/// are built once, as its actor starts -, so a component keeps them. Its
/// kind declares what this takes (`writing_for_the_model`).
///
/// # Errors
/// What building the model's component reports; `ComponentError::NoService`
/// if the kind does not declare it uses the catalogue.
pub async fn texts_of(context: &ComponentContext) -> ComponentResult<PromptTexts> {
    let profile = context.one::<dyn ModelProfileProvider>().await?.profile();
    Ok(profile.texts(context.service::<PromptCatalogue>()?))
}

/// Why what an agent's model is to be given cannot be had (issue 336):
/// what a `ContextProvider` or a `PromptProvider` answers. A plugin's
/// provider translates its own errors into it, deciding there what may be
/// shown; `crate::error::user_message` judges each variant.
#[derive(Debug, thiserror::Error)]
pub enum ContextError {
    /// A failure in words that may be shown to users.
    #[error("{0}")]
    Failed(String),
    /// What reading through the views reported, judged as view errors are.
    #[error("{0}")]
    View(#[from] ViewError),
    /// What the store reported, judged as store errors are.
    #[error("{0}")]
    Store(#[from] StoreError),
    /// A text of the prompt catalogue that cannot be had - a fault of the
    /// texts or of the provider, named by its key.
    #[error("{0}")]
    Prompt(#[from] PromptError),
    /// A prompt provider that fails closed failed with `cause`.
    #[error("component '{component}' failed")]
    Component {
        component: String,
        #[source]
        cause: Box<ContextError>,
    },
}

/// Registers with `registry` the `ContextProvider` as a facet of which an
/// agent has exactly one, whose default each kind of agent gives, and the
/// kinds of the prompt parts any agent may be given.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub fn register_all(registry: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
    registry.single::<dyn ContextProvider>(None)?;

    channel_briefing::register(registry)?;
    channel_language::register(registry)?;
    channel_mentions::register(registry)?;
    channel_participants::register(registry)?;
    current_time::register(registry)?;
    store_directories::register(registry)?;
    system_prompt::register(registry)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::AgentBodyLibrary;
    use crate::prompt::channel_briefing::CHANNEL_BRIEFING_KIND;
    use crate::prompt::channel_language::CHANNEL_LANGUAGE_KIND;
    use crate::prompt::channel_mentions::CHANNEL_MENTIONS_KIND;
    use crate::prompt::channel_participants::CHANNEL_PARTICIPANTS_KIND;
    use crate::prompt::current_time::CURRENT_TIME_KIND;
    use crate::testing::{assert_positions, with_gemma};
    use caelumora_kernel::testing::TestKernel;
    use std::sync::Arc;

    /// Every prompt kind every agent may be given that takes nothing but `position` -
    /// `system_prompt` needs its `prompt` - takes it, the kind's own default where it names none,
    /// and refuses a position there is not.
    #[tokio::test]
    async fn a_prompt_kind_takes_its_position_from_its_params() {
        use PromptPosition::{BeforeTurnInput, Start};
        let kernel = TestKernel {
            components: Box::new(with_gemma),
            libraries: vec![Arc::new(AgentBodyLibrary)],
            ..Default::default()
        }
        .build();
        let kinds = [
            (CURRENT_TIME_KIND, BeforeTurnInput),
            (CHANNEL_MENTIONS_KIND, BeforeTurnInput),
            (CHANNEL_PARTICIPANTS_KIND, Start),
            (CHANNEL_LANGUAGE_KIND, Start),
            (CHANNEL_BRIEFING_KIND, Start),
        ];
        assert_positions(&kernel, &kinds).await;
    }
}
