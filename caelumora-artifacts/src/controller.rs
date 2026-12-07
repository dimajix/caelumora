//! `ArtifactController`: the one writer of an artifact's attributes (issue 677) - what it says it
//! is, who may read and change it, and the versions published of it -, writing it as stored, since
//! nothing holds an artifact live (`StoredDocument`). Its manager makes, deletes, restores and
//! purges artifacts, and hands their controllers out.

use crate::artifact::{Artifact, ArtifactUpdateEvent, ArtifactVersion, VersionAccess};
use crate::extension::ArtifactResult;
use caelumora_domain::event::GlobalEvent;
use caelumora_domain::security::AclEntry;
use caelumora_domain::store::{StoreError, Stored};
use caelumora_kernel::controller::StoredDocument;
use caelumora_security::{AccessPolicy, ActionType, Enforcement, SecurityContext, WRITE};
use std::sync::Arc;

/// The writer of one artifact, as stored: each change begun from the artifact as stored, then
/// stored - which is where the store asks its verb -, and announced.
#[derive(Debug)]
pub struct ArtifactController {
    document: StoredDocument<Artifact>,
    /// Who may add a version (`WriteArtifact`), asked by the controller itself, since it adds it
    /// in the kernel's name.
    access_policy: Arc<dyn AccessPolicy>,
}

impl ArtifactController {
    /// The writer of `document`, whose versions are added as `access_policy` lets.
    pub(crate) fn new(
        document: StoredDocument<Artifact>,
        access_policy: Arc<dyn AccessPolicy>,
    ) -> Self {
        Self { document, access_policy }
    }

    /// Says what the artifact is; `None` or empty takes it away (`UpdateArtifact`, its owner's
    /// act, asked by the store), announced as every kind's description is (issue 638).
    ///
    /// # Errors
    /// `NotFound` if `ctx` does not reach it, or whatever the store reports - `Invalid` for a
    /// description that does not fit, `PermissionDenied` among it.
    pub async fn set_description(
        &self,
        ctx: &SecurityContext,
        description: Option<&str>,
    ) -> ArtifactResult<()> {
        self.document.write(ctx).await?.describe(description).await?;
        Ok(())
    }

    /// Gives the artifact the access list `acl` on behalf of `ctx`, as every change of the lists
    /// someone asks for is made (`Writing::change_access`): reached as `ctx` reaches it, each group
    /// the list newly names read, since who names one must read it (issue 286), then stored, which
    /// is where its owner's act is asked (`UpdateArtifact`) - whether the caller reads a group
    /// tells them nothing of others (issue 312) -, and announced without the list, which only its
    /// owner sees. Whom the list newly names reads its versions as `versions` says
    /// (`Artifact::set_acl`), as `setfacl -R` hands an entry on to a directory's files (issue 339).
    ///
    /// # Errors
    /// `NotFound` if `ctx` does not reach it, or what the store reports - `PermissionDenied`,
    /// `Validation` for an entry that names an agent, the system or nobody, or a group the caller
    /// cannot read.
    pub async fn set_access(
        &self,
        ctx: &SecurityContext,
        acl: Vec<AclEntry>,
        versions: VersionAccess,
    ) -> ArtifactResult<()> {
        let mut writing = self.document.write(ctx).await?;
        writing.change_access(|artifact| artifact.set_acl(&acl, versions)).await?;
        Ok(())
    }

    /// Requires that `ctx` may add a version to `artifact` - this artifact, as read by whoever
    /// asks (`WriteArtifact`): asked by `add_version`, and ahead of it by whoever publishes a
    /// version, before anything is kept.
    ///
    /// # Errors
    /// `PermissionDenied` if they may not.
    pub(crate) async fn require_adding(
        &self,
        ctx: &SecurityContext,
        artifact: &Artifact,
    ) -> ArtifactResult<()> {
        let adding = ActionType::custom(Artifact::KIND, &WRITE, &artifact.security_attributes);
        self.access_policy.require(ctx, adding, StoreError::PermissionDenied).await?;
        Ok(())
    }

    /// Adds `version` as the artifact's next, on behalf of `ctx`, who may add one
    /// (`WriteArtifact`) - asked ahead by whoever publishes it, asked again here -, and need not
    /// own the artifact: written in the kernel's name, whom the version's list names let read the
    /// artifact - the participants of the channel it was published in (`Artifact::add_version`,
    /// issue 316). Begun from the
    /// artifact as stored, so that a version published meanwhile comes before it; announced to
    /// whoever reads the artifact and the version (`Artifact::part_announced`). Answers the
    /// artifact as written, and the version's number.
    ///
    /// # Errors
    /// `NotFound` if the artifact went, `PermissionDenied` if `ctx` may not add a version, or
    /// whatever else the store reports.
    pub(crate) async fn add_version(
        &self,
        ctx: &SecurityContext,
        version: ArtifactVersion,
    ) -> ArtifactResult<(Arc<Artifact>, u32)> {
        let system = SecurityContext::system();
        let mut writing = self.document.write(&system).await?;
        self.require_adding(ctx, &writing.current()).await?;
        let (number, artifact) =
            writing.change(|artifact| Ok(artifact.add_version(version.clone()))).await?;
        let published = ArtifactUpdateEvent::VersionPublished(number);
        writing.announce(GlobalEvent::updated::<Artifact>(&artifact.id, &published), &artifact);
        Ok((artifact, number))
    }
}
