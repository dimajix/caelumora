//! How services are made of each other: in which order, and what is refused.

#![expect(clippy::expect_used, reason = "test code: the helpers of an integration test")]

mod common;

use caelumora_microkernel::{
    Circle, FrontendDecl, MicrokernelBuilder, Plugin, PluginBuilder, Provided, Reach, Role,
    ServiceDecl, WiringError,
};
use common::{Brings, SERVICES};
use std::error::Error;
use std::sync::Arc;

/// Reaches the frontends alone.
const FRONTENDS: Reach = Reach::of(Circle::Platform, &[Role::Frontend]);

/// An interface of one service, which another is made of.
trait Lamp: Send + Sync {
    /// The light it gives.
    fn light(&self) -> u32;
}

/// A lamp of this light.
struct Bulb(pub u32);

impl Lamp for Bulb {
    fn light(&self) -> u32 {
        self.0
    }
}

/// An interface whose service is made of a `Lamp`.
struct Room(pub Arc<dyn Lamp>);

/// The service `lamp`, which provides a `Lamp` of the light 7 to whom `reach` admits.
fn lamp(reach: Reach) -> ServiceDecl {
    ServiceDecl::new("lamp", |_| Ok(Provided::new().with::<dyn Lamp>(Arc::new(Bulb(7)))))
        .provides::<dyn Lamp>(reach)
}

/// The service `room`, made of the `Lamp`, which provides a `Room` to the frontends.
fn room() -> ServiceDecl {
    ServiceDecl::new("room", |wiring| Ok(Provided::new().with(Arc::new(Room(wiring.get()?)))))
        .uses::<dyn Lamp>()
        .provides::<Room>(FRONTENDS)
}

/// Why a program of these plugins cannot be built.
fn refused(plugins: &[&dyn Plugin]) -> WiringError {
    let builder = plugins.iter().fold(MicrokernelBuilder::new(), |b, plugin| b.platform(*plugin));
    builder.build().map(drop).expect_err("the composition is wrong")
}

#[tokio::test]
async fn a_service_is_made_after_those_it_uses() {
    let house = Brings("house", || vec![room(), lamp(SERVICES)]);
    let wired = MicrokernelBuilder::new().platform(&house).build().unwrap();
    let microkernel = wired.open().await.unwrap();
    let terminal = FrontendDecl::new("terminal", |wiring| wiring.get::<Room>()).uses::<Room>();
    let room = microkernel.frontend(terminal).unwrap();
    assert_eq!(room.0.light(), 7, "registered first, made of the lamp all the same");
}

/// A service that would panic if it were made: beside a declaration that is refused, it shows that
/// no factory runs before every declaration is checked.
fn untouched() -> ServiceDecl {
    ServiceDecl::new("untouched", |_| panic!("made")).provides::<u32>(SERVICES)
}

/// Refuses to register, as a plugin does whose own part cannot be made.
struct Refuses;

impl Plugin for Refuses {
    fn name(&self) -> &'static str {
        "refuses"
    }

    fn register(&self, _builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        Err(WiringError::Failed { client: "the plugin refuses".into(), source: "broken".into() })
    }
}

#[test]
fn a_plugin_that_cannot_register_ends_the_build() {
    let house = Brings("house", || vec![untouched()]);
    let error = refused(&[&house, &Refuses]);
    assert_eq!(error.to_string(), "the plugin refuses failed", "named as it named itself");
}

#[test]
fn a_factory_that_fails_is_named_with_its_cause() {
    let silent = Brings("silent", || {
        vec![ServiceDecl::new("silent", |_| {
            Err(WiringError::Failed { client: "the service silent".into(), source: "dark".into() })
        })]
    });
    let error = refused(&[&silent]);
    assert_eq!(error.to_string(), "the service silent failed", "named as it named itself");
    assert_eq!(error.source().unwrap().to_string(), "dark", "its cause is kept");
}

#[test]
fn an_interface_that_was_not_declared_is_refused() {
    let house = Brings("house", || {
        let room = ServiceDecl::new("room", |wiring| {
            Ok(Provided::new().with(Arc::new(Room(wiring.get()?))))
        });
        vec![lamp(SERVICES), room.provides::<Room>(FRONTENDS)]
    });
    let error = refused(&[&house]);
    assert!(
        matches!(&error, WiringError::Undeclared { client, interface }
        if client == "the service room" && interface.contains("Lamp")),
        "{error}"
    );
}

#[test]
fn an_interface_nobody_provides_is_refused() {
    let error = refused(&[&Brings("house", || vec![untouched(), room()])]);
    assert!(
        matches!(&error, WiringError::Missing { client, interface }
        if client == "the service room" && interface.contains("Lamp")),
        "{error}"
    );
}

#[test]
fn an_interface_that_does_not_reach_its_client_is_refused() {
    let error = refused(&[&Brings("house", || vec![untouched(), lamp(FRONTENDS), room()])]);
    let message = error.to_string();
    for named in ["the service room", "Lamp", "Service", "Platform"] {
        assert!(message.contains(named), "{named} is not named in: {message}");
    }
    assert!(matches!(error, WiringError::Unreachable { .. }), "{message}");
}

#[test]
fn a_service_registered_again_is_refused_with_both_plugins() {
    let first = Brings("house", || vec![lamp(SERVICES)]);
    let again = Brings("garden", || vec![lamp(SERVICES)]);
    assert_eq!(
        refused(&[&first, &again]).to_string(),
        "the service lamp is registered by the plugin house and again by the plugin garden"
    );
}

#[test]
fn an_interface_two_services_provide_is_refused_with_both() {
    let house = Brings("house", || {
        let torch = ServiceDecl::new("torch", |_| Ok(Provided::new()));
        vec![untouched(), lamp(SERVICES), torch.provides::<dyn Lamp>(SERVICES)]
    });
    let error = refused(&[&house]);
    assert!(
        matches!(&error, WiringError::RegisteredTwice { what, first, again }
        if what.contains("Lamp") && first == "the service lamp" && again == "the service torch"),
        "{error}"
    );
}

#[test]
fn an_interface_declared_and_not_made_is_refused() {
    let house = Brings("house", || {
        let dark = ServiceDecl::new("dark", |_| Ok(Provided::new().with(Arc::new(Bulb(0)))));
        vec![dark.provides::<dyn Lamp>(SERVICES)]
    });
    let error = refused(&[&house]);
    assert!(
        matches!(&error, WiringError::NotProvided { service, interface }
        if service == "the service dark" && interface.contains("dyn")),
        "{error}"
    );
}

/// The factories would panic: a cycle is found in what is declared, before any of them runs.
#[test]
fn services_that_use_each_other_are_refused_before_any_is_made() {
    let house = Brings("house", || {
        let chicken = ServiceDecl::new("chicken", |_| panic!("made")).uses::<u8>();
        let egg = ServiceDecl::new("egg", |_| panic!("made")).uses::<u16>();
        vec![chicken.provides::<u16>(SERVICES), egg.provides::<u8>(SERVICES)]
    });
    let error = refused(&[&house]);
    assert!(
        matches!(&error, WiringError::Cycle { first, second }
        if first == "the service egg" && second == "the service chicken"),
        "{error}"
    );
}

#[tokio::test]
async fn a_frontend_is_handed_what_it_declared_and_its_reach_admits() {
    let house = Brings("house", || vec![lamp(SERVICES), room()]);
    let wired = MicrokernelBuilder::new().platform(&house).build().unwrap();
    let microkernel = wired.open().await.unwrap();

    let undeclared = FrontendDecl::new("terminal", |wiring| wiring.get::<Room>());
    let error = microkernel.frontend(undeclared).map(drop).unwrap_err();
    assert!(
        matches!(&error, WiringError::Undeclared { client, .. }
        if client == "the frontend terminal"),
        "{error}"
    );

    let missing = FrontendDecl::<()>::new("terminal", |_| panic!("built")).uses::<u64>();
    let error = microkernel.frontend(missing).unwrap_err();
    assert!(
        matches!(&error, WiringError::Missing { client, .. } if client == "the frontend terminal"),
        "{error}"
    );

    let reaching = FrontendDecl::<()>::new("terminal", |_| panic!("built")).uses::<dyn Lamp>();
    let error = microkernel.frontend(reaching).unwrap_err();
    assert!(
        matches!(&error, WiringError::Unreachable { client, .. }
        if client == "the frontend terminal"),
        "{error}"
    );
}
