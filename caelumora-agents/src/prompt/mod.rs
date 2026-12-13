//! What an agent's model is given (issue 47): the facets that build it - a
//! `ContextProvider` assembles it, `PromptProvider`s contribute prompt parts -,
//! what their components share, and the built-in components that provide
//! them alone, one file per component kind. An agent has exactly one
//! `ContextProvider` and any number of `PromptProvider`s (issue 98). A
//! component that offers a prompt part along with another facet - tools,
//! say - stays in `components`.
//!
//! What the parts say is the agents' namespace of the prompt catalogue
//! (`PROMPTS`, issue 57): a provider gets the catalogue when it is made and
//! renders its text from it.

pub mod channel_briefing;
pub mod channel_language;
pub mod channel_mentions;
pub mod channel_participants;
pub mod current_time;
pub mod external_context;
pub mod request_reason;
pub mod store_directories;
pub mod system_prompt;
pub mod tool_sets;
pub mod turn_context;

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

/// The namespace of the agents' texts in the prompt catalogue.
pub const NAMESPACE: &str = "agents";

/// The agents' texts (issue 57), added to the catalogue under `NAMESPACE`
/// by `AgentsLibrary`.
pub const PROMPTS: &str = include_str!("../prompts.yaml");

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
pub(crate) async fn prompt_for(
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
pub(crate) fn withdrawal_for(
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
/// personality that provides it, or the default - `turn_context`,
/// unless the configuration names another (`AppConfig::component_defaults`).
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

/// Registers the component kinds of this directory with `registry`, and the
/// `ContextProvider` as a facet of which an agent has exactly one, with its
/// default kind (issue 99).
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub fn register_all(registry: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
    registry.single::<dyn ContextProvider>(Some(turn_context::TURN_CONTEXT_KIND))?;

    channel_briefing::register(registry)?;
    channel_language::register(registry)?;
    channel_mentions::register(registry)?;
    channel_participants::register(registry)?;
    current_time::register(registry)?;
    external_context::register(registry)?;
    request_reason::register(registry)?;
    store_directories::register(registry)?;
    system_prompt::register(registry)?;
    tool_sets::register(registry)?;
    turn_context::register(registry)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::planning::PLANNING_KIND;
    use crate::library::AgentsLibrary;
    use crate::prompt::channel_briefing::CHANNEL_BRIEFING_KIND;
    use crate::prompt::channel_language::CHANNEL_LANGUAGE_KIND;
    use crate::prompt::channel_mentions::CHANNEL_MENTIONS_KIND;
    use crate::prompt::channel_participants::CHANNEL_PARTICIPANTS_KIND;
    use crate::prompt::current_time::CURRENT_TIME_KIND;
    use crate::prompt::request_reason::REQUEST_REASON_KIND;
    use crate::prompt::tool_sets::TOOL_SETS_KIND;
    use crate::testing::agent_runtime;
    use crate::tool::calculator::CALCULATOR_KIND;
    use crate::tool::{unrun_results, ToolProvider};
    use caelumora_api::component::{ComponentError, ComponentFacets};
    use caelumora_api::model::{LanguageModelClient, ModelResult};
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::approval::{ApprovalDecision, ApprovalStatus};
    use caelumora_domain::channel::testing::bare_channel;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::context::ModelProfile;
    use caelumora_domain::course::ToolStep;
    use caelumora_domain::message::{Message, MessageEvent, MessageId};
    use caelumora_domain::operation::OperationDescription;
    use caelumora_domain::prompt_catalogue::PromptVariant;
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::tool::testing::make_waiting_call;
    use caelumora_domain::type_map::TypeKey;
    use caelumora_domain::user::UserId;
    use caelumora_domain::work::Work;
    use caelumora_kernel::component::BuildContext;
    use caelumora_kernel::component::ComponentRegistry;
    use caelumora_kernel::kernel::Kernel;
    use caelumora_kernel::session::testing::detached_participant_in;
    use caelumora_kernel::testing::TestKernel;
    use caelumora_security::SecurityContext;
    use caelumora_store::Persistence;
    use chrono::Utc;
    use futures::stream;
    use futures::stream::BoxStream;
    use futures::StreamExt;
    use serde_json::Value;
    use std::fs;
    use std::sync::Arc;

    /// A model whose profile names the variant `gemma4`, never asked.
    #[derive(Debug)]
    struct Gemma;

    #[async_trait]
    impl LanguageModelClient for Gemma {
        async fn chat_completion(
            &self,
            _: ActorId,
            _: &[Message],
            _: &[OperationDescription],
        ) -> BoxStream<'static, ModelResult<MessageEvent>> {
            stream::empty().boxed()
        }
    }

    impl ModelProfileProvider for Gemma {
        fn profile(&self) -> ModelProfile {
            ModelProfile {
                prompt_texts: Some(PromptVariant::new("gemma4").unwrap()),
                ..ModelProfile::default()
            }
        }
    }

    /// Issue 537: every prompt kind of the agents that takes nothing but `position` - the agents'
    /// `system_prompt` needs its `prompt` - takes it, the kind's own default where it names none,
    /// and refuses a position there is not.
    #[tokio::test]
    async fn a_prompt_kind_takes_its_position_from_its_params() {
        use PromptPosition::{BeforeTurnInput, End, Start};
        let kernel = kernel_with_gemma(AppConfig::default());
        let context = BuildContext::new(SecurityContext::system(), kernel.services().clone());
        let positioned = |kind: &str, params: Value| ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("model", "gemma"),
                ComponentDescriptor { params, ..ComponentDescriptor::new("part", kind) },
            ],
        };
        let position = async |kind: &str, params: Value| {
            let built = kernel
                .component_builder()
                .build(&positioned(kind, params), &[TypeKey::of::<dyn PromptProvider>()], &context)
                .await?;
            Ok::<_, ComponentError>(built.get_all::<dyn PromptProvider>()?.remove(0).position())
        };
        let kinds = [
            (CURRENT_TIME_KIND, BeforeTurnInput),
            (REQUEST_REASON_KIND, BeforeTurnInput),
            (CHANNEL_MENTIONS_KIND, BeforeTurnInput),
            (CHANNEL_PARTICIPANTS_KIND, Start),
            (CHANNEL_LANGUAGE_KIND, Start),
            (CHANNEL_BRIEFING_KIND, Start),
            (TOOL_SETS_KIND, Start),
            (PLANNING_KIND, Start),
        ];
        for (kind, default) in kinds {
            assert_eq!(position(kind, Value::Null).await.unwrap(), default, "{kind}: its default");
            let end = serde_json::json!({ "position": "end" });
            assert_eq!(position(kind, end).await.unwrap(), End, "{kind}: as configured");
            let middle = serde_json::json!({ "position": "middle" });
            assert!(position(kind, middle).await.is_err(), "{kind}: no position");
        }
    }

    /// A kernel with the agents' library and a model of the kind `gemma` (`Gemma`), configured by
    /// `config`.
    fn kernel_with_gemma(config: AppConfig) -> Arc<Kernel> {
        let components = |registry: &mut ComponentRegistry| -> Result<(), RegisteredTwice> {
            registry.register(
                ComponentKind::new("gemma")
                    .provides::<dyn LanguageModelClient>()
                    .provides::<dyn ModelProfileProvider>(),
                |_, _| {
                    let model = Arc::new(Gemma);
                    let mut facets = ComponentFacets::empty();
                    facets.insert::<dyn LanguageModelClient>(Arc::<Gemma>::clone(&model));
                    facets.insert::<dyn ModelProfileProvider>(model);
                    Ok(facets)
                },
            )?;
            Ok(())
        };
        TestKernel {
            store: Persistence::in_memory(),
            config,
            components: Box::new(components),
            libraries: vec![&AgentsLibrary],
            ..Default::default()
        }
        .build()
    }

    /// Issue 57: what writes for a model takes its texts in the variant the
    /// model's profile names - a prompt part and a tool as they are built,
    /// what the work words itself by the profile of the work -, and falls
    /// back to the default for what the variant leaves out.
    #[tokio::test]
    async fn the_texts_are_given_in_the_variant_of_the_model() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("agents.yaml"), "current_time: |\n  [Now]\n  {{ time }}\ntools:\n  calculator:\n    calculate: Computes.\nresults:\n  denied: Declined.\n").unwrap();
        let config = AppConfig {
            prompts: [("gemma4".to_string(), dir.path().to_path_buf())].into(),
            ..AppConfig::default()
        };
        let kernel = kernel_with_gemma(config);

        let components = ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("model", "gemma"),
                ComponentDescriptor::new("time", CURRENT_TIME_KIND),
                ComponentDescriptor::new("calculator", CALCULATOR_KIND),
            ],
        };
        let context = BuildContext::new(SecurityContext::system(), kernel.services().clone());
        let built = kernel
            .component_builder()
            .build(
                &components,
                &[TypeKey::of::<dyn PromptProvider>(), TypeKey::of::<dyn ToolProvider>()],
                &context,
            )
            .await
            .unwrap();
        let calculator = built.get_all::<dyn ToolProvider>().unwrap().remove(0);
        assert_eq!(
            calculator.tools()[0].description().told_a_model(),
            "Computes.",
            "the tool, in its model's variant"
        );
        assert_eq!(
            calculator.description(),
            "Evaluate mathematical expressions.",
            "what the variant leaves out, as the default"
        );

        let session = bare_session(SessionId::new());
        let channel = bare_channel(session.id);
        let actor_runtime = agent_runtime(detached_participant_in(
            Arc::clone(&kernel),
            session,
            channel,
            ActorId::Agent(AgentId::new()),
        ));
        let work = Work::default().given_as(Gemma.profile());
        let thread = ThreadId::line(actor_runtime.channel_id());
        let work_runtime = actor_runtime.work(&work);
        let situation = Situation::new(&work, &*work_runtime, thread, &[], &*actor_runtime);
        let time = built.get_all::<dyn PromptProvider>().unwrap().remove(0);
        assert!(
            time.get_prompt(&situation).await.unwrap().text.starts_with("[Now]\n"),
            "the prompt part, too"
        );
        let denied = |situation: &Situation<'_>| {
            let key = format!("{NAMESPACE}.results.denied");
            situation.texts().render(&key, ()).expect("a text of the agents")
        };
        assert!(
            denied(&situation).contains("Declined."),
            "and what the work words itself, by its profile"
        );
        let elsewhere = Work::default();
        let elsewhere_runtime = actor_runtime.work(&elsewhere);
        assert!(
            denied(&Situation::new(&elsewhere, &*elsewhere_runtime, thread, &[], &*actor_runtime))
                .contains("The user declined"),
            "work of another profile, as it"
        );

        // A call of its turn that does not run is answered so as well (`unrun_results`).
        let refused = |work: &Work| {
            let mut step = ToolStep::new(MessageId::new(), vec![make_waiting_call("asks")]);
            let approval = step.calls()[0].approval_id().expect("it waits");
            let unrun = unrun_results(actor_runtime.prompts(), work);
            let by = ActorId::User(UserId::new());
            let denied_by =
                ApprovalDecision { by, name: "alice".to_string(), by_rule: None, at: Utc::now() };
            step.decide(approval, ApprovalStatus::Denied, vec![denied_by], &unrun).expect("waited");
            step.calls()[0].result().map(|result| result.content.clone()).expect("answered")
        };
        assert!(refused(&work).contains("Declined."), "a call's result, by its turn's profile");
        assert!(refused(&elsewhere).contains("The user declined"), "and by another's");
    }
}
