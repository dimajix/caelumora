//! How the Postgres store is joined to a program: as a plugin of the microkernel that brings a
//! backend of the stores alone.

use crate::connection::Connections;
use crate::{PostgresStore, PostgresStoreConfig};
use caelumora_api::component::{service_of, Params};
use caelumora_api::error::RegisteredTwice;
use caelumora_factory::{BackendFactories, Backends};
use caelumora_microkernel::{
    Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError,
};
use caelumora_security::secret::SecretManager;
use caelumora_store::PersistenceBackend;
use std::sync::Arc;

/// The backend `postgres` of the stores (`PostgresStore`), as a plugin.
#[derive(Debug, Default)]
pub struct PostgresStorePlugin;

impl Params for PostgresStoreConfig {}

impl Plugin for PostgresStorePlugin {
    fn name(&self) -> &'static str {
        "store_postgres"
    }

    /// Registers the service `store_postgres`, which brings the backend.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new("store_postgres", |_| {
                Ok(Provided::new().with::<dyn BackendFactories<dyn PersistenceBackend>>(Arc::new(
                    PostgresStores::default(),
                )))
            })
            .provides::<dyn BackendFactories<dyn PersistenceBackend>>(Reach::of(
                Circle::Platform,
                &[Role::Service],
            )),
        )
    }
}

/// The backend `postgres`, whose stores share a pool per secret and schema.
#[derive(Debug, Default)]
pub(crate) struct PostgresStores {
    connections: Arc<Connections>,
}

impl BackendFactories<dyn PersistenceBackend> for PostgresStores {
    fn register(
        &self,
        origin: &str,
        backends: &mut Backends<dyn PersistenceBackend>,
    ) -> Result<(), RegisteredTwice> {
        let connections = Arc::clone(&self.connections);
        backends.register(origin, "postgres", move |_, config: PostgresStoreConfig, services| {
            let secrets = service_of::<SecretManager>(services)?;
            Ok(Arc::new(PostgresStore::new(connections.of(&config, secrets))))
        })
    }
}
