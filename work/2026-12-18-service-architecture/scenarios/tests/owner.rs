//! What an owner provides the components of its container: values of its own, each with its reach,
//! used as the services of the process are, and never shadowing one of them.

use domain::UserId;
use microkernel::{
    Circle, ComponentDescriptor, ComponentKind, Container, FacetType, Microkernel, OwnerProvided,
    Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, Wiring, WiringError,
};
use scenarios::compose;
use security::api::{Acting, SecurityContext};
use std::sync::Arc;

/// What a model answers: in whose name it would act now.
trait Answers: Send + Sync {
    fn acting_for(&self) -> SecurityContext;
}

/// The stand-in of a plugin's model: a component that keeps the owner's `Acting`, a handle, not
/// a context.
struct Model(Arc<dyn Acting>);

impl Answers for Model {
    fn acting_for(&self) -> SecurityContext {
        self.0.context()
    }
}

fn model(wiring: &Wiring<'_>) -> Result<Provided, WiringError> {
    let answers: Arc<dyn Answers> = Arc::new(Model(wiring.get::<dyn Acting>()?));
    Ok(Provided::new().with(answers))
}

/// The plugin of the model, whose kind uses what its owner provides.
struct ModelPlugin;

impl Plugin for ModelPlugin {
    fn name(&self) -> &'static str {
        "model"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let kind =
            ComponentKind::new("model", model).provides::<dyn Answers>().uses::<dyn Acting>();
        builder.component(kind)
    }
}

/// An agent acting in its own name.
struct AsUser(UserId);

impl Acting for AsUser {
    fn context(&self) -> SecurityContext {
        SecurityContext::User(self.0)
    }
}

/// The owner's `Acting`, of the reach declared beside it.
fn acting_as(user: u32) -> OwnerProvided {
    acting_reaching(user, <dyn Acting>::REACH)
}

/// The owner's `Acting`, of the reach.
fn acting_reaching(user: u32, reach: Reach) -> OwnerProvided {
    let acting: Arc<dyn Acting> = Arc::new(AsUser(UserId(user)));
    OwnerProvided::new().with(acting, reach)
}

fn container(microkernel: &Microkernel, owner: OwnerProvided) -> Result<Container, WiringError> {
    let config = [ComponentDescriptor::new("model", "model")];
    microkernel.container(&config, &[FacetType::of::<dyn Answers>()], owner)
}

/// In whose name the container's model acts; `None` if it has none.
fn answered(container: &Container) -> Option<SecurityContext> {
    Some(container.all::<dyn Answers>().ok()?.first()?.acting_for())
}

#[test]
fn a_component_of_the_platform_uses_what_its_owner_provides() {
    let microkernel = compose(&[&ModelPlugin], &[], &[]).unwrap();
    let container = container(&microkernel, acting_as(1)).unwrap();
    assert_eq!(answered(&container), Some(SecurityContext::User(UserId(1))));
}

#[test]
fn every_owner_provides_its_own() {
    let microkernel = compose(&[&ModelPlugin], &[], &[]).unwrap();
    let ada = container(&microkernel, acting_as(1)).unwrap();
    let bob = container(&microkernel, acting_as(2)).unwrap();
    assert_eq!(answered(&ada), Some(SecurityContext::User(UserId(1))));
    let bob = answered(&bob);
    assert_eq!(bob, Some(SecurityContext::User(UserId(2))), "one microkernel, an owner each");
}

#[test]
fn a_component_of_the_agent_side_is_refused_what_reaches_the_platform() {
    // The same plugin, listed by the program as the agent side's: its kind is refused the owner's
    // `Acting`, naming the component - the agent side could not even name it.
    let microkernel = compose(&[], &[], &[&ModelPlugin]).unwrap();
    match container(&microkernel, acting_as(1)) {
        Err(WiringError::Unreachable { client, circle, role, .. }) => {
            assert_eq!(client, "component model (kind model)");
            assert_eq!((circle, role), (Circle::Agent, Role::Component));
        }
        other => panic!("expected Unreachable, got {:?}", other.map(drop)),
    }
}

#[test]
fn a_component_of_the_platform_is_a_component_not_a_service() {
    // Listed on the platform, the kind's components are of the role `Component` there: what
    // reaches the platform's services alone they are refused.
    let microkernel = compose(&[&ModelPlugin], &[], &[]).unwrap();
    let services_alone = acting_reaching(1, Reach::of(Circle::Platform, &[Role::Service]));
    match container(&microkernel, services_alone) {
        Err(WiringError::Unreachable { client, circle, role, .. }) => {
            assert_eq!(client, "component model (kind model)");
            assert_eq!((circle, role), (Circle::Platform, Role::Component));
        }
        other => panic!("expected Unreachable, got {:?}", other.map(drop)),
    }
}

#[test]
fn a_component_whose_owner_provides_nothing_names_what_is_missing() {
    let microkernel = compose(&[&ModelPlugin], &[], &[]).unwrap();
    match container(&microkernel, OwnerProvided::new()) {
        Err(WiringError::Missing { client, .. }) => {
            assert_eq!(client, "component model (kind model)");
        }
        other => panic!("expected Missing, got {:?}", other.map(drop)),
    }
}

/// A service of the process that provides an `Acting` of its own.
struct ActingService;

impl Plugin for ActingService {
    fn name(&self) -> &'static str {
        "acting"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let decl = ServiceDecl::new("acting", |_| {
            let acting: Arc<dyn Acting> = Arc::new(AsUser(UserId(0)));
            Ok(Provided::new().with(acting))
        })
        .provides::<dyn Acting>(Reach::of(Circle::Platform, &[Role::Service]));
        builder.service(decl)
    }
}

#[test]
fn what_the_owner_provides_shadows_no_service_of_the_process() {
    let microkernel = compose(&[&ActingService, &ModelPlugin], &[], &[]).unwrap();
    match container(&microkernel, acting_as(1)) {
        Err(WiringError::Several { client, .. }) => {
            assert_eq!(client, "component model (kind model)");
        }
        other => panic!("expected Several, got {:?}", other.map(drop)),
    }
}
