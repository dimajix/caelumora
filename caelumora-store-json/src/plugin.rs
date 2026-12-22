//! How the JSON store is joined to a program: as a plugin of the microkernel that brings a backend
//! of the stores alone.

use crate::JsonStoreConfig;
use caelumora_api::component::{FactoryError, Params};
use caelumora_api::error::RegisteredTwice;
use caelumora_factory::{BackendFactories, Backends};
use caelumora_microkernel::{
    Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError,
};
use caelumora_store::PersistenceBackend;
use std::sync::Arc;

/// The backend `json` of the stores (`JsonFileStore`), as a plugin.
#[derive(Debug, Default)]
pub struct JsonStorePlugin;

impl Params for JsonStoreConfig {}

impl Plugin for JsonStorePlugin {
    fn name(&self) -> &'static str {
        "store_json"
    }

    /// Registers the service `store_json`, which brings the backend.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new("store_json", |_| {
                Ok(Provided::new().with::<dyn BackendFactories<dyn PersistenceBackend>>(Arc::new(
                    JsonStorePlugin,
                )))
            })
            .provides::<dyn BackendFactories<dyn PersistenceBackend>>(Reach::of(
                Circle::Platform,
                &[Role::Service],
            )),
        )
    }
}

impl BackendFactories<dyn PersistenceBackend> for JsonStorePlugin {
    fn register(
        &self,
        origin: &str,
        backends: &mut Backends<dyn PersistenceBackend>,
    ) -> Result<(), RegisteredTwice> {
        backends.register(origin, "json", |_, config: JsonStoreConfig, _| {
            let store = config.store().map_err(|e| FactoryError::InvalidParams(e.to_string()))?;
            Ok(Arc::new(store))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_api::component::Services;
    use caelumora_domain::config::BackendConfig;
    use caelumora_domain::user::User;
    use caelumora_security::Policies;
    use caelumora_store::Persistence;
    use serde_json::json;

    /// The stores keep their data in JSON files once the plugin is there,
    /// made from the parameters and refused naming the store.
    #[test]
    fn the_stores_keep_their_data_in_json_files() {
        let mut backends = Backends::<dyn PersistenceBackend>::new();
        BackendFactories::register(&JsonStorePlugin, "the plugin store_json", &mut backends)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let json = BackendConfig::new("json", json!({ "path": dir.path(), "journal_floor": 1024 }));
        let files =
            backends.make_one("entity store", "entity_store", &json, &Services::empty()).unwrap();
        let stores = Persistence::over(files).expect("its states, too");
        stores
            .entity_store::<User>(&Policies::permitting_all())
            .expect("its kinds are opened in its files");
        assert!(dir.path().join("entities/user").is_dir(), "below its path");

        let misspelt = BackendConfig::new("json", json!({ "pth": dir.path() }));
        let refused = backends
            .make_one("entity store", "entity_store", &misspelt, &Services::empty())
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("the entity store (json)") && refused.contains("pth"),
            "{refused}"
        );
    }
}
