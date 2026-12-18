//! The sections of the configuration: each claimed once, by the plugin whose types read it or by
//! the program, none left over, and the agent side's under `agents` alone.

mod common;

use agent::Tool;
use common::frontend_of;
use identity::api::{IdentityError, Users};
use microkernel::{
    ComponentDescriptor, FacetType, Microkernel, OwnerProvided, Plugin, PluginBuilder, WiringError,
};
use scenarios::{Server, compose, configured};
use security::api::SecurityContext;
use serde_json::{Value, json};
use std::sync::Mutex;

/// What the greeter of the microkernel says to a user it makes; `None` if anything on the way
/// fails.
fn greeting(microkernel: &Microkernel) -> Option<String> {
    let users = frontend_of::<dyn Users>(microkernel).ok()?;
    let ada = users.create(&SecurityContext::System, "ada").ok()?;
    let config = [ComponentDescriptor::new("greeter", "greeter")];
    let tools = microkernel
        .container(&config, &[FacetType::of::<dyn Tool>()], OwnerProvided::new())
        .ok()?;
    Some(tools.all::<dyn Tool>().ok()?.first()?.call(ada))
}

fn microkernel_of(tree: Value) -> Result<Microkernel, WiringError> {
    configured(tree, &[], &[], &[]).map(|(microkernel, _)| microkernel)
}

#[test]
fn a_section_is_read_by_the_types_of_its_plugin() {
    let tree = json!({
        "identity": { "longest_name": 3 },
        "agents": { "greeter": { "greeting": "hi" } },
    });
    let microkernel = microkernel_of(tree).unwrap();
    assert_eq!(greeting(&microkernel).as_deref(), Some("hi, ada"));
    let users = frontend_of::<dyn Users>(&microkernel).unwrap();
    let long = users.create(&SecurityContext::System, "adalbert");
    assert_eq!(long, Err(IdentityError::Invalid("adalbert".into())));
}

#[test]
fn a_section_left_out_is_its_default() {
    let microkernel = compose(&[], &[], &[]).unwrap();
    assert_eq!(greeting(&microkernel).as_deref(), Some("hello, ada"));
}

#[test]
fn a_section_that_cannot_be_read_names_its_key() {
    let refused = microkernel_of(json!({ "identity": { "longest": 3 } })).err();
    let Some(WiringError::SectionUnreadable { section, .. }) = refused else {
        panic!("an unknown key is taken");
    };
    assert_eq!(section, "identity");
}

/// A plugin that claims a section by a name, and keeps what it read.
struct Claimant {
    name: &'static str,
    section: &'static str,
    read: Mutex<Value>,
}

impl Claimant {
    fn of(name: &'static str, section: &'static str) -> Claimant {
        Claimant { name, section, read: Mutex::new(Value::Null) }
    }

    fn read(&self) -> Value {
        self.read.lock().map(|read| read.clone()).unwrap_or_default()
    }
}

impl Plugin for Claimant {
    fn name(&self) -> &'static str {
        self.name
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let read: Value = builder.section(self.section)?;
        if let Ok(mut kept) = self.read.lock() {
            *kept = read;
        }
        Ok(())
    }
}

#[test]
fn a_section_claimed_twice_is_refused_naming_both() {
    let rival = Claimant::of("rival", "identity");
    let refused = configured(Value::Null, &[&rival], &[], &[]).err();
    let what = "section identity".to_owned();
    let (first, second) = ("plugin identity".to_owned(), "plugin rival".to_owned());
    assert_eq!(refused, Some(WiringError::RegisteredTwice { what, first, second }));
}

#[test]
fn a_section_none_claims_is_refused_naming_its_key() {
    let refused = microkernel_of(json!({ "identiti": {} })).err();
    assert_eq!(refused, Some(WiringError::SectionUnclaimed { section: "identiti".into() }));
    let refused = microkernel_of(json!({ "agents": { "greater": {} } })).err();
    let section = "agents.greater".to_owned();
    assert_eq!(refused, Some(WiringError::SectionUnclaimed { section }));
}

#[test]
fn the_agent_side_reads_its_own_sections_alone() {
    // An agent side's plugin naming the identity's section is handed `agents.identity`, never the
    // platform's: the same name is two sections, each with its own claimant.
    let tree = json!({
        "identity": { "longest_name": 3 },
        "agents": { "identity": { "said": "the agent side's" } },
    });
    let prying = Claimant::of("prying", "identity");
    configured(tree, &[], &[], &[&prying]).unwrap();
    assert_eq!(prying.read(), json!({ "said": "the agent side's" }));
    // And the platform may not claim the agent side's sections whole.
    let greedy = Claimant::of("greedy", "agents");
    let refused = configured(Value::Null, &[&greedy], &[], &[]).err();
    let claimant = "plugin greedy".to_owned();
    assert_eq!(refused, Some(WiringError::SectionReserved { section: "agents".into(), claimant }));
}

#[test]
fn the_program_claims_its_own_section() {
    let (_, server) = configured(json!({ "server": { "port": 9000 } }), &[], &[], &[]).unwrap();
    assert_eq!(server, Server { port: 9000 });
    let (_, server) = configured(Value::Null, &[], &[], &[]).unwrap();
    assert_eq!(server, Server::default());
    let rival = Claimant::of("rival", "server");
    let refused = configured(Value::Null, &[&rival], &[], &[]).err();
    let what = "section server".to_owned();
    let (first, second) = ("the program".to_owned(), "plugin rival".to_owned());
    assert_eq!(refused, Some(WiringError::RegisteredTwice { what, first, second }));
}
