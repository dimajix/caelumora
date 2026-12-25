//! The component kind `session_operations` (issue 645): the operations of the session an agent
//! takes part in - the session's commands, carried out by the kernel - offered to its model as
//! tools, those its personality names and no other. The kernel is asked which of them the agent may
//! see and invoke (`SessionOperationsReader`), as a remote side is asked for its tools
//! (`DiscoveredTools`), and carries out each call (`SessionOperationsWriter`) in the agent's
//! context, reading from its place.

use crate::tool::{
    DiscoveredTools, Invocation, Tool, ToolError, ToolOutput, ToolProvider, ToolResult, ToolSource,
    Undiscovered,
};
use crate::turn::Turn;
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agent_body::prompt::{texts_of, writing_for_the_model};
use caelumora_agent_body::situation::Situation;
use caelumora_api::cache::ExpiringCache;
use caelumora_api::command::CommandError;
use caelumora_api::component::{
    ComponentFacets, ComponentKind, ComponentRegistration, FactoryError, FactoryResult, Params,
};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::operation::{tool_text, Operation};
use caelumora_api::session_operations::{
    InvokedIn, SessionOperationsReader, SessionOperationsWriter, TurnCall,
};
use caelumora_domain::operation::{Invokers, OperationDescription};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// The kind of the component, and the path of its texts in the catalogue.
pub const SESSION_OPERATIONS_KIND: &str = "session_operations";

/// How long what the kernel answered of the session's operations is kept before it is asked again:
/// what the agent may see changes rarely, and a call is checked anyway as it is carried out.
const REFRESH: Duration = Duration::from_secs(60);

/// What the component is configured with.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionOperationsParams {
    /// The operations of the session its agents' models are offered, by the names a model calls
    /// them by (`channel_create`), one at least: none is offered unless named.
    operations: Vec<String>,
}

impl Params for SessionOperationsParams {
    /// # Errors
    /// `InvalidParams` if it names no operation, or one by an empty name.
    fn check(&self) -> FactoryResult<()> {
        if self.operations.is_empty() || self.operations.iter().any(|name| name.trim().is_empty()) {
            let wanted = "operations: the name of an operation of the session, at least one";
            return Err(FactoryError::InvalidParams(wanted.to_string()));
        }
        Ok(())
    }
}

/// The operations of the session a personality chose, as the source of its component's tools: those
/// of `named` the kernel answers the agent may see and invoke in its channel.
#[derive(Debug)]
struct ChosenOperations {
    /// The names a model calls the operations it is offered by, as configured.
    named: Vec<String>,
    discovered: ExpiringCache<Vec<OperationDescription>>,
}

#[async_trait]
impl ToolSource for ChosenOperations {
    type Discovery = Vec<OperationDescription>;

    /// The operations of `named` the kernel answers the agent may see and invoke where it works -
    /// in its context, from its place -; none where the work reaches no session's operations.
    async fn discover(&self, situation: &Situation<'_>) -> Result<Self::Discovery, Undiscovered> {
        let reader = situation.reader::<dyn SessionOperationsReader>().await.ok_or_else(|| {
            Undiscovered {
                reason: "the session's operations cannot be reached here".to_string(),
                cause: "no reader of the session's operations is bound to the work".to_string(),
            }
        })?;
        let operations = reader.operations().await.into_iter();
        Ok(operations
            .filter(|operation| self.named.iter().any(|name| operation.is_tool_named(name)))
            .collect())
    }

    fn discovered(&self) -> &ExpiringCache<Self::Discovery> {
        &self.discovered
    }

    fn described(_discovery: &Self::Discovery) -> Option<&str> {
        None
    }

    fn tools(self: &Arc<Self>, discovery: &Self::Discovery) -> Vec<Arc<dyn Tool>> {
        discovery
            .iter()
            .map(|operation| {
                let description =
                    OperationDescription { invokers: Invokers::Model, ..operation.clone() };
                Arc::new(SessionOperationTool { description }) as Arc<dyn Tool>
            })
            .collect()
    }
}

/// An operation of the session as a tool: its model's alone (`Invokers::Model`) - a person gives
/// the session's operation itself -, carried out by the kernel in the thread of the turn.
#[derive(Debug)]
struct SessionOperationTool {
    description: OperationDescription,
}

impl Operation for SessionOperationTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for SessionOperationTool {
    /// Has the kernel carry the operation out with the call's arguments in the thread of the turn,
    /// as the call the turn made - the message that carries it and the turn (`TurnCall`) -; fails
    /// outside a step of calls, where no message carries it. The result is what it told,
    /// classified as the channel by the executor.
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let writer = turn.writer::<dyn SessionOperationsWriter>().await.ok_or_else(|| {
            ToolError::ExecutionFailed(
                "the session's operations cannot be invoked here".to_string(),
            )
        })?;
        let message = turn
            .calling_message()
            .ok_or_else(|| ToolError::ExecutionFailed("no message carries the call".to_string()))?;
        let call = TurnCall { message, turn: turn.turn_id() };
        let invoked = InvokedIn { thread: turn.situation().thread_id(), turn_call: Some(call) };
        let told = writer.invoke(&self.description.name, invocation.arguments, invoked).await;
        // Named as the model called it, not as the kernel names the operation.
        let told = told.map_err(|error| match error {
            CommandError::Unknown(_) => ToolError::UnknownTool(self.description.tool_name()),
            other => other.into(),
        })?;
        Ok(Value::String(told.text).into())
    }
}

/// Registers the component kind `session_operations`, which offers the operations of the session
/// its configuration names as tools, and writes for the agent's model.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub(super) fn register(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    kinds.register_async(
        writing_for_the_model(
            ComponentKind::new(SESSION_OPERATIONS_KIND)
                .params::<SessionOperationsParams>()
                .provides::<dyn ToolProvider>()
                .reads::<dyn SessionOperationsReader>()
                .writes::<dyn SessionOperationsWriter>(),
        ),
        |descriptor, context| async move {
            let texts = texts_of(&context).await?;
            let SessionOperationsParams { operations } =
                SessionOperationsParams::read(&descriptor.params)?;
            let source = Arc::new(ChosenOperations {
                named: operations,
                discovered: ExpiringCache::new(REFRESH),
            });
            let unnamed = tool_text(&texts, NAMESPACE, SESSION_OPERATIONS_KIND, "description", ())?;
            let tools = DiscoveredTools::new(descriptor.id.clone(), source, None, unnamed, None);
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ToolProvider>(Arc::new(tools));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The operations offered are named, one at least, none by an empty name (issue 645): none is
    /// offered unless chosen.
    #[test]
    fn the_operations_offered_are_named_one_at_least() {
        let read = |params| SessionOperationsParams::read(&params);
        assert!(read(json!({ "operations": ["channel_create"] })).is_ok());
        for refused in [
            json!({ "operations": [] }),
            json!({ "operations": ["channel_list", " "] }),
            json!({}),
            json!({ "operations": ["channel_list"], "all": true }),
        ] {
            assert!(read(refused.clone()).is_err(), "{refused}");
        }
    }
}
