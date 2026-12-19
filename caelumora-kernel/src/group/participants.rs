//! `ParticipantGroups`: the groups of the participants of a session or a channel, and of the
//! members of a project, as a dependent part of its lifecycle and of its documents.
//!
//! The group of a document is:
//!
//! - made before it, so that whoever the group lets read it hears it made;
//! - deleted with its mark and restored before it;
//! - purged after its dependents;
//! - kept in step with each change of it, one who leaves a session or a channel taken out of it
//!   first.
//!
//! All of it is done in the kernel's name. The act that was permitted is the one on what the group
//! belongs to, and a session, channel or project that is there has its group there as well,
//! whatever the caller may do with groups. Each change is announced as a team's is, by the one
//! lifecycle of groups. Which group is a kind's participants' the kind says (`WithParticipants`).

use super::keep_participants;
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::Channel;
use caelumora_domain::group::{Group, GroupId};
use caelumora_domain::project::Project;
use caelumora_domain::query::Query;
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::{Holder, Holding};
use caelumora_domain::session::Session;
use caelumora_domain::store::{StoreResult, StoreResultExt};
use caelumora_entity::compensation::all_or_nothing;
use caelumora_entity::lifecycle::{DependentPart, Lifecycle};
use caelumora_security::SecurityContext;
use std::future::Future;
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

/// The groups of participants lying in the scope of a document of a kind with participants, as the
/// one dependent part of the lifecycles and the documents of all of them.
///
/// They are:
///
/// - of a session, its own and its channels';
/// - of a channel, its own;
/// - of a project, its members'.
#[derive(Debug)]
pub(crate) struct ParticipantGroups {
    /// The one lifecycle of groups.
    groups: Arc<Lifecycle<Group>>,
}

impl ParticipantGroups {
    /// The groups kept by `groups`.
    pub(super) fn new(groups: &Arc<Lifecycle<Group>>) -> Self {
        Self { groups: Arc::clone(groups) }
    }

    /// Has `removal` take `participant` out of `holder`, a session or a channel, the group of its
    /// participants letting them go first, and puts them back where `removal` fails.
    ///
    /// Letting them go first means that one removed reaches nothing by the group once the removal
    /// is stored, and that a group that cannot be written refuses the removal. Those a change adds
    /// join the group as it is stored instead (`DependentPart::follow`), since a group written
    /// first would grant one the change then refuses.
    ///
    /// The one writer of the document holds its writing meanwhile, so that nothing else in this
    /// instance changes who takes part in it in between. It is done in the kernel's name: the
    /// caller asked whether the removal is permitted, and the store asks it again as it is stored.
    ///
    /// Another instance removing them meanwhile lets the removal find them out already
    /// (`NotFound`), and puts them back into the group of a document that no longer lists them,
    /// until its participants change next. No session that runs allows it, as it runs in one
    /// instance.
    ///
    /// # Errors
    /// What writing the group reports, `removal` then not carried out; what `removal` reports, the
    /// participant then back in the group.
    pub(crate) async fn removing<H: WithParticipants, T>(
        &self,
        holder: &H,
        participant: ActorId,
        removal: impl Future<Output = StoreResult<T>>,
    ) -> StoreResult<T> {
        let group = holder.participant_group().id;
        all_or_nothing("removing someone from a session or channel", async |log| {
            if take_out(&self.groups, group, participant).await? {
                let groups = Arc::clone(&self.groups);
                log.record("letting someone go from the group of participants", async move {
                    Ok(put_back(&groups, group, participant).await?)
                });
            }
            removal.await
        })
        .await
    }
}

/// Takes `participant` out of the group `id` as it is stored (`change_stored`). Whether it held
/// them.
///
/// # Errors
/// Whatever the store reports.
async fn take_out(
    groups: &Lifecycle<Group>,
    id: GroupId,
    participant: ActorId,
) -> StoreResult<bool> {
    change_stored(groups, id, |group| {
        let held = group.has_member(participant);
        group.members.retain(|member| *member != participant);
        held
    })
    .await
}

/// Puts `participant` back into the group `id` as it is stored (`change_stored`), where taking
/// them out went ahead of a removal that failed.
///
/// # Errors
/// Whatever the store reports.
async fn put_back(groups: &Lifecycle<Group>, id: GroupId, participant: ActorId) -> StoreResult<()> {
    change_stored(groups, id, |group| {
        let joining = !group.has_member(participant);
        if joining {
            group.members.push(participant);
        }
        joining
    })
    .await
    .map(drop)
}

/// Changes the group `id` as it is stored as `change` says, which answers whether it changed it,
/// in the kernel's name, nothing else of it changed - who else joins or leaves meanwhile keeps
/// their place. Whether it changed it: not where the group is not there, deleted or never made,
/// which this restores or makes as little as it changes what `change` leaves as it is. Written
/// meanwhile elsewhere, the group is read again and changed once more (issue 492).
///
/// # Errors
/// Whatever the store reports.
async fn change_stored(
    groups: &Lifecycle<Group>,
    id: GroupId,
    mut change: impl FnMut(&mut Group) -> bool,
) -> StoreResult<bool> {
    let store = groups.store();
    let system = SecurityContext::system();
    loop {
        let Some(mut group) = store.get(&system, id).await.optional()? else {
            return Ok(false);
        };
        if !change(&mut group) {
            return Ok(false);
        }
        if store.update(&system, &mut group).await.written()?.is_some() {
            return Ok(true);
        }
    }
}

#[async_trait]
impl<H: WithParticipants> DependentPart<H> for ParticipantGroups {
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
