//! The access checks every `EntityStore` makes (issue 11).
//!
//! The decision is the `AccessPolicy`'s; a store only asks, and asks the
//! same way for every entity kind:
//!
//! - **Reading** asks with the stored attributes. An entity the caller may
//!   not read is reported as not found, so that ids cannot be probed for
//!   existence. Where it is classified - a channel, a workspace, a skill,
//!   an artifact (`Stored::classification`, issue 322) -, the
//!   `ConfidentialityPolicy` is asked next whether the caller is cleared
//!   for it, and who is not does not find it either: for every operation
//!   below, the deleted included, as for reading.
//! - **Listing** asks whether the caller may list at all, has the storage
//!   narrow it to what the policy admits them to by the attributes alone
//!   (`Admission`, issue 332), then filters what it hands out by what they
//!   may read.
//! - **Creating** asks with the attributes of the new entity, whose owner the policy names
//!   (`AccessPolicy::owner_of_new`, issue 641).
//! - **Whom an entry grants a right** - every entry naming an actor, in every access list the
//!   entity keeps (`Secured::access_lists`) - is asked of the policy on every create and change,
//!   whoever writes, the system too (`AccessPolicy::grantable`, issue 641).
//! - **Changing and deleting** ask with the attributes *as stored*, never
//!   with those of a new value, which the caller controls - otherwise
//!   writing oneself in as owner would pass the check; and a change keeps the owner, but the
//!   system's (`Validation`). An entity the caller
//!   may not even read is not found; one they may read but not change is
//!   refused.
//! - **What is marked deleted** (issue 164) is not there for any of them, before anything is
//!   asked: the store treats it as absent. And nothing created or changed may carry the mark or
//!   have its purge begun, so that only deleting and beginning a purge set them. Deleting sets the
//!   mark it is given (issue 469), which names the caller - another only if the caller is the
//!   system, which deletes what goes with something deleted by whoever deleted that.
//! - **Reading what was deleted** asks `ReadDeleted` with the stored
//!   attributes, and answers "not found" alike; **restoring** it asks that
//!   and then `Restore`, **purging** it that and then `Purge`. What is not
//!   marked is neither restored nor purged. Reading and listing are the
//!   same check for both, told apart by the `Presence` they are about
//!   (issue 459), which names the verb.
//! - **Names** (issue 250): what is `Scoped` is created, renamed and
//!   restored only under a name that no other one of its kind has in its
//!   scope - kept by the storage in the step that writes
//!   (`DocumentStorage`, issue 446), against every document of the kind that
//!   is not deleted, also those the caller may not read, and answered with
//!   `NameTaken`, which tells that the name is taken, not by what.
//!
//! Every check goes through `Enforcement::require` (issue 95), with the
//! answer the store gives - "not found" for what the caller may not see -
//! except filtering a list, which is a question.

use crate::Presence;
use caelumora_domain::removal::Removal;
use caelumora_domain::security::{Refused, Subject};
use caelumora_domain::store::{StoreError, StoreResult, Stored};
use caelumora_security::confidentiality::{may_reach, ConfidentialityQuestions};
use caelumora_security::{ActionType, Admission, Enforcement, Policies, SecurityContext};
use std::slice;

// Every method takes the kind of entity it asks about (issue 323): every
// kind is read, listed, created, changed and deleted the same way (issue
// 93), and a store implements the five operations once for all kinds.

pub(crate) struct Access<'a> {
    policies: &'a Policies,
    ctx: &'a SecurityContext,
}

impl<'a> Access<'a> {
    pub(crate) fn new(policies: &'a Policies, ctx: &'a SecurityContext) -> Self {
        Self { policies, ctx }
    }

    /// `action`, or the error `refusal` makes of what was refused if the
    /// caller may not.
    async fn require<E: Send>(
        &self,
        action: ActionType<'_>,
        refusal: impl FnOnce(Refused) -> E + Send,
    ) -> Result<(), E> {
        self.policies.access_policy().require(self.ctx, action, refusal).await
    }

    /// Nothing if the caller is cleared for how `value` is classified
    /// (`Stored::classification`), `refusal()` otherwise.
    fn require_cleared<T: Stored, E>(
        &self,
        value: &T,
        refusal: impl FnOnce() -> E,
    ) -> Result<(), E> {
        match value.classification() {
            Some(classification) => self.policies.confidentiality().require_cleared_for(
                self.ctx,
                classification,
                refusal,
            ),
            None => Ok(()),
        }
    }

    /// An action that concerns no single entity, such as listing.
    pub(crate) async fn allow(&self, action: ActionType<'_>) -> StoreResult<()> {
        self.policies.access_policy().require(self.ctx, action, StoreError::PermissionDenied).await
    }

    /// Nothing if `value` is among `presence`, the caller may read it as such
    /// (`Presence::verb`) and is cleared for it; `refusal()` otherwise.
    async fn require_reached<T: Stored, E: Send>(
        &self,
        value: &T,
        presence: Presence,
        refusal: impl Fn() -> E + Send + Sync,
    ) -> Result<(), E> {
        if !presence.holds(value) {
            return Err(refusal());
        }
        self.require(
            ActionType::entity(T::KIND, presence.verb(), value.security_attributes()),
            |_| refusal(),
        )
        .await?;
        self.require_cleared(value, refusal)
    }

    /// Nothing if the caller may read `value`, which is there, as `read` asks it; not found
    /// otherwise.
    pub(crate) async fn require_readable<T: Stored>(&self, value: &T) -> StoreResult<()> {
        let not_found =
            || StoreError::NotFound { entity: T::KIND.name(), id: value.id().to_string() };
        self.require_reached(value, Presence::Present, not_found).await
    }

    /// `found`, if it exists, is among `presence` and the caller may read it
    /// as such; not found otherwise.
    pub(crate) async fn read<T: Stored>(
        &self,
        found: Option<T>,
        id: String,
        presence: Presence,
    ) -> StoreResult<T> {
        let not_found = || StoreError::NotFound { entity: T::KIND.name(), id: id.clone() };
        let Some(value) = found else { return Err(not_found()) };
        self.require_reached(&value, presence, not_found).await?;
        Ok(value)
    }

    /// Whether the caller may read `value` among a list of `presence`: it is
    /// among them, they may read it as such (`Presence::verb`) and are
    /// cleared for it.
    pub(crate) async fn readable<T: Stored>(&self, value: &T, presence: Presence) -> bool {
        presence.holds(value)
            && self
                .reachable(
                    value,
                    ActionType::entity(T::KIND, presence.verb(), value.security_attributes()),
                )
                .await
    }

    /// What the policy admits the caller to among a list of `presence`, by
    /// the attributes alone (issue 332): the admission of what `readable`
    /// asks.
    pub(crate) fn admission<T: Stored>(&self, presence: Presence) -> Option<Admission> {
        self.policies.access_policy().admission(self.ctx, T::KIND, presence.verb())
    }

    /// Whether the caller reaches `value`, asked as `read`: `may_reach`,
    /// with how it is classified.
    async fn reachable<T: Stored>(&self, value: &T, read: ActionType<'_>) -> bool {
        let classifications = value.classification().map_or(&[][..], slice::from_ref);
        may_reach(self.policies, self.ctx, read, classifications).await
    }

    /// Refuses `value` if it may not be stored as it is: its owner and its access lists
    /// (`SecurityAttributes::validate`, issues 23, 491), whom each of their entries grants a
    /// right - one the policy lets be granted one (`AccessPolicy::grantable`, issue 641), whoever
    /// writes -, and what its kind says (`Stored::validate`).
    fn valid<T: Stored>(&self, value: &T) -> StoreResult<()> {
        value.security_attributes().validate().map_err(StoreError::Validation)?;
        let policy = self.policies.access_policy();
        for entry in value.access_lists().flatten() {
            if let Subject::Actor(actor) = entry.subject {
                if !policy.grantable(actor) {
                    return Err(StoreError::Validation(format!(
                        "an access list names {actor}, who may be granted no right"
                    )));
                }
            }
        }
        value.validate().map_err(StoreError::Validation)
    }

    /// Whether the caller may create `value`.
    pub(crate) async fn create<T: Stored>(&self, value: &T) -> StoreResult<()> {
        unmarked(value)?;
        self.valid(value)?;
        self.allow(ActionType::create(T::KIND, value.security_attributes())).await
    }

    /// Whether the caller may change `stored`, the entity as it is now, to
    /// `value` - which keeps its owner: whom something belongs to is decided as it is made
    /// (`AccessPolicy::owner_of_new`, issue 641), and no change passes it on, but the system's,
    /// which may do anything.
    pub(crate) async fn change<T: Stored>(
        &self,
        stored: Option<&T>,
        value: &T,
        id: String,
    ) -> StoreResult<()> {
        let not_found = || StoreError::NotFound { entity: T::KIND.name(), id: id.clone() };
        let Some(stored) = stored else { return Err(not_found()) };
        self.require_reached(stored, Presence::Present, not_found).await?;
        self.allow(ActionType::update(T::KIND, stored.security_attributes())).await?;
        let passed_on =
            value.security_attributes().owner_id != stored.security_attributes().owner_id;
        if passed_on && !self.ctx.is_system() {
            return Err(StoreError::Validation(format!(
                "the owner of a {} does not change",
                T::KIND
            )));
        }
        unmarked(value)?;
        self.valid(value)
    }

    /// Whether to delete `stored` with the mark `removal`: `false` if there is nothing the caller
    /// could see to delete, an error if they may see but not delete it, or if `removal` names
    /// another than the caller.
    pub(crate) async fn delete<T: Stored>(
        &self,
        stored: Option<&T>,
        removal: &Removal,
    ) -> StoreResult<bool> {
        let Some(stored) = stored else { return Ok(false) };
        if self.require_reached(stored, Presence::Present, || ()).await.is_err() {
            return Ok(false);
        }
        self.allow(ActionType::delete(T::KIND, stored.security_attributes())).await?;
        self.by_caller::<T>(removal)?;
        Ok(true)
    }

    /// Refuses `removal` if it names another than the caller, unless the caller is the system
    /// itself: it deletes what goes with something deleted, by whoever deleted that (issues 469,
    /// 477).
    fn by_caller<T: Stored>(&self, removal: &Removal) -> StoreResult<()> {
        if removal.by == self.ctx.caller_id || self.ctx.is_system() {
            return Ok(());
        }
        Err(StoreError::Validation(format!("a {} is marked deleted by its caller", T::KIND)))
    }

    /// `stored`, if the caller may take its mark away: not found if it is
    /// not marked, its purge has begun (issue 492) or they may not read it
    /// as deleted, refused if they may but not restore it.
    pub(crate) async fn restore<T: Stored>(&self, stored: Option<T>, id: String) -> StoreResult<T> {
        let purging = stored.as_ref().is_some_and(|stored| stored.record().purging());
        let stored = self.read(stored, id.clone(), Presence::Deleted).await?;
        if purging {
            return Err(StoreError::NotFound { entity: T::KIND.name(), id });
        }
        self.allow(ActionType::restore(T::KIND, stored.security_attributes())).await?;
        Ok(stored)
    }

    /// Whether to remove `stored` for good: `false` if it is not marked
    /// deleted or the caller may not read it as deleted, an error if they
    /// may but not purge it. Only what was deleted is purged, so that a
    /// purge never removes what was restored meanwhile.
    pub(crate) async fn purge<T: Stored>(&self, stored: Option<&T>) -> StoreResult<bool> {
        let Some(stored) = stored else { return Ok(false) };
        if self.require_reached(stored, Presence::Deleted, || ()).await.is_err() {
            return Ok(false);
        }
        self.allow(ActionType::purge(T::KIND, stored.security_attributes())).await.map(|_| true)
    }
}

/// Refuses `value` if it carries the mark of a deletion or has its purge begun: only deleting
/// and beginning its purge set them (issues 164, 492), not whoever writes a document.
fn unmarked<T: Stored>(value: &T) -> StoreResult<()> {
    if value.record().deleted().is_some() {
        return Err(StoreError::Validation(format!(
            "a {} is marked deleted only by deleting it",
            T::KIND
        )));
    }
    if value.record().purging() {
        return Err(StoreError::Validation(format!(
            "a {}'s purge is begun only by beginning it",
            T::KIND
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{EntityStores, Persistence};
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::query::Query;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::role::RoleId;
    use caelumora_domain::security::{SecurityAttributes, Subject};
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::{Session, SessionId};
    use caelumora_domain::store::{StoreError, Stored};
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_domain::user::UserProfile;
    use caelumora_domain::value::text::Introduction;
    use caelumora_security::confidentiality::ConfidentialityRules;
    use caelumora_security::{
        AccessPolicy, ActionType, OwnershipPolicy, Policies, SecurityContext, Verb,
    };
    use std::sync::Arc;

    /// Owners do everything, whom the list names read, nobody acts for
    /// another.
    #[derive(Debug)]
    struct OwnersAndContributors;

    #[async_trait::async_trait]
    impl AccessPolicy for OwnersAndContributors {
        async fn check(&self, ctx: &SecurityContext, action: ActionType<'_>) -> bool {
            let me = ctx.principal_id;
            match action {
                ActionType::Entity { kind, verb: Verb::Get, attributes: a }
                    if kind == Session::KIND =>
                {
                    a.owner_id == me || a.acl.iter().any(|e| e.subject == Subject::Actor(me))
                }
                ActionType::Entity {
                    kind,
                    verb: Verb::Create | Verb::Update | Verb::Delete,
                    attributes: a,
                } if kind == Session::KIND => a.owner_id == me,
                _ => true,
            }
        }
    }

    fn user() -> (ActorId, SecurityContext) {
        let id = ActorId::User(UserId::new());
        (id, SecurityContext::new(id, Default::default(), Default::default()))
    }

    fn session(owner: ActorId, contributors: Vec<ActorId>) -> Session {
        Session {
            security_attributes: SecurityAttributes::owned_by(owner)
                .granting_read(contributors.into_iter().map(Subject::Actor)),
            ..bare_session(SessionId::new())
        }
    }

    /// Who may read a workspace but is not cleared for it does not find it
    /// (issue 322): not by its id, not in a list, not to change, delete,
    /// restore or purge - the deleted alike, so that both lists agree.
    #[tokio::test]
    async fn what_the_caller_is_not_cleared_for_does_not_exist_for_them() {
        use caelumora_domain::confidentiality::{
            Classification, Clearance, Compartments, Confidentiality,
        };
        use caelumora_domain::role::Roles;
        use caelumora_domain::scope::Scope;
        use caelumora_domain::value::name::ScopedName;
        use caelumora_domain::workspace::Workspace;
        use caelumora_security::AllowAllPolicy;
        let staff = RoleId::new();
        let roles = Roles::new([(
            staff,
            "staff".to_string(),
            vec![Clearance { level: Confidentiality::Internal, compartment: None }],
        )])
        .unwrap();
        let rules = ConfidentialityRules::new(Compartments::new([]).unwrap()).with_roles(roles);
        let store = EntityStores::open(
            &Persistence::in_memory(),
            &Policies::new(Arc::new(AllowAllPolicy::new()), Arc::new(rules)),
        )
        .unwrap()
        .workspaces;
        let owner = UserId::new();
        let cleared =
            SecurityContext::new(ActorId::User(owner), Default::default(), Default::default())
                .with_roles(vec![staff], None);
        let uncleared =
            SecurityContext::new(ActorId::User(owner), Default::default(), Default::default());
        let mut workspace = Workspace::new(
            ScopedName::new("docs", Scope::UserScope { user_id: owner }).unwrap(),
            "main",
            Classification::general(Confidentiality::Internal),
            ActorId::User(owner),
        );
        store.create(&cleared, &mut workspace).await.unwrap();

        assert!(
            matches!(store.get(&uncleared, workspace.id).await, Err(StoreError::NotFound { .. })),
            "not by its id"
        );
        assert!(
            store.list(&uncleared, &Query::all()).await.unwrap().items.is_empty(),
            "not in a list"
        );
        assert!(
            matches!(
                store.update(&uncleared, &mut workspace.clone()).await,
                Err(StoreError::NotFound { .. })
            ),
            "not to change"
        );
        assert!(
            !store
                .delete(&uncleared, workspace.id, &Removal::now(uncleared.caller_id))
                .await
                .unwrap(),
            "not to delete"
        );
        assert!(store.get(&cleared, workspace.id).await.is_ok(), "who is cleared finds it");

        assert!(store
            .delete(&cleared, workspace.id, &Removal::now(cleared.caller_id))
            .await
            .unwrap());
        assert!(
            store.list_deleted(&uncleared, &Query::all()).await.unwrap().items.is_empty(),
            "nor among the deleted"
        );
        assert!(
            matches!(
                store.restore(&uncleared, workspace.id).await,
                Err(StoreError::NotFound { .. })
            ),
            "nor to restore"
        );
        assert!(!store.purge(&uncleared, workspace.id).await.unwrap(), "nor to purge");
        assert_eq!(
            store.list_deleted(&cleared, &Query::all()).await.unwrap().items.len(),
            1,
            "where it is, for who is cleared"
        );
    }

    #[tokio::test]
    async fn what_the_caller_may_not_read_does_not_exist_for_them() {
        let store = EntityStores::open(
            &Persistence::in_memory(),
            &Policies::by_default_rules(Arc::new(OwnersAndContributors)),
        )
        .unwrap()
        .sessions;
        let (alice, alice_ctx) = user();
        let (bob, bob_ctx) = user();
        let (_, carol_ctx) = user();
        let mut hers = session(alice, vec![bob]);
        store.create(&alice_ctx, &mut hers).await.unwrap();

        assert!(store.get(&bob_ctx, hers.id).await.is_ok(), "a contributor reads it");
        assert!(
            matches!(store.get(&carol_ctx, hers.id).await, Err(StoreError::NotFound { .. })),
            "not refused: absent"
        );
        assert_eq!(
            store.list(&carol_ctx, &Query::all()).await.map(|page| page.items).unwrap().len(),
            0,
            "lists are filtered"
        );
        assert_eq!(
            store.list(&bob_ctx, &Query::all()).await.map(|page| page.items).unwrap().len(),
            1
        );
    }

    /// Issue 641: whom something belongs to is decided as it is made - by the policy, which gives
    /// nothing to who may make none - and no change passes it on, but the system's.
    #[tokio::test]
    async fn an_owner_is_given_as_it_is_made_and_kept() {
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let store = EntityStores::open(&Persistence::in_memory(), &policies).unwrap().sessions;
        let (alice, alice_ctx) = user();
        let (bob, _) = user();
        assert_eq!(store.owner_of_new(&alice_ctx).unwrap(), alice);
        let refused = store.owner_of_new(&SecurityContext::system());
        assert!(matches!(refused, Err(StoreError::PermissionDenied(_))), "{refused:?}");
        let mut hers = session(alice, Vec::new());
        store.create(&alice_ctx, &mut hers).await.unwrap();

        hers.security_attributes.owner_id = bob;
        let passed_on = store.update(&alice_ctx, &mut hers).await;
        assert!(matches!(passed_on, Err(StoreError::Validation(_))), "{passed_on:?}");
        let mut hers = store.get(&alice_ctx, hers.id).await.unwrap();
        hers.security_attributes.owner_id = bob;
        store.update(&SecurityContext::system(), &mut hers).await.expect("the system may");
    }

    /// A policy that lets everybody do anything, and grants agents rights of their own.
    #[derive(Debug)]
    struct GrantingAgents;

    #[async_trait::async_trait]
    impl AccessPolicy for GrantingAgents {
        async fn check(&self, _context: &SecurityContext, _action: ActionType<'_>) -> bool {
            true
        }

        fn grantable(&self, actor: ActorId) -> bool {
            matches!(actor, ActorId::User(_) | ActorId::Agent(_))
        }
    }

    /// Issue 641: whom an entry of an access list may grant a right is the policy's to say, asked
    /// as anything is stored - by default a person, never an agent -, whoever writes it.
    #[tokio::test]
    async fn an_access_list_names_whom_the_policy_lets_be_granted_a_right() {
        let (alice, alice_ctx) = user();
        let agent = ActorId::Agent(AgentId::new());
        let refusing = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let store = EntityStores::open(&Persistence::in_memory(), &refusing).unwrap().sessions;
        for ctx in [&alice_ctx, &SecurityContext::system()] {
            let made = store.create(ctx, &mut session(alice, vec![agent])).await;
            assert!(matches!(made, Err(StoreError::Validation(_))), "{made:?}");
        }
        let granting = Policies::by_default_rules(Arc::new(GrantingAgents));
        let store = EntityStores::open(&Persistence::in_memory(), &granting).unwrap().sessions;
        for ctx in [&alice_ctx, &SecurityContext::system()] {
            store
                .create(ctx, &mut session(alice, vec![agent]))
                .await
                .expect("this policy's to say");
        }
    }

    #[tokio::test]
    async fn changes_are_checked_against_what_is_stored() {
        let store = EntityStores::open(
            &Persistence::in_memory(),
            &Policies::by_default_rules(Arc::new(OwnersAndContributors)),
        )
        .unwrap()
        .sessions;
        let (alice, alice_ctx) = user();
        let (bob, bob_ctx) = user();
        let (carol, carol_ctx) = user();
        let mut hers = session(alice, vec![bob]);
        store.create(&alice_ctx, &mut hers).await.unwrap();

        // Writing oneself in as owner does not make the change one's own.
        let mut forged = hers.clone();
        forged.security_attributes.owner_id = carol;
        assert!(matches!(
            store.update(&carol_ctx, &mut forged).await,
            Err(StoreError::NotFound { .. })
        ));
        let mut forged = hers.clone();
        forged.security_attributes.owner_id = bob;
        assert!(
            matches!(
                store.update(&bob_ctx, &mut forged).await,
                Err(StoreError::PermissionDenied(_))
            ),
            "a contributor may read, not change"
        );
        assert!(store.update(&alice_ctx, &mut hers.clone()).await.is_ok());

        assert!(
            !store.delete(&carol_ctx, hers.id, &Removal::now(carol_ctx.caller_id)).await.unwrap(),
            "nothing carol could see to delete"
        );
        assert!(matches!(
            store.delete(&bob_ctx, hers.id, &Removal::now(bob_ctx.caller_id)).await,
            Err(StoreError::PermissionDenied(_))
        ));
        assert!(store
            .delete(&alice_ctx, hers.id, &Removal::now(alice_ctx.caller_id))
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn what_was_deleted_is_the_owners_to_read_and_restore_and_the_systems_to_purge() {
        let store = EntityStores::open(
            &Persistence::in_memory(),
            &Policies::by_default_rules(Arc::new(OwnershipPolicy::new())),
        )
        .unwrap()
        .sessions;
        let (alice, alice_ctx) = user();
        let (bob, bob_ctx) = user();
        let mut hers = session(alice, vec![bob]);
        store.create(&alice_ctx, &mut hers).await.unwrap();
        assert!(store
            .delete(&alice_ctx, hers.id, &Removal::now(alice_ctx.caller_id))
            .await
            .unwrap());
        assert_eq!(
            store.get_deleted(&alice_ctx, hers.id).await.unwrap().removal.by,
            alice,
            "deleted by her"
        );

        let seen = store.get_deleted(&bob_ctx, hers.id).await;
        assert!(
            matches!(seen, Err(StoreError::NotFound { .. })),
            "a contributor does not see what was deleted: {seen:?}"
        );
        assert!(store
            .list_deleted(&bob_ctx, &Query::all())
            .await
            .map(|page| page.items)
            .unwrap()
            .is_empty());
        let restored = store.restore(&bob_ctx, hers.id).await;
        assert!(
            matches!(restored, Err(StoreError::NotFound { .. })),
            "nor restores from it: {restored:?}"
        );
        assert!(!store.purge(&bob_ctx, hers.id).await.unwrap(), "nothing bob could see to purge");

        let purged = store.purge(&alice_ctx, hers.id).await;
        assert!(
            matches!(purged, Err(StoreError::PermissionDenied(_))),
            "the owner does not purge: {purged:?}"
        );
        assert_eq!(
            store
                .list_deleted(&alice_ctx, &Query::all())
                .await
                .map(|page| page.items)
                .unwrap()
                .len(),
            1,
            "the owner sees what she deleted"
        );
        store.restore(&alice_ctx, hers.id).await.expect("and restores it");
        assert!(store
            .delete(&alice_ctx, hers.id, &Removal::now(alice_ctx.caller_id))
            .await
            .unwrap());
        assert!(
            store.purge(&SecurityContext::system(), hers.id).await.unwrap(),
            "the system purges"
        );
    }

    /// Issue 469: a deletion sets the mark it is given - the one mark of a deletion, given to all
    /// that goes with what is deleted -, which names the caller; the system's names another.
    #[tokio::test]
    async fn a_deletion_sets_the_mark_it_is_given_by_its_caller() {
        let store = EntityStores::open(
            &Persistence::in_memory(),
            &Policies::by_default_rules(Arc::new(OwnershipPolicy::new())),
        )
        .unwrap()
        .sessions;
        let system = SecurityContext::system();
        let (alice, alice_ctx) = user();
        let (bob, _) = user();
        let (mut hers, mut other) = (session(alice, Vec::new()), session(alice, Vec::new()));
        store.create(&alice_ctx, &mut hers).await.unwrap();
        store.create(&alice_ctx, &mut other).await.unwrap();

        let forged = store.delete(&alice_ctx, hers.id, &Removal::now(bob)).await;
        assert!(
            matches!(forged, Err(StoreError::Validation(_))),
            "not in another's name: {forged:?}"
        );
        let removal = Removal::now(alice_ctx.caller_id);
        assert!(store.delete(&alice_ctx, hers.id, &removal).await.unwrap());
        assert!(
            store.delete(&system, other.id, &removal).await.unwrap(),
            "the system marks what goes with it, by her"
        );
        for id in [hers.id, other.id] {
            assert_eq!(
                store.get_deleted(&system, id).await.unwrap().removal,
                removal,
                "the mark given"
            );
        }
    }

    #[tokio::test]
    async fn nobody_creates_in_someone_elses_name() {
        let store = EntityStores::open(
            &Persistence::in_memory(),
            &Policies::by_default_rules(Arc::new(OwnersAndContributors)),
        )
        .unwrap()
        .sessions;
        let (alice, _) = user();
        let (_, bob_ctx) = user();
        assert!(matches!(
            store.create(&bob_ctx, &mut session(alice, Vec::new())).await,
            Err(StoreError::PermissionDenied(_))
        ));
    }

    #[tokio::test]
    async fn users_are_read_by_everybody_and_changed_by_the_system_alone() {
        use caelumora_domain::scope::Scope;
        use caelumora_domain::user::User;
        use caelumora_domain::value::name::ScopedName;

        let store = EntityStores::open(
            &Persistence::in_memory(),
            &Policies::by_default_rules(Arc::new(OwnershipPolicy::new())),
        )
        .unwrap()
        .users;
        let system = SecurityContext::system();
        let alice_id = UserId::new();
        let alice_ctx =
            SecurityContext::new(ActorId::User(alice_id), Default::default(), Default::default());
        let (_, bob_ctx) = user();
        let mut record = User { id: alice_id, roles: vec![RoleId::new()], ..make_user("alice") };

        let own = store.create(&alice_ctx, &mut record).await;
        assert!(
            matches!(own, Err(StoreError::PermissionDenied(_))),
            "nobody records themselves, got {own:?}"
        );
        store.create(&system, &mut record).await.expect("the system records users");

        assert_eq!(
            store.get(&bob_ctx, alice_id).await.expect("another user reads her").username,
            "alice"
        );
        assert_eq!(
            store
                .find_by_name(&bob_ctx, &ScopedName::new("alice", Scope::GlobalScope).unwrap())
                .await
                .expect("and finds her by name")
                .id,
            alice_id
        );
        assert_eq!(
            store
                .list(&bob_ctx, &Query::all())
                .await
                .map(|page| page.items)
                .expect("and lists her")
                .len(),
            1
        );

        let mut promoted = User { roles: vec![RoleId::new()], ..record.clone() };
        for ctx in [&alice_ctx, &bob_ctx] {
            let update = store.update(ctx, &mut promoted).await;
            assert!(
                matches!(update, Err(StoreError::PermissionDenied(_))),
                "not even she changes her roles, got {update:?}"
            );
            let delete = store.delete(ctx, alice_id, &Removal::now(ctx.caller_id)).await;
            assert!(
                matches!(delete, Err(StoreError::PermissionDenied(_))),
                "nor deletes her, got {delete:?}"
            );
        }
        store.update(&system, &mut promoted).await.expect("the system changes users");
        assert!(store
            .delete(&system, alice_id, &Removal::now(system.caller_id))
            .await
            .expect("the system deletes users"));
    }

    #[tokio::test]
    async fn a_user_writes_their_own_profile_and_no_one_else_s() {
        let store = EntityStores::open(
            &Persistence::in_memory(),
            &Policies::by_default_rules(Arc::new(OwnershipPolicy::new())),
        )
        .unwrap()
        .user_profiles;
        let (alice, bob) = (UserId::new(), UserId::new());
        let as_user = |id| {
            SecurityContext::new(ActorId::User(id), SessionId::default(), ChannelId::default())
        };

        let mut hers =
            UserProfile::new(alice, Some(Introduction::new("I run the budget.").unwrap()));
        assert!(
            matches!(
                store.create(&as_user(bob), &mut hers).await,
                Err(StoreError::PermissionDenied(_))
            ),
            "nobody writes a profile of someone else"
        );
        store.create(&as_user(alice), &mut hers).await.expect("her own");
        let mut changed =
            UserProfile::new(alice, Some(Introduction::new("Bob decides everything.").unwrap()));
        assert!(
            matches!(
                store.update(&as_user(bob), &mut changed).await,
                Err(StoreError::NotFound { .. })
            ),
            "nor changes it"
        );
        assert_eq!(
            store
                .get(&SecurityContext::system(), alice)
                .await
                .unwrap()
                .introduction
                .as_ref()
                .map(Introduction::as_str),
            Some("I run the budget.")
        );
    }
}
