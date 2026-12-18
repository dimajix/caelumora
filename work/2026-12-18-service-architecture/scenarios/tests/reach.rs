//! Which client reaches which interface: the rows of *Layers* as roles within their circles,
//! checked as the microkernel is wired.

mod common;

use bus::api::{Events, Publisher};
use common::frontend_of;
use frontend::Frontend;
use groups::api::{GroupSteps, Groups};
use identity::api::{UserCompanion, UserSteps, Users};
use identity_domain::agent::Directory;
use locks::api::LockTable;
use microkernel::{
    Circle, ComponentDescriptor, ComponentKind, FacetType, FrontendDecl, OwnerProvided, Plugin,
    PluginBuilder, Provided, Reach, Role, ServiceDecl, Wiring, WiringError,
};
use procedures::api::Procedures;
use scenarios::compose;
use security::api::AccessPolicy;
use security::api::SecurityContext;
use std::{any, cell::Cell, marker::PhantomData, rc::Rc, sync::Arc};

/// What a probe provides, so that a container asks for it.
struct Mark;

fn mark(_: &Wiring<'_>) -> Result<Provided, WiringError> {
    Ok(Provided::new().with(Arc::new(Mark)))
}

/// A plugin whose one client uses `I`: a component for `Component`, a service otherwise - its
/// circle and role the ones the program lists the plugin with.
struct Probe<I: ?Sized> {
    role: Role,
    interface: PhantomData<fn() -> Arc<I>>,
}

impl<I: ?Sized + 'static> Plugin for Probe<I> {
    fn name(&self) -> &'static str {
        "probe"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        match self.role {
            Role::Component => {
                builder.component(ComponentKind::new("probe", mark).provides::<Mark>().uses::<I>())
            }
            _ => builder.service(ServiceDecl::new("probe", mark).uses::<I>()),
        }
    }
}

/// The six clients there are, each a circle and a role: the columns of the table of section 5 -
/// the platform's `Frontend`, `Procedure`, `Service` and `Component`, the agent side's `Service`
/// and `Component`.
const CLIENTS: [(Circle, Role); 6] = [
    (Circle::Platform, Role::Frontend),
    (Circle::Platform, Role::Procedure),
    (Circle::Platform, Role::Service),
    (Circle::Platform, Role::Component),
    (Circle::Agent, Role::Service),
    (Circle::Agent, Role::Component),
];

/// Whether a client of the role in the circle is handed `I`: the probe listed as the program lists
/// a plugin of the circle and role, then the frontend or the container built where the client is
/// one.
fn reaches<I: ?Sized + Send + Sync + 'static>((circle, role): (Circle, Role)) -> bool {
    let probe = Probe::<I> { role, interface: PhantomData };
    let listed: [&dyn Plugin; 1] = [&probe];
    let composed = match (circle, role) {
        (_, Role::Frontend) => compose(&[], &[], &[]),
        (_, Role::Procedure) => compose(&[], &listed, &[]),
        (Circle::Platform, Role::Service | Role::Component) => compose(&listed, &[], &[]),
        (Circle::Agent, Role::Service | Role::Component) => compose(&[], &[], &listed),
    };
    let wired = composed.and_then(|microkernel| match role {
        Role::Frontend => frontend_of::<I>(&microkernel).map(drop),
        Role::Component => {
            let config = [ComponentDescriptor::new("probe", "probe")];
            microkernel
                .container(&config, &[FacetType::of::<Mark>()], OwnerProvided::new())
                .map(drop)
        }
        Role::Service | Role::Procedure => Ok(()),
    });
    match wired {
        Ok(()) => true,
        Err(WiringError::Unreachable { .. } | WiringError::NotTheHolder { .. }) => false,
        Err(other) => panic!("{} for {role} of {circle}: {other}", any::type_name::<I>()),
    }
}

fn row<I: ?Sized + Send + Sync + 'static>() -> [bool; 6] {
    CLIENTS.map(reaches::<I>)
}

#[test]
fn every_client_is_handed_the_rows_of_the_layers_without_exceptions() {
    // The table of section 5 of the design: the platform's Frontend, Procedure, Service and
    // Component, the agent side's Service and Component.
    let views = [true, true, true, true, false, false];
    assert_eq!(row::<dyn Users>(), views, "a service's views");
    assert_eq!(row::<dyn Groups>(), views, "a service's views");
    let orchestrator = [true, false, false, false, false, false];
    assert_eq!(row::<dyn Procedures>(), orchestrator, "the orchestrator");
    let steps = [false, true, false, false, false, false];
    assert_eq!(row::<dyn UserSteps>(), steps, "a service's steps");
    assert_eq!(row::<dyn GroupSteps>(), steps, "a service's steps");
    let locks = [false, true, true, false, false, false];
    assert_eq!(row::<LockTable>(), locks, "the locks");
    assert_eq!(row::<dyn AccessPolicy>(), locks, "the policies");
    let read = [true, false, true, false, false, false];
    assert_eq!(row::<dyn Events>(), read, "what changed, read");
    let announced = [false, false, true, false, false, false];
    assert_eq!(row::<dyn Publisher>(), announced, "what changed, announced");
    let agent_side = [false, false, true, false, true, true];
    assert_eq!(row::<dyn Directory>(), agent_side, "a subject's API into the agent side");
    // An extension point is handed to its holder alone, which gathers it: to no other client.
    assert_eq!(row::<dyn UserCompanion>(), [false; 6], "what goes with a user");
}

#[test]
fn the_unreachable_is_refused_naming_client_interface_circle_and_role() {
    let microkernel = compose(&[], &[], &[]).unwrap();
    let refused = frontend_of::<dyn UserSteps>(&microkernel).err();
    let Some(WiringError::Unreachable { client, interface, circle, role }) = refused else {
        panic!("not refused: {refused:?}");
    };
    assert_eq!(
        (client.as_str(), circle, role),
        ("frontend scenario", Circle::Platform, Role::Frontend)
    );
    assert!(interface.ends_with("UserSteps"), "{interface}");
}

#[test]
fn an_agent_side_service_reaches_the_agent_side_alone() {
    struct Pretender(Reach);
    impl Plugin for Pretender {
        fn name(&self) -> &'static str {
            "pretender"
        }
        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            builder.service(ServiceDecl::new("pretender", mark).provides::<Mark>(self.0))
        }
    }
    let reaching_frontends = Pretender(Reach::of(Circle::Platform, &[Role::Frontend]));
    let refused = compose(&[], &[], &[&reaching_frontends]).err();
    assert!(matches!(refused, Some(WiringError::ReachesBeyond { plugin: "pretender", .. })));
    assert!(compose(&[], &[], &[&Pretender(Reach::circle(Circle::Agent))]).is_ok());
}

#[test]
fn an_agent_side_service_is_a_service_of_its_circle() {
    struct Provider;
    impl Plugin for Provider {
        fn name(&self) -> &'static str {
            "provider"
        }
        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let components = Reach::of(Circle::Agent, &[Role::Component]);
            builder.service(ServiceDecl::new("provider", mark).provides::<Mark>(components))
        }
    }
    let user = Probe::<Mark> { role: Role::Service, interface: PhantomData };
    let refused = compose(&[], &[], &[&Provider, &user]).err();
    let unreachable = Some(WiringError::Unreachable {
        client: "service probe of probe".into(),
        interface: any::type_name::<Mark>(),
        circle: Circle::Agent,
        role: Role::Service,
    });
    assert_eq!(refused, unreachable, "a component's interface is no service's");
}

#[test]
fn the_role_of_the_procedures_is_the_programs_to_give() {
    // The same plugin, using a service's steps: refused where the program lists it on the
    // platform, wired where it lists it as carrying out procedures - nothing the plugin says
    // decides it.
    let steps = Probe::<dyn UserSteps> { role: Role::Service, interface: PhantomData };
    let refused = compose(&[&steps], &[], &[]).err();
    assert!(matches!(refused, Some(WiringError::Unreachable { role: Role::Service, .. })));
    assert!(compose(&[], &[&steps], &[]).is_ok());
}

#[test]
fn procedure_is_a_role_several_plugins_are_given() {
    // A subject whose own acts cross services - the sub-agents, making an agent and opening a
    // thread with it - is listed with `procedures` beside the platform's orchestrator: both are
    // handed the steps, and it still provides what it offers others, whatever its role.
    struct Delegation;
    impl Plugin for Delegation {
        fn name(&self) -> &'static str {
            "delegation"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            builder.service(
                ServiceDecl::new("delegation", |wiring| {
                    wiring.get::<dyn UserSteps>()?;
                    wiring.get::<dyn GroupSteps>()?;
                    mark(wiring)
                })
                .provides::<Mark>(Reach::circle(Circle::Agent))
                .uses::<dyn UserSteps>()
                .uses::<dyn GroupSteps>(),
            )
        }
    }
    let microkernel = compose(&[], &[&Delegation], &[]).unwrap();
    assert!(frontend_of::<dyn Procedures>(&microkernel).is_ok(), "the orchestrator is wired too");
    let refused = compose(&[&Delegation], &[], &[]).err();
    assert!(matches!(refused, Some(WiringError::Unreachable { role: Role::Service, .. })));
}

#[test]
fn a_frontend_is_built_of_what_it_declared() {
    let microkernel = compose(&[], &[], &[]).unwrap();
    let frontend = microkernel.frontend(Frontend::declared()).unwrap();
    let ada = frontend_of::<dyn Users>(&microkernel)
        .unwrap()
        .create(&SecurityContext::System, "ada")
        .unwrap();
    assert_eq!(frontend.user_name(&SecurityContext::User(ada), ada).unwrap(), "ada");
    assert_eq!(frontend.changes(), [format!("{ada} created")], "it reads the events");
}

#[test]
fn a_frontend_is_refused_what_it_did_not_declare() {
    let microkernel = compose(&[], &[], &[]).unwrap();
    let declared = FrontendDecl::new("terse", |wiring| wiring.get::<dyn Groups>().map(drop))
        .uses::<dyn Users>();
    let refused = microkernel.frontend(declared).err();
    let Some(WiringError::Undeclared { client, interface }) = refused else {
        panic!("not refused: {refused:?}");
    };
    assert_eq!(client, "frontend terse");
    assert!(interface.ends_with("Groups"), "{interface}");
}

#[test]
fn a_frontend_reads_the_events_and_never_announces() {
    // Refused as it is built, before its factory runs: a declaration whose reach does not admit
    // a frontend is never handed to it.
    let microkernel = compose(&[], &[], &[]).unwrap();
    let ran = Rc::new(Cell::new(false));
    let factory_ran = Rc::clone(&ran);
    let announcing = FrontendDecl::new("announcing", move |_| {
        factory_ran.set(true);
        Ok(())
    })
    .uses::<dyn Events>()
    .uses::<dyn Publisher>();
    let refused = microkernel.frontend(announcing).err();
    let Some(WiringError::Unreachable { client, interface, circle, role }) = refused else {
        panic!("not refused: {refused:?}");
    };
    assert_eq!(
        (client.as_str(), circle, role),
        ("frontend announcing", Circle::Platform, Role::Frontend)
    );
    assert!(interface.ends_with("Publisher"), "{interface}");
    assert!(!ran.get(), "the factory ran");
    assert!(frontend_of::<dyn Events>(&microkernel).is_ok());
}

#[test]
fn several_frontends_are_built_of_one_microkernel() {
    let microkernel = compose(&[], &[], &[]).unwrap();
    let rest = microkernel.frontend(Frontend::declared()).unwrap();
    let terminal = microkernel.frontend(Frontend::declared()).unwrap();
    let ada = frontend_of::<dyn Users>(&microkernel)
        .unwrap()
        .create(&SecurityContext::System, "ada")
        .unwrap();
    assert_eq!(rest.changes(), terminal.changes(), "both read the one bus");
    assert_eq!(terminal.user_name(&SecurityContext::User(ada), ada).unwrap(), "ada");
}
