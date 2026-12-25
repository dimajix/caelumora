//! Artifacts through the whole kernel as an agent publishes them, with both plugins of artifacts.
//!
//! They run in the world of the security suite (`caelumora_kernel::testing`), with its ownership
//! policy, recording what it is asked, and alice, bob and carol, whose storage of content "kept"
//! lies beside the workspaces' files. The tests of an action that acts in someone's name assert
//! what it asks, as the suite does for the kernel's.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

use caelumora_agent_body::agent_channel::AgentChannel;
use caelumora_agent_internal::testing::InternalAgents;
use caelumora_agent_internal::testing::{
    self as agent_testing, asked_as_a_call_on_the_workspace, asked_for_a_call, calling,
    register_scripted, tool_named, ONCE_MODEL_KIND,
};
use caelumora_agent_internal::tool::{Invocation, ToolError, ToolProvider};
use caelumora_api::error::RegisteredTwice;
use caelumora_artifacts::testing::{platform, store};
use caelumora_artifacts_agent::component::{
    ARTIFACTS_KIND, ARTIFACT_PUBLISH_PRESENTATION, PUBLISH_ARTIFACT,
};
use caelumora_artifacts_agent::plugin::ArtifactsAgentPlugin;
use caelumora_artifacts_domain::artifact::ArtifactId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::config::AppConfig;
use caelumora_domain::digest;
use caelumora_domain::scope::Scope;
use caelumora_domain::security::Grant;
use caelumora_domain::workspace::Workspace;
use caelumora_kernel::component::testing::{built, descriptor};
use caelumora_kernel::component::ComponentRegistry;
use caelumora_kernel::session::SessionLoop;
use caelumora_kernel::testing::{lines, TestKernel, World};
use caelumora_procedures::testing as procedures_testing;
use caelumora_procedures::Procedures;
use caelumora_workspaces::WorkspaceSpec;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::Arc;

/// The world with both plugins of the artifacts, and with agents, with the procedures across
/// services.
async fn world() -> (World, Arc<Procedures>) {
    configured(|_| Ok(()), |_| {}).await
}

/// The world `world` makes, with the component kinds `register` adds, its configuration changed
/// by `configure` (`World::configured`).
async fn configured(
    register: impl FnOnce(&mut ComponentRegistry) -> Result<(), RegisteredTwice> + Send + 'static,
    configure: impl FnOnce(&mut AppConfig),
) -> (World, Arc<Procedures>) {
    let agent_side = vec![Arc::new(InternalAgents) as _, Arc::new(ArtifactsAgentPlugin) as _];
    procedures_testing::configured(platform(), agent_side, register, configure).await
}

// --- The component --------------------------------------------------------

/// A session of alice's and bob's with alice's agent `helper` and alice's
/// workspace `docs` attached for writing by `procedures`, and the tool of a component
/// configured with `params`.
async fn with_the_tool(
    world: &World,
    procedures: &Arc<Procedures>,
    params: Value,
) -> (Arc<SessionLoop>, AgentId, Workspace, Arc<dyn ToolProvider>) {
    let alice = World::as_user(world.alice);
    let personality = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[helper], &[]).await;
    procedures.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    let tool =
        built::<dyn ToolProvider>(&world.kernel, descriptor("artifacts", ARTIFACTS_KIND, params))
            .await
            .expect("parameters it takes");
    (session, helper, docs, tool)
}

#[tokio::test]
async fn a_file_is_published_as_versions_of_an_artifact_kept_apart_from_the_workspace() {
    let (world, procedures) = world().await;
    let (session, helper, docs, tool) = with_the_tool(&world, &procedures, json!({})).await;
    let mut agent_channel = AgentChannel::default();
    let turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    let dir = world.files.path().join(docs.id.to_string());
    fs::create_dir_all(dir.join("out")).unwrap();
    fs::write(dir.join("out/report.csv"), "a,b").unwrap();

    let (first, asked) = world
        .asked(tool_named(tool.as_ref(), PUBLISH_ARTIFACT).execute(
            &Invocation::by_model(
                &json!({ "path": "out/report.csv", "description": "The figures" }),
            ),
            &turn.view(),
        ))
        .await;
    let first = first.unwrap();
    assert_eq!(
        asked.lines(),
        lines(&[
            // The session read for its project.
            "alice as helper: GetSession(alice's) yes",
            // The workspace's reader handed out (issue 516): the session reached, and the
            // workspace found usable in the channel...
            "alice as helper: GetSession(alice's) yes",
            "alice as helper: GetChannel(alice's) yes",
            "alice as helper: GetWorkspace(alice's) yes",
            "alice as helper: Publish yes",
            "alice as helper: Publish yes",
            // ...then reading the file asks again what using the workspace in the channel asks.
            "alice as helper: GetSession(alice's) yes",
            "alice as helper: GetChannel(alice's) yes",
            "alice as helper: GetWorkspace(alice's) yes",
            "alice as helper: Publish yes",
            "alice as helper: Publish yes",
            // The publisher handed out, then publishing.
            "alice as helper: GetSession(alice's) yes",
            "alice as helper: GetProject(alice's) yes",
            "alice as helper: CreateArtifact(alice's) yes",
            "alice as helper: CreateArtifact(alice's) yes",
        ]),
        "as its owner: the workspace found and read, then the artifact"
    );
    assert_eq!(
        first.classification.as_ref(),
        Some(&docs.classification),
        "classified as the workspace"
    );
    let first = first.value;
    assert_eq!(
        (
            first["name"].as_str(),
            first["version"].as_u64(),
            first["size"].as_u64(),
            first["description"].as_str()
        ),
        (Some("report.csv"), Some(1), Some(3), Some("The figures"))
    );
    assert_eq!(first["digest"], digest::content(b"a,b").to_string());

    fs::write(dir.join("out/report.csv"), "a,b\n1,2").unwrap();
    let second = tool_named(tool.as_ref(), PUBLISH_ARTIFACT)
        .execute(
            &Invocation::by_model(&json!({ "path": "out/report.csv", "name": "report.csv" })),
            &turn.view(),
        )
        .await
        .unwrap()
        .value;
    assert_eq!(
        (second["artifact"].clone(), second["version"].as_u64()),
        (first["artifact"].clone(), Some(2)),
        "a version of the same artifact"
    );
    let id: ArtifactId = first["artifact"].as_str().unwrap().parse().unwrap();
    let artifact = store(&world).get(&World::system(), id).await.unwrap();
    let project = artifact.project().unwrap().to_string();
    let kept =
        world.files.path().join("content").join("artifacts").join(project).join(id.to_string());
    let content = |number: usize| kept.join(artifact.versions[number - 1].content.to_string());
    assert_eq!(fs::read_to_string(content(1)).unwrap(), "a,b", "the first as it was");
    assert_eq!(fs::read_to_string(content(2)).unwrap(), "a,b\n1,2");
    fs::remove_file(dir.join("out/report.csv")).unwrap();
    assert!(content(2).is_file(), "kept beyond the file");

    let missing = tool_named(tool.as_ref(), PUBLISH_ARTIFACT)
        .execute(&Invocation::by_model(&json!({ "path": "out/report.csv" })), &turn.view())
        .await;
    assert!(matches!(missing, Err(ToolError::InvalidParameter(_))), "{missing:?}");
    let directory = tool_named(tool.as_ref(), PUBLISH_ARTIFACT)
        .execute(&Invocation::by_model(&json!({ "path": "out" })), &turn.view())
        .await;
    assert!(matches!(directory, Err(ToolError::InvalidParameter(_))), "{directory:?}");
    fs::write(dir.join("out/x.csv"), "x").unwrap();
    let long = tool_named(tool.as_ref(), PUBLISH_ARTIFACT)
        .execute(
            &Invocation::by_model(&json!({ "path": "out/x.csv", "name": "x".repeat(101) })),
            &turn.view(),
        )
        .await;
    assert!(
        matches!(long, Err(ToolError::InvalidParameter(_))),
        "a name of at most 100 characters: {long:?}"
    );
    drop(turn);
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 290: the tool is offered where a file can be published - where
/// the turn may use a workspace in its channel - and not where it may not,
/// saying why.
#[tokio::test]
async fn the_tool_is_offered_where_the_channel_uses_a_workspace() {
    let (world, procedures) = world().await;
    let (session, helper, _, tool) = with_the_tool(&world, &procedures, json!({})).await;
    let mut agent_channel = AgentChannel::default();
    let turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    assert_eq!(
        tool.offered(&turn.situation()).await.map(|tools| tools.len()),
        Ok(1),
        "offered where it is used"
    );
    drop(turn);

    let alice = World::as_user(world.alice);
    session.channels()[0].controller().set_uses_workspace(&alice, false).await.unwrap();
    let mut agent_channel = AgentChannel::default();
    let turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    assert_eq!(
        tool.offered(&turn.situation()).await.map(|tools| tools.len()),
        Err("there is no workspace you can use in this channel".to_string()),
        "not where the channel uses none"
    );
    drop(turn);
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Issue 282: without a storage of content the tool is not offered, and says why - asked of the
/// publisher the plugin binds to the work (issue 516), not of the session.
#[tokio::test]
async fn the_tool_is_not_offered_without_a_storage_of_content() {
    let (world, procedures) =
        configured(|_| Ok(()), |config| config.content = Default::default()).await;
    let (session, helper, _, tool) = with_the_tool(&world, &procedures, json!({})).await;
    let mut agent_channel = AgentChannel::default();
    let turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    assert_eq!(
        tool.offered(&turn.situation()).await.map(|tools| tools.len()),
        Err("no storage of content is configured".to_string())
    );
    drop(turn);
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

#[tokio::test]
async fn a_publication_is_approved_as_a_change_and_presented_as_one() {
    let (world, _) = world().await;
    let tool = |params: Value| {
        built::<dyn ToolProvider>(&world.kernel, descriptor("artifacts", ARTIFACTS_KIND, params))
    };
    let asks = async |mode: Value| {
        tool(json!({ "requires_approval": mode })).await.unwrap().tools()[0]
            .description()
            .requires_approval
    };
    assert!(
        asks(json!(true)).await && asks(json!("unless_read_only")).await,
        "it changes what is kept"
    );
    assert!(!asks(json!(false)).await);
    let unconfigured = tool(json!({})).await.unwrap();
    assert!(unconfigured.tools()[0].description().requires_approval, "unless configured");
    assert_eq!(unconfigured.tools()[0].description().presentation, ARTIFACT_PUBLISH_PRESENTATION);
    assert_eq!(
        tool_named(unconfigured.as_ref(), PUBLISH_ARTIFACT)
            .describe(&json!({ "path": "out/r.csv", "name": "Report.csv" }))
            .unwrap()
            .unwrap(),
        "Publish 'out/r.csv' in the workspace as the artifact 'Report.csv'"
    );
    let refused = tool(json!({ "requires": true })).await.unwrap_err().to_string();
    assert!(refused.contains("requires"), "nor parameters it does not take: {refused}");
}

/// An agent's publication of an artifact (issue 271) asks what a call on
/// the workspace asks, and makes the artifact its owner's - asked in the
/// same context, `CreateArtifact` for alice.
#[tokio::test]
async fn an_agents_artifact_is_published_for_its_owner() {
    let call = calling(PUBLISH_ARTIFACT, json!({ "path": "notes/a.md" }));
    let registering =
        |registry: &mut ComponentRegistry| register_scripted(registry, ONCE_MODEL_KIND, vec![call]);
    let (world, procedures) = configured(registering, |_| {}).await;
    let kept = |files: &Path, _: &Path| {
        fs::read_dir(files.join("content").join("artifacts"))
            .is_ok_and(|mut entries| entries.next().is_some())
    };
    let asked =
        asked_for_a_call(&world, &procedures, ARTIFACTS_KIND, &["notes/a.md"], kept, world.alice)
            .await;
    asked_as_a_call_on_the_workspace(&asked);
    assert!(
        asked
            .lines()
            .contains(&"alice as helper, asked by bob: CreateArtifact(alice's) yes".to_string()),
        "its owner's: {asked:?}"
    );
}

/// The plugin of the agent side brings the tool, the plugin of the platform what it publishes
/// through: the plugin of the agent side alone keeps the kernel from being built, as no plugin
/// binds the publisher.
#[test]
fn the_plugin_of_the_agent_side_needs_the_platforms() {
    let alone =
        TestKernel { agent_side: vec![Arc::new(ArtifactsAgentPlugin)], ..Default::default() }
            .try_build()
            .expect_err("no plugin binds the publisher");
    let message = format!("{alone:#}");
    assert!(message.contains("ArtifactPublisher, which no plugin binds"), "{message}");
    let both = TestKernel {
        platform: platform(),
        agent_side: vec![Arc::new(ArtifactsAgentPlugin)],
        ..Default::default()
    };
    both.try_build().expect("both");
}
