//! The functions in the world of the security suite (issue 645): given by a person as commands
//! where they are configured among them.

use caelumora_domain::command::CommandVisibility;
use caelumora_domain::component::ComponentDescriptor;
use caelumora_domain::config::AppConfig;
use caelumora_functions::calculator::CALCULATOR_KIND;
use caelumora_functions::echo::ECHO_KIND;
use caelumora_functions::library::FunctionsLibrary;
use caelumora_kernel::testing::World;
use std::sync::Arc;

/// Issue 645: the calculator among the commands is a person's `/calculate`, its line read as its
/// expression, its result told to them alone as a person writes a number.
#[tokio::test]
async fn the_calculator_among_the_commands_is_a_persons_calculate() {
    let with_calculator = |config: &mut AppConfig| {
        let calculator = ComponentDescriptor::new("calculator", CALCULATOR_KIND);
        config.commands.component_nodes.push(calculator);
    };
    let world = World::configured(
        |_| Vec::new(),
        Vec::new(),
        vec![Arc::new(FunctionsLibrary)],
        |_| Ok(()),
        with_calculator,
    )
    .await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let alice = main.user_actor(world.alice).unwrap();

    let reply = alice.execute_command(None, "calculate 2 + 2").await.expect("hers to give");
    assert_eq!(reply.output.as_deref(), Some("4"), "a whole number without a fraction");
    assert_eq!(reply.visibility, CommandVisibility::Private, "told her alone");
    let reply = alice.execute_command(None, "calculate 5 / 2").await.unwrap();
    assert_eq!(reply.output.as_deref(), Some("2.5"));
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 645: `echo` among the commands is a person's `/echo`, which tells them their message.
#[tokio::test]
async fn echo_among_the_commands_tells_its_message() {
    let with_echo = |config: &mut AppConfig| {
        config.commands.component_nodes.push(ComponentDescriptor::new("echo", ECHO_KIND));
    };
    let world = World::configured(
        |_| Vec::new(),
        Vec::new(),
        vec![Arc::new(FunctionsLibrary)],
        |_| Ok(()),
        with_echo,
    )
    .await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let alice = main.user_actor(world.alice).unwrap();

    let reply = alice.execute_command(None, "echo hi there").await.expect("hers to give");
    assert_eq!(reply.output.as_deref(), Some("hi there"));
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}
