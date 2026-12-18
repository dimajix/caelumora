//! The groups service's implementation, on the entity machinery it shares with every kind: its
//! views and steps, and what goes with a user, which the identity service takes as it deletes one.

use crate::api::{Group, GroupError, GroupName, GroupSteps, Groups};
use domain::store::Stored;
use domain::{GroupId, UserId};
use entity::{Compensated, Lifecycle};
use identity::api::{IdentityError, UserCompanion, Users};
use locks::api::Locked;
use microkernel::{Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError};
use security::api::AccessPolicy;
use security::api::SecurityContext;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use store::api::Store;

impl Stored for Group {
    type Id = GroupId;

    fn id(&self) -> GroupId {
        self.id
    }
}

/// The groups as the service keeps them: one for the process, which its two nodes share.
struct Kept {
    lifecycle: Lifecycle<Group>,
    next: AtomicU32,
}

/// The one owner of the groups.
struct GroupService {
    kept: Arc<Kept>,
    policy: Arc<dyn AccessPolicy>,
    users: Arc<dyn Users>,
}

/// What goes with a user of the groups: their memberships. A node of its own, using nothing -
/// not the identity service, which is built of it.
struct Memberships {
    kept: Arc<Kept>,
}

impl Groups for GroupService {
    fn load(&self, context: &SecurityContext, id: GroupId) -> Result<Group, GroupError> {
        let group = self.kept.lifecycle.store().load(id).map_err(|_| GroupError::NotFound(id))?;
        // A member reads the group as its own; whoever else as the system would.
        let member = match context {
            SecurityContext::User(user) if group.members.contains(user) => Some(*user),
            SecurityContext::User(_) | SecurityContext::System => None,
        };
        let refused = |_| GroupError::NotFound(id);
        self.policy.require(context, "read group", member).map_err(refused)?;
        Ok(group)
    }

    fn members_named(
        &self,
        context: &SecurityContext,
        id: GroupId,
    ) -> Result<Vec<String>, GroupError> {
        let group = self.load(context, id)?;
        let readable = |member: &UserId| self.users.load(context, *member).ok();
        Ok(group.members.iter().filter_map(readable).map(|user| user.name).collect())
    }
}

impl GroupSteps for GroupService {
    fn create(
        &self,
        locked: &Locked<'_, GroupName>,
        members: Vec<UserId>,
    ) -> Result<Compensated<GroupId>, GroupError> {
        let GroupName(name) = locked.key();
        if !self.kept.lifecycle.store().find(|group| &group.name == name).is_empty() {
            return Err(GroupError::Exists(name.clone()));
        }
        let id = GroupId(self.kept.next.fetch_add(1, Ordering::Relaxed));
        let group = Group { id, name: name.clone(), members };
        self.kept.lifecycle.create(group).map_err(|_| GroupError::Exists(name.clone()))?;
        let store = Arc::clone(self.kept.lifecycle.store());
        Ok(Compensated::new("create group", id, move || drop(store.remove(id))))
    }
}

impl UserCompanion for Memberships {
    fn delete(
        &self,
        locked: &Locked<'_, UserId>,
        id: UserId,
    ) -> Result<Compensated<()>, IdentityError> {
        if !locked.covers(&id) {
            return Err(IdentityError::NotHeld(id));
        }
        let store = Arc::clone(self.kept.lifecycle.store());
        let before = store.find(|group| group.members.contains(&id));
        for group in &before {
            let mut left = group.clone();
            left.members.retain(|member| *member != id);
            // Whole or nothing by itself: a group gone since it was found takes the others back.
            if let Err(error) = store.replace(left) {
                taken_back(&store, &before);
                return Err(IdentityError::Companion(error.to_string()));
            }
        }
        let undo = move || taken_back(&store, &before);
        Ok(Compensated::new("let the user go from the groups", (), undo))
    }
}

/// The groups as they were before a user left them.
fn taken_back(store: &Store<Group>, groups: &[Group]) {
    for group in groups {
        // A group deleted meanwhile stays deleted; the prototype has no log to tell it.
        drop(store.replace(group.clone()));
    }
}

/// The groups service as a plugin: two nodes sharing the groups kept - the service with its views
/// and steps, which uses the identity service, and the memberships that go with a user, which the
/// identity service is built of and which therefore use nothing.
pub struct GroupsPlugin;

impl Plugin for GroupsPlugin {
    fn name(&self) -> &'static str {
        "groups"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let kept = Arc::new(Kept {
            lifecycle: Lifecycle::new(Arc::new(Store::new())),
            next: AtomicU32::new(1),
        });
        let theirs = Arc::clone(&kept);
        builder.service(
            ServiceDecl::new("memberships", move |_| {
                let memberships: Arc<dyn UserCompanion> =
                    Arc::new(Memberships { kept: Arc::clone(&theirs) });
                Ok(Provided::new().with(memberships))
            })
            .provides::<dyn UserCompanion>(Reach::of(Circle::Platform, &[Role::Service])),
        )?;
        builder.service(
            ServiceDecl::new("groups", move |wiring| {
                let service = Arc::new(GroupService {
                    kept: Arc::clone(&kept),
                    policy: wiring.get()?,
                    users: wiring.get()?,
                });
                let groups: Arc<dyn Groups> = Arc::<GroupService>::clone(&service);
                let steps: Arc<dyn GroupSteps> = service;
                Ok(Provided::new().with(groups).with(steps))
            })
            .provides::<dyn Groups>(Reach::of(
                Circle::Platform,
                &[Role::Frontend, Role::Procedure, Role::Service, Role::Component],
            ))
            .provides::<dyn GroupSteps>(Reach::of(Circle::Platform, &[Role::Procedure]))
            .uses::<dyn AccessPolicy>()
            .uses::<dyn Users>(),
        )
    }
}
