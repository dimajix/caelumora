//! How an extension point is collected: from every service that provides it, by the one that
//! collects it, and by nobody else.

#![expect(clippy::expect_used, reason = "test code: the helpers of an integration test")]

mod common;

use caelumora_microkernel::{
    FrontendDecl, MicrokernelBuilder, Plugin, Provided, Reach, Role, ServiceDecl, Trust,
    WiringError,
};
use common::{built, refused, Brings, FRONTENDS};
use std::sync::Arc;

/// An extension point: a light a service brings to the hall.
trait Light: Send + Sync {
    /// How bright it is.
    fn brightness(&self) -> u32;
}

/// A light of this brightness.
struct Candle(u32);

impl Light for Candle {
    fn brightness(&self) -> u32 {
        self.0
    }
}

/// What the hall is made of: the lights collected, each with its plugin.
struct Hall(Vec<(&'static str, u32)>);

/// The service `name`, which brings a light of `brightness` to whom `reach` admits.
fn candle(name: &'static str, brightness: u32, reach: Reach) -> ServiceDecl {
    ServiceDecl::given(name).offers::<dyn Light>(Arc::new(Candle(brightness)), reach)
}

/// The service `hall`, the collector of the lights, which provides a `Hall` to whom `reach` admits.
fn hall(reach: Reach) -> ServiceDecl {
    ServiceDecl::new("hall", |wiring| {
        let lights = wiring.collected::<dyn Light>()?;
        let lights = lights.iter().map(|(plugin, light)| (*plugin, light.brightness()));
        Ok(Provided::new().with(Arc::new(Hall(lights.collect()))))
    })
    .collects::<dyn Light>()
    .provides::<Hall>(reach)
}

/// A frontend of the hall.
fn visitor() -> FrontendDecl<Arc<Hall>> {
    FrontendDecl::new("visitor", |wiring| wiring.get::<Hall>()).uses::<Hall>()
}

/// The hall a program of these plugins is made of.
async fn hall_of(plugins: Vec<Arc<dyn Plugin>>) -> Arc<Hall> {
    let microkernel = built(plugins).expect("wired").open().await.expect("opened");
    microkernel.frontend(visitor()).expect("the hall reaches the frontends")
}

#[tokio::test]
async fn an_extension_point_is_collected_from_every_provider_listed() {
    let house = Brings("house", || vec![hall(FRONTENDS), candle("wax", 3, Reach::SERVICES)]);
    let garden = Brings("garden", || vec![candle("torch", 5, Reach::SERVICES)]);
    let hall = hall_of(vec![Arc::new(house), Arc::new(garden)]).await;
    let collected = [("house", 3), ("garden", 5)];
    assert_eq!(hall.0, collected, "registered first, made after both, in the order listed");
}

/// What the torch burns.
struct Fuel;

/// Made first, the oil is collected second all the same: the torch, listed before it, is made of
/// its fuel.
#[tokio::test]
async fn an_extension_point_is_collected_in_the_order_listed_not_made() {
    let house = Brings("house", || {
        let torch = ServiceDecl::new("torch", |wiring| {
            wiring.get::<Fuel>()?;
            Ok(Provided::new().with::<dyn Light>(Arc::new(Candle(5))))
        });
        vec![hall(FRONTENDS), torch.uses::<Fuel>().provides::<dyn Light>(Reach::SERVICES)]
    });
    let garden = Brings("garden", || {
        let oil =
            ServiceDecl::given("oil").offers::<dyn Light>(Arc::new(Candle(2)), Reach::SERVICES);
        vec![oil.offers(Arc::new(Fuel), Reach::SERVICES)]
    });
    let hall = hall_of(vec![Arc::new(house), Arc::new(garden)]).await;
    assert_eq!(hall.0, [("house", 5), ("garden", 2)], "the torch first, as its plugin is");
}

/// Plugins listed by a later call come after those listed before.
#[tokio::test]
async fn plugins_listed_later_are_collected_after() {
    let house = Brings("house", || vec![hall(FRONTENDS), candle("wax", 5, Reach::SERVICES)]);
    let garden = Brings("garden", || vec![candle("torch", 2, Reach::SERVICES)]);
    let first: Vec<Arc<dyn Plugin>> = vec![Arc::new(house)];
    let later: Vec<Arc<dyn Plugin>> = vec![Arc::new(garden)];
    let builder = MicrokernelBuilder::new().with_platform(first).with_platform(later);
    let microkernel = builder.build().expect("wired").open().await.expect("opened");
    let hall = microkernel.frontend(visitor()).expect("the hall reaches the frontends");
    assert_eq!(hall.0, [("house", 5), ("garden", 2)], "the garden after the house");
}

#[tokio::test]
async fn an_extension_point_nobody_provides_is_collected_empty() {
    let house = Brings("house", || vec![hall(FRONTENDS)]);
    assert!(hall_of(vec![Arc::new(house)]).await.0.is_empty(), "no light, and no error");
}

#[test]
fn an_extension_point_is_handed_to_its_collector_alone() {
    let house: Arc<dyn Plugin> = Arc::new(Brings("house", || {
        vec![hall(Reach::SERVICES), candle("wax", 3, Reach::SERVICES)]
    }));
    let second = Brings("garden", || {
        vec![ServiceDecl::new("porch", |_| panic!("made")).collects::<dyn Light>()]
    });
    let error = refused(vec![Arc::clone(&house), Arc::new(second)]);
    assert!(
        matches!(&error, WiringError::NotTheCollector { client, interface, collector }
        if client == "the service porch" && interface.contains("Light")
            && collector == "the service hall"),
        "a second that collects it: {error}"
    );

    let user =
        Brings(
            "garden",
            || vec![ServiceDecl::new("porch", |_| panic!("made")).uses::<dyn Light>()],
        );
    let error = refused(vec![house, Arc::new(user)]);
    assert!(
        matches!(&error, WiringError::NotTheCollector { client, .. }
        if client == "the service porch"),
        "one that uses it: {error}"
    );
}

#[tokio::test]
async fn a_frontend_reaches_no_extension_point() {
    let both = Reach::of(Trust::Platform, &[Role::Service, Role::Frontend]);
    let house = Brings("house", move || vec![hall(FRONTENDS), candle("wax", 3, both)]);
    let microkernel = built(vec![Arc::new(house)]).expect("wired").open().await.expect("opened");
    let looking = FrontendDecl::<()>::new("visitor", |_| panic!("built")).uses::<dyn Light>();
    let error = microkernel.frontend(looking).unwrap_err();
    assert!(
        matches!(&error, WiringError::NotTheCollector { client, .. }
        if client == "the frontend visitor"),
        "{error}"
    );
}

#[test]
fn an_extension_point_asked_for_and_not_collected_is_refused() {
    let house = Brings("house", || {
        let blind = ServiceDecl::new("blind", |wiring| {
            wiring.collected::<dyn Light>()?;
            Ok(Provided::new())
        });
        vec![blind, candle("wax", 3, Reach::SERVICES)]
    });
    let error = refused(vec![Arc::new(house)]);
    assert!(
        matches!(&error, WiringError::Uncollected { client, interface }
        if client == "the service blind" && interface.contains("Light")),
        "{error}"
    );
}

/// What is collected is not got, what is used is not collected: neither is handed the other way.
#[test]
fn a_collection_is_not_got_and_a_use_not_collected() {
    let got = Brings("house", || {
        let greedy = ServiceDecl::new("hall", |wiring| {
            wiring.get::<dyn Light>()?;
            Ok(Provided::new())
        });
        vec![greedy.collects::<dyn Light>(), candle("wax", 3, Reach::SERVICES)]
    });
    let error = refused(vec![Arc::new(got)]);
    assert!(
        matches!(&error, WiringError::Undeclared { client, .. } if client == "the service hall"),
        "a collection got: {error}"
    );

    let collected = Brings("house", || {
        let porch = ServiceDecl::new("porch", |wiring| {
            wiring.collected::<Fuel>()?;
            Ok(Provided::new())
        });
        let fuel = ServiceDecl::given("fuel").offers(Arc::new(Fuel), Reach::SERVICES);
        vec![porch.uses::<Fuel>(), fuel]
    });
    let error = refused(vec![Arc::new(collected)]);
    assert!(
        matches!(&error, WiringError::Uncollected { client, .. } if client == "the service porch"),
        "a use collected: {error}"
    );
}

#[test]
fn a_provider_its_reach_keeps_from_the_collector_is_refused() {
    let house = Brings("house", || vec![hall(Reach::SERVICES), candle("wax", 3, FRONTENDS)]);
    let error = refused(vec![Arc::new(house)]);
    assert!(
        matches!(&error, WiringError::Unreachable { client, interface, .. }
        if client == "the service hall" && interface.contains("Light")),
        "{error}"
    );
}

/// The factories would panic: the cycle is found in what is declared.
#[test]
fn a_provider_that_uses_its_collector_is_a_cycle() {
    let house = Brings("house", || {
        let hall = ServiceDecl::new("hall", |_| panic!("made")).collects::<dyn Light>();
        let lantern = ServiceDecl::new("lantern", |_| panic!("made")).uses::<Hall>();
        vec![hall.provides::<Hall>(Reach::SERVICES), lantern.provides::<dyn Light>(Reach::SERVICES)]
    });
    let error = refused(vec![Arc::new(house)]);
    assert!(
        matches!(&error, WiringError::Cycle { first, second }
        if first == "the service lantern" && second == "the service hall"),
        "{error}"
    );
}
