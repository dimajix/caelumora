//! The arguments tools share (issue 111): the number of an entry, a classification asked for, a
//! text - each read as every argument is (`caelumora_api::operation::arguments`) -, and the
//! parameters of a tool that reclassifies (`reclassify_parameters`).

use super::{ToolError, ToolResult};
use crate::prompt::NAMESPACE;
use caelumora_api::operation::{self, tool_text};
use caelumora_domain::confidentiality::{Classification, Compartment, Confidentiality};
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters, ValueSchema};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;

/// The parameter `id` of `tool`, which takes the number of an entry, e.g. a note to revoke, of its
/// call's `arguments`.
pub fn id_argument<T: DeserializeOwned>(
    tool: &OperationDescription,
    arguments: &Value,
) -> ToolResult<T> {
    #[derive(Deserialize)]
    struct Id<T> {
        id: T,
    }
    let Id { id } = operation::arguments(tool, arguments)?;
    Ok(id)
}

/// The parameters of a tool that reclassifies the entry numbered `id`: `id`, which the tool's own
/// text describes (`caelumora_api::operation::described`), and `level` and `compartments`,
/// described by the texts every such tool shares - what `classification_argument` reads.
///
/// # Errors
/// As `tool_text`.
pub fn reclassify_parameters(prompts: &PromptTexts) -> Result<Parameters, PromptError> {
    let shared = |key| tool_text(prompts, NAMESPACE, "reclassify", key, ());
    Ok(Parameters::new([
        Parameter::required("id").taking(ValueSchema::number()),
        Parameter::required("level").described(shared("level")?),
        Parameter::optional("compartments")
            .taking(ValueSchema::array(
                ValueSchema::string().described(shared("compartments.item")?),
            ))
            .described(shared("compartments")?),
    ]))
}

/// The parameters `level` and `compartments` of `tool`, which reclassifies something (issue 133),
/// of its call's `arguments`, as a classification. One that cannot be - a public one with
/// compartments - is the model's to correct.
pub fn classification_argument(
    tool: &OperationDescription,
    arguments: &Value,
) -> ToolResult<Classification> {
    #[derive(Deserialize)]
    struct Asked {
        level: Confidentiality,
        #[serde(default)]
        compartments: Vec<String>,
    }
    let Asked { level, compartments } = operation::arguments(tool, arguments)?;
    Classification::new(level, compartments.into_iter().map(Compartment::new))
        .map_err(|e| ToolError::InvalidParameter(e.to_string()))
}

/// The parameter `text` of `tool`, which notes or remembers something, of its call's
/// `arguments`, trimmed; an empty one is no text.
pub fn text_argument(tool: &OperationDescription, arguments: &Value) -> ToolResult<String> {
    #[derive(Deserialize)]
    struct Text {
        text: String,
    }
    let Text { text } = operation::arguments(tool, arguments)?;
    let text = text.trim();
    if text.is_empty() {
        return Err(ToolError::InvalidParameter("'text' must not be empty".to_string()));
    }
    Ok(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::value::operation_name::OperationName;
    use serde_json::json;

    /// The shared arguments are read as every argument is, and what does not fit is the model's
    /// to correct.
    #[test]
    fn the_shared_arguments_are_read_and_what_does_not_fit_is_the_models_to_correct() {
        let tool = OperationDescription::new(OperationName::fixed("write note"));
        let id: u32 = id_argument(&tool, &json!({ "id": 3 })).unwrap();
        assert_eq!(id, 3);
        let missing = id_argument::<u32>(&tool, &json!({})).unwrap_err();
        assert!(
            matches!(&missing, ToolError::InvalidParameter(m) if m.contains("`id`")),
            "serde names what is missing: {missing}"
        );
        assert_eq!(text_argument(&tool, &json!({ "text": "  tea " })).unwrap(), "tea", "trimmed");
        assert!(
            matches!(
                text_argument(&tool, &json!({ "text": " " })),
                Err(ToolError::InvalidParameter(_))
            ),
            "empty is no text"
        );
        let asked = json!({ "level": "public", "compartments": ["hr"] });
        assert!(
            matches!(classification_argument(&tool, &asked), Err(ToolError::InvalidParameter(_))),
            "a public classification takes no compartments"
        );
    }
}
