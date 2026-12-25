//! The extensions of the kernel (issue 516): what a plugin, or the kernel itself, binds to the
//! session of an agent's work as the work reads it - a reader, which the work reads by, or a
//! writer, which it acts by -, each a service made from that reading, so that it acts in the work's
//! context. A component kind declares the extensions it needs (`ComponentKind::reads`, `writes`),
//! and the kernel is not built where one is bound by none. A writer may commit what a turn staged
//! of a kind (`Committing`, issue 518), which is handed to it when the turn completes.
//!
//! A plugin of the platform brings its extensions as `WorkExtensions`, which the kernel collects; a
//! plugin of the kernel binds them through the `KernelBuilder`.

use crate::session::view::SessionView;
use anyhow::{bail, Result};
use caelumora_api::component::Face;
use caelumora_api::error::RegisteredTwice;
use caelumora_api::staging::{CommitError, CommitResult, Committing};
use caelumora_domain::message::MessageId;
use caelumora_domain::turn::{StagedChange, StagedChanges};
use caelumora_domain::type_map::{ErasedArc, TypeKey};
use caelumora_factory::{Origin, Registrations};
use futures::future;
use futures::future::BoxFuture;
use futures::FutureExt;
use std::fmt;
use std::future::Future;
use std::sync::Arc;

/// What the plugins and the kernel bind to an agent's work, each by the type of what it binds and
/// as the face it is, once.
pub(super) struct Extensions {
    bindings: Registrations<TypeKey, (Face, Binding)>,
    /// What commits each kind a turn stages, by the name of the kind: the writer bound as the type
    /// the key names, and how it is handed the changes.
    committers: Registrations<&'static str, (TypeKey, Committer)>,
}

impl Default for Extensions {
    fn default() -> Self {
        Self {
            bindings: Registrations::new(|key| format!("The extension {}", key.name())),
            committers: Registrations::new(|kind| {
                format!("The committer of what is staged as '{kind}'")
            }),
        }
    }
}

/// How a bound service is made from the session of a work as the work reads it - its views; `None`
/// where it is not offered there - artifacts where no storage of content is configured, a
/// workspace the work may not use.
type Binding = Arc<dyn Fn(SessionView) -> BoxFuture<'static, Option<ErasedArc>> + Send + Sync>;

/// How a writer bound for a kind, made for a work, is handed what a turn staged of that kind.
type Committer = Arc<
    dyn Fn(ErasedArc, &StagedChanges, MessageId) -> BoxFuture<'static, CommitResult<()>>
        + Send
        + Sync,
>;

impl fmt::Debug for Extensions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Extensions")
            .field("bindings", &self.bindings.len())
            .field("committers", &self.committers.iter().map(|(k, _, _)| k).collect::<Vec<_>>())
            .finish()
    }
}

/// The binding of `T` by `bind`, made from the session of a work as the work reads it.
fn binding<T, F, Fut>(bind: F) -> Binding
where
    T: ?Sized + Send + Sync + 'static,
    F: Fn(SessionView) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Option<Arc<T>>> + Send + 'static,
{
    Arc::new(move |session| bind(session).map(|made| made.map(ErasedArc::of)).boxed())
}

/// How the writer `T` is handed what a turn staged as `C`.
fn committer<C, T>() -> Committer
where
    C: StagedChange,
    T: ?Sized + Committing<C> + 'static,
{
    Arc::new(|made, staged, after| {
        let Some(writer) = made.get::<T>().cloned() else {
            return future::ready(Err(CommitError::NotOffered(C::KIND.to_string()))).boxed();
        };
        match staged.of::<C>() {
            Ok(changes) => async move { writer.commit(changes, after).await }.boxed(),
            Err(source) => {
                let unreadable = CommitError::Unreadable { kind: C::KIND.to_string(), source };
                future::ready(Err(unreadable)).boxed()
            }
        }
    })
}

/// The readers and writers a plugin of the platform binds to every piece of work of an agent, each
/// made from the work's session as the work reads it, and what of a turn each writer commits: what
/// it provides to the kernel, which collects them.
#[derive(Default)]
pub struct WorkExtensions {
    bindings: Vec<(TypeKey, Face, Binding)>,
    /// What a writer of `bindings` commits: the kind staged, the writer, how it is handed them.
    committers: Vec<(&'static str, TypeKey, Committer)>,
}

impl fmt::Debug for WorkExtensions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bound: Vec<_> = self.bindings.iter().map(|(key, face, _)| (key.name(), face)).collect();
        let committed: Vec<_> = self.committers.iter().map(|(kind, _, _)| kind).collect();
        f.debug_struct("WorkExtensions")
            .field("bindings", &bound)
            .field("committers", &committed)
            .finish()
    }
}

impl WorkExtensions {
    /// No readers, writers or commits yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// With the reader `T` (`WorkRuntime::reader`), made by `bind` from the work's session as the
    /// work reads it, `None` where it is not offered.
    #[must_use]
    pub fn reader<T, F, Fut>(self, bind: F) -> Self
    where
        T: ?Sized + Send + Sync + 'static,
        F: Fn(SessionView) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<Arc<T>>> + Send + 'static,
    {
        self.bound(Face::Reader, TypeKey::of::<T>(), binding(bind))
    }

    /// With the writer `T` (`WorkRuntime::writer`), made as `reader` makes a reader.
    #[must_use]
    pub fn writer<T, F, Fut>(self, bind: F) -> Self
    where
        T: ?Sized + Send + Sync + 'static,
        F: Fn(SessionView) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<Arc<T>>> + Send + 'static,
    {
        self.bound(Face::Writer, TypeKey::of::<T>(), binding(bind))
    }

    /// With the writer `T`, bound by it or before, committing what a turn stages as `C`
    /// (`WorkRuntime::commit_staged`).
    #[must_use]
    pub fn commits<C, T>(mut self) -> Self
    where
        C: StagedChange,
        T: ?Sized + Committing<C> + 'static,
    {
        self.committers.push((C::KIND, TypeKey::of::<T>(), committer::<C, T>()));
        self
    }

    /// With `binding` of the type `key` names, as `face`.
    fn bound(mut self, face: Face, key: TypeKey, binding: Binding) -> Self {
        self.bindings.push((key, face, binding));
        self
    }
}

impl Extensions {
    /// Binds `T` as `face` to every piece of work by `bind`, given the work's session as the work
    /// reads it, as `origin`'s.
    ///
    /// # Errors
    /// `RegisteredTwice` if `T` is bound already: what one binds no other replaces.
    pub fn insert<T, F, Fut>(
        &mut self,
        face: Face,
        origin: Origin,
        bind: F,
    ) -> Result<(), RegisteredTwice>
    where
        T: ?Sized + Send + Sync + 'static,
        F: Fn(SessionView) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<Arc<T>>> + Send + 'static,
    {
        self.bindings.insert(TypeKey::of::<T>(), (face, binding(bind)), origin)
    }

    /// Lets the writer `T` commit what a turn stages as `C`, as `origin`'s: handed it when the turn
    /// completes (`commit`).
    ///
    /// # Errors
    /// As `committing`.
    pub fn commits<C, T>(&mut self, origin: Origin) -> Result<()>
    where
        C: StagedChange,
        T: ?Sized + Committing<C> + 'static,
    {
        self.committing(C::KIND, TypeKey::of::<T>(), committer::<C, T>(), origin)
    }

    /// Binds what each of `collected` brings, each as the plugin it names, in their order: its
    /// readers and writers, then what its writers commit.
    ///
    /// # Errors
    /// As `insert` and `committing`.
    pub fn collect(&mut self, collected: &[(&'static str, Arc<WorkExtensions>)]) -> Result<()> {
        for (plugin, brought) in collected {
            let origin = Origin::Plugin(plugin);
            for (key, face, binding) in &brought.bindings {
                self.bindings.insert(*key, (*face, Arc::clone(binding)), origin)?;
            }
            for (kind, key, committer) in &brought.committers {
                self.committing(kind, *key, Arc::clone(committer), origin)?;
            }
        }
        Ok(())
    }

    /// Lets the writer the type `key` names commit what a turn stages as `kind` by `committer`, as
    /// `origin`'s.
    ///
    /// # Errors
    /// If no writer is bound as that type; `RegisteredTwice` if what is staged as `kind` is
    /// committed already.
    fn committing(
        &mut self,
        kind: &'static str,
        key: TypeKey,
        committer: Committer,
        origin: Origin,
    ) -> Result<()> {
        if !self.binds(Face::Writer, key) {
            bail!("No writer {} is bound to commit what is staged as '{kind}'", key.name());
        }
        Ok(self.committers.insert(kind, (key, committer), origin)?)
    }

    /// Hands what a turn that ended with message `after` staged as `kind` in `staged` to the
    /// writer that commits that kind, made from `session` as the turn's work reads it.
    ///
    /// # Errors
    /// `NotOffered` if no writer commits `kind`, or none is offered there; `Unreadable` if the
    /// changes are not what it commits; what the writer reports.
    pub async fn commit(
        &self,
        session: SessionView,
        staged: &StagedChanges,
        kind: &str,
        after: MessageId,
    ) -> CommitResult<()> {
        let not_offered = || CommitError::NotOffered(kind.to_string());
        let (key, committer) = self.committers.get(kind).ok_or_else(not_offered)?;
        let made = self.made(Face::Writer, *key, session).await.ok_or_else(not_offered)?;
        committer(made, staged, after).await
    }

    /// Whether the type `key` names is bound as `face`.
    pub fn binds(&self, face: Face, key: TypeKey) -> bool {
        self.bindings.get(&key).is_some_and(|(bound, _)| *bound == face)
    }

    /// What is bound as the type `key` names, as `face`, made from `session` as a work reads it -
    /// if it is bound as that face and offered there.
    pub async fn made(&self, face: Face, key: TypeKey, session: SessionView) -> Option<ErasedArc> {
        let (bound, bind) = self.bindings.get(&key.id)?;
        if *bound != face {
            return None;
        }
        bind(session).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    /// What a turn stages of the writer below.
    #[derive(Serialize, Deserialize)]
    struct Said;
    impl StagedChange for Said {
        const KIND: &'static str = "said";
    }

    /// A writer that commits `Said`.
    trait Saying: Committing<Said> {}

    struct Says;

    #[async_trait::async_trait]
    impl Committing<Said> for Says {
        async fn commit(&self, _: Vec<Said>, _: MessageId) -> CommitResult<()> {
            Ok(())
        }
    }

    impl Saying for Says {}

    /// A reader of nothing.
    trait Ledger: Send + Sync {}

    /// Issue 518: what a turn stages of a kind is committed by a writer bound as the type that
    /// commits it, and by one writer alone.
    #[test]
    fn what_a_turn_stages_of_a_kind_is_committed_by_one_bound_writer() {
        let mut extensions = Extensions::default();
        let (first, again) = (Origin::Plugin("first"), Origin::Plugin("again"));
        let unbound = extensions.commits::<Said, dyn Saying>(first).expect_err("no writer bound");
        assert!(format!("{unbound}").starts_with("No writer"), "{unbound}");
        extensions
            .insert::<dyn Saying, _, _>(Face::Writer, first, |_| async {
                Some(Arc::new(Says) as Arc<dyn Saying>)
            })
            .unwrap();
        extensions.commits::<Said, dyn Saying>(first).expect("its writer bound");
        let refused = extensions.commits::<Said, dyn Saying>(again).expect_err("committed already");
        assert_eq!(
            format!("{refused}"),
            "The committer of what is staged as 'said' is registered by the plugin first and again \
             by the plugin again"
        );
    }

    /// What a plugin of the platform brings is bound as the face it brought it as, as that
    /// plugin's, once; its writers are bound before they commit, as a plugin of the kernel binds
    /// them.
    #[test]
    fn what_a_plugin_of_the_platform_brings_is_bound_as_its_own() {
        let says = || async { Some(Arc::new(Says) as Arc<dyn Saying>) };
        let unbound = WorkExtensions::new().commits::<Said, dyn Saying>();
        let unbound = Extensions::default().collect(&[("first", Arc::new(unbound))]);
        let unbound = unbound.expect_err("no writer brought");
        assert!(format!("{unbound}").starts_with("No writer"), "{unbound}");
        let brought = WorkExtensions::new()
            .commits::<Said, dyn Saying>()
            .writer::<dyn Saying, _, _>(move |_| says())
            .reader::<dyn Ledger, _, _>(|_| async { None });
        let brought = Arc::new(brought);
        let mut extensions = Extensions::default();
        extensions.collect(&[("first", Arc::clone(&brought))]).expect("its writer brought first");
        let (saying, ledger) = (TypeKey::of::<dyn Saying>(), TypeKey::of::<dyn Ledger>());
        assert!(extensions.binds(Face::Writer, saying), "a writer bound as a writer");
        assert!(!extensions.binds(Face::Reader, saying), "and not as a reader");
        assert!(extensions.binds(Face::Reader, ledger), "a reader bound as a reader");
        assert!(!extensions.binds(Face::Writer, ledger), "and not as a writer");
        let refused = extensions.collect(&[("again", brought)]).expect_err("bound already");
        assert_eq!(
            format!("{refused}"),
            "The extension Saying is registered by the plugin first and again by the plugin again"
        );
    }
}
