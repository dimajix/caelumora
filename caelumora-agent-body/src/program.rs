//! What the program running the agents tells them of itself, as a plugin of the agent side
//! (`ProgramPlugin`): the kind `program_log`, which tells an agent where the program writes its log
//! and what the log's lines about its session and its channel carry.
//!
//! Where the log lies is the program's to know, by its configuration's `logging.file` or its own
//! default, so the program builds the plugin with it when it lists it; a program that writes no
//! log to a file lists none. The log holds every session, user and channel of the program, so the
//! part comes only where a personality wires the kind, and says so. It never changes: in the system
//! prompt by default (parameter `position`). It names the ids of the session and the channel, and
//! is classified as the channel.

use crate::prompt::{
    texts_of, writing_for_the_model, ContextError, PositionParams, Prompt, PromptPosition,
    PromptProvider,
};
use crate::situation::Situation;
use async_trait::async_trait;
use caelumora_api::component::{
    ComponentFacets, ComponentFactories, ComponentKind, ComponentRegistration,
};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::{context, NamespaceTexts, PromptTexts};
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::path::PathBuf;
use std::sync::Arc;

pub const PROGRAM_LOG_KIND: &str = "program_log";

/// The name of the plugin, and the namespace of its texts in the prompt catalogue.
const NAMESPACE: &str = "program";

/// Its texts, added to the catalogue under `NAMESPACE`.
const PROMPTS: &str = include_str!("program_prompts.yaml");

/// The text of `program_log` in the prompt catalogue.
const LOG_TEXT: &str = "program.program_log";

/// What the program running the agents tells them of itself, as a plugin of the agent side: the
/// kind `program_log`.
#[derive(Debug)]
pub struct ProgramPlugin {
    log: PathBuf,
}

impl ProgramPlugin {
    /// The plugin of a program that writes its log to the file `log`.
    pub fn new(log: PathBuf) -> Self {
        Self { log }
    }
}

impl Plugin for ProgramPlugin {
    fn name(&self) -> &'static str {
        NAMESPACE
    }

    /// Registers the service `program`, which brings the kind `program_log` and its texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let kinds: Arc<dyn ComponentFactories> = Arc::new(Self { log: self.log.clone() });
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers(kinds, Reach::AGENT_SIDE)
                .offers(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for ProgramPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        let log = self.log.clone();
        kinds.register_async(
            writing_for_the_model(
                ComponentKind::new(PROGRAM_LOG_KIND)
                    .params::<PositionParams>()
                    .provides::<dyn PromptProvider>(),
            ),
            move |descriptor, context| {
                let log = log.clone();
                async move {
                    let prompts = texts_of(&context).await?;
                    let position =
                        PositionParams::position_of(&descriptor.params, PromptPosition::Start)?;
                    let provider = ProgramLogComponent { log, position, prompts };
                    let mut facets = ComponentFacets::empty();
                    facets.insert::<dyn PromptProvider>(Arc::new(provider));
                    Ok(facets)
                }
            },
        )
    }
}

/// The part telling where the program writes its log, at `position`.
#[derive(Debug)]
struct ProgramLogComponent {
    log: PathBuf,
    position: PromptPosition,
    prompts: PromptTexts,
}

#[async_trait]
impl PromptProvider for ProgramLogComponent {
    fn position(&self) -> PromptPosition {
        self.position
    }

    async fn get_prompt(&self, situation: &Situation<'_>) -> Result<Prompt, ContextError> {
        let text = self.prompts.render(
            LOG_TEXT,
            context! {
                log => self.log.display().to_string(),
                session_id => situation.session_id().to_string(),
                channel_id => situation.channel_id().to_string(),
            },
        )?;
        // It names the channel's id: classified as the channel.
        Ok(text.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_channel::AgentChannel;
    use crate::plugin::AgentBodyPlugin;
    use crate::testing::TurnWork;
    use caelumora_domain::actor::{ActorId, EventContext};
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::component::testing::make_components;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::type_map::TypeKey;
    use caelumora_domain::work::Work;
    use caelumora_kernel::kernel::Acting;
    use caelumora_kernel::testing::TestKernel;
    use caelumora_security::SecurityContext;

    /// The part a personality wires of the kernel with the plugin names the file the plugin was
    /// built with, says that it holds more than the agent's session, and gives the ids of the
    /// session and the channel to look for, classified as the channel.
    #[tokio::test]
    async fn the_log_the_program_writes_to_is_named_with_the_ids_to_look_for() {
        let program = ProgramPlugin::new(PathBuf::from("/var/log/caelumora/tui.log"));
        let kernel = TestKernel {
            agent_side: vec![Arc::new(AgentBodyPlugin), Arc::new(program)],
            ..Default::default()
        }
        .build();
        let wired = make_components(&[("log", PROGRAM_LOG_KIND)]);
        let context =
            Acting::given(SecurityContext::default()).build_context(kernel.services().clone());
        let container = kernel
            .component_builder()
            .build(&wired, &[TypeKey::of::<dyn PromptProvider>()], &context)
            .await
            .unwrap();
        let [part] = container.get_all::<dyn PromptProvider>().unwrap().try_into().unwrap();

        let (session, channel) = (SessionId::new(), ChannelId::new());
        let mut agent_channel = AgentChannel::default();
        agent_channel.begin_turn(
            ThreadId::default(),
            Work::new(
                EventContext::new(session, channel, ActorId::None, String::new()),
                None,
                Default::default(),
                Default::default(),
            ),
        );
        let turn = TurnWork::under_way(AgentId::new(), &agent_channel);
        let prompt = part.get_prompt(&turn.situation()).await.unwrap();
        assert!(
            prompt.text.contains("/var/log/caelumora/tui.log")
                && prompt.text.contains("every session, user and channel")
                && prompt.text.contains(&session.to_string())
                && prompt.text.contains(&channel.to_string()),
            "the log, what it holds and the ids: {}",
            prompt.text
        );
        assert_eq!(prompt.classification, None, "as the channel");
        assert_eq!(part.position(), PromptPosition::Start, "in the system prompt by default");
    }
}
