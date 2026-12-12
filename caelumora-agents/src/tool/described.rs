//! How a tool is described by the texts of the prompt catalogue (issue 57): its texts
//! (`tool_text`), its description and those of its parameters (`described`), and the parameters
//! every tool that reclassifies shares (`reclassify_parameters`).

use crate::prompt::NAMESPACE;
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::operation::ValueSchema;
use caelumora_domain::operation::{Parameter, Parameters};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use serde::Serialize;

/// The text `key` of `prompts` about the tools the component kind `kind`
/// offers (issue 57), among the texts of `namespace` - the agents' or a
/// plugin's -, rendered with `values`: `description` that of its tool set,
/// `<tool>` that of a tool, `<tool>.<path>` that of a parameter
/// (`Parameters::describe`), any other a text a tool's result gives. The
/// texts of tools are rendered once, when their component is made.
///
/// # Errors
/// `PromptError` if the catalogue has no such text, or it cannot be
/// rendered with `values`.
pub fn tool_text(
    prompts: &PromptTexts,
    namespace: &str,
    kind: &str,
    key: &str,
    values: impl Serialize,
) -> Result<String, PromptError> {
    prompts.render(&format!("{namespace}.tools.{kind}.{key}"), values)
}

/// `tool`, one of the component kind `kind`, with its instructions and the descriptions of its
/// parameters not described yet from the texts of `namespace` in `prompts`, rendered with `values`
/// (`tool_text`) - each found by the name a model is offered it by
/// (`OperationDescription::tool_name`), as the catalogue keeps them.
///
/// # Errors
/// As `tool_text`, for the first text that cannot be had.
pub fn described(
    prompts: &PromptTexts,
    namespace: &str,
    kind: &str,
    mut tool: OperationDescription,
    values: impl Serialize,
) -> Result<OperationDescription, PromptError> {
    let name = tool.tool_name();
    tool.instructions = Some(tool_text(prompts, namespace, kind, &name, &values)?);
    tool.parameters
        .describe(&name, &mut |path| tool_text(prompts, namespace, kind, path, &values))?;
    Ok(tool)
}

/// The parameters of a tool that reclassifies the entry numbered `id`:
/// `id`, which the tool's own text describes (`described`), and `level`
/// and `compartments`, described by the texts every such tool shares.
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
