//! How models served by Ollama are joined to a program: as a plugin of the microkernel that brings
//! backends of the models of the plugin `caelumora-model` alone. Which of them an agent talks to
//! the configuration says, and the program where it says none.

use crate::client;
use crate::client::OLLAMA_BACKEND;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::config::{AppConfig, BackendConfig};
use caelumora_factory::{BackendFactories, Backends};
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use caelumora_model::plugin::with_default_language_model;
use caelumora_model::LanguageModelBackend;
use serde_json::Value;
use std::sync::Arc;

/// The backend `ollama`, as a plugin.
#[derive(Debug, Default)]
pub struct OllamaModelPlugin;

impl Plugin for OllamaModelPlugin {
    fn name(&self) -> &'static str {
        "model_ollama"
    }

    /// Registers the service `model_ollama`, which brings the backend.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let brought = Arc::new(OllamaModelPlugin);
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn BackendFactories<dyn LanguageModelBackend>>(brought, Reach::SERVICES),
        )
    }
}

impl BackendFactories<dyn LanguageModelBackend> for OllamaModelPlugin {
    fn register(
        &self,
        registrar: &str,
        backends: &mut Backends<dyn LanguageModelBackend>,
    ) -> Result<(), RegisteredTwice> {
        client::register_backend(registrar, backends)
    }
}

/// `config`, with a model served by a local Ollama where its section `plugins.model` names no
/// language model - the backend `ollama` without parameters -, for a program that makes it the
/// model it offers (issues 329, 520).
pub fn with_local_model(config: AppConfig) -> AppConfig {
    let local = BackendConfig::new(OLLAMA_BACKEND, Value::Null);
    with_default_language_model(config, OLLAMA_BACKEND, local)
}
