//! How the groups are joined to a program: as the service `groups` of the microkernel, which tells
//! the policies who belongs to a group.

use crate::{GroupManager, ParticipantGroups};
use caelumora_domain::group::Group;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_events::bus::EventBus;
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
};
use caelumora_security::{Memberships, Policies};
use caelumora_store::memberships::StoreMemberships;
use caelumora_store::Persistence;
use caelumora_users::UserManager;
use std::sync::Arc;

/// The name of the service of the groups.
const GROUPS: &str = "groups";

/// The service `groups`: the manager of the teams and the groups of the participants, over the one
/// lifecycle of groups, and the memberships of its store, which the policies bind.
///
/// | Service | Uses | Provides |
/// |---|---|---|
/// | `groups` | `Persistence`, `EventBus`, `Policies`, `UserManager` | `GroupManager`, `ParticipantGroups`, `dyn Memberships` |
#[derive(Debug)]
pub struct GroupsPlugin;

impl Plugin for GroupsPlugin {
    fn name(&self) -> &'static str {
        "groups"
    }

    /// Registers the service `groups`.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new(GROUPS, made)
                .uses::<Persistence>()
                .uses::<EventBus>()
                .uses::<Policies>()
                .uses::<UserManager>()
                .provides::<GroupManager>(Reach::SERVICES)
                .provides::<ParticipantGroups>(Reach::SERVICES)
                .provides::<dyn Memberships>(Reach::SERVICES),
        )
    }
}

/// The groups kept in the stores the wiring hands, by one lifecycle announced on its event bus and
/// asking its policies; the manager asks its users whether a member named exists.
///
/// # Errors
/// As `Wiring::get`; if the store of groups cannot be opened.
fn made(wiring: &Wiring<'_>) -> Result<Provided, WiringError> {
    let store = wiring.get::<Persistence>()?.entity_store::<Group>();
    let store = store.map_err(|e| wiring.failed(e))?;
    let access_policy = Arc::clone(wiring.get::<Policies>()?.access_policy());
    let groups = Arc::new(Lifecycle::new(&store, wiring.get::<EventBus>()?, access_policy));
    let participants = Arc::new(ParticipantGroups::new(&groups));
    let manager = Arc::new(GroupManager::new(groups, wiring.get::<UserManager>()?));
    let memberships: Arc<dyn Memberships> = Arc::new(StoreMemberships::over(&store));
    Ok(Provided::new().with(manager).with(participants).with(memberships))
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::{Grant, SecurityAttributes, Subject};
    use caelumora_domain::session::Session;
    use caelumora_domain::store::Stored;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_entity::document::NamedGroups;
    use caelumora_events::plugin::EventsPlugin;
    use caelumora_microkernel::{MicrokernelBuilder, Plugin, Sections};
    use caelumora_secrets::plugin::SecretsPlugin;
    use caelumora_security::plugin::PoliciesPlugin;
    use caelumora_security::{ActionType, SecurityContext};
    use caelumora_store::plugin::StorePlugin;
    use caelumora_users::plugin::UsersPlugin;
    use std::sync::OnceLock;

    /// What a service made of the groups and the policies was handed.
    type Handed = (Arc<GroupManager>, Arc<Policies>, Arc<Persistence>);

    /// A service that uses the groups and the policies, and keeps what it was handed.
    #[derive(Debug, Default)]
    struct Probe(Arc<OnceLock<Handed>>);

    impl Plugin for Probe {
        fn name(&self) -> &'static str {
            "probe"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let handed = Arc::clone(&self.0);
            let service = ServiceDecl::new("probe", move |wiring| {
                let groups = wiring.get::<GroupManager>()?;
                let _ = handed.set((groups, wiring.get::<Policies>()?, wiring.get()?));
                Ok(Provided::new())
            });
            builder.service(service.uses::<GroupManager>().uses::<Policies>().uses::<Persistence>())
        }
    }

    #[tokio::test]
    async fn the_policies_are_told_who_belongs_to_a_group_the_service_keeps() {
        let config = AppConfig::default();
        let probe = Probe::default();
        let handed = Arc::clone(&probe.0);
        let platform: Vec<Arc<dyn Plugin>> = vec![
            Arc::new(EventsPlugin),
            Arc::new(PoliciesPlugin::new(&config)),
            Arc::new(SecretsPlugin::new(config.secrets.clone())),
            Arc::new(UsersPlugin::new(config.users.clone())),
            Arc::new(StorePlugin::new(config.persistence.clone())),
            Arc::new(GroupsPlugin),
            Arc::new(probe),
        ];
        let wired = MicrokernelBuilder::new(Sections::default()).with_platform(platform).build();
        let _microkernel = wired.expect("the services are made").open().await.unwrap();
        let (groups, policies, persistence) = handed.get().expect("what the probe was handed");
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let name = ScopedName::new("team", Scope::GlobalScope).unwrap();
        let mut team = Group { members: vec![bob], ..Group::team(name, alice) };
        let store = persistence.entity_store::<Group>().unwrap();
        store.create(&SecurityContext::system(), &mut team).await.unwrap();
        let hers =
            SecurityAttributes::owned_by(alice).granting(Subject::Group(team.id), Grant::Read);
        let reading = ActionType::get(Session::KIND, &hers);
        let access_policy = policies.access_policy();
        assert!(access_policy.check(&SecurityContext::new(bob), reading).await, "a member");
        let carol = SecurityContext::new(ActorId::User(UserId::new()));
        assert!(!access_policy.check(&carol, reading).await, "not who is none");
        let gone = groups.is_gone(team.id).await.unwrap();
        assert!(!gone, "the manager keeps the groups the policies are told of");
    }
}
