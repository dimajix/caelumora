//! What the policy learns of actors from the store (issues 23, 286): the
//! group an access list names, with who belongs to it.

use crate::EntityStore;
use async_trait::async_trait;
use caelumora_domain::group::{Group, GroupId};
use caelumora_security::{Memberships, SecurityContext};
use std::sync::{Arc, Weak};

/// `Memberships` read from the store of groups in the system's name, each time - the one group
/// asked about, never a scan.
///
/// The store holds the policy, the policy these, so the store is held weakly. Once the store is
/// gone, nobody is a member of anything - the policy refuses rather than grants.
#[derive(Debug)]
pub struct StoreMemberships {
    store: Weak<dyn EntityStore<Group>>,
}

impl StoreMemberships {
    /// The memberships read from `store`.
    pub fn over(store: &Arc<dyn EntityStore<Group>>) -> Self {
        Self { store: Arc::downgrade(store) }
    }

    fn store(&self) -> Option<Arc<dyn EntityStore<Group>>> {
        let store = self.store.upgrade();
        if store.is_none() {
            tracing::error!("Memberships were asked for once the store of groups was gone");
        }
        store
    }
}

#[async_trait]
impl Memberships for StoreMemberships {
    async fn group(&self, id: GroupId) -> Option<Group> {
        // Also one that was deleted: who belonged to it does not change with that, and the
        // participants of a deleted session or channel are told of the deletion.
        let store = self.store()?;
        store.get_kept(&SecurityContext::system(), id).await.unwrap_or_else(|e| {
            tracing::warn!("Cannot read who belongs to group {id}; nobody counts as a member: {e}");
            None
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EntityStores, Persistence};
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_security::Policies;

    #[tokio::test]
    async fn a_group_is_read_also_once_it_was_deleted() {
        let alice = ActorId::User(UserId::new());
        let bob = ActorId::User(UserId::new());
        let mut team = Group {
            members: vec![bob],
            ..Group::team(ScopedName::new("project", Default::default()).unwrap(), alice)
        };
        let store =
            EntityStores::open(&Persistence::in_memory(Policies::permitting_all())).unwrap().groups;
        let memberships = StoreMemberships::over(&store);
        store.create(&SecurityContext::system(), &mut team).await.unwrap();
        let kept = memberships.group(team.id).await.expect("the group");
        assert_eq!((kept.members, kept.record.deleted()), (vec![bob], None));
        assert!(memberships.group(GroupId::new()).await.is_none(), "none that does not exist");
        store
            .delete(&SecurityContext::system(), team.id, &Removal::now(ActorId::System))
            .await
            .unwrap();
        let deleted = memberships.group(team.id).await.expect("the deleted group");
        assert_eq!(deleted.members, [bob], "who belonged to what was deleted still did");
        assert!(deleted.record.deleted().is_some(), "and that it was deleted is said");
        drop(store);
        assert!(memberships.group(team.id).await.is_none(), "none once the store is gone");
    }
}
