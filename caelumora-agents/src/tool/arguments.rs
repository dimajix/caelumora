//! How a tool reads the arguments of a call (issue 111): as the struct that names its parameters
//! (`arguments`), and the parameters tools share - the number of an entry, a classification asked
//! for, a text.

use super::{ToolError, ToolResult};
use caelumora_domain::confidentiality::{Classification, Compartment, Confidentiality};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

/// The arguments of a tool call read as `T`, the struct that names the
/// tool's parameters - the one way built-in tools read their parameters
/// (issue 111). Arguments that do not fit are the model's to correct:
/// `InvalidParameter` with serde's account of what is wrong ("missing field
/// `text`", "invalid type: …"). No arguments at all read as an empty object,
/// so that a tool whose parameters are all optional accepts them.
///
/// Beside it, a command reads its arguments by `caelumora_api::command::arguments` (issue 645),
/// which fails as a command does (`CommandError`) and may borrow its texts, since a command's
/// arguments are read by its parameters and are never missing; this one reads owned values, as a
/// call's arguments are kept beyond the read, and takes a model's missing arguments as none.
/// Step 2 of issue 645 makes them one, with the error of an operation.
pub fn arguments<T: DeserializeOwned>(params: &Value) -> ToolResult<T> {
    let empty = Value::Object(Default::default());
    let params = if params.is_null() { &empty } else { params };
    T::deserialize(params).map_err(|e| ToolError::InvalidParameter(e.to_string()))
}

/// The parameter `id` of a tool that takes the number of an entry, e.g. a
/// note to revoke.
pub fn id_argument<T: DeserializeOwned>(params: &Value) -> ToolResult<T> {
    #[derive(Deserialize)]
    struct Id<T> {
        id: T,
    }
    let Id { id } = arguments(params)?;
    Ok(id)
}

/// The parameters `level` and `compartments` of a tool that reclassifies
/// something (issue 133), as a classification. One that cannot be - a
/// public one with compartments - is the model's to correct.
pub fn classification_argument(params: &Value) -> ToolResult<Classification> {
    #[derive(Deserialize)]
    struct Asked {
        level: Confidentiality,
        #[serde(default)]
        compartments: Vec<String>,
    }
    let Asked { level, compartments } = arguments(params)?;
    Classification::new(level, compartments.into_iter().map(Compartment::new))
        .map_err(|e| ToolError::InvalidParameter(e.to_string()))
}

/// The parameter `text` of a tool that notes or remembers something,
/// trimmed; an empty one is no text.
pub fn text_argument(params: &Value) -> ToolResult<String> {
    #[derive(Deserialize)]
    struct Text {
        text: String,
    }
    let Text { text } = arguments(params)?;
    let text = text.trim();
    if text.is_empty() {
        return Err(ToolError::InvalidParameter("'text' must not be empty".to_string()));
    }
    Ok(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn arguments_are_read_as_a_struct_and_what_does_not_fit_is_the_models_to_correct() {
        #[derive(Deserialize, Debug)]
        struct Note {
            text: String,
            #[serde(default)]
            channel: Option<String>,
        }
        #[derive(Deserialize, Debug)]
        struct Optional {
            #[serde(default)]
            channel: Option<String>,
        }

        let note: Note =
            arguments(&json!({ "text": "hello", "extra": 1 })).expect("unknown fields are ignored");
        assert_eq!((note.text.as_str(), note.channel), ("hello", None));
        let Optional { channel } =
            arguments(&Value::Null).expect("no arguments are an empty object");
        assert!(channel.is_none());

        let missing = arguments::<Note>(&json!({})).unwrap_err();
        assert!(
            matches!(&missing, ToolError::InvalidParameter(m) if m.contains("`text`")),
            "serde names what is missing: {missing}"
        );
        let wrong = arguments::<Note>(&json!({ "text": 5 })).unwrap_err();
        assert!(
            matches!(&wrong, ToolError::InvalidParameter(m) if m.contains("invalid type")),
            "{wrong}"
        );
        let id: u32 = id_argument(&json!({ "id": 3 })).unwrap();
        assert_eq!(id, 3);
        assert_eq!(text_argument(&json!({ "text": "  tea " })).unwrap(), "tea", "trimmed");
        assert!(
            matches!(text_argument(&json!({ "text": " " })), Err(ToolError::InvalidParameter(_))),
            "empty is no text"
        );
    }
}
