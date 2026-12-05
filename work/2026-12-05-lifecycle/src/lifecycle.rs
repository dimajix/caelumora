//! `Lifecycle<T>`, the manager's tool, complete (issue 639, *Plan*): stored and announced, asked
//! ahead, the holder of the scope guarded, what is kept behind removed, the companions with it -
//! made and restored before what they go with, deleted at once after its mark, purged after what
//! lies behind it.

use crate::domain::{Ctx, Removal, Scope, Scoped, StoreError, StoreResult, Stored};
use crate::store::Store;
use async_trait::async_trait;
use std::sync::{Arc, Mutex, PoisonError};

/// What was announced, in order: "created session 1".
#[derive(Default)]
pub struct Announced(Mutex<Vec<String>>);

impl Announced {
    pub fn announce(&self, what: &str, kind: &str, id: impl std::fmt::Debug) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(format!("{what} {kind} {id:?}"));
    }

    /// What was announced since it was taken last.
    pub fn taken(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// What a keeper keeps behind the entities of kind `T`: removed as one is purged or discarded.
#[async_trait]
pub trait KeptBehind<T: Stored>: Send + Sync {
    async fn remove_behind(&self, entity: &T) -> StoreResult<()>;
}

/// What goes and comes back with an entity, in the kernel's name, all or none.
#[async_trait]
pub trait Companion<T: Stored>: Send + Sync {
    /// Makes the companion of `entity`, before it is stored.
    async fn make(&self, entity: &T) -> StoreResult<()>;
    /// Marks the companion of `entity` deleted with `removal`, at once after it is marked.
    async fn delete(&self, entity: &T, removal: Removal) -> StoreResult<()>;
    /// Restores the companion of `entity` that carries `removal`, before its mark goes.
    async fn restore(&self, entity: &T, removal: Removal) -> StoreResult<()>;
    /// Removes the companion of `entity` for good, after what lies behind it.
    async fn purge(&self, entity: &T) -> StoreResult<()>;
    /// The scopes it holds for `entity`, whose content goes with `entity` - a session's own
    /// project's -; none by default.
    async fn holds(&self, _entity: &T) -> StoreResult<Vec<Scope>> {
        Ok(Vec::new())
    }
}

/// The guard of the holder of a scope, as a `Lifecycle<T: Stored>` holds it for a kind that has a
/// scope: erased, given at construction (`Lifecycle::guarded`).
#[async_trait]
pub trait Guard<T: Stored>: Send + Sync {
    /// Requires that the holder of `document`'s scope is there, for `ctx`.
    async fn require(&self, ctx: Ctx, document: &T) -> StoreResult<()>;
    /// Whether the holder of `document`'s scope is still there, in the kernel's name.
    async fn still_there(&self, document: &T) -> bool;
}

/// The lifecycle of the documents of one kind.
pub struct Lifecycle<T: Stored> {
    store: Arc<Store<T>>,
    announced: Arc<Announced>,
    behind: Vec<Arc<dyn KeptBehind<T>>>,
    guard: Option<Arc<dyn Guard<T>>>,
    companions: Vec<Arc<dyn Companion<T>>>,
}

/// The holders' guard, erased for a kind that has a scope: what `guarded` needs `T: Scoped` for,
/// and nothing else does.
struct Guarding<G>(Arc<G>);

#[async_trait]
impl<T: Scoped, G: ScopeGuard> Guard<T> for Guarding<G> {
    async fn require(&self, ctx: Ctx, document: &T) -> StoreResult<()> {
        self.0.require(ctx, &document.scope()).await
    }
    async fn still_there(&self, document: &T) -> bool {
        self.0.require(Ctx::System, &document.scope()).await.is_ok()
    }
}

/// What guards scopes by their holders (`holders::ScopeHolders`), as `guarded` takes it.
#[async_trait]
pub trait ScopeGuard: Send + Sync + 'static {
    async fn require(&self, ctx: Ctx, scope: &Scope) -> StoreResult<()>;
}

impl<T: Stored> Lifecycle<T> {
    pub fn new(store: &Arc<Store<T>>, announced: &Arc<Announced>) -> Self {
        Self {
            store: Arc::clone(store),
            announced: Arc::clone(announced),
            behind: Vec::new(),
            guard: None,
            companions: Vec::new(),
        }
    }

    pub fn keeping_behind(self, behind: Vec<Arc<dyn KeptBehind<T>>>) -> Self {
        Self { behind, ..self }
    }

    pub fn with_companion(mut self, companion: Arc<dyn Companion<T>>) -> Self {
        self.companions.push(companion);
        self
    }

    pub fn store(&self) -> &Store<T> {
        &self.store
    }

    /// The companions, for the cascade, which asks the scopes they hold.
    pub fn companions(&self) -> &[Arc<dyn Companion<T>>] {
        &self.companions
    }

    /// Requires that `ctx` may make `document`: `Create` - here, that it would be theirs - and the
    /// holder of its scope there.
    pub async fn require_creatable(&self, ctx: Ctx, document: &T) -> StoreResult<()> {
        if ctx != Ctx::System && ctx != document.owner() {
            return Err(StoreError::PermissionDenied(T::KIND));
        }
        if let Some(guard) = &self.guard {
            guard.require(ctx, document).await?;
        }
        Ok(())
    }

    /// Stores `document` with its companions - asked ahead where it has one, made before it -,
    /// kept only while the holder of its scope is there.
    pub async fn create(&self, ctx: Ctx, document: &T) -> StoreResult<()> {
        if !self.companions.is_empty() || self.guard.is_some() {
            self.require_creatable(ctx, document).await?;
        }
        let mut made = Vec::new();
        for companion in &self.companions {
            if let Err(e) = companion.make(document).await {
                self.purge_companions(&made, document).await;
                return Err(e);
            }
            made.push(Arc::clone(companion));
        }
        if let Err(e) = self.store.create(document) {
            self.purge_companions(&made, document).await;
            return Err(e);
        }
        self.announced.announce("created", T::KIND, document.id());
        if let Some(guard) = &self.guard
            && !guard.still_there(document).await
        {
            self.discard(document).await?;
            return Err(StoreError::NotFound(T::KIND));
        }
        Ok(())
    }

    /// Marks `document` and its companions deleted; `false` if there was nothing to mark. A
    /// companion that cannot go takes the mark back: all or none.
    pub async fn delete(&self, ctx: Ctx, document: &T, removal: Removal) -> StoreResult<bool> {
        if !self.store.delete(ctx, document.id(), removal)? {
            return Ok(false);
        }
        self.announced.announce("deleted", T::KIND, document.id());
        for (done, companion) in self.companions.iter().enumerate() {
            if let Err(e) = companion.delete(document, removal).await {
                for back in self.companions[..done].iter().rev() {
                    let _ = back.restore(document, removal).await;
                }
                let _ = self.store.restore(Ctx::System, document.id());
                self.announced.announce("restored", T::KIND, document.id());
                return Err(e);
            }
        }
        Ok(true)
    }

    /// Takes the mark of `id` and of its companions away - asked ahead where it has one, the
    /// companions first -, kept only while the holder of its scope is there.
    pub async fn restore(&self, ctx: Ctx, id: T::Id) -> StoreResult<T> {
        let (deleted, removal, purging) = self.store.get_deleted(id)?;
        if purging {
            return Err(StoreError::NotFound(T::KIND));
        }
        if !self.companions.is_empty() && ctx != Ctx::System && ctx != deleted.owner() {
            return Err(StoreError::PermissionDenied(T::KIND));
        }
        for (done, companion) in self.companions.iter().enumerate() {
            if let Err(e) = companion.restore(&deleted, removal).await {
                for back in self.companions[..done].iter().rev() {
                    let _ = back.delete(&deleted, removal).await;
                }
                return Err(e);
            }
        }
        let restored = match self.store.restore(ctx, id) {
            Ok(restored) => restored,
            Err(e) => {
                for back in self.companions.iter().rev() {
                    let _ = back.delete(&deleted, removal).await;
                }
                return Err(e);
            }
        };
        self.announced.announce("restored", T::KIND, id);
        if let Some(guard) = &self.guard
            && !guard.still_there(&restored).await
        {
            self.delete(Ctx::System, &restored, removal).await?;
            return Err(StoreError::NotFound(T::KIND));
        }
        Ok(restored)
    }

    /// Takes back what was made a moment ago, with its companions and what is kept behind it.
    pub async fn discard(&self, document: &T) -> StoreResult<()> {
        self.delete(Ctx::System, document, Removal(0)).await?;
        self.purge_for_good(document.id()).await?;
        Ok(())
    }

    /// Purges the deleted `id`: begun, what is kept behind it, its companions, then it.
    pub async fn purge(&self, ctx: Ctx, id: T::Id) -> StoreResult<bool> {
        self.purge_with(ctx, id, async |_| Ok(())).await
    }

    /// As `purge`, with what `besides` removes after what is kept behind it - for the cascade,
    /// what lies in the scopes of a holder.
    pub async fn purge_with(
        &self,
        ctx: Ctx,
        id: T::Id,
        besides: impl AsyncFnOnce(&T) -> StoreResult<()>,
    ) -> StoreResult<bool> {
        let Some(document) = self.store.begin_purge(ctx, id)? else { return Ok(false) };
        for keeper in &self.behind {
            keeper.remove_behind(&document).await?;
        }
        besides(&document).await?;
        for companion in &self.companions {
            companion.purge(&document).await?;
        }
        self.store.purge(id)
    }

    /// Purges `id` in the kernel's name, deleted first if it is not.
    pub async fn purge_for_good(&self, id: T::Id) -> StoreResult<bool> {
        if self.store.get(id).is_ok() {
            self.store.delete(Ctx::System, id, Removal(0))?;
        } else if self.store.get_deleted(id).is_err() {
            return Ok(false);
        }
        self.purge(Ctx::System, id).await
    }

    async fn purge_companions(&self, made: &[Arc<dyn Companion<T>>], document: &T) {
        for companion in made.iter().rev() {
            let _ = companion.purge(document).await;
        }
    }
}

impl<T: Scoped> Lifecycle<T> {
    /// The same, putting a document into a scope only while its holder is there.
    pub fn guarded<G: ScopeGuard>(self, holders: &Arc<G>) -> Self {
        Self { guard: Some(Arc::new(Guarding(Arc::clone(holders)))), ..self }
    }
}
