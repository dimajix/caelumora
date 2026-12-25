//! The sections of the configuration: claimed by the plugins as they register, among those of
//! their trust, and refused where none claimed one once all registered.

use caelumora_microkernel::{MicrokernelBuilder, Plugin, PluginBuilder, Sections, WiringError};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// A plugin that claims the section of its name, and fails unless it reads what it expects.
struct Claims(&'static str, Value);

impl Plugin for Claims {
    fn name(&self) -> &'static str {
        self.0
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let read: Value = builder.section()?;
        if read != self.1 {
            return Err(builder.failed(format!("it read {read}")));
        }
        Ok(())
    }
}

/// The sections of the platform: `name` with `value`.
fn of_the_platform(name: &str, value: Value) -> Sections {
    Sections { platform: BTreeMap::from([(name.to_string(), value)]), ..Sections::default() }
}

#[test]
fn a_plugin_reads_the_section_of_its_trust_it_claims() {
    let platform: Arc<dyn Plugin> = Arc::new(Claims("limits", json!({ "max": 2 })));
    // A section of the same name of the agent side is another, left out here.
    let agents: Arc<dyn Plugin> = Arc::new(Claims("limits", Value::Null));
    let built = MicrokernelBuilder::new(of_the_platform("limits", json!({ "max": 2 })))
        .with_platform([platform])
        .with_agent_side([agents])
        .build();
    assert!(built.is_ok(), "each read its own section: {:?}", built.err());
}

#[test]
fn a_section_nobody_claims_is_refused_once_every_plugin_registered() {
    let refused = MicrokernelBuilder::new(of_the_platform("limits", json!({})))
        .with_agent_side([Arc::new(Claims("limits", Value::Null)) as Arc<dyn Plugin>])
        .build()
        .map(drop)
        .expect_err("the platform's section is claimed by nobody");
    assert_eq!(
        refused.to_string(),
        "the configuration has a section 'plugins.limits' that nobody claims",
        "the agent side claims among its own sections alone"
    );
}

#[test]
fn a_section_two_plugins_claim_is_refused_naming_both() {
    let first: Arc<dyn Plugin> = Arc::new(Claims("limits", Value::Null));
    let again: Arc<dyn Plugin> = Arc::new(Claims("limits", Value::Null));
    // A plugin claims the section of its name alone: two claim one only as two plugins of a name.
    let refused = MicrokernelBuilder::new(Sections::default())
        .with_platform([first, again])
        .build()
        .map(drop)
        .expect_err("a section is claimed once");
    assert_eq!(
        refused.to_string(),
        "the section 'plugins.limits' of the configuration is registered by the plugin limits and \
         again by the plugin limits",
        "the refusal names the section and both plugins"
    );
}
