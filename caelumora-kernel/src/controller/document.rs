//! `LiveDocument`: the document a controller is the one writer of, as it stands (issue 358), and
//! the `Writing` of a change of it.

use crate::group::{prune_gone_groups, require_nameable};
use arc_swap::ArcSwap;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::event::{Announcing, EventPublisher, GlobalEvent};
use caelumora_domain::group::Group;
use caelumora_domain::security::{AclEntry, Grant, SecuredMut, SecurityAttributes, Subject};
use caelumora_domain::store::{Address, StoreResult, StoreResultExt, Stored, Updatable};
use caelumora_domain::value::name::{Name, Named};
use caelumora_domain::value::text::{Described, Description};
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use std::fmt::{self, Debug};
use std::slice;
use std::sync::Arc;
use tokio::sync::{Mutex, MutexGuard};
use tracing::info;

/// The document a controller is the one writer of in this instance, as it stands (issue 358):
/// every change of it is stored first - which is where the permission is checked (issue 11) -,
/// then taken over live and announced. The revision keeps a change from overwriting another (issue
/// 492); the lock held meanwhile keeps the live copy and the announcements in the order the changes
/// were stored. Every change drops from its access lists the entries naming a group that is gone
/// (issue 347). What a controller does besides - a group that follows the participants, an event
/// of its own - it does between the steps of a `Writing`.
pub(super) struct LiveDocument<T: Stored> {
    address: Address<T>,
    current: ArcSwap<T>,
    store: Arc<dyn EntityStore<T>>,
    groups: Arc<dyn EntityStore<Group>>,
    event_publisher: Arc<dyn EventPublisher>,
    write_lock: Mutex<()>,
}

impl<T: Stored + Debug> Debug for LiveDocument<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveDocument").field("current", &self.current).finish_non_exhaustive()
    }
}

impl<T: Stored + SecuredMut> LiveDocument<T> {
    /// `document`, which lies at `address`, written to `store` and announced through
    /// `event_publisher`; whether a group its access lists name is gone is looked up in `groups`.
    pub(super) fn new(
        address: Address<T>,
        document: T,
        store: Arc<dyn EntityStore<T>>,
        groups: Arc<dyn EntityStore<Group>>,
        event_publisher: Arc<dyn EventPublisher>,
    ) -> Self {
        Self {
            address,
            current: ArcSwap::from_pointee(document),
            store,
            groups,
            event_publisher,
            write_lock: Mutex::new(()),
        }
    }

    /// Where it lies: its id, or the id of the entity it lies in and its
    /// own.
    pub(super) fn address(&self) -> &Address<T> {
        &self.address
    }

    /// The document as it is now: a snapshot, to be read or handed on to an operation - not to be
    /// kept, since it does not follow later changes.
    pub(super) fn load(&self) -> Arc<T> {
        self.current.load_full()
    }

    /// Changes the document as `update` says, on behalf of `ctx`: applied
    /// (`Updatable::apply`), stored, taken over and announced, as a
    /// [`Writing`] does it. Returns it as it now stands.
    ///
    /// # Errors
    /// `StoreError::Invalid` if what `update` says does not fit, otherwise
    /// whatever the store reports, `StoreError::PermissionDenied` included;
    /// the document is then unchanged.
    pub(super) async fn update(
        &self,
        ctx: &SecurityContext,
        update: &T::Update,
    ) -> StoreResult<Arc<T>>
    where
        T: Updatable,
    {
        let mut writing = self.write().await;
        let document = writing.apply(ctx, update).await?;
        writing.announce_update(update, &document);
        Ok(document)
    }

    /// The document as `ctx` reaches it in the store now - read and cleared
    /// for, as the views reach it -, not the live copy, which a change made
    /// elsewhere may not have reached yet.
    ///
    /// # Errors
    /// `StoreError::NotFound` if `ctx` does not reach it, or whatever else
    /// the store reports.
    pub(super) async fn reached(&self, ctx: &SecurityContext) -> StoreResult<T> {
        let id = self.current.load().id();
        self.store.get(ctx, id).await
    }

    /// Takes the document over as it is stored now, read in the kernel's name, while its caller
    /// holds the lock - `take_stored`, or a `Writing` whose change was outdated.
    ///
    /// # Errors
    /// Whatever the store reports; the live copy is then unchanged.
    async fn reload(&self) -> StoreResult<()> {
        let document = self.reached(&SecurityContext::system()).await?;
        self.current.store(Arc::new(document));
        Ok(())
    }

    /// Takes `document` over, as whoever starts what holds the document read it (issue 658) -
    /// under the lock, after a change under way, and only if it is not older than the document as
    /// it stands (`StoreRecord::revision`), so that a copy read before a change of this instance
    /// does not set it back. One of the same revision is taken over: a document never stored has
    /// the first.
    pub(super) async fn take_over(&self, document: T) {
        let _lock = self.write_lock.lock().await;
        let held = self.current.load().record().revision().number();
        if document.record().revision().number() >= held {
            self.current.store(Arc::new(document));
        }
    }

    /// Takes the document over as it is stored now, as `reload` does, under
    /// the lock: for a change made elsewhere, announced or lost (issue 502),
    /// which a change of this instance under way must not be set back by.
    ///
    /// # Errors
    /// Whatever the store reports; the live copy is then unchanged.
    pub(super) async fn take_stored(&self) -> StoreResult<()> {
        let _lock = self.write_lock.lock().await;
        self.reload().await
    }

    /// Begins a change, under the lock until the `Writing` is dropped.
    pub(super) async fn write(&self) -> Writing<'_, T> {
        let lock = self.write_lock.lock().await;
        Writing { document: self, had: self.classification(), _lock: lock }
    }

    /// How the document is classified as it stands; `None` for a kind that
    /// is not.
    fn classification(&self) -> Option<Classification> {
        self.current.load().classification().cloned()
    }

    /// Announces `event` about the document as it stands, without a change
    /// of it (`Announcing::announce`).
    pub(super) fn announce(&self, event: GlobalEvent) {
        self.event_publisher.announce(event, &**self.current.load());
    }
}

/// Notes in the log that `document` was changed on behalf of `ctx`, as every
/// controller does once per change - without what changed, which may be
/// what someone wrote.
pub(super) fn log_changed<T: Stored>(ctx: &SecurityContext, document: &T) {
    info!(kind = %T::KIND, id = %document.id(), by = %ctx.caller_id, "Document changed");
}

/// A change of a `LiveDocument` under way, holding its lock: the document to change (`current`, or
/// `reached` as stored), changed, stored and taken over (`change`, `apply`), then announced
/// (`announce`, `announce_update`) - or both at once for what every kind keeps alike, its name, its
/// description and its access list (`rename`, `describe`, `set_access`, `share`, `unshare`, issue
/// 638).
pub(super) struct Writing<'a, T: Stored> {
    document: &'a LiveDocument<T>,
    /// How the document was classified as the change began: announced to
    /// who reached it so, too, so that who no longer does learns so (issue
    /// 312).
    had: Option<Classification>,
    _lock: MutexGuard<'a, ()>,
}

impl<T: Stored + SecuredMut> Writing<'_, T> {
    /// A copy of the document as it stands, to change.
    pub(super) fn current(&self) -> T {
        (**self.document.current.load()).clone()
    }

    /// The document as `ctx` reaches it in the store now
    /// (`LiveDocument::reached`), taken over live, so that the change begins
    /// from it: for a change that only who reaches it may begin. Announced
    /// to who reached it as stored.
    ///
    /// # Errors
    /// As `LiveDocument::reached`.
    pub(super) async fn reached(&mut self, ctx: &SecurityContext) -> StoreResult<T> {
        let document = self.document.reached(ctx).await?;
        self.document.current.store(Arc::new(document.clone()));
        self.had = document.classification().cloned();
        Ok(document)
    }

    /// Changes the document as `change` says, on behalf of `ctx`: applied to a copy of the document
    /// as it stands, its access lists without the entries naming a group that is gone
    /// (`prune_gone_groups`, issue 347), stored, which notes when it was changed - which is
    /// where the permission is checked - and taken over live; not yet announced. Changed elsewhere
    /// meanwhile (`StoreError::Outdated`, issue 492), the document is read again as stored - which
    /// the change then begins from, as `reached` begins it - and `change` applied once more, to
    /// that alone. Answers what `change` answered, and the document as it now stands.
    ///
    /// # Errors
    /// What `change` reports, or whatever the store reports,
    /// `StoreError::PermissionDenied` included; the document is then
    /// unchanged.
    pub(super) async fn change<R>(
        &mut self,
        ctx: &SecurityContext,
        mut change: impl FnMut(&mut T) -> StoreResult<R>,
    ) -> StoreResult<(R, Arc<T>)> {
        loop {
            let mut document = self.current();
            let answer = change(&mut document)?;
            prune_gone_groups(self.document.groups.as_ref(), document.access_lists_mut()).await;
            if self.document.store.update(ctx, &mut document).await.written()?.is_none() {
                self.document.reload().await?;
                self.had = self.document.classification();
                continue;
            }
            log_changed(ctx, &document);
            let document = Arc::new(document);
            self.document.current.store(Arc::clone(&document));
            return Ok((answer, document));
        }
    }

    /// The document with `update` applied (`Updatable::apply`), as `change`
    /// changes it.
    ///
    /// # Errors
    /// `StoreError::Invalid` if what `update` says does not fit, otherwise
    /// as `change`.
    pub(super) async fn apply(
        &mut self,
        ctx: &SecurityContext,
        update: &T::Update,
    ) -> StoreResult<Arc<T>>
    where
        T: Updatable,
    {
        self.change(ctx, |document| Ok(document.apply(update)?))
            .await
            .map(|((), document)| document)
    }

    /// Renames the document `name` on behalf of `ctx` (issue 638), as `change` changes it - which
    /// is where the store asks the kind's permission to change it and whether the name is taken in
    /// its scope (issue 250) -, and announces it, alike for every kind (`EntityChange::Renamed`).
    ///
    /// # Errors
    /// `StoreError::Invalid` if `name` is no name, otherwise as `change` - `NameTaken`,
    /// `PermissionDenied` among it; the document is then unchanged.
    pub(super) async fn rename(&mut self, ctx: &SecurityContext, name: &str) -> StoreResult<()>
    where
        T: Named,
    {
        let name = Name::new(name)?;
        let ((), document) = self
            .change(ctx, |document| {
                document.rename(name.clone());
                Ok(())
            })
            .await?;
        self.announce(GlobalEvent::renamed::<T>(&self.document.address, &name), &document);
        Ok(())
    }

    /// Describes the document anew on behalf of `ctx` (issue 638), `None` or empty taking its
    /// description away, as `change` changes it - which is where the store asks the kind's
    /// permission to change it -, and announces it, alike for every kind
    /// (`EntityChange::Described`).
    ///
    /// # Errors
    /// `StoreError::Invalid` if `description` does not fit, or the kind cannot be without one,
    /// otherwise as `change`, `PermissionDenied` among it; the document is then unchanged.
    pub(super) async fn describe(
        &mut self,
        ctx: &SecurityContext,
        description: Option<&str>,
    ) -> StoreResult<()>
    where
        T: Described,
    {
        let description = Description::optional(description)?;
        let ((), document) =
            self.change(ctx, |document| Ok(document.describe(description.clone())?)).await?;
        let described = GlobalEvent::described::<T>(&self.document.address, description.as_ref());
        self.announce(described, &document);
        Ok(())
    }

    /// Gives the document the access list `acl` on behalf of `ctx` (issues 23, 638): reached as the
    /// views reach it, each group the list newly names read - who names one must read it (issue
    /// 286) -, then changed as `change` changes it, which is where its owner's act is asked, and
    /// announced without the list, which only its owner sees (`EntityChange::AccessChanged`):
    /// whether the caller reads a group tells them nothing of others (issue 312).
    ///
    /// # Errors
    /// `StoreError::NotFound` if the caller does not reach it, `Validation` for an entry that names
    /// an agent, the system or nobody, or a group the caller cannot read; otherwise as `change` -
    /// `PermissionDenied` for anyone but its owner.
    pub(super) async fn set_access(
        &mut self,
        ctx: &SecurityContext,
        acl: Vec<AclEntry>,
    ) -> StoreResult<()> {
        let reached = self.reached(ctx).await?;
        let had = &reached.security_attributes().acl;
        require_nameable(self.document.groups.as_ref(), ctx, had, &acl).await?;
        self.change_access(ctx, |attributes| attributes.acl = acl.clone()).await
    }

    /// Gives `subject` an entry of its own in the document's access list that reaches as far as
    /// `grant`, on behalf of `ctx`, as `set_access` changes the list (`SecurityAttributes::share`):
    /// nothing written nor announced if an entry of `subject`'s grants as much already. Of the list
    /// alone: whether `subject` reaches the document otherwise is the policy's.
    ///
    /// # Errors
    /// As `set_access`.
    pub(super) async fn share(
        &mut self,
        ctx: &SecurityContext,
        subject: Subject,
        grant: Grant,
    ) -> StoreResult<()> {
        let reached = self.reached(ctx).await?;
        if !reached.security_attributes().clone().share(subject, grant) {
            return Ok(());
        }
        let had = &reached.security_attributes().acl;
        let entry = AclEntry { subject, grant };
        require_nameable(self.document.groups.as_ref(), ctx, had, slice::from_ref(&entry)).await?;
        self.change_access(ctx, |attributes| {
            attributes.share(subject, grant);
        })
        .await
    }

    /// Takes the entries of `subject` away from the document's access list, on behalf of `ctx`, as
    /// `set_access` changes it (`SecurityAttributes::unshare`): nothing written nor announced if
    /// there is none. Of the list alone, as `share`.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the caller does not reach it; otherwise as `change` -
    /// `PermissionDenied` for anyone but its owner.
    pub(super) async fn unshare(
        &mut self,
        ctx: &SecurityContext,
        subject: Subject,
    ) -> StoreResult<()> {
        let reached = self.reached(ctx).await?;
        if !reached.security_attributes().clone().unshare(subject) {
            return Ok(());
        }
        self.change_access(ctx, |attributes| {
            attributes.unshare(subject);
        })
        .await
    }

    /// Changes the document's security attributes as `change` says, as `change` changes the
    /// document, and announces that its access list changed.
    async fn change_access(
        &mut self,
        ctx: &SecurityContext,
        mut change: impl FnMut(&mut SecurityAttributes),
    ) -> StoreResult<()> {
        let ((), document) = self
            .change(ctx, |document| {
                change(document.security_attributes_mut());
                Ok(())
            })
            .await?;
        self.announce(GlobalEvent::access_changed::<T>(&self.document.address), &document);
        Ok(())
    }

    /// Announces `event` about `document`, as it was stored: to whoever may
    /// read it and, if its kind is classified, is cleared for how it was
    /// classified as the change began or how it is now.
    pub(super) fn announce(&self, event: GlobalEvent, document: &T) {
        self.announce_also_to(event, document, []);
    }

    /// Announces `event` about `document` as `announce` does, and to
    /// `subjects` besides, who may no longer read it: one who left learns so
    /// (issue 23). The grants are never stored.
    pub(super) fn announce_also_to(
        &self,
        event: GlobalEvent,
        document: &T,
        subjects: impl IntoIterator<Item = Subject>,
    ) {
        self.document.event_publisher.publish_classified(
            event,
            document.security_attributes().clone().granting_read(subjects),
            &self.classifications(document),
        );
    }

    /// Announces `update` of `document`, as `announce` does.
    pub(super) fn announce_update(&self, update: &T::Update, document: &T)
    where
        T: Updatable,
    {
        self.announce(GlobalEvent::updated::<T>(&self.document.address, update), document);
    }

    /// How `document` was classified as the change began and how it is
    /// now, once if they are the same; none for a kind that is not
    /// classified.
    fn classifications(&self, document: &T) -> Vec<Classification> {
        match (&self.had, document.classification()) {
            (Some(had), Some(now)) if had != now => vec![had.clone(), now.clone()],
            (_, now) => now.cloned().into_iter().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::EventBus;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::{Agent, PersonalityId};
    use caelumora_domain::event::EntityChange;
    use caelumora_domain::group::GroupId;
    use caelumora_domain::project::Project;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::StoreError;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_security::Policies;
    use caelumora_store::{EntityStores, Persistence};
    use std::time::Duration;
    use tokio::time;

    fn assistant() -> Agent {
        Agent::new(
            ScopedName::new("assistant", Scope::GlobalScope).unwrap(),
            PersonalityId::new(),
            ActorId::User(UserId::new()),
        )
    }

    /// Issue 499: every change of a document - of any kind a controller writes - drops from its
    /// access list the entries naming a group that is gone (issue 347), and keeps the others.
    #[tokio::test]
    async fn a_change_drops_the_entries_naming_a_group_that_is_gone() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let system = SecurityContext::system();
        let owner = UserId::new();
        let mut team = Group::team(
            ScopedName::new("team", Scope::UserScope { user_id: owner }).unwrap(),
            ActorId::User(owner),
        );
        stores.groups.create(&system, &mut team).await.unwrap();
        let mut agent = assistant();
        let there = Subject::Group(team.id);
        let gone = Subject::Group(GroupId::new());
        for subject in [there, gone] {
            agent.security_attributes.acl.push(AclEntry { subject, grant: Grant::Read });
        }
        stores.agents.create(&system, &mut agent).await.unwrap();
        let document = LiveDocument::new(
            agent.id,
            agent,
            Arc::clone(&stores.agents),
            stores.groups,
            Arc::new(()),
        );

        let ((), changed) = document.write().await.change(&system, |_| Ok(())).await.unwrap();

        let named: Vec<Subject> =
            changed.security_attributes.acl.iter().map(|entry| entry.subject).collect();
        assert_eq!(named, [there], "only the entry naming a group never there is dropped");
        let stored = stores.agents.get(&system, changed.id).await.unwrap();
        assert_eq!(stored.security_attributes.acl, changed.security_attributes.acl, "as stored");
    }

    /// Issue 638: sharing a document widens its access list and announces that it changed, alike
    /// for every kind; a share it grants already and an unshare of whom it does not name change
    /// and announce nothing.
    #[tokio::test]
    async fn sharing_announces_a_changed_access_list_and_nothing_where_nothing_changes() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let system = SecurityContext::system();
        let mut agent = assistant();
        stores.agents.create(&system, &mut agent).await.unwrap();
        let bus = Arc::new(EventBus::new(&policies));
        let mut events = bus.subscribe_all();
        let document =
            LiveDocument::new(agent.id, agent, Arc::clone(&stores.agents), stores.groups, bus);
        let reader = Subject::Actor(ActorId::User(UserId::new()));
        let nobody = Subject::Actor(ActorId::User(UserId::new()));

        document.write().await.share(&system, reader, Grant::Read).await.unwrap();
        document.write().await.share(&system, reader, Grant::Read).await.unwrap();
        document.write().await.unshare(&system, nobody).await.unwrap();

        let heard = events.drain().await;
        let changes: Vec<EntityChange> =
            heard.iter().filter_map(|e| e.about::<Agent>()).map(|(_, c)| c.clone()).collect();
        assert_eq!(changes, [EntityChange::AccessChanged], "once, for the one change");
        let acl = &document.load().security_attributes.acl;
        assert_eq!(*acl, [AclEntry { subject: reader, grant: Grant::Read }]);
    }

    /// Issue 638: renaming a document announces its new name, alike for every kind, and keeps it
    /// in its scope; a name that is none changes and announces nothing.
    #[tokio::test]
    async fn renaming_announces_the_new_name_and_nothing_for_a_name_that_is_none() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let system = SecurityContext::system();
        let mut agent = assistant();
        stores.agents.create(&system, &mut agent).await.unwrap();
        let bus = Arc::new(EventBus::new(&policies));
        let mut events = bus.subscribe_all();
        let document =
            LiveDocument::new(agent.id, agent, Arc::clone(&stores.agents), stores.groups, bus);

        document.write().await.rename(&system, "helper").await.unwrap();
        assert_eq!(document.load().name, ScopedName::new("helper", Scope::GlobalScope).unwrap());
        let refused = document.write().await.rename(&system, " ").await;

        assert!(matches!(refused, Err(StoreError::Invalid(_))), "{refused:?}");
        assert_eq!(document.load().name.name.as_str(), "helper", "unchanged by what is none");
        let heard = events.drain().await;
        let changes: Vec<EntityChange> =
            heard.iter().filter_map(|e| e.about::<Agent>()).map(|(_, c)| c.clone()).collect();
        assert_eq!(changes, [EntityChange::Renamed("helper".to_string())], "announced once");
    }

    /// Issue 638: a description is announced as it now stands, empty taking it away, and nothing
    /// for one that does not fit.
    #[tokio::test]
    async fn describing_announces_the_description_and_nothing_for_one_that_does_not_fit() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let system = SecurityContext::system();
        let mut project = Project::own_of(SessionId::new(), ActorId::User(UserId::new()));
        stores.projects.create(&system, &mut project).await.unwrap();
        let bus = Arc::new(EventBus::new(&policies));
        let mut events = bus.subscribe_all();
        let document = LiveDocument::new(
            project.id,
            project,
            Arc::clone(&stores.projects),
            stores.groups,
            bus,
        );

        document.write().await.describe(&system, Some("The figures")).await.unwrap();
        let refused = document.write().await.describe(&system, Some("two\nlines")).await;
        assert!(matches!(refused, Err(StoreError::Invalid(_))), "{refused:?}");
        let described = document.load().description.as_ref().map(ToString::to_string);
        assert_eq!(described.as_deref(), Some("The figures"), "unchanged by what does not fit");
        document.write().await.describe(&system, Some("")).await.unwrap();

        assert_eq!(document.load().description, None, "taken away");
        let heard = events.drain().await;
        let changes: Vec<EntityChange> =
            heard.iter().filter_map(|e| e.about::<Project>()).map(|(_, c)| c.clone()).collect();
        assert_eq!(
            changes,
            [
                EntityChange::Described(Some("The figures".to_string())),
                EntityChange::Described(None)
            ]
        );
    }

    /// Issue 502: taking a document over as stored waits for a change under
    /// way, so that what it read before the change cannot set it back.
    #[tokio::test]
    async fn taking_over_what_is_stored_waits_for_a_change_under_way() {
        let mut agent = assistant();
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        stores.agents.create(&SecurityContext::system(), &mut agent).await.unwrap();
        let document =
            LiveDocument::new(agent.id, agent, stores.agents, stores.groups, Arc::new(()));

        let writing = document.write().await;
        let taking = document.take_stored();
        tokio::pin!(taking);
        assert!(
            time::timeout(Duration::from_millis(50), &mut taking).await.is_err(),
            "waits while the change holds the lock"
        );
        drop(writing);
        taking.await.expect("taken over once it is done");
    }
}
