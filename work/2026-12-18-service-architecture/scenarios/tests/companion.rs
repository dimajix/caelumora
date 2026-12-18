//! What goes with a user: the identity service deletes a user with what other services keep of
//! them, by the companions they registered, under the user's lock - its own procedure, not the
//! orchestrator's -, whole or not at all.

mod common;

use common::frontend_of;
use domain::UserId;
use entity::Compensated;
use frontend::Frontend;
use groups::api::Groups;
use identity::api::{IdentityError, UserCompanion, Users};
use locks::api::Locked;
use microkernel::{Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError};
use scenarios::compose;
use security::api::SecurityContext;
use std::sync::Arc;

/// A stand-in companion that cannot let a user go.
struct Failing;

impl UserCompanion for Failing {
    fn delete(&self, _: &Locked<'_, UserId>, _: UserId) -> Result<Compensated<()>, IdentityError> {
        Err(IdentityError::Companion("cannot".into()))
    }
}

/// A plugin of a service that keeps something of users it cannot let go.
struct FailingPlugin;

impl Plugin for FailingPlugin {
    fn name(&self) -> &'static str {
        "failing"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new("failing", |_| {
                let failing: Arc<dyn UserCompanion> = Arc::new(Failing);
                Ok(Provided::new().with(failing))
            })
            .provides::<dyn UserCompanion>(Reach::of(Circle::Platform, &[Role::Service])),
        )
    }
}

/// A plugin whose companion is built of the identity service it goes with.
struct HolderUsingPlugin;

impl Plugin for HolderUsingPlugin {
    fn name(&self) -> &'static str {
        "holder-using"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new("holder-using", |wiring| {
                let _users = wiring.get::<dyn Users>()?;
                let failing: Arc<dyn UserCompanion> = Arc::new(Failing);
                Ok(Provided::new().with(failing))
            })
            .provides::<dyn UserCompanion>(Reach::of(Circle::Platform, &[Role::Service]))
            .uses::<dyn Users>(),
        )
    }
}

#[test]
fn a_user_deleted_leaves_their_groups() {
    let microkernel = compose(&[], &[], &[]).unwrap();
    let frontend = microkernel.frontend(Frontend::declared()).unwrap();
    let users = frontend_of::<dyn Users>(&microkernel).unwrap();
    let groups = frontend_of::<dyn Groups>(&microkernel).unwrap();
    let ada = users.create(&SecurityContext::System, "ada").unwrap();
    let group = frontend.rename_and_found(&SecurityContext::User(ada), ada, "ada's").unwrap();
    users.delete(&SecurityContext::User(ada), ada).unwrap();
    assert_eq!(users.load(&SecurityContext::System, ada), Err(IdentityError::NotFound(ada)));
    assert!(groups.load(&SecurityContext::System, group).unwrap().members.is_empty());
}

#[test]
fn a_companion_that_fails_takes_the_groups_left_back() {
    let microkernel = compose(&[&FailingPlugin], &[], &[]).unwrap();
    let frontend = microkernel.frontend(Frontend::declared()).unwrap();
    let users = frontend_of::<dyn Users>(&microkernel).unwrap();
    let groups = frontend_of::<dyn Groups>(&microkernel).unwrap();
    let ada = users.create(&SecurityContext::System, "ada").unwrap();
    let group = frontend.rename_and_found(&SecurityContext::User(ada), ada, "ada's").unwrap();
    // The groups let her go first; the companion after them fails, and they take her back.
    let failed = users.delete(&SecurityContext::User(ada), ada);
    assert_eq!(failed, Err(IdentityError::Companion("cannot".into())));
    assert_eq!(users.load(&SecurityContext::System, ada).unwrap().name, "ada's");
    assert_eq!(groups.load(&SecurityContext::System, group).unwrap().members, [ada]);
}

#[test]
fn a_companion_built_of_its_holder_is_a_cycle() {
    let refused = compose(&[&HolderUsingPlugin], &[], &[]).err();
    assert!(matches!(refused, Some(WiringError::Cycle { .. })), "{refused:?}");
}

/// How a rival of the identity service would take what goes with a user.
enum Rivalry {
    /// It gathers it too, by `needs`.
    Gathers,
    /// It uses it, as one interface of one provider.
    Uses,
}

/// A plugin of a service that would take what goes with a user beside its holder.
struct RivalPlugin(Rivalry);

impl Plugin for RivalPlugin {
    fn name(&self) -> &'static str {
        "rival"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let decl = ServiceDecl::new("rival", |wiring| {
            let _companions = wiring.all::<dyn UserCompanion>()?;
            Ok(Provided::new())
        });
        match self.0 {
            Rivalry::Gathers => builder.service(decl.needs::<dyn UserCompanion>()),
            Rivalry::Uses => builder.service(decl.uses::<dyn UserCompanion>()),
        }
    }
}

/// Asserts that `refused` refuses `client` an extension point, naming the identity its holder.
fn refused_as_not_the_holder(refused: Option<WiringError>, client: &str) {
    match refused {
        Some(WiringError::NotTheHolder { client: refused, interface, holder }) => {
            assert_eq!(refused, client);
            assert!(interface.ends_with("UserCompanion"), "{interface}");
            assert_eq!(holder, "service identity of identity");
        }
        other => panic!("expected NotTheHolder, got {other:?}"),
    }
}

#[test]
fn a_second_gatherer_of_an_extension_point_is_refused() {
    let refused = compose(&[&RivalPlugin(Rivalry::Gathers)], &[], &[]).err();
    refused_as_not_the_holder(refused, "service rival of rival");
}

#[test]
fn a_service_using_an_extension_point_is_refused() {
    let refused = compose(&[&RivalPlugin(Rivalry::Uses)], &[], &[]).err();
    refused_as_not_the_holder(refused, "service rival of rival");
}

#[test]
fn a_frontend_using_an_extension_point_is_refused() {
    let microkernel = compose(&[], &[], &[]).unwrap();
    let refused = frontend_of::<dyn UserCompanion>(&microkernel).err();
    refused_as_not_the_holder(refused, "frontend scenario");
}
