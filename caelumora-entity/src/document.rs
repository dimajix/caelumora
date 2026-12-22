//! The document a controller is the one writer of, and the `Writing` of a change of it.
//!
//! It is held live where running sessions hold it (`LiveDocument`), and read as stored where
//! nothing does (`StoredDocument`); a `Writing` changes either alike.
//!
//! The rules of its access lists and its members are the writing's. Two are asked before a change
//! is stored, and refuse it:
//!
//! - whoever names a group must be able to read it (`require_nameable`);
//! - a member is a user who exists (`existing_users`).
//!
//! One holds as every change is stored, and refuses nothing: an entry naming a group that is gone
//! is dropped (`prune_gone_groups`).
//!
//! What they ask of the groups and the users named is asked of their kinds (`NamedGroups`,
//! `NamedUsers`), which know nothing of documents.

use crate::lifecycle::DependentPart;
use arc_swap::ArcSwap;
use async_trait::async_trait;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::event::{Announcing, EventPublisher, GlobalEvent};
use caelumora_domain::group::{GroupId, Membered};
use caelumora_domain::security::{AclEntry, Grant, Refused, SecuredMut, Subject};
use caelumora_domain::store::{
    Address, StoreError, StoreResult, StoreResultExt, Stored, Updatable,
};
use caelumora_domain::user::UserId;
use caelumora_domain::value::name::{Name, Named};
use caelumora_domain::value::text::{Described, Description};
use caelumora_security::{AccessPolicy, ActionType, CustomVerb, Enforcement, SecurityContext};
use caelumora_store::EntityStore;
use std::fmt::{self, Debug};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::{Mutex, MutexGuard};
use tracing::{debug, info, warn};

/// A document as its controller writes it, read as stored.
///
/// It holds where the document lies, the store it is written to, the groups its access lists name
/// and are pruned of once gone, the access policy a change asks ahead of the store and a verb of
/// the kind's own is asked of (`require`), where its changes are announced, and the dependent parts
/// that follow each change. A controller of a kind nobody holds live, such as a team, holds it as
/// it is. Each change begins from the document as stored, and is changed, stored and announced by a
/// `Writing`. Nothing orders two changes in this instance but their revisions: each is stored on
/// the one it read. A `LiveDocument` holds it live.
pub struct StoredDocument<T: Stored> {
    id: T::Id,
    address: Address<T>,
    store: Arc<dyn EntityStore<T>>,
    groups: Arc<dyn NamedGroups>,
    /// Asked, before the store asks, whether whoever a change is for may make it, where the change
    /// answers or asks of others (`Writing::reached_to_change`), and whether someone may do one of
    /// the kind's own actions to it (`require`).
    access_policy: Arc<dyn AccessPolicy>,
    event_publisher: Arc<dyn EventPublisher>,
    /// What follows every change of it, once stored and before it is announced
    /// (`DependentPart::follow`), such as the group of its participants as its lifecycle keeps it.
    parts: Vec<Arc<dyn DependentPart<T>>>,
}

impl<T: Stored> Debug for StoredDocument<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let id = self.id.to_string();
        f.debug_struct("StoredDocument").field("kind", &T::KIND).field("id", &id).finish()
    }
}

impl<T: Stored + SecuredMut> StoredDocument<T> {
    /// The stored `document`, written to `store`, announced through `event_publisher`, followed by
    /// `parts` at every change, once it is stored and before it is announced
    /// (`DependentPart::follow`).
    ///
    /// A change is asked of `access_policy` where the writer asks ahead of the store, and so is a
    /// verb of the kind's own (`require`). `groups` tells whether a group its access lists name is
    /// gone, or may be named.
    pub fn new(
        document: &T,
        store: Arc<dyn EntityStore<T>>,
        groups: Arc<dyn NamedGroups>,
        access_policy: Arc<dyn AccessPolicy>,
        event_publisher: Arc<dyn EventPublisher>,
        parts: Vec<Arc<dyn DependentPart<T>>>,
    ) -> Self {
        let (id, address) = (document.id(), document.address());
        Self { id, address, store, groups, access_policy, event_publisher, parts }
    }

    /// Begins a change of the document on behalf of `ctx`, from the document as stored, read in the
    /// kernel's name.
    ///
    /// A `LiveDocument` begins one from its live copy. Whether `ctx` reaches the document was asked
    /// as its controller was handed out, and is asked again where a change needs it
    /// (`Writing::reached`) and by the store.
    ///
    /// # Errors
    /// `StoreError::NotFound` if it is gone, or whatever else the store reports.
    pub async fn write<'a>(&'a self, ctx: &'a SecurityContext) -> StoreResult<Writing<'a, T>> {
        let document = self.reached(&SecurityContext::system()).await?;
        Ok(Writing::new(self, ctx, Arc::new(document), None))
    }

    /// Requires that `ctx` may do the kind's own `verb` to `document`, this document as read
    /// (`ActionType::custom`), refused as `refusal` makes it.
    ///
    /// # Errors
    /// What `refusal` makes of the refusal if they may not.
    pub async fn require<E: Send>(
        &self,
        ctx: &SecurityContext,
        verb: &'static CustomVerb,
        document: &T,
        refusal: impl FnOnce(Refused) -> E + Send,
    ) -> Result<(), E> {
        let action = ActionType::custom(T::KIND, verb, document.security_attributes());
        self.access_policy.require(ctx, action, refusal).await
    }

    /// The document as `ctx` reaches it in the store, read and cleared for as the views reach it.
    ///
    /// # Errors
    /// `StoreError::NotFound` if `ctx` does not reach it, or whatever else the store reports.
    async fn reached(&self, ctx: &SecurityContext) -> StoreResult<T> {
        self.store.get(ctx, self.id.clone()).await
    }
}

/// The document a controller is the one writer of in this instance, as it stands: a
/// `StoredDocument` held live.
///
/// Every change of it is stored first, which is where the permission is checked, then taken over
/// live and announced. The revision keeps a change from overwriting another. The lock held
/// meanwhile keeps the live copy and the announcements in the order the changes were stored. Every
/// change drops from its access lists the entries naming a group that is gone, and is followed by
/// the dependent parts it was made with. What a controller
/// does besides, such as an event of its own, it does between the steps of a `Writing`.
///
/// It knows whether its document was deleted as it last read it (`is_deleted`), which is how its
/// controller follows a deletion and a restoring, made through the kind's lifecycle in this
/// instance or announced from elsewhere.
pub struct LiveDocument<T: Stored> {
    stored: StoredDocument<T>,
    current: ArcSwap<T>,
    /// Whether the document was gone as it was last read as stored (`take_stored`).
    deleted: AtomicBool,
    write_lock: Mutex<()>,
}

impl<T: Stored + Debug> Debug for LiveDocument<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveDocument").field("current", &self.current).finish_non_exhaustive()
    }
}

impl<T: Stored + SecuredMut> LiveDocument<T> {
    /// `document`, written to `store`, announced through `event_publisher`, followed by `parts`
    /// at every change, as a `StoredDocument` is.
    ///
    /// A change is asked of `access_policy` where the writer asks ahead of the store, and so is a
    /// verb of the kind's own (`require`). `groups` tells whether a group its access lists name is
    /// gone, or may be named.
    pub fn new(
        document: T,
        store: Arc<dyn EntityStore<T>>,
        groups: Arc<dyn NamedGroups>,
        access_policy: Arc<dyn AccessPolicy>,
        event_publisher: Arc<dyn EventPublisher>,
        parts: Vec<Arc<dyn DependentPart<T>>>,
    ) -> Self {
        let events = event_publisher;
        Self {
            stored: StoredDocument::new(&document, store, groups, access_policy, events, parts),
            current: ArcSwap::from_pointee(document),
            deleted: AtomicBool::new(false),
            write_lock: Mutex::new(()),
        }
    }

    /// Where it lies: its id, or the id of the entity it lies in and its own.
    pub fn address(&self) -> &Address<T> {
        &self.stored.address
    }

    /// The document as it is: a snapshot, to be read or handed on to an operation.
    ///
    /// It is not to be kept, since it does not follow later changes.
    pub fn load(&self) -> Arc<T> {
        self.current.load_full()
    }

    /// Changes the document as `update` says, on behalf of `ctx`, and returns it as it stands then.
    ///
    /// It is applied (`Updatable::apply`), stored, taken over and announced, as a [`Writing`] does
    /// it.
    ///
    /// # Errors
    /// `StoreError::Invalid` if what `update` says does not fit, otherwise whatever the store
    /// reports, `StoreError::PermissionDenied` included; the document is then unchanged.
    pub async fn update(&self, ctx: &SecurityContext, update: &T::Update) -> StoreResult<Arc<T>>
    where
        T: Updatable,
    {
        let mut writing = self.write(ctx).await;
        let document = writing.apply(update).await?;
        writing.announce_update(update, &document);
        Ok(document)
    }

    /// The document as `ctx` reaches it in the store, read and cleared for as the views reach it.
    ///
    /// It is not the live copy, which a change made elsewhere may not have reached yet.
    ///
    /// # Errors
    /// `StoreError::NotFound` if `ctx` does not reach it, or whatever else the store reports.
    pub async fn reached(&self, ctx: &SecurityContext) -> StoreResult<T> {
        self.stored.reached(ctx).await
    }

    /// Takes `document` over as read by whoever starts what holds the document.
    ///
    /// It is taken over under the lock, after a change under way, and only if it is not older than
    /// the document as it stands (`StoreRecord::revision`), so that a copy read before a change of
    /// this instance does not set it back. One of the same revision is taken over, since a document
    /// never stored has the first.
    pub async fn take_over(&self, document: T) {
        let _lock = self.write_lock.lock().await;
        let held = self.current.load().record().revision().number();
        if document.record().revision().number() >= held {
            self.current.store(Arc::new(document));
        }
    }

    /// Takes the document over as it is stored, read in the kernel's name, under the lock, or
    /// that it is gone.
    ///
    /// It is for a change not made through it: one made elsewhere, announced or lost, and a
    /// deletion or a restoring, also one the kind's lifecycle makes in this instance; the lock
    /// keeps a change of this instance under way from being set back by it. A document that is
    /// gone is marked deleted (`is_deleted`), with the live copy as it last stood, and one read
    /// again is no longer.
    ///
    /// # Errors
    /// Whatever else the store reports; the live copy is then unchanged.
    pub async fn take_stored(&self) -> StoreResult<()> {
        let _lock = self.write_lock.lock().await;
        match self.stored.reached(&SecurityContext::system()).await.optional()? {
            Some(document) => {
                self.current.store(Arc::new(document));
                self.deleted.store(false, Ordering::Release);
            }
            None => self.deleted.store(true, Ordering::Release),
        }
        Ok(())
    }

    /// Whether the document was gone as it was last read as stored (`take_stored`): deleted, or
    /// purged.
    pub fn is_deleted(&self) -> bool {
        self.deleted.load(Ordering::Acquire)
    }

    /// Begins a change of the live copy on behalf of `ctx`, under the lock until the `Writing` is
    /// dropped.
    pub async fn write<'a>(&'a self, ctx: &'a SecurityContext) -> Writing<'a, T> {
        let lock = self.write_lock.lock().await;
        let live = Live { current: &self.current, _lock: lock };
        Writing::new(&self.stored, ctx, self.current.load_full(), Some(live))
    }

    /// Announces `event` about the document as it stands, without a change of it
    /// (`Announcing::announce`).
    pub fn announce(&self, event: GlobalEvent) {
        self.stored.event_publisher.announce(event, &**self.current.load());
    }

    /// Requires that `ctx` may do the kind's own `verb` to `document`, as a `StoredDocument`
    /// requires it (`StoredDocument::require`).
    ///
    /// # Errors
    /// What `refusal` makes of the refusal if they may not.
    pub async fn require<E: Send>(
        &self,
        ctx: &SecurityContext,
        verb: &'static CustomVerb,
        document: &T,
        refusal: impl FnOnce(Refused) -> E + Send,
    ) -> Result<(), E> {
        self.stored.require(ctx, verb, document, refusal).await
    }
}

/// Notes in the log that `document` was changed on behalf of `ctx`, once per change.
///
/// What changed is left out, since it may be what someone wrote.
pub fn log_changed<T: Stored>(ctx: &SecurityContext, document: &T) {
    info!(kind = %T::KIND, id = %document.id(), by = %ctx.caller_id, "Document changed");
}

/// A change of a document under way, on behalf of whoever it was begun for.
///
/// It is a change of a `StoredDocument`, or of a `LiveDocument` while holding its lock. The steps:
///
/// - the document to change is `current`, or `reached` as stored;
/// - it is changed and stored, and taken over live where it is held so (`change`, `apply`);
/// - then it is announced (`announce`, `announce_update`).
///
/// What every kind keeps alike is changed and announced at once: its name, its description and its
/// access lists (`rename`, `describe`, `change_access` and its uses), and the members of a kind
/// that has them (`set_members`).
pub struct Writing<'a, T: Stored> {
    stored: &'a StoredDocument<T>,
    /// On whose behalf the document is changed: whose reach and permissions are asked.
    ctx: &'a SecurityContext,
    /// The document as it stands in this change.
    current: Arc<T>,
    /// Where it is held live, a `LiveDocument`'s; none for a `StoredDocument`.
    live: Option<Live<'a, T>>,
    /// How the document was classified as the change began.
    ///
    /// The change is announced to whoever reached it so too, so that whoever does not reach it
    /// after the change learns so.
    had: Option<Classification>,
}

/// Where a `LiveDocument` holds its document, and its lock, held while a change of it goes on.
struct Live<'a, T> {
    current: &'a ArcSwap<T>,
    _lock: MutexGuard<'a, ()>,
}

impl<'a, T: Stored + SecuredMut> Writing<'a, T> {
    /// A change of `stored` on behalf of `ctx`, begun from `current`, held live by `live` where it
    /// is held so.
    fn new(
        stored: &'a StoredDocument<T>,
        ctx: &'a SecurityContext,
        current: Arc<T>,
        live: Option<Live<'a, T>>,
    ) -> Self {
        Self { stored, ctx, had: current.classification().cloned(), current, live }
    }
}

impl<T: Stored + SecuredMut> Writing<'_, T> {
    /// A copy of the document as it stands, to change.
    ///
    /// A `StoredDocument`'s is read in the kernel's name, since whether whoever it is changed for
    /// reaches it was asked as its controller was handed out; `reached` asks it again.
    pub fn current(&self) -> T {
        (*self.current).clone()
    }

    /// The document as whoever it is changed for reaches it in the store, read and cleared for as
    /// the views reach it, not the live copy.
    ///
    /// The change then begins from it (`begin_from`). It is for a change that only whoever reaches
    /// the document may begin.
    ///
    /// # Errors
    /// `StoreError::NotFound` if they do not reach it, or whatever else the store reports.
    pub async fn reached(&mut self) -> StoreResult<T> {
        let document = self.stored.reached(self.ctx).await?;
        self.begin_from(document.clone());
        Ok(document)
    }

    /// Has the change begin from `document`, as stored: taken over, live where it is held so, and
    /// announced to whoever reached it as it was classified so, too.
    fn begin_from(&mut self, document: T) {
        self.had = document.classification().cloned();
        self.hold(Arc::new(document));
    }

    /// Takes `document` over as the one this change goes on from, live where it is held so.
    fn hold(&mut self, document: Arc<T>) {
        if let Some(live) = &self.live {
            live.current.store(Arc::clone(&document));
        }
        self.current = document;
    }

    /// Changes the document as `change` says; answers what `change` answered, and the document as
    /// it stands then.
    ///
    /// The steps:
    ///
    /// - `change` is applied to a copy of the document as it stands;
    /// - its access lists lose the entries naming a group that is gone (`prune_gone_groups`);
    /// - it is stored, which notes when it was changed and is where the permission is checked;
    /// - it is taken over, live where it is held so, and its parts follow it
    ///   (`DependentPart::follow`).
    ///
    /// It is not announced yet. If it was changed elsewhere meanwhile (`StoreError::Outdated`), the
    /// document is read again as stored in the kernel's name, the change begins from it as
    /// `reached` begins it, and `change` is applied once more, to that alone.
    ///
    /// # Errors
    /// What `change` reports, or whatever the store reports, `StoreError::PermissionDenied`
    /// included; the document is then unchanged.
    pub async fn change<R>(
        &mut self,
        mut change: impl FnMut(&mut T) -> StoreResult<R>,
    ) -> StoreResult<(R, Arc<T>)> {
        let ctx = self.ctx;
        loop {
            let had = Arc::clone(&self.current);
            let mut document = self.current();
            let answer = change(&mut document)?;
            prune_gone_groups(self.stored.groups.as_ref(), document.access_lists_mut()).await;
            if self.stored.store.update(ctx, &mut document).await.written()?.is_none() {
                self.begin_from(self.stored.reached(&SecurityContext::system()).await?);
                continue;
            }
            log_changed(ctx, &document);
            let document = Arc::new(document);
            self.hold(Arc::clone(&document));
            self.follow(&had, &document).await;
            return Ok((answer, document));
        }
    }

    /// Has the parts of the document follow its change from `had` (`DependentPart::follow`).
    ///
    /// The change is stored by then, so a part that fails is logged, and corrected by a later
    /// change.
    async fn follow(&self, had: &T, document: &T) {
        for part in &self.stored.parts {
            if let Err(e) = part.follow(had, document).await {
                let id = document.id();
                warn!(kind = %T::KIND, %id, "A part does not follow the change: {e}");
            }
        }
    }

    /// The document with `update` applied (`Updatable::apply`), as `change` changes it.
    ///
    /// # Errors
    /// `StoreError::Invalid` if what `update` says does not fit, otherwise as `change`.
    pub async fn apply(&mut self, update: &T::Update) -> StoreResult<Arc<T>>
    where
        T: Updatable,
    {
        self.change(|document| Ok(document.apply(update)?)).await.map(|((), document)| document)
    }

    /// Renames the document `name`, as `change` changes it, and announces it alike for every kind
    /// (`EntityChange::Renamed`).
    ///
    /// The store asks, as it is changed, the kind's permission to change it and whether the name is
    /// taken in its scope.
    ///
    /// # Errors
    /// `StoreError::Invalid` if `name` is no name, otherwise as `change`, `NameTaken` and
    /// `PermissionDenied` among it; the document is then unchanged.
    pub async fn rename(&mut self, name: &str) -> StoreResult<()>
    where
        T: Named,
    {
        let name = Name::new(name)?;
        let ((), document) = self
            .change(|document| {
                document.rename(name.clone());
                Ok(())
            })
            .await?;
        self.announce(GlobalEvent::renamed::<T>(&self.stored.address, &name), &document);
        Ok(())
    }

    /// Describes the document, `None` or empty taking its description away, as `change` changes it,
    /// and announces it alike for every kind (`EntityChange::Described`).
    ///
    /// The store asks, as it is changed, the kind's permission to change it.
    ///
    /// # Errors
    /// `StoreError::Invalid` if `description` does not fit, or the kind cannot be without one,
    /// otherwise as `change`, `PermissionDenied` among it; the document is then unchanged.
    pub async fn describe(&mut self, description: Option<&str>) -> StoreResult<()>
    where
        T: Described,
    {
        let description = Description::optional(description)?;
        let ((), document) =
            self.change(|document| Ok(document.describe(description.clone())?)).await?;
        let described = GlobalEvent::described::<T>(&self.stored.address, description.as_ref());
        self.announce(described, &document);
        Ok(())
    }

    /// Gives the document the access list `acl`, as every change of its lists someone asks for is
    /// made (`change_access`).
    ///
    /// # Errors
    /// As `change_access`.
    pub async fn set_access(&mut self, acl: Vec<AclEntry>) -> StoreResult<()> {
        self.change_access(|document| document.security_attributes_mut().acl.clone_from(&acl)).await
    }

    /// Changes the access lists of the document as `change` says.
    ///
    /// The steps:
    ///
    /// - the document is reached as the views reach it and its owner's act is asked
    ///   (`reached_to_change`), so that whoever may not change the lists learns nothing of them
    ///   from the answer;
    /// - each group its own access list names that it did not name before is read, since whoever
    ///   names a group must read it; `change` is applied to a copy to tell them;
    /// - the lists are changed as `change` changes the document, where the store asks the owner's
    ///   act again;
    /// - the change is announced without the lists, which only its owner sees
    ///   (`EntityChange::AccessChanged`).
    ///
    /// What a kind changes of its lists besides its own, such as an artifact's versions', is the
    /// kind's `change`.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the caller does not reach it, `PermissionDenied` for anyone but
    /// its owner, `Validation` for a group the list did not name before that the caller cannot
    /// read, or for an entry that names an agent, the system or nobody; otherwise as `change`.
    pub async fn change_access(&mut self, change: impl FnMut(&mut T)) -> StoreResult<()> {
        let reached = self.reached_to_change().await?;
        self.change_access_of(&reached, change).await
    }

    /// The document as whoever it is changed for reaches it (`reached`), once asked whether they
    /// may change it (`ActionType::update`).
    ///
    /// It is for a change that asks anything of others or answers before the store asks: the
    /// caller's own act is asked first.
    ///
    /// # Errors
    /// As `reached`, or `PermissionDenied` if they may not change it.
    async fn reached_to_change(&mut self) -> StoreResult<T> {
        let reached = self.reached().await?;
        let changing = ActionType::update(T::KIND, reached.security_attributes());
        let policy = self.stored.access_policy.as_ref();
        policy.require(self.ctx, changing, StoreError::PermissionDenied).await?;
        Ok(reached)
    }

    /// Changes the access lists of `reached`, the document as reached, as `change_access` does.
    async fn change_access_of(
        &mut self,
        reached: &T,
        mut change: impl FnMut(&mut T),
    ) -> StoreResult<()> {
        let mut changed = reached.clone();
        change(&mut changed);
        let (had, named) = (&reached.security_attributes().acl, &changed.security_attributes().acl);
        require_nameable(self.stored.groups.as_ref(), self.ctx, had, named).await?;
        let ((), document) = self
            .change(|document| {
                change(document);
                Ok(())
            })
            .await?;
        self.announce(GlobalEvent::access_changed::<T>(&self.stored.address), &document);
        Ok(())
    }

    /// Gives `subject` an entry of its own in the document's access list that reaches as far as
    /// `grant`, as `change_access` changes it (`SecurityAttributes::share`).
    ///
    /// It asks first whether whoever it is changed for may change it (`reached_to_change`). Nothing
    /// is written nor announced if an entry of `subject`'s grants as much already, and whoever may
    /// not change the document does not learn so. It is of the list alone: whether `subject`
    /// reaches the document otherwise is the policy's.
    ///
    /// # Errors
    /// As `change_access`, `PermissionDenied` for anyone but its owner also where nothing changes.
    pub async fn share(&mut self, subject: Subject, grant: Grant) -> StoreResult<()> {
        let reached = self.reached_to_change().await?;
        if !reached.security_attributes().clone().share(subject, grant) {
            return Ok(());
        }
        self.change_access_of(&reached, |document| {
            document.security_attributes_mut().share(subject, grant);
        })
        .await
    }

    /// Takes the entries of `subject` away from the document's access list, as `share` changes it
    /// (`SecurityAttributes::unshare`).
    ///
    /// Nothing is written nor announced if there is none. It is of the list alone, as `share`.
    ///
    /// # Errors
    /// As `share`.
    pub async fn unshare(&mut self, subject: Subject) -> StoreResult<()> {
        let reached = self.reached_to_change().await?;
        if !reached.security_attributes().clone().unshare(subject) {
            return Ok(());
        }
        self.change_access_of(&reached, |document| {
            document.security_attributes_mut().unshare(subject);
        })
        .await
    }

    /// Makes `members` the members of the document.
    ///
    /// The steps:
    ///
    /// - the document is reached as the views reach it, and asked whether whoever it is changed for
    ///   may change it (`ActionType::update`);
    /// - then whether each member exists is asked of `users`;
    /// - it is changed as `change` changes it, and announced to whoever reads it and to whoever
    ///   left besides (`Membered::members_changed`).
    ///
    /// The users are handed to it rather than held by every document, since only the kinds that
    /// have members need them.
    ///
    /// # Errors
    /// What `unknown` makes of a user that does not exist; `StoreError::NotFound` if whoever it is
    /// changed for does not reach it, `PermissionDenied` if they may not change it, otherwise as
    /// `change`.
    pub async fn set_members<E: From<StoreError>>(
        &mut self,
        users: &dyn NamedUsers,
        members: Vec<UserId>,
        unknown: impl FnOnce(UserId) -> E,
    ) -> Result<(), E>
    where
        T: Membered,
    {
        self.reached_to_change().await?;
        let wanted = existing_users(users, &members, unknown).await?;
        let (left, document) = self
            .change(|document| {
                let had = document.member_subjects();
                document.set_members(wanted.clone());
                let now = document.member_subjects();
                Ok(had.into_iter().filter(|member| !now.contains(member)).collect::<Vec<_>>())
            })
            .await?;
        self.announce_also_to(document.members_changed(), &document, left);
        Ok(())
    }

    /// Announces `event` about `document`, as it was stored, as the change of it is announced
    /// (`Announcing::announce_changed`).
    ///
    /// It reaches whoever may read the document, and the part it concerns if any. If its kind is
    /// classified, it reaches whoever is cleared for how it was classified as the change began or
    /// how it is after it.
    pub fn announce(&self, event: GlobalEvent, document: &T) {
        self.announce_also_to(event, document, []);
    }

    /// Announces `event` about `document` as `announce` does, and to `subjects` besides, who may no
    /// longer read it.
    ///
    /// Whoever left learns so. The grants are never stored.
    pub fn announce_also_to(
        &self,
        event: GlobalEvent,
        document: &T,
        subjects: impl IntoIterator<Item = Subject>,
    ) {
        let had = self.had.as_ref();
        self.stored.event_publisher.announce_changed(event, document, had, subjects);
    }

    /// Announces `update` of `document`, as `announce` does.
    pub fn announce_update(&self, update: &T::Update, document: &T)
    where
        T: Updatable,
    {
        self.announce(GlobalEvent::updated::<T>(&self.stored.address, update), document);
    }
}

/// The groups an access list names, as their kind tells of them: whether one may be named by
/// whoever names it, and whether one is gone.
///
/// It tells a fact, not a decision: which entries stay is the rule of access lists
/// (`require_nameable`, `prune_gone_groups`). The groups' owner answers it, as `StoreMemberships`
/// answers `Memberships`.
#[async_trait]
pub trait NamedGroups: Send + Sync + Debug {
    /// Whether `ctx` reads group `id` (`GetGroup`, asked by its store), so that they may name it.
    ///
    /// # Errors
    /// Whatever the store reports but that it is not found.
    async fn readable(&self, ctx: &SecurityContext, id: GroupId) -> StoreResult<bool>;

    /// Whether group `id` is gone, neither there nor deleted, looked for in the kernel's name.
    ///
    /// # Errors
    /// Whatever the store reports but that it is not found.
    async fn is_gone(&self, id: GroupId) -> StoreResult<bool>;
}

/// The users a membership names, as their kind tells of them: whether one exists.
///
/// The users' owner answers it.
#[async_trait]
pub trait NamedUsers: Send + Sync + Debug {
    /// Whether user `id` exists, looked for in the kernel's name.
    ///
    /// # Errors
    /// Whatever the store reports but that it is not found.
    async fn exists(&self, id: UserId) -> StoreResult<bool>;
}

/// Whether `ctx` may name every group among `entries` that `before` does not name already: they
/// read the group (`NamedGroups::readable`).
///
/// What a list named before stays, so that its owner keeps a list they change, whoever named a
/// group in it.
///
/// # Errors
/// `StoreError::Validation` naming the first group `ctx` may not read, or whatever else the groups
/// report.
async fn require_nameable(
    groups: &dyn NamedGroups,
    ctx: &SecurityContext,
    before: &[AclEntry],
    entries: &[AclEntry],
) -> StoreResult<()> {
    for entry in entries {
        let Subject::Group(group) = entry.subject else { continue };
        if before.iter().any(|named| named.subject == entry.subject) {
            continue;
        }
        if !groups.readable(ctx, group).await? {
            return Err(StoreError::Validation(format!(
                "an access list names group {group}, which you cannot read"
            )));
        }
    }
    Ok(())
}

/// `members`, each once in the order given, where each is a user who exists (`NamedUsers::exists`).
///
/// Its caller has asked first whether the change of what they become members of is permitted, so
/// that whoever may not change it learns nothing of who exists.
///
/// # Errors
/// `unknown` of the first who does not exist, or whatever the users report.
async fn existing_users<E: From<StoreError>>(
    users: &dyn NamedUsers,
    members: &[UserId],
    unknown: impl FnOnce(UserId) -> E,
) -> Result<Vec<UserId>, E> {
    let mut existing = Vec::with_capacity(members.len());
    for member in members {
        if !users.exists(*member).await? {
            return Err(unknown(*member));
        }
        if !existing.contains(member) {
            existing.push(*member);
        }
    }
    Ok(existing)
}

/// Drops from `lists`, the access lists of one entity, the entries that name a group which is gone:
/// purged, neither there nor deleted, as `groups` tell.
///
/// It runs wherever such an entity is stored, so that an entry for a group long purged goes as the
/// list is next written, not as the group is purged, which would have to find every list naming it,
/// of every kind. A deleted group comes back with what it belongs to and keeps its entries. So
/// does one whose being gone cannot be told, logged: an entry is dropped only for certain.
async fn prune_gone_groups<'a>(
    groups: &dyn NamedGroups,
    lists: impl IntoIterator<Item = &'a mut Vec<AclEntry>>,
) {
    let mut lists: Vec<&mut Vec<AclEntry>> = lists.into_iter().collect();
    let mut named = Vec::new();
    for entry in lists.iter().flat_map(|list| list.iter()) {
        match entry.subject {
            Subject::Group(group) if !named.contains(&group) => named.push(group),
            _ => {}
        }
    }
    let mut gone = Vec::new();
    for group in named {
        match groups.is_gone(group).await {
            Ok(true) => gone.push(group),
            Ok(false) => {}
            Err(e) => {
                warn!(
                    %group,
                    "Cannot tell whether group is gone; the entries naming it stay: {e}"
                );
            }
        }
    }
    if gone.is_empty() {
        return;
    }
    for list in &mut lists {
        list.retain(
            |entry| !matches!(entry.subject, Subject::Group(group) if gone.contains(&group)),
        );
    }
    debug!(groups = ?gone, "Entries naming groups that are gone dropped from an access list");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lifecycle::Lifecycle;
    use crate::testing::Announced;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::{Agent, PersonalityId};
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::event::EntityChange;
    use caelumora_domain::group::GroupId;
    use caelumora_domain::project::Project;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::StoreError;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_domain::workspace::Workspace;
    use caelumora_security::{OwnershipPolicy, Policies, WRITE};
    use caelumora_store::{EntityStores, Persistence};
    use std::sync::Mutex;
    use std::time::Duration;
    use tokio::time;

    fn assistant() -> Agent {
        Agent::new(
            ScopedName::new("assistant", Scope::GlobalScope).unwrap(),
            PersonalityId::new(),
            ActorId::User(UserId::new()),
        )
    }

    /// Every change of a document, of any kind a controller writes, drops from its access list the
    /// entries naming a group that is gone, and keeps the others.
    ///
    /// The others are those naming a group that is there, one whose being gone cannot be told, and
    /// no group.
    #[tokio::test]
    async fn a_change_drops_the_entries_naming_a_group_that_is_gone() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let system = SecurityContext::system();
        let (team, untold) = (GroupId::new(), GroupId::new());
        let mut agent = assistant();
        let there = Subject::Group(team);
        let gone = Subject::Group(GroupId::new());
        let not_told = Subject::Group(untold);
        for subject in [there, gone, not_told, Subject::Everyone] {
            agent.security_attributes.acl.push(AclEntry { subject, grant: Grant::Read });
        }
        stores.agents.create(&system, &mut agent).await.unwrap();
        let groups =
            KnownGroups { there: vec![team], untold: vec![untold], ..KnownGroups::default() };
        let document = LiveDocument::new(
            agent,
            Arc::clone(&stores.agents),
            Arc::new(groups),
            Arc::clone(policies.access_policy()),
            Arc::new(()),
            Vec::new(),
        );

        let ((), changed) = document.write(&system).await.change(|_| Ok(())).await.unwrap();

        let named: Vec<Subject> =
            changed.security_attributes.acl.iter().map(|entry| entry.subject).collect();
        assert_eq!(named, [there, not_told, Subject::Everyone], "the one gone alone is dropped");
        let stored = stores.agents.get(&system, changed.id).await.unwrap();
        assert_eq!(stored.security_attributes.acl, changed.security_attributes.acl, "as stored");
    }

    /// Sharing a document widens its access list and announces that it changed, alike for every
    /// kind; a share it grants already and an unshare of whom it does not name change and announce
    /// nothing.
    #[tokio::test]
    async fn sharing_announces_a_changed_access_list_and_nothing_where_nothing_changes() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let system = SecurityContext::system();
        let mut agent = assistant();
        stores.agents.create(&system, &mut agent).await.unwrap();
        let announced = Arc::new(Announced::default());
        let document = LiveDocument::new(
            agent,
            Arc::clone(&stores.agents),
            known(&[]),
            Arc::clone(policies.access_policy()),
            Arc::<Announced>::clone(&announced),
            Vec::new(),
        );
        let reader = Subject::Actor(ActorId::User(UserId::new()));
        let nobody = Subject::Actor(ActorId::User(UserId::new()));

        document.write(&system).await.share(reader, Grant::Read).await.unwrap();
        document.write(&system).await.share(reader, Grant::Read).await.unwrap();
        document.write(&system).await.unshare(nobody).await.unwrap();

        let heard = announced.taken();
        let changes: Vec<EntityChange> =
            heard.iter().filter_map(|e| e.about::<Agent>()).map(|(_, c)| c.clone()).collect();
        assert_eq!(changes, [EntityChange::AccessChanged], "once, for the one change");
        let acl = &document.load().security_attributes.acl;
        assert_eq!(*acl, [AclEntry { subject: reader, grant: Grant::Read }]);
    }

    /// An access change stores every list the change touches and announces it as the lists' change,
    /// once.
    #[tokio::test]
    async fn an_access_change_is_stored_and_announced_once() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let system = SecurityContext::system();
        let mut agent = assistant();
        let reader =
            AclEntry { subject: Subject::Actor(ActorId::User(UserId::new())), grant: Grant::Read };
        agent.security_attributes.acl.push(reader);
        stores.agents.create(&system, &mut agent).await.unwrap();
        let announced = Arc::new(Announced::default());
        let document = LiveDocument::new(
            agent,
            Arc::clone(&stores.agents),
            known(&[]),
            Arc::clone(policies.access_policy()),
            Arc::<Announced>::clone(&announced),
            Vec::new(),
        );
        let writer =
            AclEntry { subject: Subject::Actor(ActorId::User(UserId::new())), grant: Grant::Write };

        document
            .write(&system)
            .await
            .change_access(|agent| agent.security_attributes.acl = vec![reader, writer])
            .await
            .unwrap();

        let stored = stores.agents.get(&system, document.load().id).await.unwrap();
        assert_eq!(stored.security_attributes.acl, [reader, writer]);
        let heard = announced.taken();
        let changes: Vec<EntityChange> =
            heard.iter().filter_map(|e| e.about::<Agent>()).map(|(_, c)| c.clone()).collect();
        assert_eq!(changes, [EntityChange::AccessChanged], "once, as the lists' change");
    }

    /// The parts of a lifecycle follow each change of a document it made, live or as stored, once
    /// the change is stored and before it is announced, given the document as it was and as it is.
    #[tokio::test]
    async fn a_lifecycles_parts_follow_each_change_before_it_is_announced() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let system = SecurityContext::system();
        let mut agent = assistant();
        stores.agents.create(&system, &mut agent).await.unwrap();
        let log = Arc::new(Logged::default());
        let part: Arc<dyn DependentPart<Agent>> = Arc::<Logged>::clone(&log);
        let publisher: Arc<dyn EventPublisher> = Arc::<Logged>::clone(&log);
        let agents = Lifecycle::permitting(&stores.agents, publisher).with_part(part);

        let live = agents.live(agent, known(&[]));
        live.write(&system).await.rename("helper").await.unwrap();
        let stored = agents.stored(&live.load(), known(&[]));
        stored.write(&system).await.unwrap().rename("aide").await.unwrap();

        let logged = log.0.lock().unwrap().clone();
        let told =
            ["followed assistant to helper", "announced", "followed helper to aide", "announced"];
        assert_eq!(logged, told, "followed, then told, each time");
    }

    /// Records, in order, what it followed as a part and what was announced.
    #[derive(Debug, Default)]
    struct Logged(Mutex<Vec<String>>);

    #[async_trait::async_trait]
    impl DependentPart<Agent> for Logged {
        async fn make(&self, _document: &Agent) -> StoreResult<()> {
            Ok(())
        }

        async fn delete(&self, _document: &Agent, _removal: &Removal) -> StoreResult<()> {
            Ok(())
        }

        async fn restore(&self, _document: &Agent, _removal: &Removal) -> StoreResult<()> {
            Ok(())
        }

        async fn purge(&self, _document: &Agent) -> StoreResult<()> {
            Ok(())
        }

        async fn follow(&self, had: &Agent, document: &Agent) -> StoreResult<()> {
            let followed = format!("followed {} to {}", had.name.name, document.name.name);
            self.0.lock().unwrap().push(followed);
            Ok(())
        }
    }

    impl EventPublisher for Logged {
        fn publish_classified_part(
            &self,
            _event: GlobalEvent,
            _attributes: SecurityAttributes,
            _part: Option<SecurityAttributes>,
            _classifications: &[Classification],
        ) {
            self.0.lock().unwrap().push("announced".to_string());
        }
    }

    /// Renaming a document announces its new name, alike for every kind, and keeps it in its scope;
    /// a name that is none changes and announces nothing.
    #[tokio::test]
    async fn renaming_announces_the_new_name_and_nothing_for_a_name_that_is_none() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let system = SecurityContext::system();
        let mut agent = assistant();
        stores.agents.create(&system, &mut agent).await.unwrap();
        let announced = Arc::new(Announced::default());
        let document = LiveDocument::new(
            agent,
            Arc::clone(&stores.agents),
            known(&[]),
            Arc::clone(policies.access_policy()),
            Arc::<Announced>::clone(&announced),
            Vec::new(),
        );

        document.write(&system).await.rename("helper").await.unwrap();
        assert_eq!(document.load().name, ScopedName::new("helper", Scope::GlobalScope).unwrap());
        let refused = document.write(&system).await.rename(" ").await;

        assert!(matches!(refused, Err(StoreError::Invalid(_))), "{refused:?}");
        assert_eq!(document.load().name.name.as_str(), "helper", "unchanged by what is none");
        let heard = announced.taken();
        let changes: Vec<EntityChange> =
            heard.iter().filter_map(|e| e.about::<Agent>()).map(|(_, c)| c.clone()).collect();
        assert_eq!(changes, [EntityChange::Renamed("helper".to_string())], "announced once");
    }

    /// A description is announced as it stands, empty taking it away, and nothing for one that does
    /// not fit.
    #[tokio::test]
    async fn describing_announces_the_description_and_nothing_for_one_that_does_not_fit() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let system = SecurityContext::system();
        let mut project = Project::own_of(SessionId::new(), ActorId::User(UserId::new()));
        stores.projects.create(&system, &mut project).await.unwrap();
        let announced = Arc::new(Announced::default());
        let document = LiveDocument::new(
            project,
            Arc::clone(&stores.projects),
            known(&[]),
            Arc::clone(policies.access_policy()),
            Arc::<Announced>::clone(&announced),
            Vec::new(),
        );

        document.write(&system).await.describe(Some("The figures")).await.unwrap();
        let refused = document.write(&system).await.describe(Some("two\nlines")).await;
        assert!(matches!(refused, Err(StoreError::Invalid(_))), "{refused:?}");
        let described = document.load().description.as_ref().map(ToString::to_string);
        assert_eq!(described.as_deref(), Some("The figures"), "unchanged by what does not fit");
        document.write(&system).await.describe(Some("")).await.unwrap();

        assert_eq!(document.load().description, None, "taken away");
        let heard = announced.taken();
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

    /// Taking a document over as stored waits for a change under way, so that what it read before
    /// the change cannot set it back.
    #[tokio::test]
    async fn taking_over_what_is_stored_waits_for_a_change_under_way() {
        let mut agent = assistant();
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        stores.agents.create(&SecurityContext::system(), &mut agent).await.unwrap();
        let document = LiveDocument::new(
            agent,
            stores.agents,
            known(&[]),
            Arc::clone(policies.access_policy()),
            Arc::new(()),
            Vec::new(),
        );

        let system = SecurityContext::system();
        let writing = document.write(&system).await;
        let taking = document.take_stored();
        tokio::pin!(taking);
        assert!(
            time::timeout(Duration::from_millis(50), &mut taking).await.is_err(),
            "waits while the change holds the lock"
        );
        drop(writing);
        taking.await.expect("taken over once it is done");
    }

    /// Taking a document over as stored finds it deleted, with the live copy as it last stood, and
    /// restored again.
    #[tokio::test]
    async fn taking_over_what_is_stored_finds_it_deleted_and_restored() {
        let mut agent = assistant();
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let system = SecurityContext::system();
        stores.agents.create(&system, &mut agent).await.unwrap();
        let id = agent.id;
        let document = LiveDocument::new(
            agent,
            Arc::clone(&stores.agents),
            known(&[]),
            Arc::clone(policies.access_policy()),
            Arc::new(()),
            Vec::new(),
        );
        assert!(!document.is_deleted(), "there as it is made");

        stores.agents.delete(&system, id, &Removal::now(ActorId::System)).await.unwrap();
        document.take_stored().await.expect("that it is gone is no failure");
        assert!(document.is_deleted(), "deleted");
        assert_eq!(document.load().id, id, "the live copy as it last stood");

        stores.agents.restore(&system, id).await.unwrap();
        document.take_stored().await.unwrap();
        assert!(!document.is_deleted(), "restored");
    }

    /// A document nobody holds live is changed from the document as stored, read again and changed
    /// once more where it was changed elsewhere, pruned of the groups that are gone, and announced,
    /// as one held live is.
    #[tokio::test]
    async fn a_stored_document_is_changed_as_stored_and_announced() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let system = SecurityContext::system();
        let mut agent = assistant();
        let gone = Subject::Group(GroupId::new());
        agent.security_attributes.acl.push(AclEntry { subject: gone, grant: Grant::Read });
        stores.agents.create(&system, &mut agent).await.unwrap();
        let announced = Arc::new(Announced::default());
        let document = StoredDocument::new(
            &agent,
            Arc::clone(&stores.agents),
            known(&[]),
            Arc::clone(policies.access_policy()),
            Arc::<Announced>::clone(&announced),
            Vec::new(),
        );

        let mut writing = document.write(&system).await.unwrap();
        let reader = Subject::Actor(ActorId::User(UserId::new()));
        let mut elsewhere = stores.agents.get(&system, agent.id).await.unwrap();
        elsewhere.security_attributes.share(reader, Grant::Read);
        stores.agents.update(&system, &mut elsewhere).await.unwrap();
        writing.rename("helper").await.unwrap();
        drop(writing);

        let stored = stores.agents.get(&system, agent.id).await.unwrap();
        assert_eq!(stored.name.name.as_str(), "helper", "changed once more");
        let named: Vec<Subject> =
            stored.security_attributes.acl.iter().map(|entry| entry.subject).collect();
        assert_eq!(named, [reader], "what was written meanwhile stays, the group gone does not");
        let heard = announced.taken();
        let changes: Vec<EntityChange> =
            heard.iter().filter_map(|e| e.about::<Agent>()).map(|(_, c)| c.clone()).collect();
        assert_eq!(changes, [EntityChange::Renamed("helper".to_string())]);
    }

    /// Whoever does not reach a document nobody holds live changes nothing of it, refused where a
    /// change asks whether they reach it and by the store, as for one held live.
    ///
    /// A change is begun in their name, from the document as stored, read in the kernel's.
    #[tokio::test]
    async fn who_does_not_reach_a_stored_document_changes_nothing_of_it() {
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let system = SecurityContext::system();
        let mut agent = assistant();
        stores.agents.create(&system, &mut agent).await.unwrap();
        let agents = Arc::clone(&stores.agents);
        let document = StoredDocument::new(
            &agent,
            agents,
            known(&[]),
            Arc::clone(policies.access_policy()),
            Arc::new(()),
            Vec::new(),
        );
        let stranger = SecurityContext::new(ActorId::User(UserId::new()));

        let mut writing = document.write(&stranger).await.expect("begun as stored");
        let reached = writing.reached().await.err();
        let shared = writing.set_access(Vec::new()).await.err();
        let renamed = writing.rename("helper").await.err();
        drop(writing);

        assert!(matches!(reached, Some(StoreError::NotFound { .. })), "{reached:?}");
        assert!(matches!(shared, Some(StoreError::NotFound { .. })), "{shared:?}");
        assert!(matches!(renamed, Some(StoreError::NotFound { .. })), "the store: {renamed:?}");
        let stored = stores.agents.get(&system, agent.id).await.unwrap();
        assert_eq!(
            (stored.name, stored.security_attributes),
            (agent.name, agent.security_attributes)
        );
    }

    /// A kind's own verb is asked of the document's policy on the document as read: its owner may
    /// do it, and whoever else is refused as the caller makes the refusal.
    #[tokio::test]
    async fn a_kinds_own_verb_is_asked_of_the_documents_policy() {
        let policy = Arc::new(OwnershipPolicy::new());
        let stores = EntityStores::open(&Persistence::in_memory(Policies::permitting_all()));
        let stores = stores.unwrap();
        let owner = UserId::new();
        let mut workspace = Workspace::new(
            ScopedName::new("docs", Scope::GlobalScope).unwrap(),
            "main",
            Classification::PUBLIC,
            ActorId::User(owner),
        );
        stores.workspaces.create(&SecurityContext::system(), &mut workspace).await.unwrap();
        let workspaces = Lifecycle::new(&stores.workspaces, Arc::new(()), policy);
        let document = workspaces.stored(&workspace, known(&[]));
        let (theirs, stranger) = (ActorId::User(owner), ActorId::User(UserId::new()));
        let asked = |actor| {
            let ctx = SecurityContext::new(actor);
            let workspace = &workspace;
            let document = &document;
            async move { document.require(&ctx, &WRITE, workspace, |_| "refused").await }
        };

        assert_eq!(asked(theirs).await, Ok(()), "its owner may");
        assert_eq!(asked(stranger).await, Err("refused"), "as the caller makes it");
    }

    /// A change is announced as the document was classified as the change began and as it is, also
    /// where it began again from the document as stored, written elsewhere meanwhile.
    #[tokio::test]
    async fn a_change_is_announced_as_it_was_classified_as_it_began_and_as_it_is() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let system = SecurityContext::system();
        let mut workspace = Workspace::new(
            ScopedName::new("docs", Scope::GlobalScope).unwrap(),
            "main",
            Classification::PUBLIC,
            ActorId::User(UserId::new()),
        );
        stores.workspaces.create(&system, &mut workspace).await.unwrap();
        let announced = Arc::new(Classified::default());
        let publisher: Arc<dyn EventPublisher> = Arc::<Classified>::clone(&announced);
        let workspaces = Arc::clone(&stores.workspaces);
        let document = StoredDocument::new(
            &workspace,
            workspaces,
            known(&[]),
            Arc::clone(policies.access_policy()),
            publisher,
            Vec::new(),
        );
        let internal = Classification::general(Confidentiality::Internal);
        let confidential = Classification::general(Confidentiality::Confidential);

        let mut writing = document.write(&system).await.unwrap();
        let mut elsewhere = stores.workspaces.get(&system, workspace.id).await.unwrap();
        elsewhere.classification = internal.clone();
        stores.workspaces.update(&system, &mut elsewhere).await.unwrap();
        let reclassified = writing
            .change(|workspace| {
                workspace.classification = confidential.clone();
                Ok(())
            })
            .await
            .unwrap()
            .1;
        writing.announce(GlobalEvent::described::<Workspace>(&workspace.id, None), &reclassified);

        assert_eq!(
            *announced.0.lock().unwrap(),
            [vec![internal, confidential]],
            "as it was stored when the change began anew, and as it is"
        );
    }

    /// Records the classifications each event was published for.
    #[derive(Debug, Default)]
    struct Classified(Mutex<Vec<Vec<Classification>>>);

    impl EventPublisher for Classified {
        fn publish_classified_part(
            &self,
            _event: GlobalEvent,
            _attributes: SecurityAttributes,
            _part: Option<SecurityAttributes>,
            classifications: &[Classification],
        ) {
            self.0.lock().unwrap().push(classifications.to_vec());
        }
    }

    /// The groups as a test knows them (`NamedGroups`):
    ///
    /// - those it names there, readable by everyone;
    /// - those it names hidden, there but readable by nobody;
    /// - those whose being gone cannot be told;
    /// - every other gone, as the groups' store tells of one never made.
    #[derive(Debug, Default)]
    struct KnownGroups {
        there: Vec<GroupId>,
        hidden: Vec<GroupId>,
        untold: Vec<GroupId>,
    }

    #[async_trait]
    impl NamedGroups for KnownGroups {
        async fn readable(&self, _ctx: &SecurityContext, id: GroupId) -> StoreResult<bool> {
            Ok(self.there.contains(&id))
        }

        async fn is_gone(&self, id: GroupId) -> StoreResult<bool> {
            if self.untold.contains(&id) {
                return Err(StoreError::Backend("not read".to_string()));
            }
            Ok(!self.there.contains(&id) && !self.hidden.contains(&id))
        }
    }

    /// The groups `there`, every other gone.
    fn known(there: &[GroupId]) -> Arc<KnownGroups> {
        Arc::new(KnownGroups { there: there.to_vec(), ..KnownGroups::default() })
    }

    /// The users as a test knows them (`NamedUsers`): those it names exist, no other.
    #[derive(Debug)]
    struct KnownUsers(Vec<UserId>);

    #[async_trait]
    impl NamedUsers for KnownUsers {
        async fn exists(&self, id: UserId) -> StoreResult<bool> {
            Ok(self.0.contains(&id))
        }
    }

    /// A group is named newly only by whoever reads it, and what a list named before stays named,
    /// whoever reads it; a member is a user who exists, each once in the order given, as the lists
    /// and the members of a document are changed.
    #[tokio::test]
    async fn a_group_is_named_by_who_reads_it_and_a_member_is_a_user_who_exists() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let system = SecurityContext::system();
        let (readable, unreadable, unseen) = (GroupId::new(), GroupId::new(), GroupId::new());
        let entry = |group| AclEntry { subject: Subject::Group(group), grant: Grant::Read };
        let owner = UserId::new();
        let name = ScopedName::new("report", Scope::UserScope { user_id: owner }).unwrap();
        let mut project = Project::new(name, ActorId::User(owner));
        project.security_attributes.acl.push(entry(unreadable));
        stores.projects.create(&system, &mut project).await.unwrap();
        let hidden = vec![unreadable, unseen];
        let groups = KnownGroups { there: vec![readable], hidden, ..KnownGroups::default() };
        let document = LiveDocument::new(
            project,
            Arc::clone(&stores.projects),
            Arc::new(groups),
            Arc::clone(policies.access_policy()),
            Arc::new(()),
            Vec::new(),
        );
        let ctx = SecurityContext::new(ActorId::User(UserId::new()));

        let named = vec![entry(readable), entry(unseen)];
        let refused = document.write(&ctx).await.set_access(named).await;
        assert!(matches!(refused, Err(StoreError::Validation(_))), "{refused:?}");
        let named = vec![entry(readable), entry(unreadable)];
        document.write(&ctx).await.set_access(named.clone()).await.expect("named before");
        assert_eq!(document.load().security_attributes.acl, named);

        let (alice, bob, nobody) = (UserId::new(), UserId::new(), UserId::new());
        let users = KnownUsers(vec![alice, bob]);
        let unknown = |id: UserId| StoreError::Validation(id.to_string());
        let mut writing = document.write(&ctx).await;
        writing.set_members(&users, vec![bob, alice, bob], unknown).await.unwrap();
        drop(writing);
        assert_eq!(document.load().members, [bob, alice], "each once, in the order given");
        let mut writing = document.write(&ctx).await;
        let refused = writing.set_members(&users, vec![alice, nobody], unknown).await;
        assert!(matches!(refused, Err(StoreError::Validation(id)) if id == nobody.to_string()));
    }
}
