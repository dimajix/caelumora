//! Plugins (issue 323): subjects joined to the kernel as crates linked into the program, not loaded
//! at run time. A plugin registers what it brings when the kernel is built, in two steps: first the
//! backends of the kernel's services (`Backends`, issue 324), before anything is made; then, with
//! the kernel's services and managers made (`KernelBuilder`), its component kinds, the stores of
//! its kinds and the managers that keep them, as services, the members of a scope, its sections of
//! the configuration and of the seed. Which plugins are in is the program's choice; the kernel
//! knows none.

use crate::backend::Backends;
use crate::kernel::KernelBuilder;
use anyhow::Result;
use caelumora_api::error::RegisteredTwice;

/// A subject joined to the kernel, after the pattern of Bevy's `Plugin::build`.
pub trait Plugin: Send + Sync {
    /// Its name, as messages name it.
    fn name(&self) -> &'static str;

    /// Registers the backends it brings with `backends` - before the services they serve are made,
    /// so before `register`. None unless it says otherwise.
    ///
    /// # Errors
    /// `RegisteredTwice` if one of them is of a type registered for its service already.
    fn backends(&self, _backends: &mut Backends) -> Result<(), RegisteredTwice> {
        Ok(())
    }

    /// Registers what it brings with `kernel`.
    ///
    /// # Errors
    /// If its section of the configuration cannot be read, or a store of
    /// its cannot be opened - the process does not start then.
    fn register(&self, kernel: &mut KernelBuilder) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::BuildContext;
    use crate::kernel::Kernel;
    use crate::seed::SeedSection;
    use crate::testing::TestKernel;
    use crate::view::Viewer;
    use async_trait::async_trait;
    use caelumora_api::component::service_of;
    use caelumora_api::component::{ComponentFacets, ComponentKind};
    use caelumora_api::component::{NoParams, Params};
    use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::define_id;
    use caelumora_domain::group::Group;
    use caelumora_domain::query::NoField;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::secret::SecretResult;
    use caelumora_domain::security::{Secured, SecurityAttributes};
    use caelumora_domain::store::{
        EntityKind, NoEntity, Revision, StoreError, StoreResult, Stored,
    };
    use caelumora_domain::type_map::TypeKey;
    use caelumora_domain::value::secret_ref::SecretRef;
    use caelumora_security::secret::{SecretManager, SecretProvider};
    use caelumora_security::{Policies, SecurityContext};
    use caelumora_store::documents::{DocumentOf, DocumentStorage};
    use caelumora_store::history::HistoryStore;
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::transcript::TranscriptStore;
    use caelumora_store::{EntityStore, Persistence, PersistenceBackend, StateStore};
    use serde::{Deserialize, Serialize};
    use serde_json::Value;
    use std::fs;
    use std::ops::Not;
    use std::sync::Arc;

    define_id!(NoteId);

    /// The kind of the plugin.
    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct Note {
        id: NoteId,
        text: String,
        #[serde(default = "SecurityAttributes::systems")]
        security_attributes: SecurityAttributes,
        #[serde(default)]
        deleted: Option<Removal>,
        #[serde(default)]
        revision: Revision,
        #[serde(default, skip_serializing_if = "Not::not")]
        purging: bool,
    }

    impl Secured for Note {
        fn security_attributes(&self) -> &SecurityAttributes {
            &self.security_attributes
        }
    }

    impl Stored for Note {
        const KIND: EntityKind = EntityKind::new("note");
        type Id = NoteId;
        type Within = NoEntity;
        type Field = NoField;

        fn id(&self) -> NoteId {
            self.id
        }

        fn address(&self) -> NoteId {
            self.id()
        }

        fn deleted(&self) -> Option<&Removal> {
            self.deleted.as_ref()
        }

        fn set_deleted(&mut self, deleted: Option<Removal>) {
            self.deleted = deleted;
        }

        fn revision(&self) -> Revision {
            self.revision
        }

        fn set_revision(&mut self, revision: Revision) {
            self.revision = revision;
        }

        fn purging(&self) -> bool {
            self.purging
        }

        fn set_purging(&mut self) {
            self.purging = true;
        }
    }

    /// The manager of the plugin's kind, offered as a service.
    #[derive(Debug)]
    struct Notebook {
        notes: Arc<dyn EntityStore<Note>>,
        greeting: String,
    }

    #[async_trait]
    impl SeedSection for Notebook {
        async fn seed(&self, section: Value) -> Result<()> {
            for mut note in serde_json::from_value::<Vec<Note>>(section)? {
                self.notes.create(&SecurityContext::system(), &mut note).await?;
            }
            Ok(())
        }
    }

    /// The plugin's section of the configuration.
    #[derive(Debug, Default, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct NotesConfig {
        greeting: String,
    }

    struct Notes;

    impl Plugin for Notes {
        fn name(&self) -> &'static str {
            "notes"
        }

        fn register(&self, kernel: &mut KernelBuilder) -> Result<()> {
            let config: NotesConfig = kernel.config("notes")?;
            let notebook = Arc::new(Notebook {
                notes: kernel.entity_store::<Note>()?,
                greeting: config.greeting,
            });
            kernel.provide(Arc::clone(&notebook))?;
            kernel.seed_section("notes", notebook)?;
            kernel.components().register(
                ComponentKind::new("notebook").provides::<Notebook>().uses::<Notebook>(),
                |_, context| {
                    let notebook = Arc::clone(context.service::<Notebook>()?);
                    Ok(ComponentFacets::empty().with(notebook))
                },
            )?;
            Ok(())
        }
    }

    /// A plugin of a kind named as the kernel's groups are.
    struct Impostor;

    impl Plugin for Impostor {
        fn name(&self) -> &'static str {
            "impostor"
        }

        fn register(&self, kernel: &mut KernelBuilder) -> Result<()> {
            kernel.entity_store::<Group>()?;
            #[derive(Debug, Clone, Serialize, Deserialize)]
            struct Groupie(Note);
            impl Secured for Groupie {
                fn security_attributes(&self) -> &SecurityAttributes {
                    &self.0.security_attributes
                }
            }
            impl Stored for Groupie {
                const KIND: EntityKind = Group::KIND;
                type Id = NoteId;
                type Within = NoEntity;
                type Field = NoField;
                fn id(&self) -> NoteId {
                    self.0.id
                }

                fn address(&self) -> NoteId {
                    self.id()
                }
                fn deleted(&self) -> Option<&Removal> {
                    self.0.deleted()
                }
                fn set_deleted(&mut self, deleted: Option<Removal>) {
                    self.0.set_deleted(deleted);
                }

                fn revision(&self) -> Revision {
                    self.0.revision()
                }

                fn set_revision(&mut self, revision: Revision) {
                    self.0.set_revision(revision);
                }

                fn purging(&self) -> bool {
                    self.0.purging()
                }

                fn set_purging(&mut self) {
                    self.0.set_purging();
                }
            }
            kernel.entity_store::<Groupie>()?;
            Ok(())
        }
    }

    /// A plugin that brings a backend of a service of the kernel: secrets from a place of its own.
    struct Vault;

    #[derive(Debug)]
    struct VaultSecrets(String);

    #[async_trait]
    impl SecretProvider for VaultSecrets {
        async fn get_secret(&self, _key: &str) -> SecretResult<Option<String>> {
            Ok(Some(self.0.clone()))
        }
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct VaultConfig {
        secret: String,
    }

    impl Params for VaultConfig {}

    impl Plugin for Vault {
        fn name(&self) -> &'static str {
            "vault"
        }

        fn backends(&self, backends: &mut Backends) -> Result<(), RegisteredTwice> {
            backends.register::<dyn SecretProvider, _, _>("vault", |_, config: VaultConfig, _| {
                Ok(Arc::new(VaultSecrets(config.secret)))
            })
        }

        fn register(&self, _kernel: &mut KernelBuilder) -> Result<()> {
            Ok(())
        }
    }

    /// The kernel with `plugin` alone, configured as `config` says, or why it could not be built.
    fn built(config: AppConfig, plugin: &dyn Plugin) -> Result<Arc<Kernel>> {
        TestKernel { config, plugins: vec![plugin], ..Default::default() }.try_build()
    }

    #[tokio::test]
    async fn a_plugin_brings_its_kind_its_manager_its_component_and_its_sections() {
        let store = Persistence::in_memory();
        let config = AppConfig::from_yaml("plugins:\n  notes:\n    greeting: hello\n").unwrap();
        let kernel = TestKernel {
            store: store.clone(),
            config,
            plugins: vec![&Notes],
            ..Default::default()
        }
        .build();

        let notebook = kernel.services().get::<Notebook>().expect("its manager, a service");
        assert_eq!(notebook.greeting, "hello", "its section of the configuration");
        let views = kernel.views(Viewer::new(SecurityContext::system()));
        assert!(views.service::<Notebook>().is_some(), "reached by its views");

        // Its component kind, given the manager it uses.
        let context = BuildContext::new(SecurityContext::system(), kernel.services().clone());
        let config = ComponentConfig {
            component_nodes: vec![ComponentDescriptor::new("notebook", "notebook")],
        };
        kernel
            .component_registry()
            .build(&config, &[TypeKey::of::<Notebook>()], &context)
            .await
            .expect("built with its service");

        // Its seed section, into the store of its kind - the one the backend
        // gives whoever asks.
        let dir = tempfile::tempdir().unwrap();
        let seed = dir.path().join("seed.yaml");
        fs::write(&seed, "notes:\n- id: 3f9a5e56-e5ea-43f9-9114-2098a6f417a9\n  text: remember\n")
            .unwrap();
        kernel.seed(&[seed]).await.unwrap();
        let notes = store.entity_store::<Note>(&Policies::permitting_all()).unwrap();
        let note = notes
            .get(
                &SecurityContext::system(),
                "3f9a5e56-e5ea-43f9-9114-2098a6f417a9".parse().unwrap(),
            )
            .await
            .expect("seeded");
        assert_eq!(note.text, "remember");
    }

    /// Brings a backend of the stores, `probe`, kept in memory, that can be
    /// made only with the secrets at hand - as a database that connects by
    /// one.
    struct Probe;

    impl Plugin for Probe {
        fn name(&self) -> &'static str {
            "probe"
        }

        fn backends(&self, backends: &mut Backends) -> Result<(), RegisteredTwice> {
            backends.register::<dyn PersistenceBackend, _, _>(
                "probe",
                |_, _: NoParams, services| {
                    service_of::<SecretManager>(services)?;
                    Ok(Arc::new(MemoryStore::new()))
                },
            )
        }

        fn register(&self, _kernel: &mut KernelBuilder) -> Result<()> {
            Ok(())
        }
    }

    /// The backends of the stores are made with the secrets at hand (issue
    /// 447), which are made before them.
    #[tokio::test]
    async fn a_backend_of_the_stores_is_given_the_secrets() {
        let config = AppConfig::from_yaml(
            "persistence:\n  entity_store:\n    type: probe\n  state_store:\n    type: probe\n",
        )
        .unwrap();
        KernelBuilder::from_config(&config, &[&Probe])
            .await
            .expect("made with the secrets")
            .build()
            .unwrap();
    }

    /// Brings a backend of the stores, `ledger`, that keeps the entities
    /// alone - as a database of the entities, before it keeps the states.
    struct Ledger;

    #[derive(Debug)]
    struct EntitiesAlone(MemoryStore);

    impl PersistenceBackend for EntitiesAlone {
        fn documents(
            &self,
            kind: EntityKind,
            document_of: DocumentOf,
        ) -> StoreResult<Arc<dyn DocumentStorage>> {
            self.0.documents(kind, document_of)
        }

        fn state_store(self: Arc<Self>) -> StoreResult<Arc<dyn StateStore>> {
            Err(StoreError::Backend("the ledger keeps no states".to_string()))
        }

        fn history_store(self: Arc<Self>) -> StoreResult<Arc<dyn HistoryStore>> {
            Err(StoreError::Backend("the ledger keeps no histories".to_string()))
        }

        fn transcript_store(self: Arc<Self>) -> StoreResult<Arc<dyn TranscriptStore>> {
            Err(StoreError::Backend("the ledger keeps no transcripts".to_string()))
        }
    }

    impl Plugin for Ledger {
        fn name(&self) -> &'static str {
            "ledger"
        }

        fn backends(&self, backends: &mut Backends) -> Result<(), RegisteredTwice> {
            backends.register::<dyn PersistenceBackend, _, _>("ledger", |_, _: NoParams, _| {
                Ok(Arc::new(EntitiesAlone(MemoryStore::new())))
            })
        }

        fn register(&self, _kernel: &mut KernelBuilder) -> Result<()> {
            Ok(())
        }
    }

    /// A backend that keeps the entities alone is the entity store beside
    /// another of the states (issue 448), and fails the start as the state
    /// store, naming it.
    #[tokio::test]
    async fn a_backend_of_the_entities_alone_is_no_state_store() {
        let beside = AppConfig::from_yaml(
            "persistence:\n  entity_store:\n    type: ledger\n  state_store:\n    type: memory\n",
        )
        .unwrap();
        KernelBuilder::from_config(&beside, &[&Ledger])
            .await
            .expect("the states kept in memory")
            .build()
            .unwrap();
        let alone = AppConfig::from_yaml(
            "persistence:\n  entity_store:\n    type: ledger\n  state_store:\n    type: ledger\n",
        )
        .unwrap();
        let refused = KernelBuilder::from_config(&alone, &[&Ledger])
            .await
            .map(|_| ())
            .expect_err("it keeps no states");
        assert!(
            format!("{refused:#}")
                .contains("Cannot make the state store: backend: the ledger keeps no states"),
            "{refused:#}"
        );
    }

    #[tokio::test]
    async fn a_plugin_brings_a_backend_of_a_service_of_the_kernel() {
        let config = AppConfig::from_yaml(
            "secrets:\n  vaults:\n    remote:\n      type: vault\n      secret: s3cr3t\n",
        )
        .unwrap();
        let kernel = KernelBuilder::from_config(&config, &[&Vault]).await.unwrap().build().unwrap();
        assert_eq!(
            kernel
                .secret_manager()
                .resolve(&SecurityContext::system(), &SecretRef::new("remote/ANY").unwrap(), None)
                .await
                .unwrap(),
            "s3cr3t",
            "made by the plugin's factory"
        );
        let without = KernelBuilder::from_config(&config, &[])
            .await
            .map(|_| ())
            .expect_err("nobody brings it");
        assert!(
            format!("{without:#}").contains("the vault of secrets 'remote' (vault)"),
            "{without:#}"
        );
    }

    #[test]
    fn a_section_of_the_configuration_nobody_claims_is_an_error() {
        let refused = built(
            AppConfig::from_yaml("plugins:\n  notez:\n    greeting: hello\n").unwrap(),
            &Notes,
        )
        .expect_err("a typo");
        assert!(refused.to_string().contains("'plugins.notez'"), "{refused}");
        let unreadable = built(
            AppConfig::from_yaml("plugins:\n  notes:\n    greting: hello\n").unwrap(),
            &Notes,
        )
        .expect_err("not its section");
        assert!(format!("{unreadable:#}").contains("greting"), "{unreadable:#}");
        let again = TestKernel { plugins: vec![&Notes, &Notes], ..Default::default() }
            .try_build()
            .expect_err("claimed twice");
        assert_eq!(
            format!("{again:#}"),
            "Cannot register the plugin notes: The section 'plugins.notes' of the configuration is \
             registered by the plugin notes and again by the plugin notes",
            "{again:#}"
        );
    }

    #[test]
    fn a_kind_named_as_another_is_refused() {
        let refused = built(AppConfig::default(), &Impostor).expect_err("named as the groups are");
        assert!(refused.to_string().contains("impostor"), "names the plugin: {refused}");
        assert!(
            matches!(
                refused.root_cause().downcast_ref::<StoreError>(),
                Some(StoreError::Conflict(_))
            ),
            "{refused:#}"
        );
    }
}
