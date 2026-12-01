//! How the stores and the content of a program of one person are joined to the kernel (issue 554):
//! as backends alone, what holds the sessions of the stores and tells their directories among them
//! (issue 657).

use crate::{HomeContent, HomeContentConfig, HomeLocks, HomeStore, HomeStoreConfig, HOME};
use anyhow::Result;
use caelumora_api::component::{ComponentError, Params};
use caelumora_api::error::RegisteredTwice;
use caelumora_kernel::backend::Backends;
use caelumora_kernel::content::ContentStorage;
use caelumora_kernel::kernel::KernelBuilder;
use caelumora_kernel::plugin::Plugin;
use caelumora_store::directories::StoreDirectories;
use caelumora_store::sessions::SessionLocks;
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

    fn backends(&self, backends: &mut Backends) -> Result<(), RegisteredTwice> {
        backends.register::<dyn PersistenceBackend, _, _>(
            HOME,
            |_, config: HomeStoreConfig, _| {
                let store = HomeStore::new(&config)
                    .map_err(|e| ComponentError::InvalidConfig(e.to_string()))?;
                Ok(Arc::new(store))
            },
        )?;
        backends.register::<dyn SessionLocks, _, _>(HOME, |_, config: HomeStoreConfig, _| {
            let locks = HomeLocks::new(&config)
                .map_err(|e| ComponentError::InvalidConfig(e.to_string()))?;
            Ok(Arc::new(locks))
        })?;
        backends
            .register::<dyn StoreDirectories, _, _>(HOME, |_, config: HomeStoreConfig, _| {
                Ok(Arc::new(config.places()))
            })?;
        backends
            .register::<dyn ContentStorage, _, _>(HOME, |_, config: HomeContentConfig, _| {
                Ok(Arc::new(HomeContent::new(&config)))
            })?;
        Ok(())
    }

    fn register(&self, _kernel: &mut KernelBuilder) -> Result<()> {
        Ok(())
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

    /// The stores keep their data below the data directory once the plugin is there, made from
    /// the parameters and refused naming the store.
    #[test]
    fn the_stores_keep_their_data_below_the_data_directory() {
        let backends = Backends::with_plugins(&[&HomeStorePlugin]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let home = BackendConfig::new(
            "home",
            json!({ "data_dir": dir.path(), "config_dir": dir.path().join("config") }),
        );
        let files = backends
            .make_one::<dyn PersistenceBackend>(
                "entity store",
                "entity_store",
                &home,
                &Services::empty(),
            )
            .unwrap();
        let stores = Persistence::over(files).expect("its states, too");
        stores.entity_store::<User>(&Policies::permitting_all()).expect("its kinds are opened");
        assert!(dir.path().join("locks").is_dir(), "below its data directory");

        let misspelt = BackendConfig::new("home", json!({ "data": dir.path() }));
        let refused = backends
            .make_one::<dyn PersistenceBackend>(
                "entity store",
                "entity_store",
                &misspelt,
                &Services::empty(),
            )
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("the entity store (home)") && refused.contains("data"),
            "{refused}"
        );

        let content = BackendConfig::new("home", json!({ "data_dir": dir.path() }));
        backends
            .make_one::<dyn ContentStorage>("content", "content", &content, &Services::empty())
            .expect("its content too");
    }

    /// Issue 657: beside its stores, `home` holds their sessions and tells their directories, made
    /// of the same parameters; a backend of another type brings neither.
    #[test]
    fn beside_its_stores_it_holds_sessions_and_tells_directories() {
        let backends = Backends::with_plugins(&[&HomeStorePlugin]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let home = BackendConfig::new(
            "home",
            json!({ "data_dir": dir.path(), "config_dir": dir.path().join("config") }),
        );
        let services = Services::empty();
        let beside = |config: &BackendConfig| {
            let locks = backends
                .make_beside::<dyn SessionLocks>("session locks", "entity_store", config, &services)
                .unwrap();
            let directories = backends
                .make_beside::<dyn StoreDirectories>(
                    "directories",
                    "entity_store",
                    config,
                    &services,
                )
                .unwrap();
            (locks, directories)
        };
        let (locks, directories) = beside(&home);
        assert!(locks.is_some(), "what holds its sessions");
        assert_eq!(directories.expect("what tells its directories").data_dir(), dir.path());
        let (locks, directories) = beside(&BackendConfig::new("memory", json!({})));
        assert!(locks.is_none() && directories.is_none(), "nothing beside another store");
    }
}
