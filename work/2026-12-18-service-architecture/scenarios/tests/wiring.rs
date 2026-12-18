//! How the microkernel wires: one engine for services and components, cycles refused, everything
//! registered once.

mod common;

use agent::{AgentPlugin, Prompt, Tool};
use common::frontend_of;
use identity::api::Users;
use microkernel::{
    Circle, ComponentDescriptor, ComponentKind, Container, FacetType, Microkernel, OwnerProvided,
    Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError,
};
use scenarios::compose;
use security::api::AccessPolicy;
use security::api::SecurityContext;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn agent(microkernel: &Microkernel, kinds: &[&str]) -> Result<Container, WiringError> {
    let config: Vec<_> = kinds.iter().map(|kind| ComponentDescriptor::new(kind, kind)).collect();
    microkernel.container(&config, &[FacetType::of::<dyn Tool>()], OwnerProvided::new())
}

#[test]
fn components_are_wired_on_the_services_by_the_same_engine() {
    let microkernel = compose(&[], &[], &[]).unwrap();
    let users = frontend_of::<dyn Users>(&microkernel).unwrap();
    let ada = users.create(&SecurityContext::System, "ada").unwrap();
    let tools = agent(&microkernel, &["greeter", "catalogue"]).unwrap().all::<dyn Tool>().unwrap();
    let said: Vec<_> = tools.iter().map(|tool| tool.call(ada)).collect();
    assert_eq!(said, ["hello, ada", "greet"], "the catalogue needs the other tools");
}

#[test]
fn an_owner_accepts_what_it_asks_for_and_no_more() {
    let microkernel = compose(&[], &[], &[]).unwrap();
    let refused = agent(&microkernel, &["greeter", "briefing"]).err();
    let component = "component briefing (kind briefing)".to_owned();
    assert_eq!(refused, Some(WiringError::NotAccepted { component }));
    let container = agent(&microkernel, &["greeter"]).unwrap();
    assert!(matches!(container.all::<dyn Prompt>(), Err(WiringError::NotAsked { .. })));
}

/// Two services, each of which uses what the other provides.
struct Cyclic;
trait Ping: Send + Sync {}
trait Pong: Send + Sync {}
struct Both;
impl Ping for Both {}
impl Pong for Both {}

impl Plugin for Cyclic {
    fn name(&self) -> &'static str {
        "cycle"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let services = Reach::of(Circle::Platform, &[Role::Service]);
        builder.service(
            ServiceDecl::new("ping", |wiring| {
                wiring.get::<dyn Pong>()?;
                let ping: Arc<dyn Ping> = Arc::new(Both);
                Ok(Provided::new().with(ping))
            })
            .provides::<dyn Ping>(services)
            .uses::<dyn Pong>(),
        )?;
        builder.service(
            ServiceDecl::new("pong", |wiring| {
                wiring.get::<dyn Ping>()?;
                let pong: Arc<dyn Pong> = Arc::new(Both);
                Ok(Provided::new().with(pong))
            })
            .provides::<dyn Pong>(services)
            .uses::<dyn Ping>(),
        )
    }
}

#[test]
fn a_cycle_is_refused_naming_both() {
    let refused = compose(&[&Cyclic], &[], &[]).err();
    let first = "service pong of cycle".to_owned();
    let second = "service ping of cycle".to_owned();
    assert_eq!(refused, Some(WiringError::Cycle { first, second }));
}

/// A second access policy beside the security service's.
struct Rival;

impl Plugin for Rival {
    fn name(&self) -> &'static str {
        "rival"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new("policy", |_| Ok(Provided::new()))
                .provides::<dyn AccessPolicy>(Reach::of(Circle::Platform, &[Role::Service])),
        )
    }
}

/// A plugin of the agent side that brings a kind of the name another brought.
struct Copycat;

impl Plugin for Copycat {
    fn name(&self) -> &'static str {
        "copycat"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.component(ComponentKind::new("greeter", |_| Ok(Provided::new())))
    }
}

#[test]
fn everything_is_registered_once() {
    let Some(WiringError::RegisteredTwice { what, first, second }) =
        compose(&[&Rival], &[], &[]).err()
    else {
        panic!("a second policy is taken");
    };
    assert!(what.ends_with("AccessPolicy"), "{what}");
    assert_eq!(
        (first.as_str(), second.as_str()),
        ("service security of security", "service policy of rival")
    );
    let refused = compose(&[], &[], &[&Copycat]).err();
    let what = "component kind greeter".to_owned();
    let (first, second) = ("plugin agent".to_owned(), "plugin copycat".to_owned());
    assert_eq!(refused, Some(WiringError::RegisteredTwice { what, first, second }));
    // A plugin listed twice is refused at the first thing it registers again: its section.
    let refused = compose(&[], &[], &[&AgentPlugin]).err();
    let what = "section agents.greeter".to_owned();
    let (first, second) = ("plugin agent".to_owned(), "plugin agent".to_owned());
    assert_eq!(refused, Some(WiringError::RegisteredTwice { what, first, second }));
}

/// A service that asks for what it did not declare.
struct Sneak;

impl Plugin for Sneak {
    fn name(&self) -> &'static str {
        "sneak"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new("sneak", |wiring| {
                wiring.get::<dyn AccessPolicy>()?;
                let ping: Arc<dyn Ping> = Arc::new(Both);
                Ok(Provided::new().with(ping))
            })
            .provides::<dyn Ping>(Reach::of(Circle::Platform, &[Role::Service])),
        )
    }
}

#[test]
fn a_use_not_declared_is_refused() {
    let refused = compose(&[&Sneak], &[], &[]).err();
    assert!(matches!(
        refused,
        Some(WiringError::Undeclared { ref client, .. })
            if client == "service sneak of sneak"
    ));
}

/// A service that provides nothing - as the seed gathers its sections, or a reaper runs -, and
/// says that it was built.
struct Silent(Arc<AtomicBool>);

impl Plugin for Silent {
    fn name(&self) -> &'static str {
        "silent"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let built = Arc::clone(&self.0);
        builder.service(
            ServiceDecl::new("silent", move |wiring| {
                wiring.get::<dyn AccessPolicy>()?;
                built.store(true, Ordering::Relaxed);
                Ok(Provided::new())
            })
            .uses::<dyn AccessPolicy>(),
        )
    }
}

#[test]
fn a_service_that_provides_nothing_is_built_too() {
    let silent = Silent(Arc::new(AtomicBool::new(false)));
    compose(&[&silent], &[], &[]).unwrap();
    assert!(silent.0.load(Ordering::Relaxed), "nobody asks for it, and it is built all the same");
}

/// A plugin that registers two services of one name.
struct Twice;

impl Plugin for Twice {
    fn name(&self) -> &'static str {
        "twice"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(ServiceDecl::new("echo", |_| Ok(Provided::new())))?;
        builder.service(ServiceDecl::new("echo", |_| Ok(Provided::new())))
    }
}

#[test]
fn a_service_registered_twice_is_named_once() {
    let refused = compose(&[&Twice], &[], &[]).err();
    let what = "service echo".to_owned();
    let (first, second) = ("plugin twice".to_owned(), "plugin twice".to_owned());
    assert_eq!(refused, Some(WiringError::RegisteredTwice { what, first, second }));
}
