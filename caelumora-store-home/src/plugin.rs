//! How the stores and the content of a program of one person are joined to it: as a plugin of the
//! microkernel that brings backends alone, what holds the sessions of the stores and tells their
//! directories among them.

use crate::{HomeContent, HomeContentConfig, HomeLocks, HomeStore, HomeStoreConfig, HOME};
use caelumora_api::component::{FactoryError, Params};
use caelumora_api::error::RegisteredTwice;
use caelumora_factory::{BackendFactories, Backends};
use caelumora_kernel::content::ContentStorage;
use caelumora_locks::SessionLocks;
use caelumora_microkernel::{
    Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError,
};
use caelumora_store::directories::StoreDirectories;
use caelumora_store::PersistenceBackend;
use std::sync::Arc;

/// The backends `home` of the stores (`HomeStore`), of what holds their sessions (`HomeLocks`) and
/// tells their directories (`Places`), and of the content (`HomeContent`), as a plugin:
/// each finds where things lie below the same data directory.
#[derive(Debug, Default)]
pub struct HomeStorePlugin;

impl Params for HomeStoreConfig {}

impl Plugin for HomeStorePlugin {
    fn name(&self) -> &'static str {
        "store_home"
    }

    /// Registers the service `store_home`, which brings the backends.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let reach = Reach::of(Circle::Platform, &[Role::Service]);
        builder.service(
            ServiceDecl::new("store_home", |_| {
                let home = Arc::new(HomeStorePlugin);
                Ok(Provided::new()
                    .with::<dyn BackendFactories<dyn PersistenceBackend>>(
                        Arc::<HomeStorePlugin>::clone(&home),
                    )
                    .with::<dyn BackendFactories<dyn SessionLocks>>(Arc::<HomeStorePlugin>::clone(
                        &home,
                    ))
                    .with::<dyn BackendFactories<dyn StoreDirectories>>(
                        Arc::<HomeStorePlugin>::clone(&home),
                    )
                    .with::<dyn BackendFactories<dyn ContentStorage>>(home))
            })
            .provides::<dyn BackendFactories<dyn PersistenceBackend>>(reach)
            .provides::<dyn BackendFactories<dyn SessionLocks>>(reach)
            .provides::<dyn BackendFactories<dyn StoreDirectories>>(reach)
            .provides::<dyn BackendFactories<dyn ContentStorage>>(reach),
        )
    }
}

impl BackendFactories<dyn PersistenceBackend> for HomeStorePlugin {
    fn register(
        &self,
        origin: &str,
        backends: &mut Backends<dyn PersistenceBackend>,
    ) -> Result<(), RegisteredTwice> {
        backends.register(origin, HOME, |_, config: HomeStoreConfig, _| {
            let store =
                HomeStore::new(&config).map_err(|e| FactoryError::InvalidParams(e.to_string()))?;
            Ok(Arc::new(store))
        })
    }
}

impl BackendFactories<dyn SessionLocks> for HomeStorePlugin {
    fn register(
        &self,
        origin: &str,
        backends: &mut Backends<dyn SessionLocks>,
    ) -> Result<(), RegisteredTwice> {
        backends.register(origin, HOME, |_, config: HomeStoreConfig, _| {
            let locks =
                HomeLocks::new(&config).map_err(|e| FactoryError::InvalidParams(e.to_string()))?;
            Ok(Arc::new(locks))
        })
    }
}

impl BackendFactories<dyn StoreDirectories> for HomeStorePlugin {
    fn register(
        &self,
        origin: &str,
        backends: &mut Backends<dyn StoreDirectories>,
    ) -> Result<(), RegisteredTwice> {
        backends
            .register(origin, HOME, |_, config: HomeStoreConfig, _| Ok(Arc::new(config.places())))
    }
}

impl BackendFactories<dyn ContentStorage> for HomeStorePlugin {
    fn register(
        &self,
        origin: &str,
        backends: &mut Backends<dyn ContentStorage>,
    ) -> Result<(), RegisteredTwice> {
        backends.register(origin, HOME, |_, config: HomeContentConfig, _| {
            Ok(Arc::new(HomeContent::new(&config)))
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

    /// The backends of `T` the plugin brings.
    fn brought<T: ?Sized + 'static>() -> Backends<T>
    where
        HomeStorePlugin: BackendFactories<T>,
    {
        let mut backends = Backends::new();
        BackendFactories::<T>::register(&HomeStorePlugin, "the plugin store_home", &mut backends)
            .unwrap();
        backends
    }

    /// The stores keep their data below the data directory once the plugin is there, made from
    /// the parameters and refused naming the store.
    #[test]
    fn the_stores_keep_their_data_below_the_data_directory() {
        let dir = tempfile::tempdir().unwrap();
        let home = BackendConfig::new(
            "home",
            json!({ "data_dir": dir.path(), "config_dir": dir.path().join("config") }),
        );
        let files = brought::<dyn PersistenceBackend>()
            .make_one("entity store", "entity_store", &home, &Services::empty())
            .unwrap();
        let stores = Persistence::over(files, Policies::permitting_all()).expect("its states, too");
        stores.entity_store::<User>().expect("its kinds are opened");
        assert!(dir.path().join("locks").is_dir(), "below its data directory");

        let misspelt = BackendConfig::new("home", json!({ "data": dir.path() }));
        let refused = brought::<dyn PersistenceBackend>()
            .make_one("entity store", "entity_store", &misspelt, &Services::empty())
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("the entity store (home)") && refused.contains("data"),
            "{refused}"
        );

        let content = BackendConfig::new("home", json!({ "data_dir": dir.path() }));
        brought::<dyn ContentStorage>()
            .make_one("content", "content", &content, &Services::empty())
            .expect("its content too");
    }

    /// Issue 657: beside its stores, `home` holds their sessions and tells their directories, made
    /// of the same parameters; a backend of another type brings neither.
    #[test]
    fn beside_its_stores_it_holds_sessions_and_tells_directories() {
        let dir = tempfile::tempdir().unwrap();
        let home = BackendConfig::new(
            "home",
            json!({ "data_dir": dir.path(), "config_dir": dir.path().join("config") }),
        );
        let services = Services::empty();
        brought::<dyn SessionLocks>()
            .make_one("session locks", "entity_store", &home, &services)
            .expect("what holds its sessions");
        let directories = brought::<dyn StoreDirectories>()
            .make_one("directories", "entity_store", &home, &services)
            .expect("what tells its directories");
        assert_eq!(directories.data_dir(), dir.path());
        assert!(
            !brought::<dyn SessionLocks>().knows("memory")
                && !brought::<dyn StoreDirectories>().knows("memory"),
            "nothing beside another store"
        );
    }
}
