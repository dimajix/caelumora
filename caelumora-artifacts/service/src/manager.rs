//! The one owner of an artifact and its content (`ArtifactManager`): it publishes versions,
//! deletes, restores and purges artifacts, and hands their controllers out.
//!
//! A version is published with its content kept first, then the document, made with its first
//! version or added to by its controller (`ArtifactController`), then announced. Artifacts are
//! deleted, restored and purged by their `Lifecycle`, also with the project that holds their scope
//! (`scoped`). The manager is the only code that keeps content in the key space `artifacts` of the
//! storages of content: a version under `artifacts/<project>/<artifact>/<content>`, a key of its
//! publication's own, which the version names, and an artifact's versions under
//! `artifacts/<project>/<artifact>`.
//!
//! An artifact is published into the scope of the project its session's results go to (issue 467),
//! made with the first version of its name there and gone with the project: with the session where
//! the project is the session's own, beyond it where it is shared. Its classification is the
//! workspace's its first version was copied from; a later version from a workspace classified
//! otherwise is refused.

use crate::controller::ArtifactController;
use async_trait::async_trait;
use caelumora_api::component::{ComponentError, ComponentResult};
use caelumora_api::content::ByteStream;
use caelumora_api::error::ContentError;
use caelumora_artifacts_domain::artifact::{Artifact, ArtifactId, ArtifactVersion};
use caelumora_artifacts_domain::extension::{ArtifactError, ArtifactResult};
use caelumora_content::{keep_digested, ContentStorage};
use caelumora_domain::channel::Channel;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::config::DEFAULT_MAX_FILE_BYTES;
use caelumora_domain::content::ContentId;
use caelumora_domain::group::GroupId;
use caelumora_domain::project::{Project, ProjectId};
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::Scope;
use caelumora_domain::security::{SecurityAttributes, Subject};
use caelumora_domain::store::{Address, StoreError, StoreResult, StoreResultExt, Stored};
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::value::text::Description;
use caelumora_entity::dependent::Dependent;
use caelumora_entity::document::NamedGroups;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::scoped::ScopeHolders;
use caelumora_events::bus::EventBus;
use caelumora_factory::NamedBackends;
use caelumora_security::confidentiality::ConfidentialityQuestions;
use caelumora_security::{AccessPolicy, ActionType, Enforcement, Policies, SecurityContext};
use caelumora_store::EntityStore;
use chrono::Utc;
use serde::Deserialize;
use std::fmt;
use std::sync::Arc;
use tracing::{info, warn};

/// The section `artifacts` of the configuration (issue 271): which of the
/// storages of content (`content.storage`, issue 282) new artifacts are
/// kept in, and how large a version may be. Without a storage of content no
/// artifact can be published.
#[derive(Debug, Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct ArtifactsConfig {
    pub max_bytes: u64,
    /// The storage new artifacts are made in; needed where there are
    /// several, the one there is where there is one.
    pub keep_in: Option<String>,
}

impl Default for ArtifactsConfig {
    fn default() -> Self {
        Self { max_bytes: DEFAULT_MAX_FILE_BYTES, keep_in: None }
    }
}

/// The key the content `content` lies under, of the artifact whose versions lie under `versions`.
fn content_key(versions: &str, content: ContentId) -> String {
    format!("{versions}/{content}")
}

/// The key every version of artifact `artifact` lies under, in the project `project` it lies in:
/// known before the document is, which does not exist at the first publication, and fixed, since
/// an artifact stays in its project.
fn versions_key(project: ProjectId, artifact: ArtifactId) -> String {
    format!("artifacts/{project}/{artifact}")
}

/// The key every version of `artifact` lies under.
///
/// # Errors
/// `InvalidScope` for a document that could not be stored (`Artifact::project`).
fn versions_key_of(artifact: &Artifact) -> ArtifactResult<String> {
    let project = artifact.project().ok_or(ArtifactError::InvalidScope)?;
    Ok(versions_key(project, artifact.id))
}

pub struct ArtifactManager {
    /// The lifecycle of artifacts: each made - by publishing its first version, announced with
    /// it -, deleted, restored and purged by it, announced as each is (issue 593). It is guarded
    /// by the holders of the scopes artifacts lie in (issue 458) - a new artifact kept only while
    /// its project is there (issue 467) -, and the artifacts go with them
    /// (`lifecycle_of_artifacts`).
    artifacts: Arc<Lifecycle<Artifact>>,
    /// The projects, reached in the caller's name before anything is published into one.
    projects: Arc<dyn EntityStore<Project>>,
    /// The groups the artifacts' lists name: the controllers prune their lists of those gone and
    /// ask of a list that names one.
    groups: Arc<dyn NamedGroups>,
    /// Who may create an artifact, and what may flow where: into a storage that keeps it. Who may
    /// add a version is asked of its document.
    policies: Policies,
    storages: Arc<NamedBackends<dyn ContentStorage>>,
    /// The storage new artifacts are made in, with its name.
    keep_in: Option<(String, Arc<dyn ContentStorage>)>,
    max_bytes: u64,
}

impl fmt::Debug for ArtifactManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArtifactManager")
            .field("keep_in", &self.keep_in.as_ref().map(|(name, _)| name))
            .finish_non_exhaustive()
    }
}

impl ArtifactManager {
    /// The manager of the artifacts `artifacts` keeps, published into the projects of `projects`,
    /// their lists naming `groups`, asking `policies`, their versions in the storages of content
    /// `storages`, new ones in the storage `config` says.
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` where `config` names no storage of `storages`, or none
    /// among several.
    pub fn new(
        artifacts: Arc<Lifecycle<Artifact>>,
        projects: Arc<dyn EntityStore<Project>>,
        groups: Arc<dyn NamedGroups>,
        policies: Policies,
        storages: Arc<NamedBackends<dyn ContentStorage>>,
        config: &ArtifactsConfig,
    ) -> ComponentResult<Self> {
        let keep_in = storages
            .chosen(config.keep_in.as_deref())
            .map_err(|why| {
                ComponentError::InvalidConfig(format!("plugins.artifacts.keep_in {why}"))
            })?
            .map(|(name, storage)| (name.to_string(), Arc::clone(storage)));
        Ok(Self {
            artifacts,
            projects,
            groups,
            policies,
            storages,
            keep_in,
            max_bytes: config.max_bytes,
        })
    }

    /// The store of artifacts, which the views read in the viewer's name.
    pub(crate) fn store(&self) -> &dyn EntityStore<Artifact> {
        self.artifacts.store().as_ref()
    }

    /// Whether artifacts can be published: a storage is configured.
    pub fn is_configured(&self) -> bool {
        self.keep_in.is_some()
    }

    /// The controller of artifact `id` (issue 677), handed out to `ctx` only if it reaches the
    /// artifact - read and cleared for, as the views reach it -; whoever changes the artifact
    /// through it is asked as they do.
    ///
    /// # Errors
    /// `NotFound` if there is no such artifact, and equally if `ctx` does not reach it; whatever
    /// else the store reports.
    pub async fn controller(
        &self,
        ctx: &SecurityContext,
        id: ArtifactId,
    ) -> ArtifactResult<ArtifactController> {
        let artifact = self.artifacts.store().get(ctx, id).await?;
        Ok(self.controller_of(&artifact))
    }

    /// The controller of `artifact`, read already by whoever asks for it.
    fn controller_of(&self, artifact: &Artifact) -> ArtifactController {
        let document = self.artifacts.stored(artifact, Arc::clone(&self.groups));
        ArtifactController::new(document)
    }

    /// Publishes `content` - its size and its bytes, as a file of a workspace is read -, classified
    /// as `classification`, as a version of the artifact `name` - in the scope of the project the
    /// session's results go to (issue 467) -, published in the channel at `channel` (its `Address`)
    /// by the agent `ctx` names as its caller, for the user it acts for: the artifact of that name
    /// there gains a version, or is made with its first. The project is reached in their name
    /// (`GetProject`) - who reads it publishes into it -, first, unlike a session a workspace is
    /// made in, which is asked after the caller's own verb: whether the caller may add to an
    /// artifact found by name tells whether one of that name lies in the project, which who does
    /// not read it must not learn. Then they may add a version to the artifact - asked ahead of its
    /// controller, which asks again as it adds it (`WriteArtifact`, `ArtifactController`) -, or
    /// make it (`CreateArtifact`), asked before anything is kept; its storage may hold what is so
    /// classified. Where the content comes from is the caller's (issue 296): read before
    /// the artifact's own permission is asked, it gives nothing away to one who could read it. The
    /// caller vouches for `classification`, `channel` and the project of `name`: the workspace the
    /// content was read from, the channel it was reached through and its session's project (the
    /// component `artifacts` reads them through the turn) - never what a client names. The artifact
    /// is read by the members of the project, a version by the participants of the channel alone.
    /// The content is kept first, its digest taken as it is; a document that cannot be stored
    /// leaves no content. Answers the artifact as it is now, and the number of the new version.
    ///
    /// # Errors
    /// `NotConfigured`, `InvalidScope` for a name in another scope than a project's, `Invalid` for
    /// a description that does not fit, `ClassifiedOtherwise`, `StorageNotCleared`, `StorageGone`
    /// for an artifact whose storage is no longer configured,
    /// `Content` for a version too large, other than said, or a storage that failed, or whatever
    /// the store reports - `NotFound` for a project the caller does not read, `PermissionDenied`
    /// for who may make none (`owner_of_new`, issue 641) or not this one, and `NameTaken` among
    /// it.
    pub async fn publish(
        &self,
        ctx: &SecurityContext,
        (session, channel): Address<Channel>,
        (size, content): (u64, ByteStream),
        classification: &Classification,
        name: &ScopedName,
        description: Option<&str>,
    ) -> ArtifactResult<(Artifact, u32)> {
        let owner = self.artifacts.store().owner_of_new(ctx)?;
        let Scope::ProjectScope { project_id } = name.scope else {
            return Err(ArtifactError::InvalidScope);
        };
        let description = Description::optional(description)?;
        self.projects.get(ctx, project_id).await?;
        // Found whoever's it is, so that one not the caller's to add to is
        // refused as such rather than taken for a name to make anew.
        let existing = self
            .artifacts
            .store()
            .find_by_name(&SecurityContext::system(), name)
            .await
            .optional()?;
        let (id, (storage_name, storage)) = match &existing {
            Some(artifact) => {
                self.controller_of(artifact).require_adding(ctx, artifact).await?;
                if artifact.classification != *classification {
                    return Err(ArtifactError::ClassifiedOtherwise(artifact.name.name.to_string()));
                }
                (artifact.id, (&artifact.storage, self.storages.kept_in(&artifact.storage)?))
            }
            None => {
                let attributes = SecurityAttributes::owned_by(owner);
                self.policies
                    .access_policy()
                    .require(
                        ctx,
                        ActionType::create(Artifact::KIND, &attributes),
                        StoreError::PermissionDenied,
                    )
                    .await?;
                let (name, storage) = self.keep_in.as_ref().ok_or(ArtifactError::NotConfigured)?;
                (ArtifactId::new(), (name, storage))
            }
        };
        self.policies.confidentiality().require_storable(
            ctx,
            classification,
            storage.destination(),
            || ArtifactError::StorageNotCleared(storage_name.clone()),
        )?;

        // Under a key of this publication's own, so that another publication of the artifact
        // meanwhile keeps its content beside it, whichever number each is given (issue 492).
        let content_id = ContentId::new();
        let digest = keep_digested(
            storage.as_ref(),
            &content_key(&versions_key(project_id, id), content_id),
            size,
            content,
            self.max_bytes,
        )
        .await?;

        // Read by the participants of the channel it is published in (issues 23, 316) - the group
        // of its participants (issue 286) -, who read the artifact for it
        // (`Artifact::add_version`): a draft published where few are reaches nobody who reads a
        // later version published where many are. The members of the project read the artifact
        // alone, granted as it is made (issue 467): that it is there, and the versions published
        // where they took part; an owner who takes that back keeps it so.
        let participants = Subject::Group(GroupId::of_channel(channel));
        let members = Subject::Group(GroupId::of_project(project_id));
        // Numbered as the document is written (`Artifact::new`, `Artifact::add_version`).
        let mut version = ArtifactVersion {
            number: 0,
            content: content_id,
            size,
            digest,
            media_type: None,
            description,
            session_id: session,
            channel_id: channel,
            published_by: ctx.caller_id,
            published_at: Utc::now(),
            acl: Vec::new(),
        };
        version.grant_reading(participants);
        // A new artifact is made by its lifecycle: heard made by whoever reads it and its first
        // version (`Artifact::part_announced`), and kept only while the project is there (issue
        // 458) - taken back with its content otherwise, which leaves `forget` nothing to remove.
        // Where the store cannot even mark it deleted as it is taken back, it stays live in a
        // project deleted meanwhile and `forget` removes its content all the same: it goes with
        // the project's purge, and is left without content only if the project is restored - a
        // deletion racing a publication, and a failing store besides. A version is added by the
        // artifact's controller: one that was there before goes with the project if it was
        // written first, and is not found by the write otherwise - marked deleted, changed since
        // it was read (issue 492).
        let made = existing.is_none();
        let stored = match existing {
            Some(artifact) => {
                let adding = self.controller_of(&artifact).add_version(ctx, version).await;
                adding.map(|(artifact, number)| (Arc::unwrap_or_clone(artifact), number))
            }
            None => {
                let mut artifact = Artifact::new(
                    id,
                    name.clone(),
                    storage_name,
                    classification.clone(),
                    owner,
                    version,
                );
                artifact.grant_reading(members);
                let created = self.artifacts.create(ctx, &mut artifact).await;
                created.map(|()| (artifact, 1)).map_err(ArtifactError::from)
            }
        };
        let (artifact, number) = match stored {
            Ok(written) => written,
            Err(e) => {
                self.forget(storage, project_id, id, content_id, made).await;
                return Err(e);
            }
        };
        info!(artifact = %id, version = number, by = %ctx.caller_id, "Artifact published");
        Ok((artifact, number))
    }

    /// Removes what was kept as `content` of artifact `artifact` of `project` for a publication
    /// that failed after - all of it for an artifact that was to be made by it. Logged where it
    /// fails: the failure that led here is what the caller is told.
    async fn forget(
        &self,
        storage: &Arc<dyn ContentStorage>,
        project: ProjectId,
        artifact: ArtifactId,
        content: ContentId,
        made: bool,
    ) {
        let versions = versions_key(project, artifact);
        let removed = if made {
            storage.remove_under(&versions).await
        } else {
            storage.delete(&content_key(&versions, content)).await
        };
        if let Err(e) = removed {
            warn!(
                %project,
                %artifact,
                %content,
                "What was kept of a publication that failed stays: {e}"
            );
        }
    }

    /// The content of version `number` of `artifact`, with its size -
    /// asking nothing: whoever reaches the artifact decided who may
    /// (`ArtifactView::content`, issue 292).
    ///
    /// # Errors
    /// `VersionNotFound`, `StorageGone`, `InvalidScope` for a document that could not be stored, or
    /// `Content`.
    pub(crate) async fn content_of(
        &self,
        artifact: &Artifact,
        number: u32,
    ) -> ArtifactResult<(u64, ByteStream)> {
        let Some(version) = artifact.version(number) else {
            return Err(ArtifactError::VersionNotFound { artifact: artifact.id, version: number });
        };
        self.storages
            .kept_in(&artifact.storage)?
            .get(&content_key(&versions_key_of(artifact)?, version.content))
            .await
            .map_err(|e| match e {
                ContentError::NotFound(_) => {
                    ArtifactError::VersionNotFound { artifact: artifact.id, version: number }
                }
                e => e.into(),
            })
    }

    /// Deletes artifact `id` (`DeleteArtifact`), its content kept until it
    /// is purged; `false` if there was none the caller could reach, by the store.
    ///
    /// # Errors
    /// Whatever the store reports, `PermissionDenied` included.
    pub async fn delete(&self, ctx: &SecurityContext, id: ArtifactId) -> ArtifactResult<bool> {
        let Some(artifact) = self.artifacts.store().get(ctx, id).await.optional()? else {
            return Ok(false);
        };
        if !self.artifacts.delete(ctx, &artifact, &Removal::now(ctx.caller_id)).await? {
            return Ok(false);
        }
        info!(artifact = %id, by = %ctx.caller_id, "Artifact deleted");
        Ok(true)
    }

    /// Takes the deletion of artifact `id` back (`Restore`), if the project
    /// that holds its scope is still there (issue 458). Returns the artifact
    /// as it is restored.
    ///
    /// # Errors
    /// `NotFound` if it is not deleted, not the caller's to restore or its
    /// purge is begun (issue 492), or if its project is gone, or whatever
    /// else the store reports - `NameTaken` among it.
    pub async fn restore(&self, ctx: &SecurityContext, id: ArtifactId) -> ArtifactResult<Artifact> {
        let artifact = self.artifacts.restore(ctx, id).await?;
        info!(artifact = %id, by = %ctx.caller_id, "Artifact restored");
        Ok(artifact)
    }

    /// Removes the deleted artifact `id` for good, its content first, by the storage it lies in,
    /// in the order of every purge of an entity with dependents (`Lifecycle::purge`).
    ///
    /// `Purge` is asked before anything is removed. Content that cannot be removed leaves the
    /// artifact deleted, its purge begun, so that the next purge tries again. `false` if there was
    /// nothing deleted the caller could see.
    ///
    /// # Errors
    /// `PermissionDenied`; `StoreError::Backend` if its storage is no longer configured or cannot
    /// remove the content (issue 639); or whatever else the store reports.
    pub async fn purge(&self, ctx: &SecurityContext, id: ArtifactId) -> ArtifactResult<bool> {
        let purged = self.artifacts.purge(ctx, id).await?;
        if purged {
            info!(artifact = %id, by = %ctx.caller_id, "Artifact purged");
        }
        Ok(purged)
    }
}

/// The lifecycle of the artifacts in `store`, announced on `events` and asking `policy`.
///
/// It purges an artifact with its content, every version of it, in `storages`; it puts an artifact
/// into a scope only while `holders` hold it, so that a new one is kept only while its project is
/// there.
pub(crate) fn lifecycle_of_artifacts(
    store: &Arc<dyn EntityStore<Artifact>>,
    events: &Arc<EventBus>,
    policy: Arc<dyn AccessPolicy>,
    storages: &Arc<NamedBackends<dyn ContentStorage>>,
    holders: &Arc<dyn ScopeHolders>,
) -> Lifecycle<Artifact> {
    let content: Arc<dyn Dependent<Artifact>> = Arc::new(ArtifactContents(Arc::clone(storages)));
    let announcing = Arc::<EventBus>::clone(events);
    Lifecycle::new(store, announcing, policy).with_dependents(vec![content]).guarded(holders)
}

/// The content of artifacts, in the storages of content it lies in.
struct ArtifactContents(Arc<NamedBackends<dyn ContentStorage>>);

/// The content of an artifact goes with it - every version of it -: removed by the storage it lies
/// in, as the artifact is purged or discarded.
#[async_trait]
impl Dependent<Artifact> for ArtifactContents {
    /// # Errors
    /// As `StoreError::Backend`, a storage no longer configured or one that cannot remove it, or a
    /// document that could not be stored.
    async fn purge(&self, artifact: &Artifact) -> StoreResult<()> {
        let removed = async {
            let key = versions_key_of(artifact)?;
            self.0.kept_in(&artifact.storage)?.remove_under(&key).await?;
            Ok::<_, ArtifactError>(())
        };
        removed.await.map_err(|e| {
            StoreError::Backend(format!(
                "the content of artifact {} cannot be removed: {e}",
                artifact.id
            ))
        })
    }
}
