//! The program's composition: the plugins it is built of, each listed with the circle and role it
//! gives them.

use agent::AgentPlugin;
use bus::BusPlugin;
use groups::GroupsPlugin;
use identity::IdentityPlugin;
use locks::LocksPlugin;
use microkernel::{Microkernel, MicrokernelBuilder, Plugin, WiringError};
use procedures::ProceduresPlugin;
use security::SecurityPlugin;
use serde::Deserialize;
use serde_json::Value;

/// What the configuration says of the program's own server (section `server`): where it listens -
/// a section the program claims itself, as no plugin reads it.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    /// The port it listens on.
    pub port: u16,
}

impl Default for Server {
    fn default() -> Server {
        Server { port: 8080 }
    }
}

/// The program's microkernel, with the plugins given besides its own: of the platform, carrying out
/// procedures, of the agent side; configured by nothing.
///
/// # Errors
/// What `MicrokernelBuilder::build` returns.
pub fn compose(
    platform: &[&dyn Plugin],
    procedures: &[&dyn Plugin],
    agents: &[&dyn Plugin],
) -> Result<Microkernel, WiringError> {
    let tree = Value::Null;
    configured(tree, platform, procedures, agents).map(|(microkernel, _)| microkernel)
}

/// The program's microkernel as `compose` makes it, configured by the tree, and the program's own
/// section of it, the server's.
///
/// # Errors
/// What claiming the program's section and `MicrokernelBuilder::build` return.
pub fn configured(
    tree: Value,
    platform: &[&dyn Plugin],
    procedures: &[&dyn Plugin],
    agents: &[&dyn Plugin],
) -> Result<(Microkernel, Server), WiringError> {
    let mut builder = MicrokernelBuilder::new(tree)
        .platform(&SecurityPlugin)
        .platform(&BusPlugin)
        .platform(&LocksPlugin)
        .platform(&IdentityPlugin)
        .platform(&GroupsPlugin)
        .procedures(&ProceduresPlugin)
        .agents(&AgentPlugin);
    for plugin in platform {
        builder = builder.platform(*plugin);
    }
    for plugin in procedures {
        builder = builder.procedures(*plugin);
    }
    for plugin in agents {
        builder = builder.agents(*plugin);
    }
    let server = builder.section("server")?;
    Ok((builder.build()?, server))
}
