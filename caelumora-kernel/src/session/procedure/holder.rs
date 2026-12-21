//! The cascade of a holder, a session, a channel or a project, written once.
//!
//! What goes with a holder goes and comes back with it, in one order for every holder:
//!
//! - its dependent parts go with its mark, by its `Lifecycle` (`DependentPart`);
//! - what it holds is deleted and restored as far as the caller may: what lies in the scopes it
//!   holds, its own and those its parts hold, such as a session's own project's
//!   (`ScopedEntities`), and what lies within it apart from its scopes, such as a project's
//!   sessions (`Within`);
//! - its dependents are purged by its `Lifecycle` as it is purged (`Dependent`).
//!
//! What is left that the caller may not delete keeps the holder (`ScopeNotEmpty`). A purge removes
//! all of it, in the kernel's name.
//!
//! The procedures of a holder lock, read and ask what concerns them, and do what belongs to what
//! runs, such as stopping a running session or taking a channel off its session's list. The
//! cascade is the change of the holder and what lies in it, which they carry out by it, each step
//! recorded to be undone (`CompensationLog`).

use crate::kernel::Kernel;
use async_trait::async_trait;
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::{Holder, Scope};
use caelumora_domain::store::{EntityKind, StoreError, StoreResult};
use caelumora_entity::compensation::CompensationLog;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::scoped::ScopeNotEmpty;
use caelumora_security::SecurityContext;
use caelumora_store::Deleted;
use std::sync::Arc;
use tracing::warn;

/// A holder the cascade goes through: its lifecycle, as the kernel's managers hold it, and what
/// lies within it apart from its scopes.
pub(crate) trait Cascaded: Holder {
    /// What the procedures of the holder fail with.
    type Error: From<StoreError> + From<ScopeNotEmpty> + Send;

    /// Its lifecycle, as the kernel's managers hold it.
    fn lifecycle(kernel: &Kernel) -> &Arc<Lifecycle<Self>>;

    /// What lies within it apart from its scopes, and goes with it as a whole; nothing by default.
    fn within() -> Vec<&'static dyn Within<Self>> {
        Vec::new()
    }
}

/// What lies within a holder apart from its scopes - a project's sessions -, each going with it by
/// its own cascade.
#[async_trait]
pub(crate) trait Within<H: Cascaded>: Send + Sync {
    /// The kind of what lies within the holder, as what is left of it is counted.
    fn kind(&self) -> EntityKind;

    /// Deletes what lies within `holder` on behalf of `ctx`, marked with `removal`, each whole or
    /// not at all, as far as `ctx` may; answers how many are left.
    ///
    /// # Errors
    /// Whatever else deleting one fails with; what was deleted before stays deleted.
    async fn delete_within(
        &self,
        kernel: &Kernel,
        ctx: &SecurityContext,
        holder: &H,
        removal: &Removal,
    ) -> Result<usize, H::Error>;

    /// Restores what lies within `holder` and carries `removal`, as far as `ctx` may; what cannot
    /// come back is logged and stays deleted.
    async fn restore_within(
        &self,
        kernel: &Kernel,
        ctx: &SecurityContext,
        holder: &H,
        removal: &Removal,
    );

    /// Purges what lies within `holder` and is deleted, in the kernel's name.
    ///
    /// # Errors
    /// Whatever purging one fails with.
    async fn purge_within(&self, kernel: &Kernel, holder: &H) -> Result<(), H::Error>;
}

/// The scopes `holder` holds, whose content goes with it: its own, and those its parts hold.
///
/// # Errors
/// Whatever the store reports.
async fn scopes<H: Cascaded>(kernel: &Kernel, holder: &H) -> StoreResult<Vec<Scope>> {
    let mut scopes = vec![holder.holds()];
    scopes.extend(H::lifecycle(kernel).parts_hold(holder).await?);
    Ok(scopes)
}

/// Deletes `holder` on behalf of `ctx` with what lies in it, marked with `removal`.
///
/// In this order:
///
/// 1. it is marked with its parts (`Lifecycle::delete`), so that nothing is put into its scopes
///    afterwards; `log` takes the mark away again, in the kernel's name, if a later step fails;
/// 2. what lies within it is deleted, as far as `ctx` may;
/// 3. what lies in its scopes is deleted, as far as `ctx` may.
///
/// What is left refuses its deletion (`ScopeNotEmpty`). `false` if there was nothing to mark.
///
/// # Errors
/// `ScopeNotEmpty` with how many of each kind are left; whatever else the stores or what lies
/// within it fail with.
pub(crate) async fn delete<H: Cascaded>(
    log: &mut CompensationLog,
    kernel: &Kernel,
    ctx: &SecurityContext,
    holder: &H,
    removal: &Removal,
) -> Result<bool, H::Error> {
    let lifecycle = H::lifecycle(kernel);
    if !lifecycle.delete(ctx, holder, removal).await? {
        return Ok(false);
    }
    {
        let (lifecycle, id) = (Arc::clone(lifecycle), holder.id());
        log.record("marking a holder deleted", async move {
            let system = SecurityContext::system();
            Ok(lifecycle.restore(&system, id).await.map(drop)?)
        });
    }
    let mut left = Vec::new();
    for within in H::within() {
        let kept = within.delete_within(kernel, ctx, holder, removal).await?;
        if kept > 0 {
            left.push((within.kind(), kept));
        }
    }
    let scopes = scopes(kernel, holder).await?;
    left.extend(kernel.scoped_entities().delete_lying_in(ctx, &scopes, removal).await?);
    ScopeNotEmpty::require_empty(&holder.holds(), left)?;
    Ok(true)
}

/// Takes the mark of the deleted holder `deleted` away on behalf of `ctx`, with its parts first
/// (`Lifecycle::restore_deleted`).
///
/// `deleted` is read by its procedure (`Lifecycle::deleted`), which asks what concerns it first.
/// It records in `log` how it is marked again with its parts, in the kernel's name, if a later
/// step fails. What lay in it comes back by `restore_lying_in`, once
/// whatever else the procedure does with the holder is done.
///
/// # Errors
/// Whatever its lifecycle reports - `StoreError::PermissionDenied` if `ctx` may not restore it.
pub(crate) async fn restore<H: Cascaded>(
    log: &mut CompensationLog,
    kernel: &Kernel,
    ctx: &SecurityContext,
    deleted: Deleted<H>,
) -> Result<H, H::Error> {
    let lifecycle = H::lifecycle(kernel);
    let removal = deleted.removal.clone();
    let holder = lifecycle.restore_deleted(ctx, deleted).await?;
    {
        let (lifecycle, restored) = (Arc::clone(lifecycle), holder.clone());
        log.record("taking a holder's mark away", async move {
            let system = SecurityContext::system();
            Ok(lifecycle.delete(&system, &restored, &removal).await.map(drop)?)
        });
    }
    Ok(holder)
}

/// Restores what lies in `holder` and carries `removal`, its mark - what lies within it, then what
/// lies in its scopes -, as far as `ctx` may. What cannot come back - not the caller's, its name
/// taken meanwhile, its purge begun - stays deleted and is logged: the holder is back all the same.
pub(crate) async fn restore_lying_in<H: Cascaded>(
    kernel: &Kernel,
    ctx: &SecurityContext,
    holder: &H,
    removal: &Removal,
) {
    for within in H::within() {
        within.restore_within(kernel, ctx, holder, removal).await;
    }
    let restored = async {
        let scopes = scopes(kernel, holder).await?;
        kernel.scoped_entities().restore_lying_in(ctx, &scopes, removal).await
    };
    if let Err(e) = restored.await {
        let (kind, id) = (H::KIND, holder.id());
        warn!(%kind, %id, "It was restored, but not what lies in its scopes: {e}");
    }
}

/// Removes the deleted holder `id` for good on behalf of `ctx` with what lies in it, in the order
/// of every purge (`Lifecycle::purge_with`).
///
/// 1. its purge begun (`Purge`, asked by the store);
/// 2. its dependents;
/// 3. in the kernel's name, what lies within it and in its scopes;
/// 4. its parts and itself.
///
/// A step that fails leaves it deleted, its purge begun, for the next purge to finish. `false` if
/// there was nothing deleted the caller could see.
///
/// # Errors
/// Whatever the stores, a dependent or what lies within it fail with.
pub(crate) async fn purge<H: Cascaded>(
    kernel: &Kernel,
    ctx: &SecurityContext,
    id: H::Id,
) -> Result<bool, H::Error> {
    let removing = async |holder: &H| -> Result<(), H::Error> {
        for within in H::within() {
            within.purge_within(kernel, holder).await?;
        }
        let scopes = scopes(kernel, holder).await?;
        kernel.scoped_entities().purge_lying_in(&scopes).await?;
        Ok(())
    };
    H::lifecycle(kernel).purge_with(ctx, id, removing).await
}
