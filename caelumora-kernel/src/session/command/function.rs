//! Functions as commands (issue 645): the bridge by which a person gives an operation that needs no
//! host (`Function`) as a command of the channel - the command providers of components built for
//! a session's commands, its function components among them (`command_providers`), the commands
//! of a component that gives functions (`FunctionCommands`), each a function as a command
//! (`FunctionCommand`), its result told to the issuer alone.

use crate::session::command::{ChannelCommand, CommandContext, CommandProvider};
use async_trait::async_trait;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::component::{ComponentContainer, ComponentImpl, ComponentResult};
use caelumora_api::function::{Function, FunctionError, FunctionProvider};
use caelumora_api::operation::Operation;
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::OperationDescription;
use serde_json::Value;
use std::sync::Arc;

/// The providers of the commands of `components`: those that give commands, and those that give
/// functions, as commands (`FunctionCommands`) - in the order of the configuration, each with its
/// component's id and fail policy.
///
/// # Errors
/// `ComponentError::Undeclared` if the components were not built for both facets.
pub(crate) fn command_providers(
    components: &ComponentContainer,
) -> ComponentResult<Vec<ComponentImpl<dyn CommandProvider>>> {
    components.get_all_or::<dyn CommandProvider, dyn FunctionProvider>(|functions| {
        Arc::new(FunctionCommands(functions))
    })
}

/// The functions of a component as commands of the channel (issue 645): every one of them, as an
/// operation of the session - which of them a person may give, the session's operations decide as
/// they decide it of every command (`Invokers`, `SessionOperations`).
#[derive(Debug)]
struct FunctionCommands(Arc<dyn FunctionProvider>);

impl CommandProvider for FunctionCommands {
    fn commands(&self) -> Vec<Arc<dyn ChannelCommand>> {
        let functions = self.0.functions().into_iter();
        functions
            .map(|function| Arc::new(FunctionCommand(function)) as Arc<dyn ChannelCommand>)
            .collect()
    }
}

/// A function as a command: called with the arguments the line gives it, its result told to the
/// issuer alone (`Function::tell`).
#[derive(Debug)]
struct FunctionCommand(Arc<dyn Function>);

impl Operation for FunctionCommand {
    fn description(&self) -> &OperationDescription {
        self.0.description()
    }
}

#[async_trait]
impl ChannelCommand for FunctionCommand {
    async fn execute(
        &self,
        args: &Value,
        _context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        let command = || self.description().name.to_string();
        let value = self.0.call(args).await.map_err(|error| match error {
            FunctionError::InvalidArguments(reason) => {
                CommandError::InvalidArguments { command: command(), reason }
            }
            FunctionError::Failed(reason) => CommandError::Failed { command: command(), reason },
        })?;
        Ok(CommandOutput::private(self.0.tell(&value)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::ComponentFactories;
    use crate::kernel::Acting;
    use crate::session::channel::testing::as_command_error;
    use crate::session::command::CommandExecutor;
    use crate::testing::{permissions, TestKernel, World};
    use anyhow::Result;
    use caelumora_api::component::{ComponentFacets, ComponentKind, ComponentRegistration};
    use caelumora_api::error::RegisteredTwice;
    use caelumora_api::function::{FixedFunctions, FunctionResult};
    use caelumora_api::operation;
    use caelumora_domain::command::{CommandVisibility, HELP_KIND};
    use caelumora_domain::component::testing::make_components;
    use caelumora_domain::component::ComponentDescriptor;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::operation::{Invokers, Parameter, Parameters, ValueSchema};
    use caelumora_domain::value::operation_name::OperationName;
    use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
    use caelumora_security::SecurityContext;
    use serde::Deserialize;
    use std::sync::Arc;

    /// A function that doubles a number, and refuses one below zero.
    #[derive(Debug)]
    struct Double(OperationDescription);

    impl Operation for Double {
        fn description(&self) -> &OperationDescription {
            &self.0
        }
    }

    #[async_trait]
    impl Function for Double {
        async fn call(&self, arguments: &Value) -> FunctionResult<Value> {
            #[derive(Deserialize)]
            struct Number {
                number: f64,
            }
            let Number { number } = operation::arguments(self.description(), arguments)?;
            match number < 0.0 {
                true => Err(FunctionError::Failed("below zero".to_string())),
                false => Ok(Value::from(number * 2.0)),
            }
        }
    }

    /// A plugin of the agent side that brings the functions `double`, and `secret`, its model's
    /// alone.
    #[derive(Debug)]
    struct Doubling;

    impl Plugin for Doubling {
        fn name(&self) -> &'static str {
            "doubling"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let kinds: Arc<dyn ComponentFactories> = Arc::new(Doubling);
            builder.service(ServiceDecl::given(self.name()).offers(kinds, Reach::AGENT_SIDE))
        }
    }

    impl ComponentFactories for Doubling {
        fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
            let kind = ComponentKind::new("doubling").provides::<dyn FunctionProvider>();
            kinds.register(kind, |_, _| {
                // Optional to the line, so that the function itself refuses a call without one.
                let number = Parameter::optional("number").taking(ValueSchema::number());
                let double = OperationDescription {
                    parameters: Parameters::new([number]),
                    ..OperationDescription::new(OperationName::of_tool_name("double"))
                };
                let secret = OperationDescription {
                    invokers: Invokers::Model,
                    ..OperationDescription::new(OperationName::of_tool_name("secret"))
                };
                let functions = FixedFunctions::new(
                    "Doubles.".to_string(),
                    vec![Arc::new(Double(double)), Arc::new(Double(secret))],
                );
                let mut facets = ComponentFacets::empty();
                facets.insert::<dyn FunctionProvider>(Arc::new(functions));
                Ok(facets)
            })
        }
    }

    /// A function of a plugin of the agent side configured among the commands is given by a person
    /// as a command, seen and run as every command is (`ShowCommand`, `ExecuteCommand`), its result
    /// told to them alone, its failure as the command's; one its model's alone is none.
    #[tokio::test]
    async fn a_function_among_the_commands_is_given_by_a_person_as_one() {
        let with_doubling = |config: &mut AppConfig| {
            config.commands.component_nodes.push(ComponentDescriptor::new("doubling", "doubling"));
        };
        let world =
            World::configured(Vec::new(), vec![Arc::new(Doubling)], |_| Ok(()), with_doubling)
                .await;
        let session = world.shared_session(&[], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let alice = main.user_actor(world.alice).unwrap();

        let (doubled, asked) = world.asked(alice.execute_command(None, "double 21")).await;
        let doubled = doubled.expect("hers to give");
        assert_eq!(doubled.output.as_deref(), Some("42.0"));
        assert_eq!(doubled.visibility, CommandVisibility::Private, "told her alone");
        assert_eq!(
            asked.permissions(),
            permissions(&["alice: ShowCommand(alice's) yes", "alice: ExecuteCommand(alice's) yes"])
        );

        let refused = alice.execute_command(None, "double -1").await.expect_err("below zero");
        let failed = |error: &CommandError| {
            matches!(error, CommandError::Failed { command, reason }
                if command == "double" && reason == "below zero")
        };
        assert!(failed(as_command_error(&refused)), "{refused:?}");
        let refused = alice.execute_command(None, "double").await.expect_err("no number");
        let invalid = |error: &CommandError| {
            matches!(error, CommandError::InvalidArguments { command, reason }
                if command == "double" && reason.contains("number"))
        };
        assert!(invalid(as_command_error(&refused)), "the function's own refusal: {refused:?}");
        let commands = alice.visible_commands().await;
        assert!(!commands.iter().any(|c| c.name.as_str() == "secret"), "no person's command");
        let unknown = alice.execute_command(None, "secret").await.expect_err("its model's alone");
        assert!(matches!(as_command_error(&unknown), CommandError::Unknown(_)), "{unknown:?}");
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    /// Issue 645: the providers of a session's commands stand in the order of the configuration,
    /// whichever facet each provides - a component that gives functions before one that gives
    /// commands owns a name first and is listed first.
    #[tokio::test]
    async fn functions_and_commands_stand_as_they_are_configured() {
        let kernel =
            TestKernel { agent_side: vec![Arc::new(Doubling)], ..Default::default() }.build();
        let context =
            Acting::given(SecurityContext::system()).build_context(kernel.services().clone());
        let config = make_components(&[("doubling", "doubling"), ("help", HELP_KIND)]);
        let built = kernel
            .component_builder()
            .build(&config, CommandExecutor::COMPONENT_FACETS, &context)
            .await
            .unwrap();
        let ids: Vec<String> =
            command_providers(&built).unwrap().into_iter().map(|provider| provider.id).collect();
        assert_eq!(ids, ["doubling", "help"]);
    }

    /// Issue 645: a function its model's alone is among the session's commands as a command
    /// hidden from every person is - it takes its name: another command of that name keeps the
    /// session's commands from being built.
    #[tokio::test]
    async fn a_function_a_person_may_not_give_takes_its_name_among_the_commands() {
        let kernel =
            TestKernel { agent_side: vec![Arc::new(Doubling)], ..Default::default() }.build();
        let context =
            Acting::given(SecurityContext::system()).build_context(kernel.services().clone());
        let config = make_components(&[("doubling", "doubling")]);
        let built = kernel
            .component_builder()
            .build(&config, CommandExecutor::COMPONENT_FACETS, &context)
            .await
            .unwrap();
        let mut providers = command_providers(&built).unwrap();
        let persons = OperationDescription::new(OperationName::of_tool_name("secret"));
        let functions = FixedFunctions::new("Tells.".to_string(), vec![Arc::new(Double(persons))]);
        providers.push(ComponentImpl {
            id: "telling".to_string(),
            fail_policy: Default::default(),
            facet: Arc::new(FunctionCommands(Arc::new(functions))),
        });
        let error = CommandExecutor::new(Arc::clone(kernel.access_policy()), providers)
            .expect_err("two commands named `secret`");
        assert!(error.to_string().contains("/secret"), "{error}");
    }
}
