//! The backends of a service: how one is configured (`BackendConfig`), the factories of its types
//! (`Backends`), those a plugin brings (`BackendFactories`), the backends made of what the
//! configuration names (`NamedBackends`), and why one could not be made (`BackendError`).
//!
//! A type is registered for a service once: a second factory is refused, not put in place of the
//! first, so that no plugin replaces another's backend unnoticed. A factory is given its parameters
//! read and checked (`Params::read`), so that none can leave out the check, and asks the services
//! it is made with for what it needs of them. A backend is made once for the process, from the
//! configuration, before anything it serves exists.

use crate::error::{FactoryError, FactoryResult, RegisteredTwice, StorageGone};
use crate::params::Params;
use crate::registration::{Registrar, Registrations};
use crate::type_map::{TypeKey, TypeMap};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// A backend of a service: its `type`, by which the kernel finds the factory registered for it, the
/// kernel's or a plugin's, and its parameters, written beside the type and read by that factory. A
/// type no factory is registered for, or parameters it cannot read, are refused when the kernel is
/// built.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct BackendConfig {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(flatten)]
    pub params: Map<String, Value>,
}

impl BackendConfig {
    /// The backend of the type `kind` with `params`, an object or nothing.
    pub fn new(kind: &str, params: Value) -> Self {
        let params = match params {
            Value::Object(params) => params,
            _ => Map::new(),
        };
        Self { kind: kind.to_string(), params }
    }
}

/// A backend of a service that could not be made, as `cause` says: `backend` names it, such as
/// "the storage of workspaces 'main'", and `kind` is its type.
#[derive(Debug, thiserror::Error)]
#[error("{backend} ({kind}) cannot be made: {cause}")]
pub struct BackendError {
    backend: String,
    kind: String,
    #[source]
    cause: FactoryError,
}

/// What makes a backend of `T`: given the name it is configured under (its position in a chain),
/// its parameters and the services it is made with.
type Factory<T> = Box<dyn Fn(&str, &Value, &TypeMap) -> FactoryResult<Arc<T>> + Send + Sync>;

/// The backends of the service served by `T`: the factories of its types, each registered once,
/// and the backends made of what the configuration names.
pub struct Backends<T: ?Sized> {
    /// The factory of each type, with who registered it.
    factories: Registrations<String, Factory<T>>,
    /// Who registers now: the owner, or the plugin whose backends are collected (`collect`).
    registrar: Registrar,
}

impl<T: ?Sized + 'static> Backends<T> {
    /// None registered.
    ///
    /// What is registered outside `collect` is `owner`'s: the plugin of the service the backends
    /// serve, or the kernel. It takes its owner, as each service owns its own backends.
    pub fn new(owner: Registrar) -> Self {
        let describe =
            |kind: &String| format!("The backend '{kind}' of {}", TypeKey::of::<T>().name());
        Self { factories: Registrations::new(describe), registrar: owner }
    }

    /// Registers `factory` for the type `kind`, made from its parameters `C` (`NoParams` for one
    /// that takes none), read and checked by `Params::read` before it is called, as whoever
    /// registers now: the owner, or the plugin whose backends are collected.
    ///
    /// # Errors
    /// `RegisteredTwice` if a factory is registered for `kind` already: the first is kept.
    pub fn register<C, F>(&mut self, kind: &str, factory: F) -> Result<(), RegisteredTwice>
    where
        C: Params + 'static,
        F: Fn(&str, C, &TypeMap) -> FactoryResult<Arc<T>> + Send + Sync + 'static,
    {
        let factory: Factory<T> =
            Box::new(move |name, params, services| factory(name, C::read(params)?, services));
        self.factories.insert(kind.to_string(), factory, self.registrar)
    }

    /// Registers what each of `collected` brings, each as who brought it, in their order; what is
    /// registered after it is of whoever registered before.
    ///
    /// # Errors
    /// `RegisteredTwice` if one brings a type registered already: the first is kept.
    pub fn collect(
        &mut self,
        collected: &[(Registrar, Arc<dyn BackendFactories<T>>)],
    ) -> Result<(), RegisteredTwice> {
        let before = self.registrar;
        let registered = collected.iter().try_for_each(|(registrar, factories)| {
            self.registrar = *registrar;
            factories.register(self)
        });
        self.registrar = before;
        registered
    }

    /// Whether a factory is registered for the type `kind`.
    pub fn knows(&self, kind: &str) -> bool {
        self.factories.contains(kind)
    }

    /// The one backend `config` names, configured as `name`; `what` names it in messages, such as
    /// "entity store".
    ///
    /// # Errors
    /// `BackendError` naming it if it cannot be made.
    pub fn make_one(
        &self,
        what: &str,
        name: &str,
        config: &BackendConfig,
        services: &TypeMap,
    ) -> Result<Arc<T>, BackendError> {
        self.make(&format!("the {what}"), name, config, services)
    }

    /// The backends `configs` names, by their names; `what` names one of them in messages, such as
    /// "storage of workspaces".
    ///
    /// # Errors
    /// `BackendError` naming the first that cannot be made.
    pub fn make_named(
        &self,
        what: &str,
        configs: &BTreeMap<String, BackendConfig>,
        services: &TypeMap,
    ) -> Result<NamedBackends<T>, BackendError> {
        configs
            .iter()
            .map(|(name, config)| {
                let backend = format!("the {what} '{name}'");
                Ok((name.clone(), self.make(&backend, name, config, services)?))
            })
            .collect::<Result<_, _>>()
            .map(NamedBackends)
    }

    /// The chain of backends `configs` names, in its order, each named by its position; `what`
    /// names one of them in messages, such as "user backend".
    ///
    /// # Errors
    /// `BackendError` naming the first that cannot be made.
    pub fn make_chain(
        &self,
        what: &str,
        configs: &[BackendConfig],
        services: &TypeMap,
    ) -> Result<Vec<Arc<T>>, BackendError> {
        configs
            .iter()
            .enumerate()
            .map(|(at, config)| {
                let position = (at + 1).to_string();
                self.make(&format!("the {what} {position}"), &position, config, services)
            })
            .collect()
    }

    /// The backend `config` names, configured as `name`, described as `backend` in messages.
    fn make(
        &self,
        backend: &str,
        name: &str,
        config: &BackendConfig,
        services: &TypeMap,
    ) -> Result<Arc<T>, BackendError> {
        let made = match self.factories.get(&config.kind) {
            Some(factory) => factory(name, &Value::Object(config.params.clone()), services),
            None => {
                let mut known: Vec<_> =
                    self.factories.iter().map(|(kind, _, _)| kind.as_str()).collect();
                known.sort_unstable();
                Err(FactoryError::InvalidParams(format!(
                    "no backend of this type is known; known are: {}",
                    known.join(", ")
                )))
            }
        };
        made.map_err(|cause| BackendError {
            backend: backend.to_string(),
            kind: config.kind.clone(),
            cause,
        })
    }
}

/// The factories of backends of the service served by `T` that a plugin brings: what it provides
/// to that service, which collects them (`Backends::collect`).
pub trait BackendFactories<T: ?Sized>: Send + Sync {
    /// Registers each with `backends`, as the plugin that brings them.
    ///
    /// # Errors
    /// `RegisteredTwice` if one is of a type registered already.
    fn register(&self, backends: &mut Backends<T>) -> Result<(), RegisteredTwice>;
}

/// The backends a section of the configuration names, by their names, which what lies there, or
/// what asks one, refers to its backend by: the storages of workspaces, the storages of content,
/// the models. Shown by their names alone: a backend's parameters may name places of the host.
pub struct NamedBackends<T: ?Sized>(BTreeMap<String, Arc<T>>);

/// Why no backend of a `NamedBackends` could be chosen (`chosen`), as the end of a sentence about
/// the parameter that names it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unchosen {
    #[error("names '{0}', which is not configured")]
    Unknown(String),
    #[error("has to name one where there are several")]
    Unnamed,
}

impl<T: ?Sized> NamedBackends<T> {
    /// The backend `name`, if one is configured.
    pub fn get(&self, name: &str) -> Option<&Arc<T>> {
        self.0.get(name)
    }

    /// The backend `name` that something kept names as where it lies.
    ///
    /// # Errors
    /// `StorageGone` if it is no longer configured.
    pub fn kept_in(&self, name: &str) -> Result<&Arc<T>, StorageGone> {
        self.0.get(name).ok_or_else(|| StorageGone(name.to_string()))
    }

    /// The one to use, with its name: `named`, which has to be one of them, or the one there is;
    /// `None` where none is configured.
    ///
    /// # Errors
    /// `Unknown` if `named` is none of them, `Unnamed` if nothing is named among several.
    pub fn chosen(&self, named: Option<&str>) -> Result<Option<(&str, &Arc<T>)>, Unchosen> {
        let chosen = match named {
            Some(name) => Some(
                self.0.get_key_value(name).ok_or_else(|| Unchosen::Unknown(name.to_string()))?,
            ),
            None if self.0.len() > 1 => return Err(Unchosen::Unnamed),
            None => self.0.iter().next(),
        };
        Ok(chosen.map(|(name, backend)| (name.as_str(), backend)))
    }

    /// Every backend, by its name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Arc<T>)> {
        self.0.iter().map(|(name, backend)| (name.as_str(), backend))
    }
}

/// None configured.
impl<T: ?Sized> Default for NamedBackends<T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<T: ?Sized> fmt::Debug for NamedBackends<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.0.keys()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::NoParams;
    use serde_json::json;

    /// A service with backends of its own.
    trait Greeter: Send + Sync {
        fn greet(&self) -> String;
    }

    struct Fixed(String);

    impl Greeter for Fixed {
        fn greet(&self) -> String {
            self.0.clone()
        }
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct FixedConfig {
        greeting: String,
    }

    impl Params for FixedConfig {}

    fn greeters() -> Backends<dyn Greeter> {
        let mut backends = Backends::new(Registrar::Test);
        backends
            .register("fixed", |name, config: FixedConfig, _| {
                Ok(Arc::new(Fixed(format!("{} from {name}", config.greeting))) as Arc<dyn Greeter>)
            })
            .expect("registered once");
        backends
    }

    #[test]
    fn a_backend_is_made_by_the_factory_of_its_type_from_its_parameters() {
        let configs =
            [("front".to_string(), BackendConfig::new("fixed", json!({ "greeting": "hello" })))]
                .into();
        let made = greeters().make_named("greeter", &configs, &TypeMap::empty()).unwrap();
        assert_eq!(
            made.get("front").unwrap().greet(),
            "hello from front",
            "given its name and its parameters"
        );
        let chain = greeters()
            .make_chain(
                "greeter",
                &[BackendConfig::new("fixed", json!({ "greeting": "hi" }))],
                &TypeMap::empty(),
            )
            .unwrap();
        assert_eq!(chain[0].greet(), "hi from 1", "in a chain, named by its position");
        assert!(greeters().knows("fixed"), "the type registered");
        assert!(!greeters().knows("loud"), "no other");
    }

    #[test]
    fn of_the_backends_by_name_the_one_named_is_chosen_or_the_one_there_is() {
        let named = |names: &[&str]| {
            let configs = names
                .iter()
                .map(|name| {
                    (name.to_string(), BackendConfig::new("fixed", json!({ "greeting": "hi" })))
                })
                .collect();
            greeters().make_named("greeter", &configs, &TypeMap::empty()).unwrap()
        };
        let front = named(&["front"]);
        let (name, greeter) = front.chosen(None).unwrap().expect("the one there is");
        assert_eq!(
            (name, greeter.greet().as_str()),
            ("front", "hi from front"),
            "with the backend itself"
        );
        assert!(named(&[]).chosen(None).unwrap().is_none(), "none configured");
        let several = named(&["a", "b"]);
        assert_eq!(
            several.chosen(None).err(),
            Some(Unchosen::Unnamed),
            "which one, among several, must be said"
        );
        assert_eq!(several.chosen(Some("b")).unwrap().map(|(name, _)| name), Some("b"));
        assert_eq!(
            several.chosen(Some("c")).err(),
            Some(Unchosen::Unknown("c".to_string())),
            "not one that is not there"
        );
        assert_eq!(several.iter().map(|(name, _)| name).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(format!("{several:?}"), r#"["a", "b"]"#, "shown by their names alone");
    }

    #[test]
    fn a_type_registered_again_is_refused_naming_both_and_the_first_kept() {
        let mut backends = Backends::<dyn Greeter>::new(Registrar::Platform("first"));
        let greeting = |greeting: &'static str| {
            move |_: &str, _: NoParams, _: &TypeMap| {
                Ok(Arc::new(Fixed(greeting.to_string())) as Arc<dyn Greeter>)
            }
        };
        backends.register("local", greeting("hello")).unwrap();
        let second: Arc<dyn BackendFactories<dyn Greeter>> = Arc::new(Greets("again"));
        let refused = backends.collect(&[(Registrar::Platform("second"), second)]);
        let refused = refused.expect_err("taken");
        assert_eq!(
            refused.to_string(),
            "The backend 'local' of Greeter is registered by the plugin first and again by the \
             plugin second"
        );
        let config = BackendConfig::new("local", json!({}));
        let made = backends.make_one("greeter", "front", &config, &TypeMap::empty());
        assert_eq!(made.unwrap().greet(), "hello", "the first kept");
    }

    /// Brings a greeter `local`.
    struct Greets(&'static str);

    impl BackendFactories<dyn Greeter> for Greets {
        fn register(&self, backends: &mut Backends<dyn Greeter>) -> Result<(), RegisteredTwice> {
            let greeting = self.0;
            backends.register("local", move |_, _: NoParams, _| {
                Ok(Arc::new(Fixed(greeting.to_string())) as Arc<dyn Greeter>)
            })
        }
    }

    /// What the plugins bring is collected as theirs, in their order, and what is registered after
    /// it is the owner's again.
    #[test]
    fn what_plugins_bring_is_collected_as_theirs_in_their_order() {
        let collected = |plugins: &[(&'static str, &'static str)]| {
            let collected: Vec<_> = plugins
                .iter()
                .map(|&(plugin, greeting)| {
                    let factories: Arc<dyn BackendFactories<dyn Greeter>> =
                        Arc::new(Greets(greeting));
                    (Registrar::Platform(plugin), factories)
                })
                .collect();
            let mut backends = Backends::new(Registrar::Kernel);
            backends.collect(&collected).map(|()| backends)
        };
        let mut backends = collected(&[("first", "hello")]).unwrap();
        let config = BackendConfig::new("local", json!({}));
        let made = backends.make_one("greeter", "front", &config, &TypeMap::empty());
        assert_eq!(made.unwrap().greet(), "hello", "the plugin's");
        let again = |_: &str, _: NoParams, _: &TypeMap| {
            Ok(Arc::new(Fixed("again".to_string())) as Arc<dyn Greeter>)
        };
        let refused = backends.register("local", again).expect_err("the plugin's");
        assert_eq!(
            refused.to_string(),
            "The backend 'local' of Greeter is registered by the plugin first and again by the \
             kernel",
            "what is registered after the plugins is the owner's again"
        );
        let refused = collected(&[("first", "hello"), ("second", "again")]).map(drop);
        assert_eq!(
            refused.expect_err("the first plugin's").to_string(),
            "The backend 'local' of Greeter is registered by the plugin first and again by the \
             plugin second"
        );
    }

    #[test]
    fn an_unknown_type_or_wrong_parameters_are_refused_naming_the_backend() {
        let unknown = [("front".to_string(), BackendConfig::new("loud", json!({})))].into();
        let refused = greeters()
            .make_named("greeter", &unknown, &TypeMap::empty())
            .map(drop)
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("the greeter 'front' (loud)") && refused.contains("known are: fixed"),
            "{refused}"
        );
        let wrong = [BackendConfig::new("fixed", json!({ "greting": "hello" }))];
        let refused = greeters()
            .make_chain("greeter", &wrong, &TypeMap::empty())
            .map(drop)
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("the greeter 1 (fixed)") && refused.contains("greting"),
            "{refused}"
        );
    }
}
