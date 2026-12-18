//! A procedure over the objects of two services: locked, asked ahead, undone where a step fails -
//! and a service whole without it.

#![expect(clippy::unwrap_used, reason = "test code: the helpers of an integration test")]

mod common;

use bus::BusPlugin;
use common::frontend_of;
use domain::UserId;
use frontend::Frontend;
use identity::IdentityPlugin;
use identity::api::Users;
use locks::LocksPlugin;
use microkernel::{Microkernel, MicrokernelBuilder};
use procedures::api::ProcedureError;
use scenarios::compose;
use security::SecurityPlugin;
use security::api::SecurityContext;
use serde_json::Value;

fn users(microkernel: &Microkernel, names: &[&str]) -> Vec<UserId> {
    let users = frontend_of::<dyn Users>(microkernel).unwrap();
    names.iter().map(|name| users.create(&SecurityContext::System, name).unwrap()).collect()
}

#[test]
fn a_procedure_changes_the_objects_of_two_services() {
    let microkernel = compose(&[], &[], &[]).unwrap();
    let frontend = microkernel.frontend(Frontend::declared()).unwrap();
    let [ada] = users(&microkernel, &["ada"])[..] else { panic!("one user made") };
    let as_ada = SecurityContext::User(ada);
    let group = frontend.rename_and_found(&as_ada, ada, "ada lovelace").unwrap();
    assert_eq!(frontend.user_name(&as_ada, ada).unwrap(), "ada lovelace");
    assert_eq!(frontend.members(&as_ada, group).unwrap(), ["ada lovelace"], "read across services");
}

#[test]
fn a_step_that_fails_undoes_the_steps_before() {
    let microkernel = compose(&[], &[], &[]).unwrap();
    let frontend = microkernel.frontend(Frontend::declared()).unwrap();
    let [ada, bob] = users(&microkernel, &["ada", "bob"])[..] else { panic!("two users made") };
    frontend.rename_and_found(&SecurityContext::User(ada), ada, "taken").unwrap();
    let failed = frontend.rename_and_found(&SecurityContext::User(bob), bob, "taken");
    assert!(matches!(failed, Err(ProcedureError::Failed(_))), "{failed:?}");
    assert_eq!(frontend.user_name(&SecurityContext::User(bob), bob).unwrap(), "bob");
}

#[test]
fn a_procedure_asks_ahead_in_the_callers_name() {
    let microkernel = compose(&[], &[], &[]).unwrap();
    let frontend = microkernel.frontend(Frontend::declared()).unwrap();
    let [ada, bob] = users(&microkernel, &["ada", "bob"])[..] else { panic!("two users made") };
    let refused = frontend.rename_and_found(&SecurityContext::User(bob), ada, "bob's now");
    assert!(matches!(refused, Err(ProcedureError::Refused(_))), "{refused:?}");
    assert_eq!(frontend.user_name(&SecurityContext::User(ada), ada).unwrap(), "ada");
}

#[test]
fn a_service_is_whole_without_the_orchestrator() {
    // No procedures listed: the identity service renames by its own act, under its own lock.
    let microkernel = MicrokernelBuilder::new(Value::Null)
        .platform(&SecurityPlugin)
        .platform(&BusPlugin)
        .platform(&LocksPlugin)
        .platform(&IdentityPlugin)
        .build()
        .unwrap();
    let users = frontend_of::<dyn Users>(&microkernel).unwrap();
    let ada = users.create(&SecurityContext::System, "ada").unwrap();
    users.rename(&SecurityContext::User(ada), ada, "ada lovelace").unwrap();
    assert_eq!(users.load(&SecurityContext::User(ada), ada).unwrap().name, "ada lovelace");
}
