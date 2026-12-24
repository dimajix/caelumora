//! The node of one stored entity and the navigation to it, alike for every kind that is read as it
//! is stored - agents, workspaces, projects, groups, session templates, a plugin's skills and
//! artifacts: reached by its id, listed, listed by a condition, and listed as deleted, each asked
//! of the kind's store in the viewer's name. Sessions, channels and participants, which a running
//! loop holds, are navigated by hand.

use super::Views;
use async_trait::async_trait;
use caelumora_api::reader::{ViewError, ViewResult};
use caelumora_domain::query::Query;
use caelumora_domain::scope::Scoped;
use caelumora_domain::security::Secured;
use caelumora_domain::snapshot::DeletedSnapshot;
use caelumora_domain::store::{StoreResultExt, Stored};
use caelumora_security::{AccessQuestions, Verb};
use caelumora_store::EntityStore;

/// The field a list of `V`'s kind is asked by.
type FieldOf<V> = <<V as EntityView>::Entity as Stored>::Field;

/// The id `V`'s kind is found by.
type IdOf<V> = <<V as EntityView>::Entity as Stored>::Id;

/// A node of the views that stands for one stored entity the viewer read (issue 640), which
/// `Views::entity`, `entities`, `entities_where` and `deleted` reach. A node decides nothing:
/// whoever changes the entity asks again.
#[async_trait]
pub trait EntityView: Sized + Send + Sync {
    /// The kind it stands for.
    type Entity: Stored + Scoped;

    /// The store its kind is read from, in the viewer's name.
    ///
    /// # Errors
    /// `Failed` if the kernel has no store of the kind - a plugin's, built without the plugin.
    fn store(views: &Views) -> ViewResult<&dyn EntityStore<Self::Entity>>;

    /// What of its kind is listed to the viewer, as found and as deleted: all they may read,
    /// unless the kind narrows it.
    ///
    /// # Errors
    /// `Failed` if what narrows it cannot be read.
    async fn listed(_views: &Views) -> ViewResult<Query<FieldOf<Self>>> {
        Ok(Query::all())
    }

    /// The node of `entity`, which the viewer read.
    async fn of(views: Views, entity: Self::Entity) -> Self;

    /// The views it was reached through, which an extension of a plugin reads from (issue 328).
    fn views(&self) -> &Views;

    /// The entity it stands for, as read.
    fn entity(&self) -> &Self::Entity;

    /// Whether the viewer may change it (`Update`).
    async fn may_change(&self) -> bool {
        let views = self.views();
        let attributes = self.entity().security_attributes();
        views.access_policy().may::<Self::Entity>(views.context(), Verb::Update, attributes).await
    }
}

impl Views {
    /// The entity `id` of `V`'s kind, if the viewer may read it (`Get`) and is cleared for it.
    ///
    /// # Errors
    /// `NotFound` if there is none they may read; `Failed` if the store cannot read it.
    pub async fn entity<V: EntityView>(&self, id: IdOf<V>) -> ViewResult<V> {
        let kind = V::Entity::KIND.name();
        match V::store(self)?.get(self.context(), id.clone()).await.optional() {
            Ok(Some(entity)) => Ok(V::of(self.clone(), entity).await),
            Ok(None) => Err(ViewError::NotFound { entity: kind, id: id.to_string() }),
            Err(e) => Err(ViewError::failed(e, format!("reading {kind} {id}"))),
        }
    }

    /// The entities of `V`'s kind listed to the viewer (`EntityView::listed`), in the order the
    /// store lists them.
    ///
    /// # Errors
    /// `Failed` if the store cannot list them.
    pub async fn entities<V: EntityView>(&self) -> ViewResult<Vec<V>> {
        self.entities_where(&V::listed(self).await?).await
    }

    /// The entities of `V`'s kind that meet `query` and the viewer may read - what lies in a
    /// project, say -, in the order the store lists them.
    ///
    /// # Errors
    /// `Failed` if the store cannot list them.
    pub async fn entities_where<V: EntityView>(
        &self,
        query: &Query<FieldOf<V>>,
    ) -> ViewResult<Vec<V>> {
        let kind = V::Entity::KIND.name();
        let found = V::store(self)?
            .list(self.context(), query)
            .await
            .map_err(|e| ViewError::failed(e, format!("listing the {kind}s")))?
            .items;
        let mut nodes = Vec::with_capacity(found.len());
        for entity in found {
            nodes.push(V::of(self.clone(), entity).await);
        }
        Ok(nodes)
    }

    /// What of `V`'s kind listed to the viewer (`EntityView::listed`) was deleted and they may
    /// read as such, each called by its name, with whether they may restore and purge it
    /// (`deleted_of`).
    ///
    /// # Errors
    /// `Failed` if the store cannot list them.
    pub async fn deleted<V: EntityView>(&self) -> ViewResult<Vec<DeletedSnapshot<IdOf<V>>>> {
        let kind = V::Entity::KIND.name();
        let listed = V::listed(self).await?;
        self.deleted_of(V::store(self)?, &listed, |entity| entity.scoped_name().to_string())
            .await
            .map_err(|e| ViewError::failed(e, format!("listing the deleted {kind}s")))
    }
}
