//! The service of skills through the whole kernel: the plugin joined to the world of the security
//! suite (`caelumora_kernel::testing`), with agents to own a session but no plugin of the agent
//! side of skills. The tests of an action that acts in someone's name assert what it asks, as the
//! suite does for the kernel's.
#![expect(clippy::expect_used, reason = "test code: what fails here fails the test that runs it")]

use caelumora_agent_internal::testing::InternalAgents;
use caelumora_api::reader::ViewError;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::confidentiality::{Classification, Confidentiality};
use caelumora_domain::event::EntityChange;
use caelumora_domain::group::GroupId;
use caelumora_domain::query::Query;
use caelumora_domain::scope::Scope;
use caelumora_domain::security::{AclEntry, Grant, Subject};
use caelumora_domain::store::{StoreError, Stored};
use caelumora_kernel::session::view::{EntityView, Viewer};
use caelumora_kernel::session::SessionLoop;
use caelumora_kernel::testing::{TestKernel, World};
use caelumora_security::SecurityContext;
use caelumora_skills::manager::SkillManager;
use caelumora_skills::plugin::SkillsPlugin;
use caelumora_skills::view::SkillView;
use caelumora_skills_domain::extension::SkillError;
use caelumora_skills_domain::skill::Skill;
use caelumora_store::testing::ContendedStore;
use caelumora_store::EntityStore;
use std::fs;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// The plugins of the platform of a world with skills: theirs.
fn platform() -> Vec<Arc<dyn caelumora_microkernel::Plugin>> {
    vec![Arc::new(SkillsPlugin)]
}

/// The world with skills, and with agents.
async fn world() -> World {
    World::configured(
        vec![Arc::new(SkillsPlugin)],
        vec![Arc::new(InternalAgents)],
        |_| Ok(()),
        |_| {},
    )
    .await
}

/// The one writer of skills of `world`.
fn manager(world: &World) -> Arc<SkillManager> {
    Arc::clone(world.kernel.services().get::<SkillManager>().expect("a service of the plugin"))
}

/// The store of skills of `world`, as the plugin has it.
fn store(world: &World) -> Arc<dyn EntityStore<Skill>> {
    world.entity_store::<Skill>()
}

/// A session of alice and bob with alice's agent `helper`, in a channel
/// classified internal.
async fn with_an_agent(world: &World) -> (Arc<SessionLoop>, AgentId) {
    let personality = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    (world.shared_session(&[helper], &[]).await, helper)
}

// --- The seed --------------------------------------------------------------

#[tokio::test]
async fn the_skills_of_a_seed_are_the_systems_and_seeded_once() {
    let world = world().await;
    let dir = tempfile::tempdir().unwrap();
    let seed = dir.path().join("seed.yaml");
    fs::write(&seed, "skills:\n- id: 4f9a5e56-e5ea-43f9-9114-2098a6f417a9\n  name: quiz\n  description: How to run a quiz\n  body: Ask.\n  classification: { level: internal }\n").unwrap();
    let seeds = [seed];
    world.kernel.seed(&seeds).await.unwrap();
    world.kernel.seed(&seeds).await.expect("seeding again is no conflict");
    let skills =
        store(&world).list(&World::system(), &Query::all()).await.map(|page| page.items).unwrap();
    assert_eq!(skills.len(), 1, "once");
    assert_eq!(skills[0].security_attributes.owner_id, ActorId::System, "the system's");
}

// --- Who may do what (the security suite) ------------------------------------

/// A skill of a session's scope (issue 178) goes with the session: deleted
/// with it and restored with it - the plugin's manager a member of the
/// scope (issue 323).
#[tokio::test]
async fn a_skill_of_a_sessions_scope_is_deleted_and_restored_with_it() {
    let world = world().await;
    let (session, _) = with_an_agent(&world).await;
    let alice = World::as_user(world.alice);
    let made = manager(&world)
        .create(
            &alice,
            "deploy",
            Scope::SessionScope { session_id: session.id() },
            "How we deploy",
            "1. Build.",
            Classification::general(Confidentiality::Internal),
        )
        .await
        .expect("hers, in her session");
    let id = session.id();
    drop(session);

    world.kernel.delete_session(&alice, id).await.expect("hers to delete");
    assert!(store(&world).get(&World::system(), made.id).await.is_err(), "deleted with it");
    // Nothing is put into the scope of a deleted session (issue 458).
    let in_session = Scope::SessionScope { session_id: id };
    let internal = Classification::general(Confidentiality::Internal);
    let refused =
        manager(&world).create(&alice, "late", in_session, "Too late", "1.", internal).await;
    assert!(matches!(refused, Err(SkillError::Store(StoreError::NotFound { .. }))), "{refused:?}");
    let refused = manager(&world).restore(&alice, made.id).await;
    assert!(matches!(refused, Err(SkillError::NotFound(_))), "{refused:?}");
    world.kernel.restore_session(&alice, id).await.expect("hers to restore");
    assert!(store(&world).get(&World::system(), made.id).await.is_ok(), "restored with it");
}

/// Issues 312, 639: making a skill in a session's scope is asked before the session is read, by
/// the skills' lifecycle (`require_creatable`), and by the store again.
#[tokio::test]
async fn making_a_skill_is_asked_before_its_session_is_read() {
    let world = world().await;
    let (session, _) = with_an_agent(&world).await;
    let alice = World::as_user(world.alice);
    let in_session = Scope::SessionScope { session_id: session.id() };
    let internal = Classification::general(Confidentiality::Internal);
    let skills = manager(&world);
    let making = skills.create(&alice, "deploy", in_session, "How", "1.", internal);
    let (made, asked) = world.asked(making).await;
    made.expect("hers, in her session");
    let asked = asked.lines();
    let first = |what: &str| asked.iter().position(|line| line.contains(what));
    let (making, reading) = (first("CreateSkill"), first("GetSession"));
    assert!(making.is_some() && making < reading, "made asked first: {asked:?}");
    let makings = asked.iter().filter(|line| line.contains("CreateSkill")).count();
    assert_eq!(makings, 2, "and by the store again: {asked:?}");
}

/// Issue 492: a skill is changed once more, as it is now, when it was written meanwhile.
#[tokio::test]
async fn a_skill_is_changed_once_more_when_it_was_written_meanwhile() {
    let (store, refusals) = ContendedStore::stores(Skill::KIND);
    let kernel =
        TestKernel { store: store.clone(), platform: platform(), ..Default::default() }.build();
    let manager = kernel.services().get::<SkillManager>().expect("a service of the plugin");
    let system = SecurityContext::system();
    let mut heard = kernel.event_bus().subscribe_all();
    let skill = manager
        .create(
            &system,
            "notes",
            Scope::GlobalScope,
            "How to",
            "1. Write.",
            Classification::default(),
        )
        .await
        .unwrap();

    refusals.store(1, Ordering::SeqCst);
    let controller = manager.controller(&system, skill.id).await.unwrap();
    controller.set_name(&system, "release-notes").await.expect("changed once more");
    assert_eq!(refusals.load(Ordering::SeqCst), 0, "refused once");
    assert_eq!(
        store.entity_store::<Skill>().unwrap().get(&system, skill.id).await.unwrap().name.name,
        "release-notes"
    );
    let renamed = heard.drain().await.into_iter().find_map(|event| match event.about::<Skill>() {
        Some((_, EntityChange::Renamed(name))) => Some(name.clone()),
        _ => None,
    });
    assert_eq!(renamed.as_deref(), Some("release-notes"), "renamed as every kind is (issue 638)");
}

/// Issue 638: a skill is described as every kind is, and announced so; it cannot be without a
/// description, so that an empty one is refused and the skill left as it was.
#[tokio::test]
async fn a_skill_is_described_as_every_kind_is_and_never_without_one() {
    let world = world().await;
    let system = SecurityContext::system();
    let mut heard = world.kernel.event_bus().subscribe_all();
    let skill = manager(&world)
        .create(
            &system,
            "notes",
            Scope::GlobalScope,
            "How to",
            "1. Write.",
            Classification::default(),
        )
        .await
        .unwrap();

    let controller = manager(&world).controller(&system, skill.id).await.unwrap();
    controller.set_description(&system, "How we take notes").await.unwrap();
    let refused = controller.set_description(&system, "").await;

    assert!(matches!(refused, Err(SkillError::Store(StoreError::Invalid(_)))), "{refused:?}");
    let stored = store(&world).get(&system, skill.id).await.unwrap();
    assert_eq!(stored.description.as_str(), "How we take notes", "left as it was");
    let changes: Vec<EntityChange> = heard
        .drain()
        .await
        .iter()
        .filter_map(|event| event.about::<Skill>().map(|(_, change)| change.clone()))
        .collect();
    assert_eq!(
        changes,
        [EntityChange::Created, EntityChange::Described(Some("How we take notes".to_string()))]
    );
}

/// Issue 677: a skill's controller is handed out only to whom reaches the skill, and a change
/// through it is asked by the store as it is stored - pruned, as every kind's change is, of the
/// entries naming a group that is gone (issue 347).
#[tokio::test]
async fn a_skill_is_written_by_its_controller_for_whom_reaches_it() {
    let world = world().await;
    let (alice, carol) = (World::as_user(world.alice), World::as_user(world.carol));
    let system = SecurityContext::system();
    let skill = manager(&world)
        .create(
            &alice,
            "notes",
            Scope::UserScope { user_id: world.alice },
            "How to",
            "1. Write.",
            Classification::default(),
        )
        .await
        .expect("hers");
    let mut gone = store(&world).get(&system, skill.id).await.unwrap();
    gone.security_attributes
        .acl
        .push(AclEntry { subject: Subject::Group(GroupId::new()), grant: Grant::Read });
    store(&world).update(&system, &mut gone).await.unwrap();

    let refused = manager(&world).controller(&carol, skill.id).await.err();
    assert!(
        matches!(refused, Some(SkillError::NotFound(id)) if id == skill.id),
        "not handed out to who does not reach it: {refused:?}"
    );
    let (renamed, asked) = world
        .asked(async {
            let controller = manager(&world).controller(&alice, skill.id).await?;
            controller.set_name(&alice, "release-notes").await
        })
        .await;
    renamed.expect("hers to rename");
    let reached = ["alice: GetSkill(alice's) yes", "alice: Cleared(alice) internal"];
    let updated = ["alice: UpdateSkill(alice's) yes"];
    assert_eq!(
        asked.lines(),
        [reached.as_slice(), &reached, &updated].concat(),
        "reached as handed out and as it is stored, then her own act"
    );
    let stored = store(&world).get(&system, skill.id).await.unwrap();
    assert_eq!(stored.name.name.as_str(), "release-notes");
    assert!(stored.security_attributes.acl.is_empty(), "the group gone is dropped");
}

/// Issue 677: a skill is reclassified by its controller, handed out only to whom reaches the skill,
/// so that who does not learns nothing of the classification asked for; who reaches it is asked
/// whether they are cleared for the new one before the store asks their act, and changes nothing
/// if they are not.
#[tokio::test]
async fn a_skill_is_reclassified_only_by_whom_reaches_it_and_is_cleared_for_the_new_one() {
    let world = world().await;
    let (alice, carol) = (World::as_user(world.alice), World::as_user(world.carol));
    let system = SecurityContext::system();
    let skill = manager(&world)
        .create(
            &alice,
            "notes",
            Scope::UserScope { user_id: world.alice },
            "How to",
            "1. Write.",
            Classification::default(),
        )
        .await
        .expect("hers");
    let confidential = Classification::general(Confidentiality::Confidential);

    let (refused, asked) = world
        .asked(async {
            let controller = manager(&world).controller(&carol, skill.id).await?;
            controller.set_classification(&carol, confidential.clone()).await
        })
        .await;
    assert!(matches!(refused, Err(SkillError::NotFound(id)) if id == skill.id), "{refused:?}");
    assert_eq!(asked.lines(), ["carol: GetSkill(alice's) no"], "nothing of the classification");
    let (uncleared, asked) = world
        .asked(async {
            let controller = manager(&world).controller(&alice, skill.id).await?;
            controller.set_classification(&alice, confidential.clone()).await
        })
        .await;
    assert!(matches!(uncleared, Err(SkillError::NotCleared)), "{uncleared:?}");
    assert_eq!(
        asked.lines(),
        [
            "alice: GetSkill(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: Cleared(alice) internal"
        ],
        "reached as handed out, then how far she is cleared, short of the new one - her act never \
         asked"
    );
    let stored = store(&world).get(&system, skill.id).await.unwrap();
    assert_eq!(stored.classification, Classification::default(), "unchanged");
}

/// Issue 640: a skill is reached as every stored kind is - its owner finds it, lists it and lists
/// it deleted; whom it is not shared with finds none of it, answered as the views' `NotFound`.
#[tokio::test]
async fn a_skill_is_reached_as_every_stored_kind_is() {
    let world = world().await;
    let alice = World::as_user(world.alice);
    let bob = World::as_user(world.bob);
    let manager = manager(&world);
    let hers = manager
        .create(
            &alice,
            "notes",
            Scope::UserScope { user_id: world.alice },
            "How she takes notes",
            "1. Write.",
            Classification::CHANNEL_DEFAULT,
        )
        .await
        .unwrap();
    let views = |ctx: &SecurityContext| world.kernel.views(Viewer::new(ctx.clone()));
    let found = views(&alice).entity::<SkillView>(hers.id).await.expect("its owner finds it");
    assert_eq!(found.name(), "notes");
    let listed = views(&alice).entities::<SkillView>().await.unwrap();
    assert!(listed.iter().any(|skill| skill.entity().id == hers.id), "and lists it");
    let hidden = views(&bob).entity::<SkillView>(hers.id).await.err();
    assert!(matches!(hidden, Some(ViewError::NotFound { entity: "skill", .. })), "{hidden:?}");

    manager.delete(&alice, hers.id).await.unwrap();
    let deleted = views(&alice).deleted::<SkillView>().await.unwrap();
    assert_eq!(
        deleted.iter().map(|d| (d.id, d.name.as_str())).collect::<Vec<_>>(),
        [(hers.id, "notes")],
        "deleted, by its name"
    );
    assert!(views(&bob).deleted::<SkillView>().await.unwrap().is_empty(), "not to a stranger");
}
