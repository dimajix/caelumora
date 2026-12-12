//! What an operation takes (issue 645): its parameters, in the order a line gives them, each with
//! what a person types and a model is told of it - one description for a tool and a command alike.
//!
//! A tool is offered to a model as one object of its parameters (`Parameters::schema`); a command
//! is typed by a person as a line, its parameters in their order, a keyword before one that has it
//! (`Parameters::usage`). What a parameter's value is - its type and description, nested values
//! included - is a `ToolParameters`; what a frontend may complete it from is its `ParameterKind`.

use crate::tool::{ArgumentLanguage, ToolParameters};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What an operation takes, in the order a line gives it (issue 645): a tool's parameters, offered
/// to its model as one object (`schema`), and a command's, typed in a line (`usage`). None unless
/// given.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Parameters(Vec<Parameter>);

impl Parameters {
    /// The parameters `parameters`, in their order.
    pub fn new(parameters: impl IntoIterator<Item = Parameter>) -> Self {
        Self(parameters.into_iter().collect())
    }

    /// The parameters of the object a JSON Schema describes - as MCP and OpenAPI write a tool's
    /// input -, read as `ToolParameters::from_json_schema` reads a value, its references resolved
    /// in `document`: each property of the object, in the order of its name, required where the
    /// object says so. A schema of anything but an object takes none, since what a model gives a
    /// call is an object; a name the object's `required` lists without a property of its is left
    /// out, since a model is offered the parameters alone (`schema`).
    pub fn from_json_schema(schema: &Value, document: &Value) -> Self {
        match ToolParameters::from_json_schema(schema, document) {
            ToolParameters::Object { properties, required } => {
                let mut properties: Vec<(String, ToolParameters)> =
                    properties.into_iter().collect();
                properties.sort_by(|(l, _), (r, _)| l.cmp(r));
                Self::new(properties.into_iter().map(|(name, value)| Parameter {
                    required: required.contains(&name),
                    value,
                    ..Parameter::optional(&name)
                }))
            }
            _ => Self::default(),
        }
    }

    /// Its parameters, in their order.
    pub fn iter(&self) -> impl Iterator<Item = &Parameter> {
        self.0.iter()
    }

    /// Whether the operation cannot do without one of them.
    pub fn any_required(&self) -> bool {
        self.0.iter().any(|parameter| parameter.required)
    }

    /// Them as a line writes them - `<personality> [as <name>]` (`Parameter::written`) -, `None`
    /// where it takes none.
    pub fn usage(&self) -> Option<String> {
        let written: Vec<String> = self.0.iter().map(Parameter::written).collect();
        (!written.is_empty()).then(|| written.join(" "))
    }

    /// Them as the one object a model is offered and gives a call: each a property of it, by its
    /// name, required where it is.
    pub fn schema(&self) -> ToolParameters {
        let properties = self.0.iter().map(|p| (p.name.clone(), p.value.clone()));
        let required = self.0.iter().filter(|p| p.required).map(|p| p.name.clone());
        ToolParameters::object(properties, required.collect::<Vec<_>>())
    }

    /// Describes every parameter not described yet, and what it holds, by what `text` answers for
    /// its path: `<path>.<name>` for a parameter, below it as `ToolParameters::describe` describes
    /// a value - `ask_user.questions.choices.label`. One described already keeps its description:
    /// a text that several tools share.
    ///
    /// # Errors
    /// The first error `text` answers.
    pub fn describe<E>(
        &mut self,
        path: &str,
        text: &mut impl FnMut(&str) -> Result<String, E>,
    ) -> Result<(), E> {
        for parameter in &mut self.0 {
            parameter.value.describe_at(&format!("{path}.{}", parameter.name), text)?;
        }
        Ok(())
    }

    /// The language the parameter `name` is written in, if it is a string written in one.
    pub fn language_of(&self, name: &str) -> Option<ArgumentLanguage> {
        match &self.0.iter().find(|parameter| parameter.name == name)?.value {
            ToolParameters::String { language, .. } => *language,
            _ => None,
        }
    }
}

/// A parameter of an operation (issues 583, 645): what it is called, whether it must be given, the
/// word that introduces it in a line, if one does - `as` of `/agent create <personality> [as
/// <name>]` -, what a frontend may complete it from, and what its value is. In a line, the last an
/// operation takes is the rest of it, since what it names may hold spaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parameter {
    /// What it is called: in a line's usage, where it is missing, and the property a model gives.
    pub name: String,
    /// Whether the operation cannot do without it.
    pub required: bool,
    /// The word it is introduced by in a line, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyword: Option<String>,
    /// What it takes, to complete it from; text unless named.
    #[serde(default, skip_serializing_if = "ParameterKind::is_text")]
    pub kind: ParameterKind,
    /// What its value is - its type and description -, as a model is told it: a string unless
    /// `taking` says otherwise.
    pub value: ToolParameters,
}

impl Parameter {
    /// The parameter `name` an operation cannot do without, taking a string.
    pub fn required(name: &str) -> Self {
        Self {
            name: name.to_string(),
            required: true,
            keyword: None,
            kind: ParameterKind::Text,
            value: ToolParameters::string(),
        }
    }

    /// The parameter `name` an operation does without, taking a string.
    pub fn optional(name: &str) -> Self {
        Self { required: false, ..Self::required(name) }
    }

    /// The parameter, introduced by `keyword`.
    pub fn introduced_by(self, keyword: &str) -> Self {
        Self { keyword: Some(keyword.to_string()), ..self }
    }

    /// The parameter, taking what `kind` names.
    pub fn of_kind(self, kind: ParameterKind) -> Self {
        Self { kind, ..self }
    }

    /// The parameter, its value what `value` says: its type and description.
    pub fn taking(self, value: ToolParameters) -> Self {
        Self { value, ..self }
    }

    /// The parameter, described by `text` (`ToolParameters::described`).
    pub fn described(self, text: impl Into<String>) -> Self {
        Self { value: self.value.described(text), ..self }
    }

    /// How it is written in a line's usage: `<name>` if it is required, `[name]` if not; with its
    /// keyword before it - `as <name>`, `[as <name>]`.
    fn written(&self) -> String {
        match (&self.keyword, self.required) {
            (None, true) => format!("<{}>", self.name),
            (None, false) => format!("[{}]", self.name),
            (Some(keyword), true) => format!("{keyword} <{}>", self.name),
            (Some(keyword), false) => format!("[{keyword} <{}>]", self.name),
        }
    }
}

/// What a parameter takes (issue 579): what a frontend may complete it from. How the operation
/// reads it is its own - one that takes someone takes a handle or a name alike (`named_one`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParameterKind {
    /// Anything written: nothing to complete it from.
    #[default]
    Text,
    /// A participant of the channel, by its handle.
    Participant,
    /// An agent taking part in the channel, by its handle: what a command acts on in the channel.
    Agent,
    /// An agent of the session, as `/agent list` shows it, by its handle: what a command acts on
    /// whether it takes part in the channel or not.
    SessionAgent,
    /// A channel of the session, by its name.
    Channel,
    /// A channel of the session the user takes part in, by its name: what a command acts on where
    /// the user is.
    JoinedChannel,
    /// A personality, by its name.
    Personality,
    /// A command or a group of commands, by its name.
    Command,
    /// A session of the terminal's directory, by its id.
    Session,
    /// A session template, by its name.
    Template,
}

impl ParameterKind {
    /// Whether it is text, which nothing completes - and is left out where a parameter is written
    /// down.
    fn is_text(&self) -> bool {
        *self == ParameterKind::Text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A parameter is written as it is required or not, its keyword before it.
    #[test]
    fn parameters_are_written_as_they_are_taken() {
        let create = Parameters::new([
            Parameter::required("personality"),
            Parameter::optional("name").introduced_by("as"),
        ]);
        assert_eq!(create.usage().as_deref(), Some("<personality> [as <name>]"));
        let written = |parameter: Parameter| parameter.written();
        assert_eq!(written(Parameter::optional("agent")), "[agent]");
        assert_eq!(written(Parameter::required("to").introduced_by("as")), "as <to>");
        assert_eq!(Parameters::default().usage(), None, "none taken");
    }

    /// Issue 579: what a parameter takes is told by its kind, and text - which nothing completes -
    /// is left out where it is written down, as it is read where it is missing.
    #[test]
    fn a_parameter_tells_what_it_takes_and_text_unless_named() {
        let channel = Parameter::optional("channel").of_kind(ParameterKind::Channel);
        let written = serde_json::to_value(&channel).unwrap();
        assert_eq!(written["kind"], "channel");
        assert_eq!(serde_json::from_value::<Parameter>(written).unwrap(), channel);
        let usage = Parameters::new([channel]).usage();
        assert_eq!(usage.as_deref(), Some("[channel]"), "its kind is not written in a usage");
        let text = serde_json::to_value(Parameter::required("name")).unwrap();
        assert!(text.get("kind").is_none(), "text is left out: {text}");
        assert_eq!(serde_json::from_value::<Parameter>(text).unwrap().kind, ParameterKind::Text);
    }

    /// Issue 645: a model is offered the parameters as one object, each a property of it, required
    /// where it is; they keep their order, which a line gives them in.
    #[test]
    fn a_model_is_offered_the_parameters_as_one_object() {
        let parameters = Parameters::new([
            Parameter::required("path").described("Where"),
            Parameter::optional("all").taking(ToolParameters::boolean()),
        ]);
        let schema = serde_json::to_value(parameters.schema()).unwrap();
        assert_eq!(
            schema,
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Where" },
                    "all": { "type": "boolean" },
                },
                "required": ["path"],
            })
        );
        let names: Vec<&str> = parameters.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["path", "all"]);
    }

    /// A JSON Schema's object gives a parameter of each property, by the order of their names,
    /// required where it says so; a schema of anything else none.
    #[test]
    fn a_json_schema_gives_the_properties_of_its_object() {
        let schema = json!({
            "type": "object",
            "properties": { "b": { "type": "number" }, "a": { "type": "string" } },
            "required": ["b"],
        });
        let read = Parameters::from_json_schema(&schema, &schema);
        let read: Vec<(&str, bool)> = read.iter().map(|p| (p.name.as_str(), p.required)).collect();
        assert_eq!(read, [("a", false), ("b", true)]);
        let string = json!({ "type": "string" });
        assert_eq!(Parameters::from_json_schema(&string, &string), Parameters::default());
    }

    /// Each parameter is described by the text of its path, and what it holds below it; one
    /// described already keeps its text.
    #[test]
    fn the_parameters_are_described_by_their_paths() {
        let mut parameters = Parameters::new([
            Parameter::required("text"),
            Parameter::optional("ask")
                .taking(ToolParameters::array(ToolParameters::string()))
                .described("Whom"),
        ]);
        parameters.describe("ask_user", &mut |path| Ok::<_, ()>(format!("<{path}>"))).unwrap();
        let schema = serde_json::to_value(parameters.schema()).unwrap();
        assert_eq!(schema["properties"]["text"]["description"], "<ask_user.text>");
        assert_eq!(schema["properties"]["ask"]["description"], "Whom");
        assert_eq!(schema["properties"]["ask"]["items"]["description"], "<ask_user.ask.item>");
    }
}
