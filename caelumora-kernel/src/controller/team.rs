//! `TeamController`: the one writer of a team's attributes (issue 677), its name and its members,
//! writing it as stored, since nothing holds a team live (`StoredDocument`). The `GroupManager`
//! makes, deletes, restores and purges teams; the `ControllerManager` hands their controllers out.

use super::document::StoredDocument;
use crate::group::{existing_users, GroupError, GroupResult};
use caelumora_domain::actor::ActorId;
use caelumora_domain::event::GlobalEvent;
use caelumora_domain::group::{Group, GroupUpdateEvent};
use caelumora_domain::security::Subject;
use caelumora_domain::store::{StoreError, Stored};
use caelumora_domain::user::{User, UserId};
use caelumora_security::{AccessPolicy, ActionType, Enforcement, SecurityContext};
use caelumora_store::EntityStore;
use std::fmt;
use std::sync::Arc;

/// The writer of one team, as stored: each change begun from the team as stored, then stored -
/// which is where the store asks its verb (`UpdateGroup`) -, and announced to whoever reads it,
/// before and after.
pub struct TeamController {
    team: StoredDocument<Group>,
    /// The users, whether each member named exists is asked of, in the kernel's name.
    users: Arc<dyn EntityStore<User>>,
    /// Asked whether the caller may change the team before anything of others is asked (issue
    /// 312).
    access_policy: Arc<dyn AccessPolicy>,
}

impl fmt::Debug for TeamController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TeamController").field("team", &self.team).finish_non_exhaustive()
    }
}

impl TeamController {
    /// The writer of `team`, whose members are looked up in `users` and whose changes
    /// `access_policy` is asked of ahead.
    pub(super) fn new(
        team: StoredDocument<Group>,
        users: Arc<dyn EntityStore<User>>,
        access_policy: Arc<dyn AccessPolicy>,
    ) -> Self {
        Self { team, users, access_policy }
    }

    /// Renames the team `name` on behalf of `ctx` (`UpdateGroup`), as every kind is renamed
    /// (`Writing::rename`, issue 638).
    ///
    /// # Errors
    /// `NotFound` if `ctx` does not reach it, or what the store reports - `Invalid` for a name
    /// that is none, `NameTaken`, `PermissionDenied` among it.
    pub async fn set_name(&self, ctx: &SecurityContext, name: &str) -> GroupResult<()> {
        self.team.write(ctx).await?.rename(name).await?;
        Ok(())
    }

    /// Makes `members` the members of the team, on behalf of `ctx`: reached as the views reach it,
    /// then asked whether they may change it (`UpdateGroup`) before whether each member exists is
    /// asked in the kernel's name (issue 312), then stored, where the store asks it again. Who is
    /// no longer among them no longer reads what was shared with it, and learns so.
    ///
    /// # Errors
    /// `UnknownMember` for a user that does not exist; `NotFound` if `ctx` does not reach it,
    /// otherwise what the store reports, `PermissionDenied` among it.
    pub async fn set_members(
        &self,
        ctx: &SecurityContext,
        members: Vec<UserId>,
    ) -> GroupResult<()> {
        let mut writing = self.team.write(ctx).await?;
        let team = writing.reached().await?;
        let changing = ActionType::update(Group::KIND, &team.security_attributes);
        self.access_policy.require(ctx, changing, StoreError::PermissionDenied).await?;
        let wanted =
            existing_users(self.users.as_ref(), &members, GroupError::UnknownMember).await?;
        let wanted: Vec<ActorId> = wanted.into_iter().map(ActorId::User).collect();
        let (left, team) = writing
            .change(|team| {
                let left: Vec<Subject> = team
                    .members
                    .iter()
                    .filter(|member| !wanted.contains(member))
                    .map(|member| Subject::Actor(*member))
                    .collect();
                team.members = wanted.clone();
                Ok(left)
            })
            .await?;
        let changed = GlobalEvent::updated::<Group>(&team.id, &GroupUpdateEvent::MembersChanged);
        writing.announce_also_to(changed, &team, left);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{EventBus, SubscriptionTopic};
    use caelumora_domain::event::{EntityChange, EventPublisher};
    use caelumora_domain::scope::Scope;
    use caelumora_domain::value::name::{Name, ScopedName};
    use caelumora_security::{OwnershipPolicy, Policies};
    use caelumora_store::testing::ContendedStore;
    use caelumora_store::{EntityStores, Persistence};
    use std::sync::atomic::Ordering;

    /// The controller of `team`, kept in `stores` and announced on `events`.
    fn controller(team: &Group, stores: &EntityStores, events: &Arc<EventBus>) -> TeamController {
        let events: Arc<dyn EventPublisher> = Arc::<EventBus>::clone(events);
        let groups = Arc::clone(&stores.groups);
        let document = StoredDocument::new(team, Arc::clone(&stores.groups), groups, events);
        let policy = Arc::new(OwnershipPolicy::new());
        TeamController::new(document, Arc::clone(&stores.users), policy)
    }

    /// The team `name` of `owner`, stored in `stores`.
    async fn team(stores: &EntityStores, owner: UserId, name: &str) -> Group {
        let scope = Scope::UserScope { user_id: owner };
        let mut team = Group::team(ScopedName::new(name, scope).unwrap(), ActorId::User(owner));
        stores.groups.create(&SecurityContext::system(), &mut team).await.unwrap();
        team
    }

    /// The context of `user`.
    fn as_user(user: UserId) -> SecurityContext {
        SecurityContext::new(ActorId::User(user), Default::default(), Default::default())
    }

    /// Issue 492: a team is changed once more, as it is now, when it was written meanwhile, and
    /// renamed as every kind is (issue 638).
    #[tokio::test]
    async fn a_team_is_changed_once_more_when_it_was_written_meanwhile() {
        let (stores, refusals) = ContendedStore::stores(Group::KIND);
        let stores = EntityStores::open(&stores, &Policies::permitting_all()).unwrap();
        let events = Arc::new(EventBus::new(&Policies::permitting_all()));
        let mut heard = events.subscribe_all();
        let alice = UserId::new();
        let team = team(&stores, alice, "Helpers").await;

        refusals.store(1, Ordering::SeqCst);
        let hers = as_user(alice);
        controller(&team, &stores, &events).set_name(&hers, "Experts").await.unwrap();

        assert_eq!(refusals.load(Ordering::SeqCst), 0, "refused once");
        assert_eq!(stores.groups.get(&hers, team.id).await.unwrap().name.name, "Experts");
        let changes: Vec<EntityChange> = heard
            .drain()
            .await
            .iter()
            .filter_map(|event| event.about::<Group>().map(|(_, change)| change.clone()))
            .collect();
        assert_eq!(changes, [EntityChange::Renamed("Experts".to_string())]);
    }

    /// Issue 23: who is no longer among a team's members learns so, though they read it no longer;
    /// who was never among them hears nothing of it.
    #[tokio::test]
    async fn who_leaves_a_team_learns_so() {
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let system = SecurityContext::system();
        let mut users = Vec::new();
        for name in ["alice", "bob", "carol"] {
            let mut user = User::new(Name::new(name).unwrap());
            stores.users.create(&system, &mut user).await.unwrap();
            users.push(user.id);
        }
        let (alice, bob, carol) = (users[0], users[1], users[2]);
        let events = Arc::new(EventBus::new(&policies));
        let team = team(&stores, alice, "Helpers").await;
        let controller = controller(&team, &stores, &events);
        controller.set_members(&as_user(alice), vec![bob]).await.unwrap();
        let mut his = events.subscribe(as_user(bob), vec![SubscriptionTopic::All]);
        let mut hers = events.subscribe(as_user(carol), vec![SubscriptionTopic::All]);

        controller.set_members(&as_user(alice), Vec::new()).await.unwrap();

        let changed = |events: Vec<GlobalEvent>| -> Vec<EntityChange> {
            events.iter().filter_map(|e| e.about::<Group>().map(|(_, c)| c.clone())).collect()
        };
        let members_changed =
            GlobalEvent::updated::<Group>(&team.id, &GroupUpdateEvent::MembersChanged).change;
        assert_eq!(changed(his.drain().await), [members_changed], "bob, who left");
        assert_eq!(changed(hers.drain().await), [], "carol, never among them");
        let stored = stores.groups.get(&system, team.id).await.unwrap();
        assert!(stored.members.is_empty(), "nobody left in it");
    }
}
