//! The holders of the scopes of the kernel's kinds, listed once (`scope_holders`).
//!
//! They are the sessions, the channels and the projects, each a `StoredHolders` of the entity
//! machinery's (`caelumora_entity::scoped`), for the guarded lifecycles of every kind that lies in
//! a scope. What the kernel's kinds do with their scopes, which its tests hold:
//!
//! - what lies in a session's scope, and in the scopes of its channels, is deleted with the
//!   session, restored with it and purged with it: personalities, session templates, component
//!   bundles, agents, workspaces with their places, and what a plugin's kind puts there;
//! - what lies in a channel's scope is deleted and restored with the channel;
//! - what lies in a project's scope goes with the project, and with the session whose own project
//!   it is;
//! - the group of the participants of a session or channel lies in its scope too, but is not among
//!   it: it is the session's or channel's dependent part, deleted and restored with its own mark;
//! - personalities, session templates and component bundles, which have no owner of their own, have
//!   a lifecycle that announces nothing.

use caelumora_entity::scoped::{ScopeHolders, StoredHolders};
use caelumora_store::EntityStores;
use std::sync::Arc;

/// The holders of the scopes of the kernel's kinds, as `stores` keep them: the sessions, the
/// channels and the projects.
///
/// This is the one place they are listed.
pub(crate) fn scope_holders(stores: &EntityStores) -> Arc<ScopeHolders> {
    Arc::new(ScopeHolders::new(vec![
        Arc::new(StoredHolders::new(Arc::clone(&stores.sessions))),
        Arc::new(StoredHolders::new(Arc::clone(&stores.channels))),
        Arc::new(StoredHolders::new(Arc::clone(&stores.projects))),
    ]))
}

#[cfg(test)]
mod tests {
    use crate::event::EventBus;
    use crate::testing::World;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::component::testing::make_bundle;
    use caelumora_domain::component::ComponentBundle;
    use caelumora_domain::event::EntityChange;
    use caelumora_domain::project::ProjectId;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::StoreError;
    use caelumora_entity::lifecycle::Lifecycle;
    use caelumora_entity::testing::changes_of;
    use caelumora_security::{AllowAllPolicy, SecurityContext};
    use std::slice;
    use std::sync::Arc;

    /// What lies in a scope and announces nothing of its own, such as a component bundle, is
    /// deleted and restored with its holder without a word.
    ///
    /// The kernel's bus carries all the same what other writers announce of the same kind.
    #[tokio::test]
    async fn what_announces_nothing_goes_with_its_holder_without_a_word() {
        let world = World::new().await;
        let session = world.session_of(&[], &[], &[]).await;
        let in_session = Scope::SessionScope { session_id: session.id() };
        let stores = world.kernel.entity_stores();
        let system = SecurityContext::system();
        let mut subscription = world.kernel.event_bus().subscribe_all();
        let mut bundle = make_bundle("quiet", &in_session);
        let announcing = Lifecycle::new(
            &stores.component_bundles,
            Arc::<EventBus>::clone(world.kernel.event_bus()),
            Arc::new(AllowAllPolicy::new()),
        );
        announcing.create(&system, &mut bundle).await.unwrap();
        let heard = changes_of::<ComponentBundle>(&subscription.drain().await, &bundle.id);
        assert_eq!(heard, [EntityChange::Created], "the bus carries it");

        let scoped = world.kernel.scoped_entities();
        let mark = Removal::now(ActorId::System);
        let holders = slice::from_ref(&in_session);
        scoped.delete_lying_in(&system, holders, &mark).await.unwrap();
        assert!(stores.component_bundles.get(&system, bundle.id).await.is_err(), "gone with it");
        scoped.restore_lying_in(&system, holders, &mark).await.unwrap();
        stores.component_bundles.get(&system, bundle.id).await.expect("back with it");
        let heard = changes_of::<ComponentBundle>(&subscription.drain().await, &bundle.id);
        assert!(heard.is_empty(), "neither announced: {heard:?}");
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    /// Every scope with a holder, a session's, a channel's and a project's, has its kind among the
    /// holders the kernel lists.
    ///
    /// What lies in such a scope whose holder is not there is refused as the holder's kind refuses
    /// it (`NotFound`), not as a scope that no kind holds.
    #[tokio::test]
    async fn every_scope_with_a_holder_has_its_kind_listed() {
        let world = World::new().await;
        let stores = world.kernel.entity_stores();
        let system = SecurityContext::system();
        let events = Arc::<EventBus>::clone(world.kernel.event_bus());
        let guarded = Lifecycle::permitting(&stores.component_bundles, events)
            .guarded(&super::scope_holders(stores));
        let scopes = [
            Scope::SessionScope { session_id: SessionId::new() },
            Scope::ChannelScope { session_id: SessionId::new(), channel_id: ChannelId::new() },
            Scope::ProjectScope { project_id: ProjectId::new() },
        ];
        for scope in scopes {
            let refused = guarded.create(&system, &mut make_bundle("held", &scope)).await;
            assert!(
                matches!(refused, Err(StoreError::NotFound { .. })),
                "{scope:?} is refused by its holder's kind: {refused:?}"
            );
        }
    }
}
