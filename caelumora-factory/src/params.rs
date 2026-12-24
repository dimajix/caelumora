//! The parameters a backend or a component is configured with, read and checked.

use crate::error::{FactoryError, FactoryResult};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{Map, Value};

/// What a component kind or a backend type takes as its parameters: a struct
/// `#[serde(deny_unknown_fields)]`, read from its params by `read`, which refuses a parameter it
/// does not know, and checked there beyond the types of its fields.
///
/// It says what a valid value is, and nothing of what the value means: that is said by what takes
/// it, such as the remote sides a component kind extracts of it (`ComponentKind::extracts`).
pub trait Params: DeserializeOwned {
    /// `params` read as these parameters; left out, they are read as an empty object, so that
    /// parameters whose fields all have a default are built from them.
    ///
    /// A parameter is given a value or left out, never `null`: written without a value in YAML, it
    /// is more likely a mistake than meant as left out, and a field that may be left out (`Option`)
    /// would take it as left out where another field refuses it.
    ///
    /// Not to be overridden: the registry and the backends rely on it; parameters check their
    /// values in `check`.
    ///
    /// # Errors
    /// `FactoryError::InvalidParams` if they are no object, since a list would be read by the order
    /// of the fields; if a parameter is `null`; if they are not these parameters, naming the
    /// parameter that is not what it should be, where it is one; or if `check` finds them wrong.
    fn read(params: &Value) -> FactoryResult<Self> {
        let empty = Value::Object(Map::new());
        let params = match params {
            Value::Null => &empty,
            Value::Object(given) => {
                if let Some((name, _)) = given.iter().find(|(_, value)| value.is_null()) {
                    return Err(FactoryError::InvalidParams(format!(
                        "invalid parameter '{name}': it has no value"
                    )));
                }
                params
            }
            _ => {
                return Err(FactoryError::InvalidParams(
                    "invalid parameters: they must be an object".to_string(),
                ))
            }
        };
        let read: Self = serde_path_to_error::deserialize(params).map_err(|e| {
            let path = e.path().to_string();
            let message = match path.as_str() {
                "." => format!("invalid parameters: {}", e.inner()),
                parameter => format!("invalid parameter '{parameter}': {}", e.inner()),
            };
            FactoryError::InvalidParams(message)
        })?;
        read.check()?;
        Ok(read)
    }

    /// Whether the values go together beyond what the types of the fields say, such as a share
    /// within its bounds or a number at least 1. Nothing is checked unless its kind or type says
    /// otherwise.
    ///
    /// # Errors
    /// `FactoryError::InvalidParams` naming the parameter that is not what it should be.
    fn check(&self) -> FactoryResult<()> {
        Ok(())
    }
}

/// The parameters of what takes none, a component kind that declares none or a backend: an object
/// without fields, so that a misspelt one is refused rather than ignored.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoParams {}

impl Params for NoParams {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn params_left_out_give_the_defaults() {
        #[derive(Debug, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct LimitParams {
            #[serde(default)]
            limit: u32,
        }
        impl Params for LimitParams {}
        assert_eq!(LimitParams::read(&Value::Null).unwrap().limit, 0, "left out: all defaults");
        assert_eq!(LimitParams::read(&json!({ "limit": 3 })).unwrap().limit, 3);
        let message = LimitParams::read(&json!({ "limti": 3 })).unwrap_err().to_string();
        assert!(
            message.starts_with(
                "invalid configuration: invalid parameter 'limti': unknown field `limti`"
            ),
            "{message}"
        );
        let message = LimitParams::read(&json!({ "limit": -1 })).unwrap_err().to_string();
        assert!(
            message.starts_with("invalid configuration: invalid parameter 'limit': invalid value"),
            "the parameter named: {message}"
        );
        assert!(
            LimitParams::read(&json!([3])).is_err(),
            "a list is not read by the order of the fields"
        );
    }

    #[test]
    fn a_parameter_without_a_value_is_refused_whether_it_may_be_left_out_or_not() {
        #[derive(Debug, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct TitleParams {
            #[serde(default)]
            title: Option<String>,
        }
        impl Params for TitleParams {}
        assert!(TitleParams::read(&json!({})).unwrap().title.is_none());
        let message = TitleParams::read(&json!({ "title": null })).unwrap_err().to_string();
        assert!(
            message.contains("invalid parameter 'title': it has no value"),
            "not taken as left out: {message}"
        );
    }
}
