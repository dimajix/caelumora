//! How the session templates are joined to a program: as the service `templates` of the
//! microkernel, which makes their lifecycle.

use caelumora_domain::template::SessionTemplate;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
};
use caelumora_security::Policies;
use caelumora_store::Persistence;
use std::sync::Arc;

/// The name of the service of the session templates.
const TEMPLATES: &str = "templates";

/// The service `templates`: the lifecycle of the session templates, which it provides, so that a
/// template goes with the holder of the scope it lies in.
///
/// The lifecycle announces nothing and guards no holder, since only the seed makes templates.
///
/// | Service | Uses | Provides |
/// |---|---|---|
/// | `templates` | `Persistence`, `Policies` | `Lifecycle<SessionTemplate>` |
#[derive(Debug)]
pub struct TemplatesPlugin;

impl Plugin for TemplatesPlugin {
    fn name(&self) -> &'static str {
        "templates"
    }

    /// Registers the service `templates`.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new(TEMPLATES, made)
                .uses::<Persistence>()
                .uses::<Policies>()
                .provides::<Lifecycle<SessionTemplate>>(Reach::SERVICES),
        )
    }
}

/// The session templates kept in the store the wiring hands, by a lifecycle asking its policies.
///
/// # Errors
/// As `Wiring::get`; if the store of session templates cannot be opened.
fn made(wiring: &Wiring<'_>) -> Result<Provided, WiringError> {
    let persistence = wiring.get::<Persistence>()?;
    let templates = persistence.entity_store::<SessionTemplate>().map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let policy = Arc::clone(policies.access_policy());
    let lifecycle = Lifecycle::new(&templates, Arc::new(()), policy);
    Ok(Provided::new().with(Arc::new(lifecycle)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::template::testing::make_template;
    use caelumora_events::plugin::EventsPlugin;
    use caelumora_groups::plugin::GroupsPlugin;
    use caelumora_microkernel::{MicrokernelBuilder, Sections};
    use caelumora_secrets::plugin::SecretsPlugin;
    use caelumora_security::plugin::PoliciesPlugin;
    use caelumora_security::SecurityContext;
    use caelumora_store::plugin::StorePlugin;
    use caelumora_store::EntityStores;
    use caelumora_users::plugin::UsersPlugin;
    use std::sync::OnceLock;

    /// What a service is handed of the session templates, beside the stores.
    type Handed = (Arc<Lifecycle<SessionTemplate>>, Arc<Persistence>);

    /// A service that uses the lifecycle of session templates, and keeps it with the stores it was
    /// handed.
    #[derive(Default)]
    struct Probe {
        handed: Arc<OnceLock<Handed>>,
    }

    impl Plugin for Probe {
        fn name(&self) -> &'static str {
            "probe"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let handed = Arc::clone(&self.handed);
            let service = ServiceDecl::new("probe", move |wiring| {
                let _ = handed.set((wiring.get()?, wiring.get()?));
                Ok(Provided::new())
            });
            let service = service.uses::<Lifecycle<SessionTemplate>>();
            builder.service(service.uses::<Persistence>())
        }
    }

    /// The lifecycle the service provides is of the store the others are handed: a template kept
    /// there is purged by it.
    #[tokio::test]
    async fn the_lifecycle_purges_the_templates_of_the_store() {
        let config = AppConfig::default();
        let probe = Probe::default();
        let handed = Arc::clone(&probe.handed);
        let platform: Vec<Arc<dyn Plugin>> = vec![
            Arc::new(EventsPlugin),
            Arc::new(PoliciesPlugin::new(&config)),
            Arc::new(SecretsPlugin::new(config.secrets.clone())),
            Arc::new(UsersPlugin::new(config.users.clone())),
            Arc::new(StorePlugin::new(config.persistence.clone())),
            Arc::new(GroupsPlugin),
            Arc::new(TemplatesPlugin),
            Arc::new(probe),
        ];
        let wired = MicrokernelBuilder::new(Sections::default()).with_platform(platform).build();
        let _microkernel = wired.expect("the services are made").open().await.unwrap();
        let (lifecycle, persistence) = handed.get().expect("what the probe was handed");
        let system = SecurityContext::system();
        let stores = EntityStores::open(persistence).unwrap();
        let mut template = make_template("review");
        stores.session_templates.create(&system, &mut template).await.unwrap();

        assert!(lifecycle.purge_for_good(template.id).await.unwrap(), "purged");

        let gone = stores.session_templates.get_deleted(&system, template.id).await;
        assert!(gone.is_err(), "gone from the store: {gone:?}");
    }
}
