//! How the policies are joined to a program: as the service `policies` of the microkernel, which
//! learns who belongs to a group from the memberships it binds.

use crate::{Memberships, Policies};
use caelumora_domain::config::AppConfig;
#[cfg(any(test, feature = "test-support"))]
use caelumora_microkernel::Binding;
use caelumora_microkernel::{Plugin, PluginBuilder, Provided, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// The name of the service of the policies.
const POLICIES: &str = "policies";

/// The service `policies`: the policies of the process, which learn who belongs to a group from
/// the memberships the service binds, provided by whoever keeps the groups. Bound once their
/// provider is made, which uses the policies: until then, nobody is a member of anything.
///
/// | Service | Binds | Provides |
/// |---|---|---|
/// | `policies` | `dyn Memberships` | `Policies` |
#[derive(Debug)]
pub struct PoliciesPlugin {
    policies: Source,
}

/// Where the policies come from.
#[derive(Debug)]
enum Source {
    /// The configuration's `security`, `compartments` and `roles`, of which it reads no other.
    Configured(Box<AppConfig>),
    /// A test's, with the binding of the memberships they read.
    #[cfg(any(test, feature = "test-support"))]
    Given(Policies, Binding<dyn Memberships>),
}

impl PoliciesPlugin {
    /// The policies `config` chooses (`Policies::configured`).
    pub fn new(config: &AppConfig) -> Self {
        Self { policies: Source::Configured(Box::new(config.clone())) }
    }
}

/// What tests give a program past its configuration: the policies.
#[cfg(any(test, feature = "test-support"))]
impl PoliciesPlugin {
    /// The policies given, which learn who belongs to a group from `memberships`; `memberships` is
    /// bound to the memberships the service binds, as it is made.
    pub fn over(policies: Policies, memberships: Binding<dyn Memberships>) -> Self {
        Self { policies: Source::Given(policies, memberships) }
    }
}

impl Plugin for PoliciesPlugin {
    fn name(&self) -> &'static str {
        "policies"
    }

    /// Registers the service `policies`.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let service = match &self.policies {
            Source::Configured(config) => {
                let config = config.as_ref().clone();
                ServiceDecl::new(POLICIES, move |wiring| {
                    let memberships = Arc::new(wiring.binding::<dyn Memberships>()?);
                    let policies = Policies::configured(&config, memberships);
                    Ok(Provided::new().with(Arc::new(policies)))
                })
            }
            #[cfg(any(test, feature = "test-support"))]
            Source::Given(policies, memberships) => {
                let (policies, memberships) = (policies.clone(), memberships.clone());
                ServiceDecl::new(POLICIES, move |wiring| {
                    memberships.bind(Arc::new(wiring.binding::<dyn Memberships>()?));
                    Ok(Provided::new().with(Arc::new(policies.clone())))
                })
            }
        };
        builder.service(service.binds::<dyn Memberships>().provides::<Policies>(Reach::SERVICES))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{context, user, Known};
    use crate::{ActionType, OwnershipPolicy};
    use caelumora_domain::group::GroupId;
    use caelumora_domain::security::{Grant, SecurityAttributes, Subject};
    use caelumora_domain::session::Session;
    use caelumora_domain::store::Stored;
    use caelumora_microkernel::{MicrokernelBuilder, Sections};
    use std::sync::OnceLock;

    /// The plugin of a service of groups made of the policies, which tells who belongs to them as
    /// `Known` does, and keeps the policies it was made of.
    #[derive(Debug, Default)]
    struct Groups {
        known: Arc<Known>,
        policies: Arc<OnceLock<Arc<Policies>>>,
    }

    impl Plugin for Groups {
        fn name(&self) -> &'static str {
            "groups"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let (known, policies) = (Arc::clone(&self.known), Arc::clone(&self.policies));
            let service = ServiceDecl::new("groups", move |wiring| {
                let _ = policies.set(wiring.get::<Policies>()?);
                Ok(Provided::new().with(Arc::<Known>::clone(&known) as Arc<dyn Memberships>))
            });
            builder.service(service.uses::<Policies>().provides::<dyn Memberships>(Reach::SERVICES))
        }
    }

    /// The policies `policies` makes, as the service of groups knowing `known` is made of them.
    fn wired(policies: PoliciesPlugin, known: Known) -> Arc<Policies> {
        let groups = Groups { known: Arc::new(known), ..Groups::default() };
        let made = Arc::clone(&groups.policies);
        let platform: Vec<Arc<dyn Plugin>> = vec![Arc::new(policies), Arc::new(groups)];
        MicrokernelBuilder::new(Sections::default())
            .with_platform(platform)
            .build()
            .expect("the services are made");
        Arc::clone(made.get().expect("the policies the groups were made of"))
    }

    #[tokio::test]
    async fn the_configured_policies_learn_who_belongs_to_a_group_from_its_provider() {
        let (alice, bob) = (user(), user());
        let place = GroupId::new();
        let hers = SecurityAttributes::owned_by(alice).granting(Subject::Group(place), Grant::Read);
        let known = Known { members: vec![(bob, place)], ..Known::default() };
        let policies = wired(PoliciesPlugin::new(&AppConfig::default()), known);
        let reading = ActionType::get(Session::KIND, &hers);
        let access_policy = policies.access_policy();
        assert!(access_policy.check(&context(bob), reading).await, "a member, as the groups tell");
        assert!(!access_policy.check(&context(user()), reading).await, "not who is none");
    }

    #[tokio::test]
    async fn the_given_policies_read_what_they_are_given_bound_to_the_provider() {
        let (alice, bob) = (user(), user());
        let place = GroupId::new();
        let hers = SecurityAttributes::owned_by(alice).granting(Subject::Group(place), Grant::Read);
        let memberships = Binding::<dyn Memberships>::default();
        let reading = ActionType::get(Session::KIND, &hers);
        let given = Policies::by_default_rules(Arc::new(OwnershipPolicy::with_memberships(
            Arc::new(memberships.clone()),
        )));
        assert!(!given.access_policy().check(&context(bob), reading).await, "none while unbound");
        let known = Known { members: vec![(bob, place)], ..Known::default() };
        let policies = wired(PoliciesPlugin::over(given, memberships), known);
        assert!(
            policies.access_policy().check(&context(bob), reading).await,
            "a member once bound"
        );
    }
}
