//! `ParticipantGroups`: the groups of the participants of a session or a channel, and of the
//! members of a project, as a companion of its lifecycle (issues 348, 467, 639) - made before it,
//! so that whoever the group lets read it hears it made, deleted with its mark, restored before
//! it, purged after what lies behind it, all in the kernel's name: the act that was permitted is
//! the one on what the group belongs to, and a session, channel or project that is there has its
//! group there as well, whatever the caller may do with groups. Each change is announced as a
//! team's is (issue 319), by the one lifecycle of groups.

use super::keep_participants;
use crate::compensation::all_or_nothing;
use crate::lifecycle::{Companion, Lifecycle};
use async_trait::async_trait;
use caelumora_domain::group::Group;
use caelumora_domain::query::Query;
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::{Holder, LiesIn};
use caelumora_domain::store::StoreResult;
use caelumora_security::SecurityContext;
use std::sync::Arc;

/// The groups of participants lying in the scope of a document of kind `H` - of a session, its own
/// and its channels'; of a channel, its own; of a project, its members' -, as a companion of the
/// lifecycle of `H`.
pub(crate) struct ParticipantGroups<H> {
    /// The one lifecycle of groups.
    groups: Arc<Lifecycle<Group>>,
    /// The group of a document's participants as it is now (`Group::of_session`, …), which lies in
    /// the scope the document holds.
    group_of: fn(&H) -> Group,
}

impl<H> ParticipantGroups<H> {
    /// The groups kept by `groups`, the group of a document's participants being `group_of` it.
    pub(crate) fn new(groups: &Arc<Lifecycle<Group>>, group_of: fn(&H) -> Group) -> Self {
        Self { groups: Arc::clone(groups), group_of }
    }
}

#[async_trait]
impl<H: Holder> Companion<H> for ParticipantGroups<H> {
    /// Stores the group of `holder`'s participants as they are (`keep_participants`): made, or
    /// restored if it was left deleted, announced so.
    async fn make(&self, holder: &H) -> StoreResult<()> {
        keep_participants(&self.groups, (self.group_of)(holder)).await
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
        let group = (self.group_of)(holder);
        if (self.group_of)(had).members == group.members {
            return Ok(());
        }
        keep_participants(&self.groups, group).await
    }

    /// Removes the group of `holder`'s participants for good; those of a session's channels go
    /// with the channels.
    async fn purge(&self, holder: &H) -> StoreResult<()> {
        self.groups.purge_for_good((self.group_of)(holder).id).await.map(drop)
    }
}
