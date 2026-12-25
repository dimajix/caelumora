//! The tools of the workspace through the whole kernel (issues 251, 264, 267, 290, 428): the plugin
//! joined to the world of the security suite - the ownership policy, recording what it is asked,
//! and alice, bob and carol (`caelumora_kernel::testing`) - with the agents
//! (`caelumora_agent_internal::testing`). The tests of an action that acts in someone's name assert
//! what it asks, as the suite does for the kernel's.

use async_trait::async_trait;
use caelumora_agent_internal::testing::InternalAgents;
use caelumora_agent_internal::testing::{
    asked_as_a_call_on_the_workspace, asked_for_a_call, calling, register_scripted, ONCE_MODEL_KIND,
};
use caelumora_agent_internal::tool::{
    FixedTools, Invocation, Tool, ToolOutput, ToolProvider, ToolResult,
};
use caelumora_agent_internal::turn::Turn;
use caelumora_api::command::CommandError;
use caelumora_api::component::{ComponentFacets, ComponentKind};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::operation::Operation;
use caelumora_domain::actor::{ActorEvent, ActorId};
use caelumora_domain::agent::Personality;
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::scope::Scope;
use caelumora_domain::security::Grant;
use caelumora_domain::tool::ToolResultStatus;
use caelumora_domain::user::UserId;
use caelumora_domain::value::operation_name::OperationName;
use caelumora_kernel::component::ComponentRegistry;
use caelumora_kernel::session::view::Viewer;
use caelumora_kernel::testing::{Checks, World};
use caelumora_procedures::testing::world_with;
use caelumora_tool_workspace::component::WORKSPACE_KIND;
use caelumora_tool_workspace::plugin::WorkspaceToolPlugin;
use caelumora_workspaces::WorkspaceSpec;
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::time;

/// What is asked when the agent of `owner`, asked by bob, makes `call` in the
/// session's workspace, where the files `present` lie already - one that
/// leaves `made`, a file of the workspace.
async fn asked_for_a_call_on_the_workspace(
    function: &str,
    arguments: Value,
    present: &[&str],
    made: &str,
    owner: fn(&World) -> UserId,
) -> Checks {
    let agent_side = vec![Arc::new(InternalAgents) as _, Arc::new(WorkspaceToolPlugin) as _];
    let (world, procedures) = world_with(Vec::new(), agent_side, {
        let call = calling(function, arguments);
        move |registry| register_scripted(registry, ONCE_MODEL_KIND, vec![call])
    })
    .await;
    let kind = WORKSPACE_KIND;
    let done = |_: &Path, place: &Path| place.join(made).is_file();
    asked_for_a_call(&world, &procedures, kind, present, done, owner(&world)).await
}

/// An agent's command (issue 251).
#[tokio::test]
async fn an_agents_command_is_called_for_its_owner_and_reaches_the_workspace_through_its_channel() {
    let asked = asked_for_a_call_on_the_workspace(
        "run_command",
        serde_json::json!({ "command": "echo ran > ran.txt" }),
        &[],
        "ran.txt",
        |world| world.alice,
    )
    .await;
    asked_as_a_call_on_the_workspace(&asked);
    assert!(
        asked
            .lines()
            .contains(&"alice as helper, asked by bob: WriteWorkspace(alice's) yes".to_string()),
        "a command may change anything: {asked:?}"
    );
}

/// An agent's change of a file (issue 251, step 9) asks what a command asks.
#[tokio::test]
async fn an_agents_file_tool_asks_what_a_command_asks() {
    let asked = asked_for_a_call_on_the_workspace(
        "write_file",
        serde_json::json!({ "path": "notes/a.md", "content": "written" }),
        &[],
        "notes/a.md",
        |world| world.alice,
    )
    .await;
    asked_as_a_call_on_the_workspace(&asked);
    assert!(
        asked
            .lines()
            .contains(&"alice as helper, asked by bob: WriteWorkspace(alice's) yes".to_string()),
        "a change of its files: {asked:?}"
    );
}

/// An agent's move of a file (issue 267) asks what any change of a file
/// asks.
#[tokio::test]
async fn an_agents_move_of_a_file_asks_what_a_change_asks() {
    let asked = asked_for_a_call_on_the_workspace(
        "move_file",
        serde_json::json!({ "from": "notes/a.md", "to": "archive/a.md" }),
        &["notes/a.md"],
        "archive/a.md",
        |world| world.alice,
    )
    .await;
    asked_as_a_call_on_the_workspace(&asked);
}

/// An agent reaches the workspace of a session its owner does not take part in (issue 264): carol's
/// agent, in alice's session with bob, reaches its files through the session it takes part in
/// itself - read as carol, by the agent's own taking part.
#[tokio::test]
async fn an_agent_reaches_the_workspace_of_a_session_its_owner_does_not_take_part_in() {
    let asked = asked_for_a_call_on_the_workspace(
        "run_command",
        serde_json::json!({ "command": "echo ran > ran.txt" }),
        &[],
        "ran.txt",
        |world| world.carol,
    )
    .await;
    assert!(
        asked
            .lines()
            .contains(&"carol as helper, asked by bob: GetSession(alice's) yes".to_string()),
        "the session it takes part in: {asked:?}"
    );
}

/// What an agent is offered of a workspace (issue 290): the tools its list lets the agent call in
/// its channel - in a turn, as its owner's - those that only read files where it grants reading, a
/// call of another refused as unknown before anything is asked of it; every one where it grants
/// changing; none where the channel uses no workspace, saying why. A call of one offered is checked
/// again as it runs (the tool's own tests, and the kernel's suite for what the list grants).
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn an_agent_is_offered_the_workspace_tools_its_list_lets_it_call_in_its_channel() {
    let write =
        calling("write_file", serde_json::json!({ "path": "notes/a.md", "content": "written" }));
    let (world, procedures) = world_with(
        Vec::new(),
        vec![Arc::new(InternalAgents), Arc::new(WorkspaceToolPlugin)],
        |registry| register_scripted(registry, ONCE_MODEL_KIND, vec![write]),
    )
    .await;
    let mut working = Personality {
        components: ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("model", ONCE_MODEL_KIND),
                ComponentDescriptor {
                    params: serde_json::json!({ "requires_approval": false }),
                    ..ComponentDescriptor::new("workspace", WORKSPACE_KIND)
                },
            ],
        },
        ..world.personality("working", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut working)
        .await
        .unwrap();
    let helper = world.agent("helper", world.bob, &working).await;
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "shell"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[helper], &[]).await;
    procedures.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Read)).await.unwrap();
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&bob, session.id()).await.expect("he opens it");
    let mut watch = main.user_actor(world.bob).expect("he takes part").watch();

    let (answered, asked) = world
        .asked(async {
            main.user_actor(world.bob)
                .unwrap()
                .send_message(None, Some("@helper write it".to_string()), None, Vec::new())
                .await
                .expect("sent");
            time::timeout(Duration::from_secs(5), async {
                loop {
                    if let ActorEvent::CompleteMessageGenerated(message) =
                        watch.recv().await.expect("the channel runs").event
                    {
                        if let Some(result) = message.tool_results.first() {
                            break (result.status, result.content.clone());
                        }
                    }
                }
            })
            .await
            .expect("the call is answered")
        })
        .await;
    let asked = asked.lines();
    let (status, content) = answered;
    assert_eq!(
        status,
        ToolResultStatus::UnknownTool,
        "not offered where the list grants reading: {content}"
    );
    assert!(
        content.contains("read_file") && !content.contains("run_command"),
        "it names what it was offered: {content}"
    );
    assert!(
        asked.contains(&"bob as helper: WriteWorkspace(alice's) no".to_string()),
        "asked as the turn began, as its owner's: {asked:?}"
    );
    assert!(
        !asked.iter().any(|line| line.contains("CallTool")),
        "refused before anything is asked of the call: {asked:?}"
    );
    assert!(
        !world.files.path().join("shell").join(docs.id.to_string()).join("notes/a.md").exists(),
        "nothing written"
    );

    let offered = || async {
        let view = world
            .kernel
            .views(Viewer::new(World::as_user(world.bob)))
            .channel(session.id(), main.id())
            .await
            .unwrap();
        let sets =
            view.participant(ActorId::Agent(helper)).await.unwrap().tool_sets().await.unwrap();
        let mut names: Vec<String> = sets[0].tools.iter().map(|tool| tool.tool_name()).collect();
        names.sort();
        (names, sets[0].unavailable.clone())
    };
    assert_eq!(
        offered().await,
        (
            ["grep_files", "list_files", "publish_file", "read_file"].map(String::from).to_vec(),
            None
        ),
        "what only reads"
    );
    procedures.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    let (changing, unavailable) = offered().await;
    assert_eq!(
        (changing.len(), unavailable),
        (11, None),
        "every one where it grants changing: {changing:?}"
    );
    main.controller().set_uses_workspace(&alice, false).await.unwrap();
    assert_eq!(
        offered().await,
        (Vec::new(), Some("there is no workspace you can use in this channel".to_string())),
        "none where the channel uses none"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Issue 645: the workspace's tools are an agent's model's alone - a person reaches the workspace
/// by `/workspace run` and the REST server's files, in their own name, never by having the agent
/// carry out its tool with its owner's rights: a line naming the agent with one is refused, and
/// nothing runs - so also for the agent's owner, where the session's commands hold no `shell`.
/// `helper` has nothing else a person may invoke, so the line is refused saying it carries out no
/// operation for them; `greeter` has one (`greet`), so the line is unknown.
#[tokio::test]
async fn a_person_does_not_have_an_agent_carry_out_a_tool_of_the_workspace() {
    let (world, procedures) = world_with(
        Vec::new(),
        vec![Arc::new(InternalAgents), Arc::new(WorkspaceToolPlugin)],
        |registry| {
            register_scripted(registry, ONCE_MODEL_KIND, Vec::new())?;
            register_greeting(registry)
        },
    )
    .await;
    let personality = async |name: &str, more: &[ComponentDescriptor]| {
        let mut nodes = vec![
            ComponentDescriptor::new("model", ONCE_MODEL_KIND),
            ComponentDescriptor {
                params: serde_json::json!({ "requires_approval": false }),
                ..ComponentDescriptor::new("workspace", WORKSPACE_KIND)
            },
        ];
        nodes.extend_from_slice(more);
        let mut personality = Personality {
            components: ComponentConfig { component_nodes: nodes },
            ..world.personality(name, None, &[]).await
        };
        world
            .kernel
            .entity_stores()
            .personalities
            .update(&World::system(), &mut personality)
            .await
            .unwrap();
        personality
    };
    let working = personality("working", &[]).await;
    let greeting = ComponentDescriptor::new("greeting", GREETING_KIND);
    let greeting = personality("greeting", &[greeting]).await;
    let helper = world.agent("helper", world.alice, &working).await;
    let greeter = world.agent("greeter", world.alice, &greeting).await;
    let alice = World::as_user(world.alice);
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "shell"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[helper, greeter], &[]).await;
    procedures.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    let main = Arc::clone(&session.channels()[0]);
    let actor = main.user_actor(world.alice).expect("she takes part");
    let place = world.files.path().join("shell").join(docs.id.to_string());
    let refused = async |line: &str| {
        let refused = actor.execute_command(None, line).await.expect_err("refused");
        refused.downcast::<CommandError>().expect("a command's error")
    };

    for line in ["run command @helper echo ran > ran.txt", "write file @helper ran.txt ran"] {
        let refused = refused(line).await;
        assert!(
            matches!(
                &refused,
                CommandError::InvalidArguments { reason, .. }
                    if reason.contains("@helper carries out no operation")
            ),
            "{line}: {refused}"
        );
    }
    for line in ["run command @greeter echo ran > ran.txt", "write file @greeter ran.txt ran"] {
        let refused = refused(line).await;
        assert!(matches!(&refused, CommandError::Unknown(_)), "{line}: {refused}");
    }
    assert!(!place.join("ran.txt").exists(), "nothing ran, nothing written");
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// The kind of a component whose one tool, `greet`, a person may invoke as well as its model.
const GREETING_KIND: &str = "test_greeting";

/// The tool `greet`, which answers a greeting.
#[derive(Debug)]
struct Greet(OperationDescription);

impl Operation for Greet {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl Tool for Greet {
    async fn execute(
        &self,
        _invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        Ok(ToolOutput::of_turn(Value::from("hello"), turn))
    }
}

/// Registers `GREETING_KIND` with `registry`.
fn register_greeting(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(ComponentKind::new(GREETING_KIND).provides::<dyn ToolProvider>(), |_, _| {
        let greet = Greet(OperationDescription::new(OperationName::fixed("greet")));
        let tools = FixedTools::new("Greets.".to_string(), vec![Arc::new(greet)]);
        let mut facets = ComponentFacets::empty();
        facets.insert::<dyn ToolProvider>(Arc::new(tools));
        Ok(facets)
    })
}
