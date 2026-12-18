//! The agent side's stand-in: the component kinds a plugin of the agent side brings, and the
//! facets they offer.
//!
//! The program lists it as `agents`, so its components are `Component` of the circle `Agent`
//! whatever they declare, and reach only what reaches that circle - the identity's `Directory`,
//! not its `Users`.
//!
//! The compiler holds the trust boundary: the agent side names the identity's domain crate,
//!
//! ```
//! use identity_domain::agent::Directory;
//!
//! fn shown(directory: &dyn Directory, user: domain::UserId) -> Option<String> {
//!     directory.name_of(user)
//! }
//! ```
//!
//! but no interface of the platform, as it links no crate of it:
//!
//! ```compile_fail
//! use identity::api::Users;
//!
//! fn read(_: &dyn Users) {}
//! ```

use domain::UserId;
use identity_domain::agent::Directory;
use microkernel::{ComponentKind, Plugin, PluginBuilder, Provided, WiringError};
use serde::Deserialize;
use std::sync::Arc;

/// A tool an agent's model may call: the facet many components contribute to.
pub trait Tool: Send + Sync {
    /// Its name.
    fn name(&self) -> String;

    /// Calls it about the user.
    fn call(&self, user: UserId) -> String;
}

/// A part of an agent's prompt: a facet an agent asks for beside its tools.
pub trait Prompt: Send + Sync {
    /// The text it adds.
    fn text(&self) -> String;
}

/// What the configuration says of the greeter (section `agents.greeter`): how it greets.
#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct GreeterSection {
    greeting: String,
}

impl Default for GreeterSection {
    fn default() -> GreeterSection {
        GreeterSection { greeting: "hello".into() }
    }
}

/// Greets a user by the name the directory shows.
struct Greeter {
    greeting: String,
    directory: Arc<dyn Directory>,
}

impl Tool for Greeter {
    fn name(&self) -> String {
        "greet".into()
    }

    fn call(&self, user: UserId) -> String {
        let name = self.directory.name_of(user).unwrap_or_else(|| "stranger".into());
        format!("{}, {name}", self.greeting)
    }
}

/// Names the other tools of its agent.
struct Catalogue {
    others: Vec<String>,
}

impl Tool for Catalogue {
    fn name(&self) -> String {
        "catalogue".into()
    }

    fn call(&self, _: UserId) -> String {
        self.others.join(", ")
    }
}

struct Briefing;

impl Prompt for Briefing {
    fn text(&self) -> String {
        "be brief".into()
    }
}

/// The agent side's plugin: the component kinds it brings.
pub struct AgentPlugin;

impl Plugin for AgentPlugin {
    fn name(&self) -> &'static str {
        "agent"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let section: GreeterSection = builder.section("greeter")?;
        builder.component(
            ComponentKind::new("greeter", move |wiring| {
                let greeting = section.greeting.clone();
                let tool: Arc<dyn Tool> = Arc::new(Greeter { greeting, directory: wiring.get()? });
                Ok(Provided::new().with(tool))
            })
            .provides::<dyn Tool>()
            .uses::<dyn Directory>(),
        )?;
        builder.component(
            ComponentKind::new("catalogue", |wiring| {
                let others = wiring.all::<dyn Tool>()?.iter().map(|tool| tool.name()).collect();
                let tool: Arc<dyn Tool> = Arc::new(Catalogue { others });
                Ok(Provided::new().with(tool))
            })
            .provides::<dyn Tool>()
            .needs::<dyn Tool>(),
        )?;
        builder.component(
            ComponentKind::new("briefing", |_| {
                let prompt: Arc<dyn Prompt> = Arc::new(Briefing);
                Ok(Provided::new().with(prompt))
            })
            .provides::<dyn Prompt>(),
        )
    }
}
