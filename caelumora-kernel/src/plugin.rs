//! Plugins: subjects joined to the kernel as crates linked into the program, not loaded at run
//! time. A plugin declares through the service `kernel` what it uses and collects of the other
//! services beside what the kernel does (`wired`), such as the backends of its service; then, with
//! the kernel's services and managers made (`KernelBuilder`), it registers its component kinds,
//! the stores of its kinds and the managers that keep them, as services, the members of a scope,
//! its sections of the configuration and of the seed. Which plugins are in is the program's
//! choice; the kernel knows none.

pub use caelumora_microkernel::ServiceDecl;

use crate::kernel::KernelBuilder;
use anyhow::Result;

/// A subject joined to the kernel, after the pattern of Bevy's `Plugin::build`.
pub trait Plugin: Send + Sync {
    /// Its name, as messages name it.
    fn name(&self) -> &'static str;

    /// The service `kernel` as it is declared, with the backends of its service the plugin needs,
    /// which the kernel collects for it (`KernelBuilder::make_named`). Nothing unless it says
    /// otherwise.
    fn wired(&self, kernel: ServiceDecl) -> ServiceDecl {
        kernel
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
    use crate::kernel::Acting;
    use crate::kernel::Kernel;
    use crate::seed::SeedSection;
    use crate::session::view::Viewer;
    use crate::testing::TestKernel;
    use async_trait::async_trait;
    use caelumora_api::component::{ComponentFacets, ComponentKind};
    use caelumora_domain::component::testing::make_components;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::define_id;
    use caelumora_domain::group::Group;
    use caelumora_domain::query::NoField;
    use caelumora_domain::security::{Secured, SecurityAttributes};
    use caelumora_domain::store::{EntityKind, NoEntity, StoreError, StoreRecord, Stored};
    use caelumora_domain::type_map::TypeKey;
    use caelumora_security::{Policies, SecurityContext};
    use caelumora_store::{EntityStore, Persistence};
    use serde::{Deserialize, Serialize};
    use serde_json::Value;
    use std::fs;
    use std::sync::Arc;

    define_id!(NoteId);

    /// The kind of the plugin.
    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct Note {
        id: NoteId,
        text: String,
        #[serde(default = "SecurityAttributes::systems")]
        security_attributes: SecurityAttributes,
        /// What the store keeps of it beside its content.
        #[serde(flatten)]
        record: StoreRecord,
    }

    impl Secured for Note {
        fn security_attributes(&self) -> &SecurityAttributes {
            &self.security_attributes
        }
    }

    impl Stored for Note {
        const KIND: EntityKind = EntityKind::new("note");
        type Id = NoteId;
        type Parent = NoEntity;
        type Field = NoField;

        fn id(&self) -> NoteId {
            self.id
        }

        fn address(&self) -> NoteId {
            self.id()
        }

        fn record(&self) -> &StoreRecord {
            &self.record
        }

        fn record_mut(&mut self) -> &mut StoreRecord {
            &mut self.record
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
                type Parent = NoEntity;
                type Field = NoField;
                fn id(&self) -> NoteId {
                    self.0.id
                }

                fn address(&self) -> NoteId {
                    self.id()
                }

                fn record(&self) -> &StoreRecord {
                    self.0.record()
                }

                fn record_mut(&mut self) -> &mut StoreRecord {
                    self.0.record_mut()
                }
            }
            kernel.entity_store::<Groupie>()?;
            Ok(())
        }
    }

    /// The kernel with `plugin` alone, configured as `config` says, or why it could not be built.
    fn built(config: AppConfig, plugin: impl Plugin + 'static) -> Result<Arc<Kernel>> {
        TestKernel { config, plugins: vec![Arc::new(plugin)], ..Default::default() }.try_build()
    }

    #[tokio::test]
    async fn a_plugin_brings_its_kind_its_manager_its_component_and_its_sections() {
        let store = Persistence::in_memory(Policies::permitting_all());
        let config = AppConfig::from_yaml("plugins:\n  notes:\n    greeting: hello\n").unwrap();
        let kernel = TestKernel {
            store: store.clone(),
            config,
            plugins: vec![Arc::new(Notes)],
            ..Default::default()
        }
        .build();

        let notebook = kernel.services().get::<Notebook>().expect("its manager, a service");
        assert_eq!(notebook.greeting, "hello", "its section of the configuration");
        let views = kernel.views(Viewer::new(SecurityContext::system()));
        assert!(views.service::<Notebook>().is_some(), "reached by its views");

        // Its component kind, given the manager it uses.
        let context =
            Acting::given(SecurityContext::system()).build_context(kernel.services().clone());
        let config = make_components(&[("notebook", "notebook")]);
        kernel
            .component_builder()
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
        let notes = store.entity_store::<Note>().unwrap();
        let note = notes
            .get(
                &SecurityContext::system(),
                "3f9a5e56-e5ea-43f9-9114-2098a6f417a9".parse().unwrap(),
            )
            .await
            .expect("seeded");
        assert_eq!(note.text, "remember");
    }

    #[test]
    fn a_section_of_the_configuration_nobody_claims_is_an_error() {
        let refused = built(
            AppConfig::from_yaml("plugins:\n  notez:\n    greeting: hello\n").unwrap(),
            Notes,
        )
        .expect_err("a typo");
        assert!(refused.to_string().contains("'plugins.notez'"), "{refused}");
        let unreadable =
            built(AppConfig::from_yaml("plugins:\n  notes:\n    greting: hello\n").unwrap(), Notes)
                .expect_err("not its section");
        assert!(format!("{unreadable:#}").contains("greting"), "{unreadable:#}");
        let again =
            TestKernel { plugins: vec![Arc::new(Notes), Arc::new(Notes)], ..Default::default() }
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
        let refused = built(AppConfig::default(), Impostor).expect_err("named as the groups are");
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
