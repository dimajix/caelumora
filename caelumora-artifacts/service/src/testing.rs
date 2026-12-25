//! What the tests of artifacts share, behind the feature `test-support` as the kernel's `testing`
//! is: the plugins of the platform, the artifacts' manager and store, a file, and publishing one.
#![expect(clippy::expect_used, reason = "test code: what fails here fails the test that runs it")]

use crate::manager::ArtifactManager;
use crate::plugin::ArtifactsPlugin;
use bytes::Bytes;
use caelumora_api::content::ByteStream;
use caelumora_api::workspace::files::WorkspacePath;
use caelumora_artifacts_domain::artifact::Artifact;
use caelumora_artifacts_domain::extension::ArtifactError;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::scope::Scope;
use caelumora_domain::session::SessionId;
use caelumora_domain::value::name::ScopedName;
use caelumora_kernel::testing::World;
use caelumora_kernel::workspace::testing::reader_in;
use caelumora_microkernel::Plugin;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use futures::stream;
use std::sync::Arc;

/// The plugins of the platform of a world with artifacts: theirs, which claims its section.
pub fn platform() -> Vec<Arc<dyn Plugin>> {
    vec![Arc::new(ArtifactsPlugin)]
}

/// The one owner of artifacts of `world`.
pub fn manager(world: &World) -> Arc<ArtifactManager> {
    Arc::clone(world.kernel.services().get::<ArtifactManager>().expect("a service of the plugin"))
}

/// The store of artifacts of `world`, as the plugin has it.
pub fn store(world: &World) -> Arc<dyn EntityStore<Artifact>> {
    world.entity_store::<Artifact>()
}

/// A file of `text`, as a storage of content is handed one.
pub fn file(text: &'static str) -> ByteStream {
    Box::pin(stream::iter([Ok(Bytes::from_static(text.as_bytes()))]))
}

/// Publishes the file `at` of the workspace of channel `channel` as a version of the artifact
/// `name`, in `ctx`'s name, as the component `artifacts` does: the workspace reached there for
/// reading, the file read, and what was read handed to the `ArtifactManager`, named in the scope
/// of the session's project.
///
/// # Errors
/// As `ArtifactManager::publish`, and `Invalid` for a name that is none.
pub async fn publish(
    world: &World,
    ctx: &SecurityContext,
    session: SessionId,
    channel: ChannelId,
    at: &WorkspacePath,
    name: &str,
    description: Option<&str>,
) -> Result<(Artifact, u32), ArtifactError> {
    let running = world.kernel.open_session(&World::system(), session).await.expect("the session");
    let name =
        ScopedName::new(name, Scope::ProjectScope { project_id: running.session().project })?;
    let (workspace, files) =
        reader_in(&running, channel, ctx).await.expect("the workspace, to read");
    let content = files.read(at).await.expect("the file");
    manager(world)
        .publish(ctx, (session, channel), content, &workspace.classification, &name, description)
        .await
}
