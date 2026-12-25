//! Artifacts as a viewer reaches them: the node of an artifact (`ArtifactView`, an `EntityView` of
//! the kernel's views) and the plugin's extensions of the views.
//!
//! A viewer reaches their own and those shared with them by name among their artifacts, those
//! published in a channel they read through the channel, and those that lie in a project they read
//! through the project: the plugin extends the kernel's views (`ArtifactViews`, for itself), the
//! channel's (`ArtifactChannelViews`) and the project's (`ArtifactProjectViews`). What an agent's
//! work publishes is the publisher's (`WorkArtifactPublisher`), in the context of the work's views.
//! An artifact is read by its list, wherever the viewer acts and cleared for its classification,
//! with the versions whose own list they are read by as well (`Artifact::version_attributes`).
//! Nothing of its content is reachable past it but through `content`, which hands out only a
//! version it holds.

use crate::manager::ArtifactManager;
use async_trait::async_trait;
use caelumora_api::content::ByteStream;
use caelumora_api::reader::{ViewError, ViewResult};
use caelumora_artifacts_domain::artifact::{
    Artifact, ArtifactField, ArtifactSnapshot, ArtifactVersion, PublicationSnapshot,
};
use caelumora_artifacts_domain::extension::{ArtifactError, ArtifactPublisher, ArtifactResult};
use caelumora_domain::channel::Channel;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::scope::Scope;
use caelumora_domain::store::Address;
use caelumora_domain::value::name::{Name, ScopedName};
use caelumora_kernel::session::view::ProjectView;
use caelumora_kernel::session::view::{ChannelView, EntityView, Views};
use caelumora_security::{AccessQuestions, Verb, WRITE};
use caelumora_store::EntityStore;
use std::collections::BTreeMap;
use std::mem;
use std::sync::Arc;
use tracing::warn;

/// What the nodes and extensions of this module reach of artifacts through the kernel's `Views`:
/// their manager. The artifacts themselves are reached as every stored kind is (`Views::entity`,
/// `entities`, `deleted` with `ArtifactView`).
pub(crate) trait ArtifactViews {
    /// The one owner of artifacts, which the plugin offers as a service.
    ///
    /// # Errors
    /// `NotJoined` if the kernel was built without the plugin.
    fn artifact_manager(&self) -> ArtifactResult<&Arc<ArtifactManager>>;
}

impl ArtifactViews for Views {
    fn artifact_manager(&self) -> ArtifactResult<&Arc<ArtifactManager>> {
        self.service::<ArtifactManager>().ok_or(ArtifactError::NotJoined)
    }
}

/// The artifacts a channel's view reaches (issue 328): what was published
/// in it, from the plugin. Whether the viewer reads the channel is the
/// channel's to say (`ChannelView::reading`).
#[async_trait]
pub trait ArtifactChannelViews {
    /// The artifacts with a version published in this channel that the
    /// viewer may read, each with the versions published here alone - for
    /// a reader of the whole channel, since what was published in it is
    /// part of what was said there (issues 271, 23). Reading them goes
    /// through the artifact's list, which publishing granted the channel's
    /// participants (issue 316); the content of a version is reached by the
    /// artifact, never through the channel.
    ///
    /// # Errors
    /// `Failed` if the store cannot list them, or without the plugin.
    async fn artifacts(&self) -> ViewResult<Vec<ArtifactView>>;
}

#[async_trait]
impl ArtifactChannelViews for ChannelView {
    async fn artifacts(&self) -> ViewResult<Vec<ArtifactView>> {
        if !self.whole() {
            return Ok(Vec::new());
        }
        let (session, channel) = (self.session().id(), self.id());
        // Those with a version published here, which the store is asked for
        // alone (issue 293).
        let here = Filter::And(vec![
            Filter::eq(ArtifactField::VersionSession, session),
            Filter::eq(ArtifactField::VersionChannel, channel),
        ]);
        let views = self.views();
        let all = ArtifactView::store(views)?
            .list(views.context(), &Query::filtered(Filter::any(ArtifactField::Versions, here)))
            .await
            .map_err(|e| ViewError::failed(e, "listing the artifacts published in a channel"))?
            .items;
        // Cut to the versions published here before each is asked whether it may be read.
        let mut published = Vec::new();
        for mut artifact in all {
            artifact
                .versions
                .retain(|version| version.session_id == session && version.channel_id == channel);
            let view = ArtifactView::of(views.clone(), artifact).await;
            if !view.artifact.versions.is_empty() {
                published.push(view);
            }
        }
        Ok(published)
    }
}

/// The artifacts a project's view reaches (issue 467): what lies in it, from the plugin.
#[async_trait]
pub trait ArtifactProjectViews {
    /// The artifacts that lie in this project and the viewer may read, each with the versions
    /// they may read: a member reads every artifact - its list names the project's members -,
    /// and the versions published in the channels they took part in. The store is asked for
    /// these alone, in the viewer's name.
    ///
    /// # Errors
    /// `Failed` if the store cannot list them, or without the plugin.
    async fn artifacts(&self) -> ViewResult<Vec<ArtifactView>>;
}

#[async_trait]
impl ArtifactProjectViews for ProjectView {
    async fn artifacts(&self) -> ViewResult<Vec<ArtifactView>> {
        let lying_here = Filter::lying_within(&Scope::ProjectScope { project_id: self.id() });
        self.views().entities_where::<ArtifactView>(&Query::filtered(lying_here)).await
    }
}

#[derive(Clone)]
pub struct ArtifactView {
    views: Views,
    /// With the versions the viewer may read alone.
    artifact: Artifact,
}

#[async_trait]
impl EntityView for ArtifactView {
    type Entity = Artifact;

    fn store(views: &Views) -> ViewResult<&dyn EntityStore<Artifact>> {
        let manager =
            views.artifact_manager().map_err(|e| ViewError::failed(e, "reaching artifacts"))?;
        Ok(manager.store())
    }

    /// Their own and those shared with them by name - an entry of the artifact's list naming
    /// them, one of their roles or a team they belong to (`Views::subjects`, issues 293, 308). What
    /// they read only as a participant of a channel is found through that channel
    /// (`ArtifactChannelViews::artifacts`), so the participants of a session or channel are not
    /// named. The store is asked for these alone, in the viewer's name.
    async fn listed(views: &Views) -> ViewResult<Query<ArtifactField>> {
        let subjects = views.subjects().await?;
        let named = Filter::is_in(ArtifactField::Subject, subjects);
        Ok(Query::filtered(Filter::Or(vec![
            Filter::eq(ArtifactField::Owner, views.context().principal_id),
            Filter::any(ArtifactField::Acl, named),
        ])))
    }

    /// `artifact`, with the versions whose own list lets the viewer read them as well (issue
    /// 316).
    async fn of(views: Views, mut artifact: Artifact) -> Self {
        let context = views.context();
        let mut readable = Vec::with_capacity(artifact.versions.len());
        for version in mem::take(&mut artifact.versions) {
            if views
                .access_policy()
                .may::<Artifact>(context, Verb::Get, &artifact.version_attributes(&version))
                .await
            {
                readable.push(version);
            }
        }
        artifact.versions = readable;
        Self { views, artifact }
    }

    fn views(&self) -> &Views {
        &self.views
    }

    /// The artifact, with the versions the viewer may read alone.
    fn entity(&self) -> &Artifact {
        &self.artifact
    }
}

impl ArtifactView {
    /// The content of version `number`, if it is one the viewer may read -
    /// asked when the view was made -, with its size.
    ///
    /// # Errors
    /// `VersionNotFound` if it is no version they may read, or does not exist; `StorageGone`,
    /// `InvalidScope` for a document that could not be stored, or `Content`; `NotJoined` without
    /// the plugin.
    pub async fn content(&self, number: u32) -> ArtifactResult<(u64, ByteStream)> {
        if self.artifact.version(number).is_none() {
            return Err(ArtifactError::VersionNotFound {
                artifact: self.artifact.id,
                version: number,
            });
        }
        self.views.artifact_manager()?.content_of(&self.artifact, number).await
    }

    /// The artifact as the viewer sees it: whether they may change it or add
    /// to it, and for its owner whom it and its versions are shared with -
    /// not where its versions were published, as where artifacts are
    /// listed.
    pub async fn snapshot(&self) -> ArtifactSnapshot {
        self.snapshot_of(BTreeMap::new()).await
    }

    /// The artifact as the viewer sees it, as `snapshot`, with where its
    /// versions were published and by whom (issue 291) - where one artifact
    /// is read, since every version's channel is reached for it.
    pub async fn snapshot_with_publications(&self) -> ArtifactSnapshot {
        let mut publications = BTreeMap::new();
        for version in &self.artifact.versions {
            if let Some(publication) = self.publication(version).await {
                publications.insert(version.number, publication);
            }
        }
        self.snapshot_of(publications).await
    }

    async fn snapshot_of(
        &self,
        publications: BTreeMap<u32, PublicationSnapshot>,
    ) -> ArtifactSnapshot {
        let context = self.views.context();
        let access_policy = self.views.access_policy();
        let can_change = self.may_change().await;
        let can_write = access_policy
            .may::<Artifact>(context, Verb::Custom(&WRITE), &self.artifact.security_attributes)
            .await;
        let (mut access, mut version_access) = (Vec::new(), BTreeMap::new());
        if can_change {
            access = self.views.access_snapshots(&self.artifact.security_attributes.acl).await;
            for version in &self.artifact.versions {
                version_access
                    .insert(version.number, self.views.access_snapshots(&version.acl).await);
            }
        }
        ArtifactSnapshot {
            artifact: self.artifact.clone(),
            can_change,
            can_write,
            access,
            version_access,
            publications,
        }
    }

    /// Where `version` was published and by whom, if the viewer may read
    /// the channel - reached as every channel is (`Views::channel_of`), so
    /// that a version shared beyond it names nothing of it. A channel that
    /// cannot be read is logged and named as one the viewer may not read.
    async fn publication(&self, version: &ArtifactVersion) -> Option<PublicationSnapshot> {
        let channel = match self.views.channel_of(version.session_id, version.channel_id).await {
            Ok(reached) => reached.there()?,
            Err(e) => {
                warn!(
                    artifact = %self.artifact.id,
                    version = version.number,
                    "Where the version was published cannot be read: {e}"
                );
                return None;
            }
        };
        let published_by = match channel.participant(version.published_by).await {
            Ok(participant) => participant.name().map(Name::to_string),
            Err(_) => None,
        };
        Some(PublicationSnapshot {
            session_name: channel.session().name().to_string(),
            channel_name: channel.name().to_string(),
            published_by,
        })
    }
}

/// What a piece of work publishes as artifacts, in the name of its views' viewer: what the plugin
/// binds.
pub(crate) struct WorkArtifactPublisher {
    views: Views,
    manager: Arc<ArtifactManager>,
}

impl WorkArtifactPublisher {
    /// What the work of `views` publishes into the artifacts `manager` keeps.
    pub fn of_work(views: Views, manager: Arc<ArtifactManager>) -> Self {
        Self { views, manager }
    }
}

#[async_trait]
impl ArtifactPublisher for WorkArtifactPublisher {
    async fn publish(
        &self,
        channel: Address<Channel>,
        content: (u64, ByteStream),
        classification: &Classification,
        name: &ScopedName,
        description: Option<&str>,
    ) -> ArtifactResult<(Artifact, u32)> {
        let context = self.views.context();
        self.manager.publish(context, channel, content, classification, name, description).await
    }
}
