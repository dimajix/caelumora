//! The built-in `/agent create` command (issues 555, 560).

use crate::agent::{AgentManager, AgentSpec};
use crate::command::{command_error, ChannelCommand, CommandContext};
use anyhow::Error;
use async_trait::async_trait;
use caelumora_api::command::{arguments, CommandError, CommandResult};
use caelumora_api::operation::Operation;
use caelumora_api::reader::ViewError;
use caelumora_domain::command::{CommandDescription, CommandOutput};
use caelumora_domain::operation::{Parameter, ParameterKind, Parameters};
use caelumora_domain::scope::Scope;
use caelumora_domain::value::name::Name;
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

const CREATE_COMMAND_NAME: &str = "agent create";

/// `/agent create <personality> [as <name>]`: makes an agent of the personality named.
#[derive(Debug)]
pub(super) struct CreateCommand {
    description: CommandDescription,
    agents: Arc<AgentManager>,
}

impl CreateCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new(agents: Arc<AgentManager>) -> Self {
        let description = CommandDescription {
            name: OperationName::fixed(CREATE_COMMAND_NAME),
            aliases: Vec::new(),
            description:
                "Makes an agent of the personality named, in this session, named after it unless named."
                    .to_string(),
            parameters: Parameters::new([
                Parameter::required("personality").of_kind(ParameterKind::Personality),
                Parameter::optional("name").introduced_by("as"),
            ]),
            owners_only: false,
        };
        Self { description, agents }
    }
}

impl Operation for CreateCommand {
    fn description(&self) -> &CommandDescription {
        &self.description
    }
}

#[async_trait]
impl ChannelCommand for CreateCommand {
    /// Runs `/agent create` with `args`, making the agent with `agents`: of the personality named,
    /// as the issuer finds it from the channel (`Views::personality_named`), in the session's
    /// scope - or in the channel's, for a personality of the channel's scope, which makes agents
    /// only there (`Scope::admits`) -, named after the personality unless `as` names it; the last
    /// `as` separates the two, so that a personality's name may hold one (`AgentManager::create`).
    /// It does not bring the agent in: `/participant add` does. Only the issuer is answered:
    /// nothing changed in the channel.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            personality: &'a str,
            #[serde(borrow)]
            name: Option<&'a str>,
        }
        let Arguments { personality, name } = arguments(self.description(), args)?;
        let agents = self.agents.as_ref();
        let invalid = |reason: String| CommandError::InvalidArguments {
            command: CREATE_COMMAND_NAME.to_string(),
            reason,
        };
        let name = name.unwrap_or(personality);
        let unusable = |what: &str| invalid(format!("'{what}' is no name"));
        let personality = Name::new(personality).map_err(|_| unusable(personality))?;
        let name = Name::new(name).map_err(|_| unusable(name))?;
        let failed = |e: Error| command_error(CREATE_COMMAND_NAME, &e);
        let views = context.views(CREATE_COMMAND_NAME)?;
        let session_id = context.channel.session_id();
        let place = Scope::ChannelScope { session_id, channel_id: context.channel.id() };
        let personality = match views.personality_named(&personality, &place).await {
            Ok(personality) => personality,
            Err(e @ ViewError::NoPersonalityNamed(_)) => return Err(invalid(e.to_string())),
            Err(e) => return Err(failed(e.into())),
        };
        let scope = match &personality.name.scope {
            in_channel @ Scope::ChannelScope { .. } => in_channel.clone(),
            _ => Scope::SessionScope { session_id },
        };
        let spec = AgentSpec::new(name.as_str(), scope, personality.id);
        let agent = agents
            .create(&context.issuer.security_context(), spec)
            .await
            .map_err(|e| failed(e.into()))?;
        Ok(CommandOutput::private(format!(
            "Made the agent {} of {}; /participant add brings it into a channel.",
            agent.name.name, personality.name.name
        )))
    }
}
