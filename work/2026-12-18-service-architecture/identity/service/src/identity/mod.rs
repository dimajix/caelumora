//! The identity service's implementation: one type behind its three interfaces, taking what goes
//! with a user from the companions other services registered.

use crate::api::{IdentityError, User, UserCompanion, UserSteps, Users};
use bus::api::Publisher;
use domain::UserId;
use domain::store::StoreError;
use entity::{Compensated, Lifecycle, all_or_nothing};
use identity_domain::agent::Directory;
use locks::api::{LockTable, Locked};
use microkernel::{Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError};
use security::api::AccessPolicy;
use security::api::SecurityContext;
use serde::Deserialize;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use store::api::Store;

/// What the configuration says of the users (section `identity`): how long a name may be.
#[derive(Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct IdentitySection {
    longest_name: usize,
}

impl Default for IdentitySection {
    fn default() -> IdentitySection {
        IdentitySection { longest_name: 64 }
    }
}

/// The one owner of the users.
pub(crate) struct UserService {
    section: IdentitySection,
    lifecycle: Lifecycle<User>,
    policy: Arc<dyn AccessPolicy>,
    bus: Arc<dyn Publisher>,
    locks: Arc<LockTable>,
    companions: Vec<Arc<dyn UserCompanion>>,
    next: AtomicU32,
}

impl UserService {
    /// The service, configured by its section, asking the policy, announcing on the bus, locking
    /// in the process's table, and taking what goes with a user from the companions.
    pub(crate) fn new(
        section: IdentitySection,
        policy: Arc<dyn AccessPolicy>,
        bus: Arc<dyn Publisher>,
        locks: Arc<LockTable>,
        companions: Vec<Arc<dyn UserCompanion>>,
    ) -> UserService {
        let lifecycle = Lifecycle::new(Arc::new(Store::new()));
        let next = AtomicU32::new(1);
        UserService { section, lifecycle, policy, bus, locks, companions, next }
    }

    /// The name, trimmed, if it is one: not empty, and no longer than the section allows.
    fn valid(&self, name: &str) -> Result<String, IdentityError> {
        match name.trim() {
            "" => Err(IdentityError::Invalid(name.to_owned())),
            long if long.chars().count() > self.section.longest_name => {
                Err(IdentityError::Invalid(name.to_owned()))
            }
            name => Ok(name.to_owned()),
        }
    }
}

impl Users for UserService {
    fn load(&self, context: &SecurityContext, id: UserId) -> Result<User, IdentityError> {
        let refused = |_| IdentityError::NotFound(id);
        self.policy.require(context, "read user", Some(id)).map_err(refused)?;
        self.lifecycle.store().load(id).map_err(|_| IdentityError::NotFound(id))
    }

    fn create(&self, context: &SecurityContext, name: &str) -> Result<UserId, IdentityError> {
        self.policy.require(context, "create user", None).map_err(IdentityError::Refused)?;
        let id = UserId(self.next.fetch_add(1, Ordering::Relaxed));
        let user = User { id, name: self.valid(name)? };
        self.lifecycle.create(user).map_err(|_| IdentityError::Invalid(name.to_owned()))?;
        self.bus.announce(format!("{id} created"));
        Ok(id)
    }

    fn rename(
        &self,
        context: &SecurityContext,
        id: UserId,
        name: &str,
    ) -> Result<(), IdentityError> {
        self.policy.require(context, "rename user", Some(id)).map_err(IdentityError::Refused)?;
        let locked = self.locks.exclusive(id).map_err(|busy| IdentityError::Busy(busy.key))?;
        all_or_nothing(|log| {
            log.keep(UserSteps::rename(self, &locked, id, name)?);
            Ok(())
        })
    }

    fn delete(&self, context: &SecurityContext, id: UserId) -> Result<(), IdentityError> {
        self.policy.require(context, "delete user", Some(id)).map_err(IdentityError::Refused)?;
        let locked = self.locks.exclusive(id).map_err(|busy| IdentityError::Busy(busy.key))?;
        // What goes with the user goes first, and comes back if anything after it fails.
        all_or_nothing(|log| {
            for companion in &self.companions {
                log.keep(companion.delete(&locked, id)?);
            }
            log.keep(UserSteps::delete(self, &locked, id)?);
            Ok(())
        })
    }
}

impl UserSteps for UserService {
    fn rename(
        &self,
        locked: &Locked<'_, UserId>,
        id: UserId,
        name: &str,
    ) -> Result<Compensated<()>, IdentityError> {
        if !locked.covers(&id) {
            return Err(IdentityError::NotHeld(id));
        }
        let user = User { id, name: self.valid(name)? };
        let store = self.lifecycle.store();
        let before = store.replace(user).map_err(|error| match error {
            StoreError::NotFound { .. } | StoreError::Exists { .. } => IdentityError::NotFound(id),
        })?;
        self.bus.announce(format!("{id} renamed"));
        let (store, bus) = (Arc::clone(store), Arc::clone(&self.bus));
        // An undo that fails would be logged with the id; the prototype has no log.
        let undo = move || {
            if store.replace(before).is_ok() {
                bus.announce(format!("{id} renamed back"));
            }
        };
        Ok(Compensated::new("rename user", (), undo))
    }

    fn delete(
        &self,
        locked: &Locked<'_, UserId>,
        id: UserId,
    ) -> Result<Compensated<()>, IdentityError> {
        if !locked.covers(&id) {
            return Err(IdentityError::NotHeld(id));
        }
        let user = self.lifecycle.delete(id).ok_or(IdentityError::NotFound(id))?;
        self.bus.announce(format!("{id} deleted"));
        let (store, bus) = (Arc::clone(self.lifecycle.store()), Arc::clone(&self.bus));
        let undo = move || {
            if store.insert(user).is_ok() {
                bus.announce(format!("{id} restored"));
            }
        };
        Ok(Compensated::new("delete user", (), undo))
    }
}

impl Directory for UserService {
    fn name_of(&self, id: UserId) -> Option<String> {
        self.lifecycle.store().load(id).ok().map(|user| user.name)
    }
}

/// The identity service as a plugin.
pub struct IdentityPlugin;

impl Plugin for IdentityPlugin {
    fn name(&self) -> &'static str {
        "identity"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let section: IdentitySection = builder.section("identity")?;
        builder.service(
            ServiceDecl::new("identity", move |wiring| {
                let service = Arc::new(UserService::new(
                    section,
                    wiring.get::<dyn AccessPolicy>()?,
                    wiring.get()?,
                    wiring.get()?,
                    wiring.all()?,
                ));
                let users: Arc<dyn Users> = Arc::<UserService>::clone(&service);
                let steps: Arc<dyn UserSteps> = Arc::<UserService>::clone(&service);
                let directory: Arc<dyn Directory> = service;
                Ok(Provided::new().with(users).with(steps).with(directory))
            })
            .provides::<dyn Users>(Reach::of(
                Circle::Platform,
                &[Role::Frontend, Role::Procedure, Role::Service, Role::Component],
            ))
            .provides::<dyn UserSteps>(Reach::of(Circle::Platform, &[Role::Procedure]))
            .provides::<dyn Directory>(
                Reach::of(Circle::Platform, &[Role::Service]).and(Reach::circle(Circle::Agent)),
            )
            .uses::<dyn AccessPolicy>()
            .uses::<dyn Publisher>()
            .uses::<LockTable>()
            .needs::<dyn UserCompanion>(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{IdentitySection, UserService};
    use crate::api::{IdentityError, UserCompanion, UserSteps, Users};
    use bus::api::Publisher;
    use domain::{Refused, UserId};
    use entity::{Compensated, Compensation};
    use locks::api::{LockTable, Locked};
    use security::api::AccessPolicy;
    use security::api::SecurityContext;
    use std::sync::{Arc, Mutex, PoisonError};

    /// A stand-in policy that answers every question alike.
    struct Answering(bool);

    impl AccessPolicy for Answering {
        fn require(
            &self,
            _: &SecurityContext,
            act: &str,
            _: Option<UserId>,
        ) -> Result<(), Refused> {
            match self.0 {
                true => Ok(()),
                false => Err(Refused { act: act.to_owned() }),
            }
        }
    }

    /// A stand-in publisher that keeps what it was told.
    #[derive(Default)]
    struct Kept(Mutex<Vec<String>>);

    impl Publisher for Kept {
        fn announce(&self, what: String) {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).push(what);
        }
    }

    impl Kept {
        fn announced(&self) -> Vec<String> {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
        }
    }

    /// A stand-in companion that keeps nothing and fails, as a service's would that cannot let a
    /// user go.
    struct Failing;

    impl UserCompanion for Failing {
        fn delete(
            &self,
            _: &Locked<'_, UserId>,
            _: UserId,
        ) -> Result<Compensated<()>, IdentityError> {
            Err(IdentityError::Companion("cannot".into()))
        }
    }

    fn with(
        allows: bool,
        companions: Vec<Arc<dyn UserCompanion>>,
    ) -> (UserService, Arc<Kept>, Arc<LockTable>) {
        let bus = Arc::new(Kept::default());
        let locks = Arc::new(LockTable::new());
        let policy = Arc::new(Answering(allows));
        let publisher = Arc::<Kept>::clone(&bus);
        let section = IdentitySection::default();
        let service = UserService::new(section, policy, publisher, Arc::clone(&locks), companions);
        (service, bus, locks)
    }

    fn service(allows: bool) -> (UserService, Arc<Kept>, Arc<LockTable>) {
        with(allows, Vec::new())
    }

    fn name(service: &UserService, id: UserId) -> String {
        service.load(&SecurityContext::System, id).unwrap().name
    }

    #[test]
    fn a_service_is_used_alone_its_act_locking_for_its_own_step() {
        let (service, bus, locks) = service(true);
        let id = service.create(&SecurityContext::System, "ada").unwrap();
        Users::rename(&service, &SecurityContext::System, id, "ada l.").unwrap();
        assert_eq!(name(&service, id), "ada l.");
        assert_eq!(bus.announced(), ["user 1 created", "user 1 renamed"]);
        // The act let its lock go; held by another change, the act is refused.
        let held = locks.exclusive(id).unwrap();
        let busy = Users::rename(&service, &SecurityContext::System, id, "ada");
        assert_eq!(busy, Err(IdentityError::Busy("user 1".into())));
        drop(held);
    }

    #[test]
    fn a_step_is_taken_back_alone_by_its_undo() {
        let (service, bus, locks) = service(true);
        let id = service.create(&SecurityContext::System, "ada").unwrap();
        let locked = locks.exclusive(id).unwrap();
        let mut log = Compensation::new();
        log.keep(UserSteps::rename(&service, &locked, id, "ada l.").unwrap());
        assert_eq!(name(&service, id), "ada l.");
        assert_eq!(log.undo(), ["rename user"]);
        assert_eq!(name(&service, id), "ada");
        assert_eq!(bus.announced(), ["user 1 created", "user 1 renamed", "user 1 renamed back"]);
    }

    #[test]
    fn a_step_refuses_a_lock_that_does_not_cover_its_object() {
        let (service, _, locks) = service(true);
        let ada = service.create(&SecurityContext::System, "ada").unwrap();
        let bob = service.create(&SecurityContext::System, "bob").unwrap();
        let locked = locks.exclusive(bob).unwrap();
        let refused = UserSteps::rename(&service, &locked, ada, "ada l.").err();
        assert_eq!(refused, Some(IdentityError::NotHeld(ada)));
        assert_eq!(name(&service, ada), "ada");
    }

    #[test]
    fn a_user_is_deleted_by_the_service_alone_without_a_companion() {
        let (service, bus, locks) = service(true);
        let id = service.create(&SecurityContext::System, "ada").unwrap();
        Users::delete(&service, &SecurityContext::System, id).unwrap();
        assert_eq!(service.load(&SecurityContext::System, id), Err(IdentityError::NotFound(id)));
        assert_eq!(bus.announced(), ["user 1 created", "user 1 deleted"]);
        // The act let its lock go.
        drop(locks.exclusive(id).unwrap());
    }

    #[test]
    fn a_companion_that_fails_keeps_the_user() {
        let (service, bus, _) = with(true, vec![Arc::new(Failing)]);
        let id = service.create(&SecurityContext::System, "ada").unwrap();
        let failed = Users::delete(&service, &SecurityContext::System, id);
        assert_eq!(failed, Err(IdentityError::Companion("cannot".into())));
        assert_eq!(name(&service, id), "ada");
        assert_eq!(bus.announced(), ["user 1 created"]);
    }

    #[test]
    fn a_user_the_caller_may_not_read_is_not_found() {
        let (service, _, _) = service(false);
        let refused = service.create(&SecurityContext::System, "ada");
        assert!(matches!(refused, Err(IdentityError::Refused(_))), "{refused:?}");
        let other = SecurityContext::User(UserId(9));
        assert_eq!(service.load(&other, UserId(1)), Err(IdentityError::NotFound(UserId(1))));
    }
}
