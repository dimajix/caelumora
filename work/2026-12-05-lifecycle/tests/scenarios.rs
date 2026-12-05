//! The scenarios of issue 639: the one order of the companions, the cascade of each holder, the
//! guard, and a project with its sessions.

use futures::executor::block_on;
use lifecycle_prototype::cascade::{
    CascadeError, Kernel, all_or_nothing, channels_of, delete, purge, restore,
};
use lifecycle_prototype::companions::own_project_id;
use lifecycle_prototype::domain::{Agent, Channel, Ctx, Removal, Scope, Session, StoreError};

const ALICE: u32 = 1;
const BOB: u32 = 2;

/// A session of Alice's with one channel, made as the kernel makes it, in its own project.
fn session(kernel: &Kernel, id: u32) -> Session {
    let mut session = Session { id, owner: ALICE, project: 0, channels: vec![id * 10] };
    session.project = own_project_id(&session);
    block_on(kernel.sessions.create(Ctx::User(ALICE), &session)).unwrap();
    let channel = Channel { id: id * 10, session: id, owner: ALICE };
    block_on(kernel.channels.create(Ctx::User(ALICE), &channel)).unwrap();
    session
}

fn agent(kernel: &Kernel, id: u32, owner: u32, scope: Scope) -> Result<(), StoreError> {
    block_on(kernel.agents.create(Ctx::User(owner), &Agent { id, owner, scope }))
}

/// The one order: the companions are made before what they go with - the group, then the own
/// project with its own group -, deleted at once after its mark, restored before it.
#[test]
fn companions_go_in_the_one_order() {
    let kernel = Kernel::new();
    let session = session(&kernel, 1);
    assert_eq!(
        kernel.announced.taken(),
        [
            "created group Session(1)",
            "created group Project(1001)",
            "created project 1001",
            "created session 1",
            "created group Channel(1, 10)",
            "created channel 10",
        ]
    );

    let deleted = block_on(all_or_nothing(async |log| {
        delete(log, &kernel, Ctx::User(ALICE), &session, Removal(7)).await
    }));
    assert_eq!(deleted, Ok(true));
    let announced = kernel.announced.taken();
    assert_eq!(announced[0], "deleted session 1", "its mark first");
    // The groups lying in its scope in the order the store lists them.
    let mut groups = announced[1..3].to_vec();
    groups.sort();
    assert_eq!(groups, ["deleted group Channel(1, 10)", "deleted group Session(1)"]);
    assert_eq!(
        announced[3..],
        ["deleted project 1001", "deleted group Project(1001)"],
        "the channel is hidden with its session, its group goes, then its own project"
    );

    block_on(all_or_nothing(async |log| {
        restore::<Session>(log, &kernel, Ctx::User(ALICE), 1).await
    }))
    .unwrap();
    let restored = kernel.announced.taken();
    let position = |what: &str| restored.iter().position(|e| e == what).unwrap();
    assert!(position("restored group Session(1)") < position("restored session 1"));
    assert!(position("restored project 1001") < position("restored session 1"));
}

/// What lies in the scopes of a session - its own, its channels', its own project's - goes with
/// it as far as the caller may delete it; what is left keeps it, all of it back.
#[test]
fn what_is_left_keeps_the_session() {
    let kernel = Kernel::new();
    let session = session(&kernel, 2);
    agent(&kernel, 1, ALICE, Scope::Channel(2, 20)).unwrap();
    agent(&kernel, 2, ALICE, Scope::Project(own_project_id(&session))).unwrap();
    agent(&kernel, 3, BOB, Scope::Session(2)).unwrap();
    kernel.announced.taken();

    let refused = block_on(all_or_nothing(async |log| {
        delete(log, &kernel, Ctx::User(ALICE), &session, Removal(8)).await
    }));
    assert_eq!(refused, Err(CascadeError::ScopeNotEmpty(Scope::Session(2), 1)));
    assert!(kernel.sessions.store().get(2).is_ok(), "kept");
    assert!(kernel.groups.store().get(Scope::Session(2)).is_ok(), "with its group");
    assert!(kernel.projects.store().get(own_project_id(&session)).is_ok(), "and its project");
    assert!(kernel.agents.store().get(1).is_err(), "what she may delete stays deleted");
    assert!(kernel.agents.store().get(3).is_ok(), "Bob's is left");
}

/// A session deleted and purged takes all of it along: its channels with their groups, what lay
/// in its scopes, its own project with its group.
#[test]
fn a_purged_session_takes_all_of_it_along() {
    let kernel = Kernel::new();
    let session = session(&kernel, 3);
    agent(&kernel, 1, ALICE, Scope::Channel(3, 30)).unwrap();
    agent(&kernel, 2, ALICE, Scope::Project(own_project_id(&session))).unwrap();
    let ctx = Ctx::User(ALICE);
    let deleted =
        block_on(all_or_nothing(async |log| delete(log, &kernel, ctx, &session, Removal(9)).await));
    assert_eq!(deleted, Ok(true));
    assert_eq!(channels_of(&kernel, &session).len(), 1, "its channel hidden, not deleted");

    assert_eq!(block_on(purge::<Session>(&kernel, Ctx::System, 3)), Ok(true));
    assert!(
        kernel.channels.store().get(30).is_err()
            && kernel.channels.store().get_deleted(30).is_err()
    );
    assert!(kernel.groups.store().get_deleted(Scope::Channel(3, 30)).is_err(), "its group");
    assert!(kernel.groups.store().get_deleted(Scope::Session(3)).is_err());
    assert!(
        kernel.agents.store().get_deleted(1).is_err()
            && kernel.agents.store().get_deleted(2).is_err()
    );
    assert!(kernel.projects.store().get_deleted(own_project_id(&session)).is_err(), "its project");
    assert!(kernel.groups.store().get_deleted(Scope::Project(own_project_id(&session))).is_err());
}

/// A channel is a holder as a session is: deleted with what lies in its scope and its group.
#[test]
fn a_channel_is_a_holder_like_the_others() {
    let kernel = Kernel::new();
    session(&kernel, 4);
    agent(&kernel, 1, ALICE, Scope::Channel(4, 40)).unwrap();
    let channel = kernel.channels.store().get(40).unwrap();
    let deleted = block_on(all_or_nothing(async |log| {
        delete(log, &kernel, Ctx::User(ALICE), &channel, Removal(10)).await
    }));
    assert_eq!(deleted, Ok(true));
    assert!(kernel.agents.store().get(1).is_err(), "what lay in its scope");
    assert!(kernel.groups.store().get(Scope::Channel(4, 40)).is_err(), "its group");
    assert!(kernel.groups.store().get(Scope::Session(4)).is_ok(), "not its session's");
}

/// Nothing is put into the scope of a holder that is gone: asked ahead, by the lifecycle.
#[test]
fn nothing_goes_into_the_scope_of_a_holder_gone() {
    let kernel = Kernel::new();
    let session = session(&kernel, 5);
    block_on(all_or_nothing(async |log| {
        delete(log, &kernel, Ctx::User(ALICE), &session, Removal(11)).await
    }))
    .unwrap();
    assert_eq!(agent(&kernel, 1, ALICE, Scope::Session(5)), Err(StoreError::NotFound("session")));
    assert_eq!(agent(&kernel, 2, ALICE, Scope::Global), Ok(()), "a scope without a holder");
}

/// A project goes with its sessions, each whole or not at all; one the caller may not delete
/// keeps the project.
#[test]
fn a_project_goes_with_its_sessions() {
    let kernel = Kernel::new();
    let shared =
        lifecycle_prototype::domain::Project { id: 77, owner: ALICE, scope: Scope::Global };
    block_on(kernel.projects.create(Ctx::User(ALICE), &shared)).unwrap();
    let mut hers = session(&kernel, 6);
    hers.project = 77;
    kernel.sessions.store().create(&hers).unwrap();
    let mut his = Session { id: 8, owner: BOB, project: 77, channels: Vec::new() };
    block_on(kernel.sessions.create(Ctx::User(BOB), &his)).unwrap();

    let refused = block_on(all_or_nothing(async |log| {
        delete(log, &kernel, Ctx::User(ALICE), &shared, Removal(12)).await
    }));
    assert_eq!(refused, Err(CascadeError::ScopeNotEmpty(Scope::Project(77), 1)));
    assert!(kernel.projects.store().get(77).is_ok(), "kept for Bob's session");
    assert!(kernel.sessions.store().get(6).is_err(), "hers deleted");

    his.project = 0;
    kernel.sessions.store().create(&his).unwrap();
    let deleted = block_on(all_or_nothing(async |log| {
        delete(log, &kernel, Ctx::User(ALICE), &shared, Removal(13)).await
    }));
    assert_eq!(deleted, Ok(true));
    assert_eq!(
        block_on(purge::<lifecycle_prototype::domain::Project>(&kernel, Ctx::System, 77)),
        Ok(true)
    );
}
