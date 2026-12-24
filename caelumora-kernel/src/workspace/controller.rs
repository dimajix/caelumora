//! `WorkspaceController`: the one writer of a live workspace in this instance, with its storage.

use crate::workspace::require_classification;
use crate::workspace::storage::WorkspaceStorage;
use async_trait::async_trait;
use caelumora_api::error::StorageGone;
use caelumora_api::workspace::files::{WorkspaceFiles, WorkspaceFilesReader};
use caelumora_api::workspace::shell::Shell;
use caelumora_api::workspace::{WorkspaceError, WorkspaceResult};
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::{Channel, ChannelId};
use caelumora_domain::confidentiality::{Classification, Place, Reading};
use caelumora_domain::privacy::SessionPrivacy;
use caelumora_domain::scope::Scope;
use caelumora_domain::security::{AclEntry, Grant, Subject};
use caelumora_domain::session::Session;
use caelumora_domain::store::{StoreResult, StoreResultExt};
use caelumora_domain::workspace::{Workspace, WorkspaceId, WorkspaceUpdateEvent};
use caelumora_entity::controller::{ControllerLoader, SharedController};
use caelumora_entity::document::{LiveDocument, NamedGroups};
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_factory::NamedBackends;
use caelumora_security::confidentiality::{channel_reading, ReadingBasis};
use caelumora_security::{AccessQuestions, Policies, SecurityContext, Verb, WRITE};
use std::sync::Arc;
use tracing::warn;
use uuid::Uuid;

/// The scope of the shell a workspace has in channel `id`: a process is its channel's.
pub(crate) fn scope_of(id: ChannelId) -> String {
    id.to_string()
}

/// The channel the scope `scope` is the scope of; `None` for one that is no channel's.
pub(crate) fn channel_of(scope: &str) -> Option<ChannelId> {
    scope.parse::<Uuid>().ok().map(ChannelId::from)
}

/// The live workspace in this instance (issue 344), shared by everything that uses it - a workspace
/// of its owner's or the global scope may be attached to several sessions, and is used directly
/// too: the one writer of what it is - its name, its description, its classification and its access
/// list -, and what hands out its files to whoever may use them, directly or in a channel of a
/// session it is attached to (issue 251, decision 10). Making, deleting, restoring and purging it
/// are the `WorkspaceManager`'s.
///
/// In a channel, it is asked of the session and the channel as the caller
/// gives them - live from a running session, as stored otherwise -, and
/// read itself as stored now: an operation in a channel relies on nothing
/// its caller reached before (issue 296).
///
/// Every change reaches the workspace first as the views reach it - by the
/// store, in the caller's name -, so that whoever does not reach it learns
/// nothing else of it, and is applied to it as stored: a change made
/// elsewhere may not have reached the live copy yet, an access list never
/// does by its announcement.
#[derive(Debug)]
pub struct WorkspaceController {
    workspace: LiveDocument<Workspace>,
    /// The storage the workspace's files lie in; none if it is no longer
    /// configured.
    storage: Option<Arc<dyn WorkspaceStorage>>,
    /// Who may read a session and the workspace in a channel, and what may flow where and who is
    /// cleared for what. Who may change its files is asked of its document (`WriteWorkspace`).
    policies: Policies,
}

impl WorkspaceController {
    /// The writer of the live `workspace`, whose files lie in `storage`, used as `policies` let.
    ///
    /// The instance holds one controller per workspace, kept by its kind's `SharedControllers`.
    fn new(
        workspace: LiveDocument<Workspace>,
        storage: Option<Arc<dyn WorkspaceStorage>>,
        policies: Policies,
    ) -> Self {
        Self { workspace, storage, policies }
    }

    /// The workspace as it is now: a snapshot, to be read or handed on to an operation - not to be
    /// kept, since it does not follow later changes.
    pub fn load(&self) -> Arc<Workspace> {
        self.workspace.load()
    }

    pub fn id(&self) -> WorkspaceId {
        *self.workspace.address()
    }

    /// Whether its storage has a shell - asked of its storage, without reaching one; `false` for a
    /// storage no longer configured.
    pub fn has_shell(&self) -> bool {
        self.storage.as_ref().is_some_and(|storage| storage.has_shell())
    }

    /// Its files to read, for whoever `ctx` acts for to read directly, wherever they act (issue
    /// 23): reached as the views reach it, through a reader of its files, which changes nothing
    /// (issue 516).
    ///
    /// # Errors
    /// `NotFound` if they do not reach it, so that nothing can be probed; `StorageGone`; a
    /// `StorageError` of reaching its place; or whatever else the store reports.
    pub async fn reader(
        &self,
        ctx: &SecurityContext,
    ) -> WorkspaceResult<Arc<dyn WorkspaceFilesReader>> {
        let workspace = self.reached(ctx).await?;
        Ok(self.made(&workspace).await?)
    }

    /// Its files, for whoever `ctx` acts for to change them directly, wherever they act: reached as
    /// the views reach it, if its list lets them change them (`WriteWorkspace`).
    ///
    /// # Errors
    /// As `reader`, and `ReadOnly` if they may not change its files.
    pub async fn files(&self, ctx: &SecurityContext) -> WorkspaceResult<Arc<dyn WorkspaceFiles>> {
        let workspace = self.reached(ctx).await?;
        self.require_write(ctx, &workspace).await?;
        self.made(&workspace).await
    }

    /// The files of `workspace`, handed out by its storage.
    async fn made(&self, workspace: &Workspace) -> WorkspaceResult<Arc<dyn WorkspaceFiles>> {
        Ok(self.storage(workspace)?.files_for(self.id()).await?)
    }

    /// The workspace, if the caller of `ctx` may use it in `channel` of `session` (issue 251,
    /// decision 10): it is the session's, the channel is the session's and uses it, the caller is
    /// one of its current participants, its access list lets `ctx` read it (`GetWorkspace`, issue
    /// 23) and the workspace and the channel flow both ways - asked as the policy asks what an
    /// actor puts into a channel (`ConfidentialityPolicy::may_publish`). `None` otherwise, also
    /// when the workspace is gone, without saying which of them failed. Whether the caller may read
    /// the session and the channel is not asked here: whoever gives them reached them (`files_in`,
    /// the views).
    ///
    /// The workspace is read in the system's name, and whether the caller may read it is asked here
    /// of the access policy, not by the store: the store would also ask their clearance for its
    /// classification, for which the flow both ways stands here.
    ///
    /// # Errors
    /// Whatever reading the workspace reports, other than its absence.
    pub async fn usable_in(
        &self,
        ctx: &SecurityContext,
        session: &Session,
        channel: &Channel,
    ) -> WorkspaceResult<Option<Workspace>> {
        let takes_part = channel.lists(ctx.caller_id);
        if session.workspace != Some(self.id())
            || channel.session_id != session.id
            || !channel.uses_workspace
            || !takes_part
        {
            return Ok(None);
        }
        let Some(workspace) =
            self.workspace.reached(&SecurityContext::system()).await.optional()?
        else {
            warn!(
                session = %session.id,
                workspace = %self.id(),
                "The workspace attached to a session is gone"
            );
            return Ok(None);
        };
        if !workspace.name.scope.admits(&Scope::SessionScope { session_id: session.id }) {
            warn!(
                session = %session.id,
                workspace = %self.id(),
                "A workspace of another session's scope is attached to a session"
            );
            return Ok(None);
        }
        if !self
            .policies
            .access_policy()
            .may::<Workspace>(ctx, Verb::Get, &workspace.security_attributes)
            .await
        {
            return Ok(None);
        }
        let (inside, outside) = (&workspace.classification, &channel.classification);
        let flows = self.policies.confidentiality().may_publish(ctx, inside, outside)
            && self.policies.confidentiality().may_publish(ctx, outside, inside);
        Ok(flows.then_some(workspace))
    }

    /// The workspace and its files to read, through a reader that changes nothing, if whoever `ctx`
    /// acts for may use it in `channel` of `session` (issue 296), as `usable_in_channel` asks.
    ///
    /// # Errors
    /// What `usable_in_channel` reports, `StorageGone`, or a `StorageError` of reaching its place.
    pub async fn reader_in(
        &self,
        ctx: &SecurityContext,
        session: &Session,
        channel: &Channel,
    ) -> WorkspaceResult<(Workspace, Arc<dyn WorkspaceFilesReader>)> {
        let workspace = self.usable_in_channel(ctx, session, channel, Grant::Read).await?;
        let reader = self.made(&workspace).await?;
        Ok((workspace, reader))
    }

    /// The workspace and its files, to change them, if whoever `ctx` acts for may change them in
    /// `channel` of `session`, as `usable_in_channel` asks (`WriteWorkspace`).
    ///
    /// # Errors
    /// As `reader_in`, and `ReadOnly` if they may not change its files.
    pub async fn files_in(
        &self,
        ctx: &SecurityContext,
        session: &Session,
        channel: &Channel,
    ) -> WorkspaceResult<(Workspace, Arc<dyn WorkspaceFiles>)> {
        let workspace = self.usable_in_channel(ctx, session, channel, Grant::Write).await?;
        let files = self.made(&workspace).await?;
        Ok((workspace, files))
    }

    /// The workspace and its shell as `channel` sees it - the processes started in that channel
    /// alone (issues 251, 296) -, if whoever `ctx` acts for may change its files there, as
    /// `files_in` asks; no shell where its storage gives none. The one place that makes a channel
    /// the scope of a shell.
    ///
    /// # Errors
    /// What `files_in` reports.
    pub async fn shell_in(
        &self,
        ctx: &SecurityContext,
        session: &Session,
        channel: &Channel,
    ) -> WorkspaceResult<(Workspace, Option<Arc<dyn Shell>>)> {
        let workspace = self.usable_in_channel(ctx, session, channel, Grant::Write).await?;
        let shell = self.storage(&workspace)?.shell_for(self.id(), &scope_of(channel.id)).await?;
        Ok((workspace, shell))
    }

    /// The workspace, if whoever `ctx` acts for may use it in `channel` of `session` for what
    /// `need` asks: if they may read the session (`GetSession`) and the channel as a whole
    /// (`confidentiality::channel_reading`), it is usable there (`usable_in`), and, to change its
    /// files, its list lets them (`WriteWorkspace`). An agent reads the channel from the one it
    /// acts in, a user by their roles; who reads only what of it was released acts nowhere in it.
    ///
    /// # Errors
    /// `NotUsableInChannel` if they may not use it there, `ReadOnly` if they
    /// may not change its files where `need` asks to, or what the store
    /// reports.
    pub async fn usable_in_channel(
        &self,
        ctx: &SecurityContext,
        session: &Session,
        channel: &Channel,
        need: Grant,
    ) -> WorkspaceResult<Workspace> {
        if !self
            .policies
            .access_policy()
            .may::<Session>(ctx, Verb::Get, &session.security_attributes)
            .await
        {
            return Err(WorkspaceError::NotUsableInChannel);
        }
        let at = Place::of(channel, SessionPrivacy::of(session));
        // An agent uses the workspace only in the channel it acts in (`ParticipantRuntime`), and so
        // reads it from there.
        let agent = matches!(ctx.caller_id, ActorId::Agent(_));
        let basis = ReadingBasis::of(agent.then_some(&at));
        if channel_reading(&self.policies, ctx, &channel.security_attributes, &at, basis).await
            != Some(Reading::Whole)
        {
            return Err(WorkspaceError::NotUsableInChannel);
        }
        let workspace = self
            .usable_in(ctx, session, channel)
            .await?
            .ok_or(WorkspaceError::NotUsableInChannel)?;
        if need == Grant::Write {
            self.require_write(ctx, &workspace).await?;
        }
        Ok(workspace)
    }

    /// Renames the workspace on behalf of `ctx` (`UpdateWorkspace`, asked by the store), as every
    /// kind is renamed (`Writing::rename`, issue 638).
    ///
    /// # Errors
    /// `NotFound` if the caller does not reach it, `StoreError::Invalid` if the name is no name,
    /// `NameTaken` if another of its kind has it in its scope, otherwise whatever the store
    /// reports, `PermissionDenied` included; it is then unchanged.
    pub async fn set_name(&self, ctx: &SecurityContext, name: &str) -> WorkspaceResult<()> {
        Ok(self.workspace.write(ctx).await.rename(name).await?)
    }

    /// Says what the workspace holds, on behalf of `ctx` (`UpdateWorkspace`, asked by the store),
    /// as every kind is described (`Writing::describe`, issue 638); `None` or empty takes it away.
    ///
    /// # Errors
    /// `NotFound` if the caller does not reach it, `StoreError::Invalid` if the description does
    /// not fit, otherwise whatever the store reports, `PermissionDenied` included; it is then
    /// unchanged.
    pub async fn set_description(
        &self,
        ctx: &SecurityContext,
        description: Option<&str>,
    ) -> WorkspaceResult<()> {
        Ok(self.workspace.write(ctx).await.describe(description).await?)
    }

    /// Reclassifies the workspace as a whole on behalf of `ctx`: lowering releases every file in
    /// it. Reached as the views reach it, the classification validated and its flow asked - which
    /// tells the caller nothing of others (issue 312) -, then stored, which is where the permission
    /// is checked (`UpdateWorkspace`), taken over live and announced. Its owner must be cleared for
    /// the new classification; which channels may use it follows at their next use.
    ///
    /// # Errors
    /// `NotFound` if the caller does not reach it, `StorageGone` if its storage is no longer
    /// configured, `ClassificationRefused`, `StorageNotCleared` or `NotCleared`, or whatever the
    /// store reports.
    pub async fn set_classification(
        &self,
        ctx: &SecurityContext,
        classification: Classification,
    ) -> WorkspaceResult<()> {
        let mut writing = self.workspace.write(ctx).await;
        let workspace = writing.reached().await?;
        let storage = self.storage(&workspace)?;
        require_classification(
            self.policies.confidentiality().as_ref(),
            ctx,
            &workspace.storage,
            storage.as_ref(),
            &classification,
        )?;
        let event = WorkspaceUpdateEvent::ClassificationChanged(classification);
        let workspace = writing.apply(&event).await?;
        writing.announce_update(&event, &workspace);
        Ok(())
    }

    /// Gives the workspace the access list `acl` (issue 23) on behalf of `ctx`, as every access
    /// change is made (`Writing::change_access`): reached as the views reach it and its owner's act
    /// asked (`UpdateWorkspace`) before anything of the list is - each group the list newly names
    /// read, who names one must read it (issue 286) -, then stored, where the store asks the act
    /// again: whether the caller reads a group tells them nothing of others (issue 312). Announced
    /// without the list, which only its owner sees.
    ///
    /// # Errors
    /// `NotFound` if the caller does not reach it, a `StoreError` -
    /// `PermissionDenied` for anyone but its owner, `Validation` for an
    /// entry that names an agent, the system or nobody, or a group the
    /// caller cannot read.
    pub async fn set_access(
        &self,
        ctx: &SecurityContext,
        acl: Vec<AclEntry>,
    ) -> WorkspaceResult<()> {
        Ok(self.workspace.write(ctx).await.set_access(acl).await?)
    }

    /// Shares the workspace with `subject` as far as `grant` reaches, on behalf of `ctx`: an entry
    /// added to its access list, unless one already grants `subject` as much - one that grants less
    /// is widened; who may not change the workspace is refused also where nothing would change.
    ///
    /// # Errors
    /// As [`Self::set_access`].
    pub async fn share(
        &self,
        ctx: &SecurityContext,
        subject: Subject,
        grant: Grant,
    ) -> WorkspaceResult<()> {
        Ok(self.workspace.write(ctx).await.share(subject, grant).await?)
    }

    /// The workspace as `ctx` reaches it, as stored now: read and cleared
    /// for, by the store (issues 304, 322).
    ///
    /// # Errors
    /// `NotFound` if they do not reach it, or whatever else the store
    /// reports.
    async fn reached(&self, ctx: &SecurityContext) -> WorkspaceResult<Workspace> {
        self.workspace.reached(ctx).await.map_err(WorkspaceError::from)
    }

    /// Requires that whoever `ctx` acts for may change the files of `workspace`, this one as they
    /// reached it (`WriteWorkspace`, asked by its document).
    ///
    /// # Errors
    /// `ReadOnly` if they may not.
    async fn require_write(
        &self,
        ctx: &SecurityContext,
        workspace: &Workspace,
    ) -> WorkspaceResult<()> {
        let read_only = |refused| WorkspaceError::ReadOnly { id: workspace.id, refused };
        self.workspace.require(ctx, &WRITE, workspace, read_only).await
    }

    /// The storage `workspace` - this one, as reached - lies in.
    ///
    /// # Errors
    /// `StorageGone` if it is no longer configured.
    fn storage(&self, workspace: &Workspace) -> WorkspaceResult<&Arc<dyn WorkspaceStorage>> {
        Ok(self.storage.as_ref().ok_or_else(|| StorageGone(workspace.storage.clone()))?)
    }
}

#[async_trait]
impl SharedController for WorkspaceController {
    type Document = Workspace;
    type Shown = Workspace;

    fn id(&self) -> WorkspaceId {
        WorkspaceController::id(self)
    }

    fn shown(&self) -> Arc<Workspace> {
        self.load()
    }

    fn is_deleted(&self) -> bool {
        self.workspace.is_deleted()
    }

    async fn reload(&self) -> StoreResult<()> {
        self.workspace.take_stored().await
    }
}

/// What the workspaces' controllers are made of: their lifecycle, whose documents they are, the
/// storages of their files, the policies they ask, and the groups their access lists name.
pub(super) struct WorkspaceLoader {
    workspaces: Arc<Lifecycle<Workspace>>,
    storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
    policies: Policies,
    groups: Arc<dyn NamedGroups>,
}

impl WorkspaceLoader {
    /// The loader of the workspaces of `workspaces`, whose live documents it makes, their files in
    /// `storages`, asking `policies`.
    ///
    /// `groups` tells of the groups their lists name.
    pub fn new(
        workspaces: Arc<Lifecycle<Workspace>>,
        storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
        policies: &Policies,
        groups: Arc<dyn NamedGroups>,
    ) -> Self {
        Self { workspaces, storages, policies: policies.clone(), groups }
    }
}

#[async_trait]
impl ControllerLoader<WorkspaceController> for WorkspaceLoader {
    /// With its storage, if that is still configured.
    async fn load(&self, id: WorkspaceId) -> StoreResult<WorkspaceController> {
        let workspace = self.workspaces.store().get(&SecurityContext::system(), id).await?;
        let storage = self.storages.get(&workspace.storage).cloned();
        let document = self.workspaces.live(workspace, Arc::clone(&self.groups));
        Ok(WorkspaceController::new(document, storage, self.policies.clone()))
    }
}
