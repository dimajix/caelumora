//! How a backend is configured: its type and its parameters.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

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
