//! How the kernel serves a library's registration (`caelumora_api::library`, issue 516): the part
//! of the `KernelBuilder` a library may use.

use crate::kernel::KernelBuilder;
use anyhow::Result;
use caelumora_api::actor::{AgentFactory, Threads};
use caelumora_api::component::LibraryComponents;
use caelumora_api::library::LibraryBuilder;
use caelumora_domain::agent::PersonalityKind;
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::prompt_catalogue::PromptError;
use caelumora_domain::type_map::{ErasedArc, TypeKey};
use serde_json::Value;

/// The part of the `KernelBuilder` a library registers with.
pub(crate) struct ForLibrary<'a, 'w>(pub(crate) &'a mut KernelBuilder<'w>);

impl LibraryBuilder for ForLibrary<'_, '_> {
    fn components(&mut self) -> LibraryComponents<'_> {
        self.0.components().library_components()
    }

    fn register_agent_kind(
        &mut self,
        kind: PersonalityKind,
        facets: &'static [TypeKey],
        defaults: ComponentConfig,
        threads: Threads,
        factory: AgentFactory,
    ) -> Result<()> {
        Ok(self.0.register_agent_kind(kind, facets, defaults, threads, factory)?)
    }

    fn add_prompts(&mut self, namespace: &str, yaml: &str) -> Result<(), PromptError> {
        self.0.prompts().add(namespace, yaml)
    }

    fn section(&mut self, name: &str) -> Result<Option<Value>> {
        Ok(self.0.library_section(name)?)
    }

    fn provide_erased(&mut self, service: ErasedArc) -> Result<()> {
        Ok(self.0.offer(service)?)
    }
}
