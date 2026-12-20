//! How components are written down: the descriptors of a personality, a
//! template, a channel or the configuration, and the bundles of them that
//! several include by `kind: "ref"` (issue 270).

use crate::scope::{ScopeField, Scoped};
use crate::security::{Secured, SecurityAttributes};
use crate::store::{EntityKind, NoEntity, StoreRecord, Stored};
use crate::value::name::ScopedName;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The components of a personality, a template or the configuration -
/// written by hand (configuration, seed files), so the fields with a
/// default may be left out there (issue 108). Written as the list of its
/// descriptors, directly under the key that holds it (issue 201).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ComponentConfig {
    pub component_nodes: Vec<ComponentDescriptor>,
}

/// One component, written by hand like its `ComponentConfig`: the fields
/// with a default may be left out (issue 108).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentDescriptor {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub fail_policy: ComponentFailPolicy,
}

impl ComponentDescriptor {
    /// The component `id` of `kind`, with everything else as it is when
    /// left out by hand.
    pub fn new(id: &str, kind: &str) -> Self {
        Self {
            id: id.to_string(),
            kind: kind.to_string(),
            params: Value::Null,
            fail_policy: Default::default(),
        }
    }
}

define_id!(ComponentBundleId);

/// A bundle of components (issues 270, 455): a list of descriptors kept as
/// an entity of its own, which a `ComponentConfig` includes by `kind: "ref"`
/// and its name - one component, or several that personalities share -,
/// with who may use and change it (issue 11). Its name is unique in its
/// scope (issue 250).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComponentBundle {
    pub id: ComponentBundleId,
    /// What a `ref` finds it by: its name and where it lies (issue 177), the
    /// global scope unless named.
    #[serde(flatten)]
    pub name: ScopedName,
    /// What a `ref` to it stands for, in their order.
    pub components: ComponentConfig,
    /// Who may use it - read it, as whoever builds what includes it - and
    /// change it.
    #[serde(default = "SecurityAttributes::systems")]
    pub security_attributes: SecurityAttributes,
    /// What the store keeps of it beside its content.
    #[serde(flatten)]
    pub record: StoreRecord,
}

impl ComponentBundle {
    /// A new bundle of `components` under `name`, with `security_attributes`.
    pub fn new(
        name: ScopedName,
        components: ComponentConfig,
        security_attributes: SecurityAttributes,
    ) -> Self {
        Self {
            id: ComponentBundleId::new(),
            name,
            components,
            security_attributes,
            record: StoreRecord::default(),
        }
    }
}

impl Stored for ComponentBundle {
    const KIND: EntityKind = EntityKind::configuration("component_bundle");
    type Id = ComponentBundleId;
    type Parent = NoEntity;
    type Field = ScopeField;

    fn id(&self) -> ComponentBundleId {
        self.id
    }

    fn address(&self) -> ComponentBundleId {
        self.id()
    }

    fn record(&self) -> &StoreRecord {
        &self.record
    }

    fn record_mut(&mut self) -> &mut StoreRecord {
        &mut self.record
    }

    fn unique_name(&self) -> Option<ScopedName> {
        Some(self.scoped_name())
    }
}

impl Secured for ComponentBundle {
    fn security_attributes(&self) -> &SecurityAttributes {
        &self.security_attributes
    }
}

impl Scoped for ComponentBundle {
    fn scoped_name(&self) -> ScopedName {
        self.name.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ComponentFailPolicy {
    #[default]
    FailOpen,
    FailClosed,
}

/// What the tests of other crates make bundles and their components by.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;
    use crate::scope::Scope;

    /// A bundle `name` in `scope`, the system's, of no components.
    #[expect(
        clippy::expect_used,
        reason = "test code: a name that is none fails the test that gives it"
    )]
    pub fn make_bundle(name: &str, scope: &Scope) -> ComponentBundle {
        let name = ScopedName::new(name, scope.clone()).expect("a test's name of a bundle is one");
        ComponentBundle::new(name, ComponentConfig::default(), SecurityAttributes::systems())
    }

    /// The components `nodes`, each an id and its kind, in their order.
    pub fn make_components(nodes: &[(&str, &str)]) -> ComponentConfig {
        let nodes = nodes.iter().map(|(id, kind)| ComponentDescriptor::new(id, kind));
        ComponentConfig { component_nodes: nodes.collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{make_bundle, make_components};
    use super::*;
    use crate::actor::ActorId;
    use crate::scope::Scope;
    use crate::user::UserId;

    #[test]
    fn a_bundle_is_written_as_its_id_its_name_its_list_and_its_attributes() {
        let owner = ActorId::System;
        let user_id = UserId::new();
        let components = make_components(&[("search", "web_search"), ("stop", "turn_end")]);
        let bundle = ComponentBundle {
            components: components.clone(),
            security_attributes: SecurityAttributes::owned_by(owner),
            ..make_bundle("basics", &Scope::UserScope { user_id })
        };
        let json = serde_json::to_value(&bundle).unwrap();
        assert_eq!(json["id"], bundle.id.to_string());
        assert_eq!(json["name"], "basics", "its name and scope flattened, as a definition's are");
        assert!(json["scope"]["UserScope"].is_object(), "{json}");
        assert_eq!(
            json["components"][1]["kind"], "turn_end",
            "the list directly under its key (issue 201)"
        );
        assert_eq!(json["security_attributes"]["owner_id"], serde_json::to_value(owner).unwrap());

        let read: ComponentBundle = serde_json::from_value(json).unwrap();
        assert_eq!((read.id, read.scoped_name()), (bundle.id, bundle.scoped_name()));
        assert_eq!(read.components, components, "in its order");
        assert_eq!(read.security_attributes.owner_id, owner);
        let global: ComponentBundle = serde_json::from_value(
            serde_json::json!({ "id": bundle.id, "name": "basics", "components": [] }),
        )
        .unwrap();
        assert_eq!(global.name.scope, Scope::GlobalScope, "global unless named");
    }
}
