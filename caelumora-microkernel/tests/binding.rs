//! How an interface is bound: handed to the service that binds it once its provider is made, which
//! may be made of that service, and to nobody else.

#![expect(clippy::expect_used, reason = "test code: the helpers of an integration test")]

mod common;

use caelumora_microkernel::{
    Binding, Circle, FrontendDecl, Plugin, Provided, Reach, Role, ServiceDecl, WiringError,
};
use common::{built, refused, Brings, FRONTENDS};
use std::sync::Arc;

/// What a guard asks: who is on the list.
trait Roster: Send + Sync {
    /// Whether `name` is on the list.
    fn lists(&self, name: &str) -> bool;
}

/// A list of names.
struct List(&'static [&'static str]);

impl Roster for List {
    fn lists(&self, name: &str) -> bool {
        self.0.contains(&name)
    }
}

/// A gate, which lets through whom its roster lists, once it is bound to one.
struct Gate {
    roster: Binding<dyn Roster>,
    /// Whether the roster was bound as the gate was made.
    bound_as_made: bool,
}

impl Gate {
    /// Whether `name` may pass: nobody, while the gate knows no roster.
    fn admits(&self, name: &str) -> bool {
        self.roster.get().is_some_and(|roster| roster.lists(name))
    }
}

/// The service `gate`, which binds the roster and provides itself to the services and the
/// frontends.
fn gate() -> ServiceDecl {
    ServiceDecl::new("gate", |wiring| {
        let roster = wiring.binding::<dyn Roster>()?;
        let bound_as_made = roster.get().is_some();
        Ok(Provided::new().with(Arc::new(Gate { roster, bound_as_made })))
    })
    .binds::<dyn Roster>()
    .provides::<Gate>(Reach::of(Circle::Platform, &[Role::Service, Role::Frontend]))
}

/// The service `list`, made of the gate, which binds the roster it provides. It keeps nothing of
/// the gate, so that the two make no cycle of `Arc`s.
fn list() -> ServiceDecl {
    ServiceDecl::new("list", |wiring| {
        wiring.get::<Gate>()?;
        Ok(Provided::new().with::<dyn Roster>(Arc::new(List(&["alice"]))))
    })
    .uses::<Gate>()
    .provides::<dyn Roster>(Reach::SERVICES)
}

/// A frontend of the gate.
fn visitor() -> FrontendDecl<Arc<Gate>> {
    FrontendDecl::new("visitor", |wiring| wiring.get::<Gate>()).uses::<Gate>()
}

/// The gate a program of these services is made of.
async fn gate_of(services: fn() -> Vec<ServiceDecl>) -> Arc<Gate> {
    let plugins: Vec<Arc<dyn Plugin>> = vec![Arc::new(Brings("house", services))];
    let microkernel = built(plugins).expect("wired").open().await.expect("opened");
    microkernel.frontend(visitor()).expect("the gate reaches the frontends")
}

#[tokio::test]
async fn a_binding_is_bound_once_its_provider_is_made_of_its_holder() {
    let gate = gate_of(|| vec![gate(), list()]).await;
    assert!(!gate.bound_as_made, "the list is made after the gate, of it");
    assert!(gate.admits("alice"), "bound once the list is made");
    assert!(!gate.admits("bob"), "{:?}", gate.roster);
}

/// A roster made of nothing, before the gate.
struct Plain;

impl Roster for Plain {
    fn lists(&self, name: &str) -> bool {
        name == "carol"
    }
}

#[tokio::test]
async fn a_binding_whose_provider_is_made_first_is_bound_as_its_holder_is_made() {
    let gate = gate_of(|| {
        let plain =
            ServiceDecl::given("plain").offers::<dyn Roster>(Arc::new(Plain), Reach::SERVICES);
        vec![plain, gate()]
    })
    .await;
    assert!(gate.bound_as_made && gate.admits("carol"), "{:?}", gate.roster);
}

/// How a test declares a service.
type Declared = fn() -> ServiceDecl;

/// What is declared beside the gate and the list, by `house`.
fn house(beside: Declared) -> Vec<Arc<dyn Plugin>> {
    vec![Arc::new(Brings("house", move || vec![gate(), list(), beside()]))]
}

/// The factories would panic: what is declared is refused first.
#[test]
fn a_binding_is_handed_to_its_holder_alone() {
    let others: [(Declared, &str); 3] = [
        (|| ServiceDecl::new("porch", |_| panic!("made")).uses::<dyn Roster>(), "uses"),
        (|| ServiceDecl::new("porch", |_| panic!("made")).binds::<dyn Roster>(), "binds"),
        (|| ServiceDecl::new("porch", |_| panic!("made")).needs::<dyn Roster>(), "needs"),
    ];
    for (other, which) in others {
        let error = refused(house(other));
        assert!(
            matches!(&error, WiringError::NotTheHolder { client, interface, holder }
            if client == "the service porch" && holder == "the service gate"
                && interface.contains("Roster")),
            "one that {which} it: {error}"
        );
    }
}

#[test]
fn a_binding_has_one_provider_that_reaches_its_holder() {
    let plugins: Vec<Arc<dyn Plugin>> = vec![Arc::new(Brings("house", || vec![gate()]))];
    let error = refused(plugins);
    assert!(
        matches!(&error, WiringError::Missing { client, interface }
        if client == "the service gate" && interface.contains("Roster")),
        "none provides it: {error}"
    );

    let error = refused(house(|| {
        ServiceDecl::given("plain").offers::<dyn Roster>(Arc::new(Plain), Reach::SERVICES)
    }));
    assert!(
        matches!(&error, WiringError::RegisteredTwice { first, again, .. }
        if first == "the service list" && again == "the service plain"),
        "two provide it: {error}"
    );

    let plugins: Vec<Arc<dyn Plugin>> = vec![Arc::new(Brings("house", || {
        let plain = ServiceDecl::given("plain").offers::<dyn Roster>(Arc::new(Plain), FRONTENDS);
        vec![gate(), plain]
    }))];
    let error = refused(plugins);
    assert!(
        matches!(&error, WiringError::Unreachable { client, .. } if client == "the service gate"),
        "its reach keeps it from the holder: {error}"
    );
}

#[test]
fn a_binding_not_declared_is_refused() {
    let error = refused(house(|| {
        ServiceDecl::new("porch", |wiring| {
            wiring.binding::<dyn Roster>()?;
            Ok(Provided::new())
        })
    }));
    assert!(
        matches!(&error, WiringError::Unbound { client, interface }
        if client == "the service porch" && interface.contains("Roster")),
        "the gate binds it, the porch asks: {error}"
    );
}

#[tokio::test]
async fn a_frontend_reaches_no_binding() {
    let plugins: Vec<Arc<dyn Plugin>> = vec![Arc::new(Brings("house", || {
        let plain = ServiceDecl::given("plain").offers::<dyn Roster>(Arc::new(Plain), FRONTENDS);
        let gate = ServiceDecl::new("gate", |_| Ok(Provided::new())).binds::<dyn Roster>();
        vec![plain, gate.provides::<Gate>(FRONTENDS)]
    }))];
    let error = built(plugins);
    let error = error.map(drop).expect_err("its reach keeps the plain roster from the gate");
    assert!(matches!(error, WiringError::Unreachable { .. }), "{error}");

    let microkernel = built(house(|| {
        ServiceDecl::given("plain").offers::<Plain>(Arc::new(Plain), Reach::SERVICES)
    }))
    .expect("wired")
    .open()
    .await
    .expect("opened");
    let roster = FrontendDecl::new("visitor", |wiring| wiring.get::<dyn Roster>());
    let error = microkernel.frontend(roster.uses::<dyn Roster>()).map(drop).expect_err("bound");
    assert!(
        matches!(&error, WiringError::NotTheHolder { client, holder, .. }
        if client == "the frontend visitor" && holder == "the service gate"),
        "{error}"
    );
}

/// The factories would panic: what is declared is refused first.
#[test]
fn a_binding_needed_too_has_one_provider() {
    let error = refused(vec![Arc::new(Brings("house", || {
        let gate = ServiceDecl::new("gate", |_| panic!("made"));
        let plain =
            ServiceDecl::given("plain").offers::<dyn Roster>(Arc::new(Plain), Reach::SERVICES);
        vec![gate.needs::<dyn Roster>().binds::<dyn Roster>(), list(), plain]
    }))]);
    assert!(
        matches!(&error, WiringError::RegisteredTwice { first, again, .. }
        if first == "the service list" && again == "the service plain"),
        "{error}"
    );
}
