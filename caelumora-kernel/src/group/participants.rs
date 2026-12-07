//! `ParticipantGroups`: the groups of the participants of a session or a channel, and of the
//! members of a project, as a companion of its lifecycle and of its documents (issues 348, 467,
//! 639, 677) - made before it, so that whoever the group lets read it hears it made, deleted with
//! its mark, restored before it, purged after what lies behind it, kept in step with each change of
//! it, all in the kernel's name: the act that was permitted is the one on what the group belongs
//! to, and a session, channel or project that is there has its group there as well, whatever the
//! caller may do with groups. Each change is announced as a team's is (issue 319), by the one
//! lifecycle of groups. Which group is a kind's participants' the kind says (`WithParticipants`).

use super::keep_participants;
use crate::compensation::all_or_nothing;
use crate::lifecycle::{Companion, Lifecycle};
use async_trait::async_trait;
use caelumora_domain::channel::Channel;
use caelumora_domain::group::Group;
use caelumora_domain::project::Project;
use caelumora_domain::query::Query;
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::{Holder, LiesIn};
use caelumora_domain::session::Session;
use caelumora_domain::store::StoreResult;
use caelumora_security::SecurityContext;
use std::sync::Arc;

/// A kind whose documents keep a group of who takes part in them, which an access list names - a
/// session, a channel, a project (issues 286, 467).
pub(crate) trait WithParticipants: Holder {
    /// The group of its participants as they are now, lying in the scope it holds.
    fn participant_group(&self) -> Group;
}

impl WithParticipants for Session {
    fn participant_group(&self) -> Group {
        Group::of_session(self)
    }
}

impl WithParticipants for Channel {
    fn participant_group(&self) -> Group {
        Group::of_channel(self)
    }
}

/// A project's members are the group of who takes part in it.
impl WithParticipants for Project {
    fn participant_group(&self) -> Group {
        Group::of_project(self)
    }
}

/// The groups of participants lying in the scope of a document of a kind with participants - of a
/// session, its own and its channels'; of a channel, its own; of a project, its members' -, as the
/// one companion of the lifecycles and the documents of all of them.
#[derive(Debug)]
pub(super) struct ParticipantGroups {
    /// The one lifecycle of groups.
    groups: Arc<Lifecycle<Group>>,
}

impl ParticipantGroups {
    /// The groups kept by `groups`.
    pub(super) fn new(groups: &Arc<Lifecycle<Group>>) -> Self {
        Self { groups: Arc::clone(groups) }
    }
}

#[async_trait]
impl<H: WithParticipants> Companion<H> for ParticipantGroups {
    /// Stores the group of `holder`'s participants as they are (`keep_participants`): made, or
    /// restored if it was left deleted, announced so.
    async fn make(&self, holder: &H) -> StoreResult<()> {
        keep_participants(&self.groups, holder.participant_group()).await
    }

    /// Deletes the groups lying in `holder`'s scope, marked with `removal`, its mark (issue 469):
    /// all of them or, if one fails, none - those deleted before are restored again. One deleted
    /// meanwhile by another - with a channel, say - is not this deletion's.
    async fn delete(&self, holder: &H, removal: &Removal) -> StoreResult<()> {
        let system = SecurityContext::system();
        let lying_in = Query::filtered(Group::lying_in(holder));
        let groups = self.groups.store().list(&system, &lying_in).await?.items;
        all_or_nothing("deleting the groups of participants", async |log| {
            for group in groups {
                if self.groups.delete(&system, &group, removal).await? {
                    let lifecycle = Arc::clone(&self.groups);
                    log.record("deleting a group of participants", async move {
                        let system = SecurityContext::system();
                        Ok(lifecycle.restore(&system, group.id).await.map(drop)?)
                    });
                }
            }
            Ok(())
        })
        .await
    }

    /// Restores the groups lying in `holder`'s scope that carry `removal` - deleted with it, not
    /// with a channel deleted before it (issue 469): all of them or, if one fails, none - those
    /// restored before are marked again with `removal`.
    async fn restore(&self, holder: &H, removal: &Removal) -> StoreResult<()> {
        let system = SecurityContext::system();
        let store = self.groups.store();
        let lying_in = Query::filtered(Group::lying_in(holder));
        let groups = store.list_deleted_with(&system, removal.id, &lying_in).await?.items;
        all_or_nothing("restoring the groups of participants", async |log| {
            for group in groups {
                let restored = self.groups.restore(&system, group.id).await?;
                let (lifecycle, removal) = (Arc::clone(&self.groups), removal.clone());
                log.record("restoring a group of participants", async move {
                    let system = SecurityContext::system();
                    Ok(lifecycle.delete(&system, &restored, &removal).await.map(drop)?)
                });
            }
            Ok(())
        })
        .await
    }

    /// Lets the group of `holder`'s participants follow them where the change of `had` into
    /// `holder` changed them (`keep_participants`): its participants' change was permitted and is
    /// stored. Corrected by the next change of the participants, which derives the group anew,
    /// where it fails.
    async fn follow(&self, had: &H, holder: &H) -> StoreResult<()> {
        let group = holder.participant_group();
        if had.participant_group().members == group.members {
            return Ok(());
        }
        keep_participants(&self.groups, group).await
    }

    /// Removes the group of `holder`'s participants for good; those of a session's channels go
    /// with the channels.
    async fn purge(&self, holder: &H) -> StoreResult<()> {
        self.groups.purge_for_good(holder.participant_group().id).await.map(drop)
    }
}
