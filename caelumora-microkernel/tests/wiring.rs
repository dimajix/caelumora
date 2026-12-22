//! How services are made of each other: in which order, and what is refused.

#![expect(clippy::expect_used, reason = "test code: the helpers of an integration test")]

mod common;

use caelumora_microkernel::{
    FrontendDecl, Plugin, PluginBuilder, Provided, Reach, ServiceDecl, WiringError,
};
use common::{built, refused, Brings, FRONTENDS};
use std::error::Error;
use std::sync::Arc;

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
    ServiceDecl::given("lamp").offers::<dyn Lamp>(Arc::new(Bulb(7)), reach)
}

/// The service `room`, made of the `Lamp`, which provides a `Room` to the frontends.
fn room() -> ServiceDecl {
    ServiceDecl::new("room", |wiring| Ok(Provided::new().with(Arc::new(Room(wiring.get()?)))))
        .uses::<dyn Lamp>()
        .provides::<Room>(FRONTENDS)
}

#[tokio::test]
async fn a_service_is_made_after_those_it_uses() {
    let house = Brings("house", || vec![room(), lamp(Reach::SERVICES)]);
    let wired = built(vec![Arc::new(house)]).unwrap();
    let microkernel = wired.open().await.unwrap();
    let terminal = FrontendDecl::new("terminal", |wiring| wiring.get::<Room>()).uses::<Room>();
    let room = microkernel.frontend(terminal).unwrap();
    assert_eq!(room.0.light(), 7, "registered first, made of the lamp all the same");
}

/// A given service provides what it is offered, and a service with a factory what it is offered
/// beside what it makes.
#[tokio::test]
async fn a_service_provides_what_it_is_offered() {
    let house = Brings("house", || {
        let lamp =
            ServiceDecl::given("lamp").offers::<dyn Lamp>(Arc::new(Bulb(3)), Reach::SERVICES);
        vec![room().offers(Arc::new(4_u32), FRONTENDS), lamp]
    });
    let microkernel = built(vec![Arc::new(house)]).unwrap().open().await.unwrap();
    let terminal =
        FrontendDecl::new("terminal", |wiring| Ok((wiring.get::<Room>()?, wiring.get::<u32>()?)));
    let (room, number) = microkernel.frontend(terminal.uses::<Room>().uses::<u32>()).unwrap();
    assert_eq!(room.0.light(), 3, "the lamp offered");
    assert_eq!(*number, 4, "offered beside the room made");
}

/// A service that would panic if it were made: beside a declaration that is refused, it shows that
/// no factory runs before every declaration is checked.
fn untouched() -> ServiceDecl {
    ServiceDecl::new("untouched", |_| panic!("made")).provides::<u32>(Reach::SERVICES)
}

/// Refuses to register, as a plugin does whose own part cannot be made.
struct Refuses;

impl Plugin for Refuses {
    fn name(&self) -> &'static str {
        "refuses"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        Err(builder.failed("broken"))
    }
}

#[test]
fn a_plugin_that_cannot_register_ends_the_build() {
    let house = Brings("house", || vec![untouched()]);
    let error = refused(vec![Arc::new(house), Arc::new(Refuses)]);
    assert_eq!(error.to_string(), "the plugin refuses failed", "named by its builder");
}

#[test]
fn a_factory_that_fails_is_named_with_its_cause() {
    let silent =
        Brings("silent", || vec![ServiceDecl::new("silent", |wiring| Err(wiring.failed("dark")))]);
    let error = refused(vec![Arc::new(silent)]);
    assert_eq!(error.to_string(), "the service silent failed", "named by its wiring");
    assert_eq!(error.source().unwrap().to_string(), "dark", "its cause is kept");
}

#[test]
fn an_interface_that_was_not_declared_is_refused() {
    let house = Brings("house", || {
        let room = ServiceDecl::new("room", |wiring| {
            Ok(Provided::new().with(Arc::new(Room(wiring.get()?))))
        });
        vec![lamp(Reach::SERVICES), room.provides::<Room>(FRONTENDS)]
    });
    let error = refused(vec![Arc::new(house)]);
    assert!(
        matches!(&error, WiringError::Undeclared { client, interface }
        if client == "the service room" && interface.contains("Lamp")),
        "{error}"
    );
}

#[test]
fn an_interface_nobody_provides_is_refused() {
    let error = refused(vec![Arc::new(Brings("house", || vec![untouched(), room()]))]);
    assert!(
        matches!(&error, WiringError::Missing { client, interface }
        if client == "the service room" && interface.contains("Lamp")),
        "{error}"
    );
}

#[test]
fn an_interface_that_does_not_reach_its_client_is_refused() {
    let error =
        refused(vec![Arc::new(Brings("house", || vec![untouched(), lamp(FRONTENDS), room()]))]);
    let message = error.to_string();
    for named in ["the service room", "Lamp", "Service", "Platform"] {
        assert!(message.contains(named), "{named} is not named in: {message}");
    }
    assert!(matches!(error, WiringError::Unreachable { .. }), "{message}");
}

#[test]
fn a_service_registered_again_is_refused_with_both_plugins() {
    let first = Brings("house", || vec![lamp(Reach::SERVICES)]);
    let again = Brings("garden", || vec![lamp(Reach::SERVICES)]);
    assert_eq!(
        refused(vec![Arc::new(first), Arc::new(again)]).to_string(),
        "the service lamp is registered by the plugin house and again by the plugin garden"
    );
}

#[test]
fn an_interface_two_services_provide_is_refused_with_both() {
    let house = Brings("house", || {
        let torch = ServiceDecl::given("torch");
        vec![untouched(), lamp(Reach::SERVICES), torch.provides::<dyn Lamp>(Reach::SERVICES)]
    });
    let error = refused(vec![Arc::new(house)]);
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
        vec![dark.provides::<dyn Lamp>(Reach::SERVICES)]
    });
    let error = refused(vec![Arc::new(house)]);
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
        vec![chicken.provides::<u16>(Reach::SERVICES), egg.provides::<u8>(Reach::SERVICES)]
    });
    let error = refused(vec![Arc::new(house)]);
    assert!(
        matches!(&error, WiringError::Cycle { first, second }
        if first == "the service egg" && second == "the service chicken"),
        "{error}"
    );
}

#[tokio::test]
async fn a_frontend_is_handed_what_it_declared_and_its_reach_admits() {
    let house = Brings("house", || vec![lamp(Reach::SERVICES), room()]);
    let wired = built(vec![Arc::new(house)]).unwrap();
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
