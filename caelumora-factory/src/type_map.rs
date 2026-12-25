//! Values by their type: the facets a component provides, the services of the kernel, the stores a
//! backend opened. Each is an `Arc<T>` of a trait object or a type, found by `T` (`ErasedArc`).

use std::any::{type_name, Any, TypeId};
use std::borrow::Borrow;
use std::collections::HashMap;
use std::fmt::{self, Debug, Formatter};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// A type, by its id and its name for messages: of a facet a component provides, of a service, of
/// a store. It is made in a constant expression (`of`), so that a list of types can be a constant.
#[derive(Clone, Copy)]
pub struct TypeKey {
    pub id: TypeId,
    /// The name, found only when it is asked for: `type_name` cannot be
    /// called in a constant expression.
    name: fn() -> &'static str,
}

impl TypeKey {
    pub const fn of<T: ?Sized + 'static>() -> Self {
        Self { id: TypeId::of::<T>(), name: type_name::<T> }
    }

    /// The type's name without its paths, nor `dyn`: `dyn crate::prompt::PromptProvider` is
    /// `PromptProvider`, `dyn kernel::dependent::Dependent<domain::channel::Channel>` is
    /// `Dependent<Channel>`.
    pub fn name(&self) -> String {
        short_name((self.name)())
    }
}

/// Two keys are of one type where their ids are, whatever their names: a key is found by its id
/// (`Borrow<TypeId>`), and `type_name` may name one type twice.
impl PartialEq for TypeKey {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for TypeKey {}

impl Hash for TypeKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl Borrow<TypeId> for TypeKey {
    fn borrow(&self) -> &TypeId {
        &self.id
    }
}

impl Debug for TypeKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name())
    }
}

/// `full`, a type's name as `type_name` writes it, without the path of any type in it, nor `dyn`.
fn short_name(full: &str) -> String {
    let mut short = String::with_capacity(full.len());
    // Where the name being written began: what a `::` after it drops, being its path.
    let mut began = 0;
    let mut chars = full.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ':' && chars.peek() == Some(&':') {
            chars.next();
            short.truncate(began);
        } else if c.is_alphanumeric() || c == '_' {
            short.push(c);
        } else {
            short.push(c);
            began = short.len();
        }
    }
    short.replace("dyn ", "")
}

/// An `Arc<T>` of a trait object or a type, with `T` forgotten until it is asked for again
/// (`get`) but for its key: what is kept of a value found by its type, here and wherever else one
/// is.
#[derive(Clone)]
pub struct ErasedArc {
    key: TypeKey,
    value: Arc<dyn Any + Send + Sync>,
}

impl ErasedArc {
    /// `value`, its type forgotten but for its key.
    pub fn of<T: ?Sized + Send + Sync + 'static>(value: Arc<T>) -> Self {
        Self { key: TypeKey::of::<T>(), value: Arc::new(value) }
    }

    /// The key of the type it was made of.
    pub fn key(&self) -> TypeKey {
        self.key
    }

    /// The value, if it is an `Arc<T>`.
    pub fn get<T: ?Sized + Send + Sync + 'static>(&self) -> Option<&Arc<T>> {
        self.value.downcast_ref::<Arc<T>>()
    }
}

impl Debug for ErasedArc {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "ErasedArc({})", self.key.name())
    }
}

/// Values by their type, each an `Arc<T>` of a trait object or a type.
#[derive(Default, Debug, Clone)]
pub struct TypeMap {
    map: HashMap<TypeId, ErasedArc>,
}

impl TypeMap {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn insert<T: ?Sized + Send + Sync + 'static>(&mut self, value: Arc<T>) {
        self.insert_erased(ErasedArc::of(value));
    }

    /// Inserts `value`, its type forgotten, under the key of its type.
    pub fn insert_erased(&mut self, value: ErasedArc) {
        self.map.insert(value.key().id, value);
    }

    /// It with `value` besides.
    pub fn with<T: ?Sized + Send + Sync + 'static>(mut self, value: Arc<T>) -> Self {
        self.insert(value);
        self
    }

    pub fn get<T: ?Sized + Send + Sync + 'static>(&self) -> Option<&Arc<T>> {
        self.map.get(&TypeId::of::<T>()).and_then(ErasedArc::get::<T>)
    }

    /// It with the values of `keys` alone.
    pub fn only(&self, keys: &[TypeKey]) -> Self {
        let map = keys
            .iter()
            .filter_map(|key| self.map.get(&key.id).map(|value| (key.id, value.clone())))
            .collect();
        Self { map }
    }

    /// The values, each its type forgotten but for its key, in no order.
    pub fn values(&self) -> impl Iterator<Item = &ErasedArc> {
        self.map.values()
    }

    /// The names of the values' types, sorted, for messages.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = self.map.values().map(|value| value.key().name()).collect();
        names.sort_unstable();
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_found_by_its_type_and_made_once() {
        let map = TypeMap::empty().with(Arc::new(7u32));
        assert_eq!(map.get::<u32>().map(|v| **v), Some(7));
        assert!(map.get::<dyn Debug + Send + Sync>().is_none(), "by the type it was put in as");
        assert_eq!(map.names(), ["u32"]);
    }

    /// A value whose type is forgotten keeps its key, and is found by its type alone.
    #[test]
    fn an_erased_value_is_kept_under_the_key_of_its_type() {
        trait Facet: Send + Sync {}
        impl Facet for u32 {}
        let value = ErasedArc::of(Arc::new(7u32) as Arc<dyn Facet>);
        assert_eq!(value.key().id, TypeId::of::<dyn Facet>());
        let mut map = TypeMap::empty();
        map.insert_erased(value);
        assert!(map.get::<dyn Facet>().is_some());
        assert!(map.get::<u32>().is_none(), "by the type it was made of");
        assert_eq!(map.names(), ["Facet"]);
        let keys: Vec<_> = map.values().map(ErasedArc::key).collect();
        assert_eq!(keys, [TypeKey::of::<dyn Facet>()], "its values keep their keys");
    }

    /// A list of types can be a constant, and each is named without its path.
    #[test]
    fn a_type_key_is_made_in_a_constant() {
        trait Facet {}
        const KEYS: &[TypeKey] = &[TypeKey::of::<dyn Facet>(), TypeKey::of::<String>()];
        assert_eq!(KEYS[1].id, TypeId::of::<String>());
        assert_eq!(KEYS.iter().map(TypeKey::name).collect::<Vec<_>>(), ["Facet", "String"]);
        assert_eq!(
            short_name(
                "dyn caelumora_entity::dependent::Dependent<caelumora_domain::channel::Channel>"
            ),
            "Dependent<Channel>",
            "nor those of the types it is made of"
        );
    }
}
