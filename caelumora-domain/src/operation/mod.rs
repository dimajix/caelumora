//! What an operation is, what it takes, who may invoke it and invoked a call of it, and what it
//! declares of its calls - who sees them, how they are shown, what they touch (issue 645): one
//! description for a tool and a command alike (`OperationDescription`, `description`), its
//! parameters, in the order a line gives them, each with what a person types and a model is told of
//! it, who may invoke it (`Invokers`) and the `Invoker` of a call; who sees its calls
//! (`visibility`), how they are shown (`presentation`), what a call reads and writes (`access`,
//! issue 667).
//!
//! A tool is offered to a model as one object of its parameters (`Parameters::schema`); a command
//! is typed by a person as a line, its parameters in their order, a keyword before one that has it
//! (`Parameters::usage`), and read by them into the object a model would give
//! (`Parameters::read_line`), or refused with why (`LineError`). What a parameter's value is - its
//! type and description, nested values included - is a `ValueSchema` (`value`); what a frontend
//! may complete it from is its `ParameterKind`. Who may invoke it are its `Invokers`, who invoked a
//! call of it its `Invoker`.

mod access;
mod description;
mod invoker;
mod presentation;
mod value;
mod visibility;

pub use access::{Access, AccessMode, Accesses, ResourcePattern};
pub use description::{told_apart, LeftOut, OperationDescription, ToldApart};
pub use invoker::{Invoker, Invokers};
pub use presentation::CallPresentation;
pub use value::{ArgumentLanguage, ValueSchema};
pub use visibility::CallVisibility;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};

/// What an operation takes, in the order a line gives it (issue 645): a tool's parameters, offered
/// to its model as one object (`schema`), and a command's, typed in a line (`usage`) and read from
/// it (`read_line`). None unless given.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Parameters(Vec<Parameter>);

impl Parameters {
    /// The parameters `parameters`, in their order.
    pub fn new(parameters: impl IntoIterator<Item = Parameter>) -> Self {
        Self(parameters.into_iter().collect())
    }

    /// The parameters of the object a JSON Schema describes - as MCP and OpenAPI write a tool's
    /// input -, read as `ValueSchema::from_json_schema` reads a value, its references resolved
    /// in `document`: each property of the object, in the order of its name, required where the
    /// object says so. A schema of anything but an object takes none, since what a model gives a
    /// call is an object; a name the object's `required` lists without a property of its is left
    /// out, since a model is offered the parameters alone (`schema`).
    pub fn from_json_schema(schema: &Value, document: &Value) -> Self {
        match ValueSchema::from_json_schema(schema, document) {
            ValueSchema::Object { properties, required } => {
                let mut properties: Vec<(String, ValueSchema)> = properties.into_iter().collect();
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
    pub fn schema(&self) -> ValueSchema {
        let properties = self.0.iter().map(|p| (p.name.clone(), p.value.clone()));
        let required = self.0.iter().filter(|p| p.required).map(|p| p.name.clone());
        ValueSchema::object(properties, required.collect::<Vec<_>>())
    }

    /// Describes every parameter not described yet, and what it holds, by what `text` answers for
    /// its path: `<path>.<name>` for a parameter, below it as `ValueSchema::describe` describes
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
            ValueSchema::String { language, .. } => *language,
            _ => None,
        }
    }

    /// The argument object the rest of a line gives (issue 645), as a model gives a call's: each
    /// parameter in its order, by its name. One a keyword introduces is given where the keyword
    /// stands as a word, and the parameter before it takes what comes before the keyword's last
    /// such place - so that what it names may hold the keyword; another followed by a parameter
    /// takes one word; the last takes the rest of the line, since what it names may hold spaces.
    /// A value is a string as it is written, a number or a boolean read as one where its parameter
    /// takes it; a parameter not given is left out. Nothing beyond splitting the line: what a value
    /// names - whom, which channel - is the operation's to find.
    ///
    /// # Errors
    /// `LineError` if the line gives arguments to an operation that takes none, leaves out one it
    /// requires, or gives a value its parameter does not take.
    pub fn read_line(&self, line: &str) -> Result<Value, LineError> {
        let mut rest = line.trim();
        if self.0.is_empty() && !rest.is_empty() {
            return Err(LineError::NoneTaken);
        }
        let missing = || LineError::Missing(self.usage().unwrap_or_default());
        let mut arguments = Map::new();
        for (index, parameter) in self.0.iter().enumerate() {
            if let Some(keyword) = &parameter.keyword {
                match word_after(rest, keyword) {
                    Some(after) => rest = after,
                    None if parameter.required => return Err(missing()),
                    None => continue,
                }
            }
            let (taken, after) = match self.takes(index) {
                Takes::Rest => (rest, ""),
                Takes::UpTo(keyword) => match last_word_at(rest, keyword) {
                    Some(at) => (rest[..at].trim_end(), &rest[at..]),
                    None => (rest, ""),
                },
                Takes::Word => match rest.split_once(char::is_whitespace) {
                    Some((word, after)) => (word, after.trim_start()),
                    None => (rest, ""),
                },
            };
            rest = after;
            match taken.is_empty() {
                true if parameter.required => return Err(missing()),
                true => {}
                false => {
                    arguments.insert(parameter.name.clone(), parameter.value_of(taken)?);
                }
            }
        }
        match rest.is_empty() {
            true => Ok(Value::Object(arguments)),
            false => Err(missing()),
        }
    }

    /// Whether a line can give `value` as the parameter `name`, as `read_line` reads it: a value
    /// its parameter takes, not empty, without whitespace around it, which `read_line` trims, and
    /// of one word where the parameter takes one (`takes`). One holding the keyword of the next
    /// parameter as a word a line gives only where that parameter follows. Not, for a parameter it
    /// does not have.
    pub fn line_gives(&self, name: &str, value: &str) -> bool {
        let Some(at) = self.0.iter().position(|parameter| parameter.name == name) else {
            return false;
        };
        let fits = match self.takes(at) {
            Takes::Word => !value.contains(char::is_whitespace),
            Takes::UpTo(_) | Takes::Rest => true,
        };
        fits && !value.is_empty() && value.trim() == value && self.0[at].value_of(value).is_ok()
    }

    /// How much of a line the parameter at `index` takes (`read_line`): one followed by a parameter
    /// a keyword introduces takes what comes before the keyword, another followed by a parameter
    /// one word, the last the rest of the line.
    fn takes(&self, index: usize) -> Takes<'_> {
        match self.0.get(index + 1) {
            None => Takes::Rest,
            Some(Parameter { keyword: Some(keyword), .. }) => Takes::UpTo(keyword),
            Some(_) => Takes::Word,
        }
    }
}

/// How much of a line a parameter takes (`Parameters::takes`).
enum Takes<'a> {
    /// One word.
    Word,
    /// What comes before the last place of the keyword, as a word.
    UpTo(&'a str),
    /// The rest of the line.
    Rest,
}

/// Where `word` stands last in `line` as a word between two others - whitespace of any kind before
/// and after it -, so that a word before it and one after it are given.
fn last_word_at(line: &str, word: &str) -> Option<usize> {
    let bounded = |at: usize| {
        let before = line[..at].chars().next_back().is_some_and(char::is_whitespace);
        let after = line[at + word.len()..].chars().next().is_some_and(char::is_whitespace);
        before && after
    };
    line.rmatch_indices(word).map(|(at, _)| at).find(|at| bounded(*at))
}

/// What follows `word` at the beginning of `line`, where it stands there as a word.
fn word_after<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let after = line.strip_prefix(word)?;
    match after.is_empty() || after.starts_with(char::is_whitespace) {
        true => Some(after.trim_start()),
        false => None,
    }
}

/// Why the rest of a line gives no arguments of an operation (`Parameters::read_line`), in words
/// for whoever typed it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LineError {
    /// The operation takes no arguments, and the line gives some.
    #[error("it takes no arguments")]
    NoneTaken,
    /// The line leaves out a parameter the operation requires: what it takes, as a line writes it.
    #[error("it takes {0}")]
    Missing(String),
    /// A value is not of the type its parameter takes.
    #[error("'{value}' is no {expected}, which <{name}> takes")]
    Mistyped { name: String, value: String, expected: &'static str },
    /// The parameter takes a list or an object, which a line does not write.
    #[error("<{0}> cannot be given in a line")]
    NotInALine(String),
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
    pub value: ValueSchema,
}

impl Parameter {
    /// The parameter `name` an operation cannot do without, taking a string.
    pub fn required(name: &str) -> Self {
        Self {
            name: name.to_string(),
            required: true,
            keyword: None,
            kind: ParameterKind::Text,
            value: ValueSchema::string(),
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
    pub fn taking(self, value: ValueSchema) -> Self {
        Self { value, ..self }
    }

    /// The parameter, described by `text` (`ValueSchema::described`).
    pub fn described(self, text: impl Into<String>) -> Self {
        Self { value: self.value.described(text), ..self }
    }

    /// Its value as `text`, written in a line, gives it: a string as it is, a number or a boolean
    /// read as one.
    ///
    /// # Errors
    /// `LineError::Mistyped` if `text` is no value of the type it takes; `NotInALine` if it takes a
    /// list or an object.
    fn value_of(&self, text: &str) -> Result<Value, LineError> {
        let mistyped = |expected| LineError::Mistyped {
            name: self.name.clone(),
            value: text.to_string(),
            expected,
        };
        match self.value {
            ValueSchema::String { .. } => Ok(Value::String(text.to_string())),
            ValueSchema::Number { .. } => serde_json::from_str::<Number>(text)
                .map(Value::Number)
                .map_err(|_| mistyped("number")),
            ValueSchema::Boolean { .. } => match text {
                "true" => Ok(Value::Bool(true)),
                "false" => Ok(Value::Bool(false)),
                _ => Err(mistyped("boolean")),
            },
            ValueSchema::Array { .. } | ValueSchema::Object { .. } => {
                Err(LineError::NotInALine(self.name.clone()))
            }
        }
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
            Parameter::optional("all").taking(ValueSchema::boolean()),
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

    /// Issue 645: a line is read by the parameters in their order - one followed by another takes
    /// a word, the last the rest of the line -, a parameter not given left out.
    #[test]
    fn a_line_gives_the_parameters_in_their_order() {
        let subagent =
            Parameters::new([Parameter::required("personality"), Parameter::required("brief")]);
        let read = subagent.read_line("  researcher  Find it, and  tell me. ").unwrap();
        assert_eq!(read, json!({ "personality": "researcher", "brief": "Find it, and  tell me." }));
        let wakeup = Parameters::new([Parameter::optional("agent")]);
        assert_eq!(wakeup.read_line(" ").unwrap(), json!({}), "not given, left out");
        assert_eq!(wakeup.read_line("@bob").unwrap(), json!({ "agent": "@bob" }));
    }

    /// Issue 645: a line gives a value as `read_line` reads it: one holding whitespace only to a
    /// parameter that takes more than one word - the last, or one a keyword's follows -, and only
    /// a value its parameter takes.
    #[test]
    fn a_line_gives_a_value_of_several_words_only_where_it_takes_them() {
        let subagent =
            Parameters::new([Parameter::required("personality"), Parameter::required("brief")]);
        assert!(subagent.line_gives("personality", "researcher"));
        assert!(!subagent.line_gives("personality", "research assistant"), "one word");
        assert!(subagent.line_gives("brief", "find it"), "the last, the rest");
        assert!(!subagent.line_gives("goal", "find"), "no such parameter");
        let create = Parameters::new([
            Parameter::required("personality"),
            Parameter::optional("name").introduced_by("as"),
        ]);
        assert!(create.line_gives("personality", "Team Lead"), "up to the keyword");
        assert!(!create.line_gives("personality", " "), "nothing given");
        assert!(!create.line_gives("personality", " Team Lead"), "trimmed as it is read");
        let typed = Parameters::new([
            Parameter::required("count").taking(ValueSchema::number()),
            Parameter::required("ask").taking(ValueSchema::array(ValueSchema::string())),
        ]);
        assert!(typed.line_gives("count", "3"));
        assert!(!typed.line_gives("count", "three"), "no value it takes");
        assert!(!typed.line_gives("ask", "this"), "a list, which a line does not write");
    }

    /// A parameter a keyword introduces is given after the keyword, and the one before it takes
    /// what comes before the keyword's last place as a word - so that it may hold the keyword.
    #[test]
    fn a_keyword_introduces_its_parameter() {
        let create = Parameters::new([
            Parameter::required("personality"),
            Parameter::optional("name").introduced_by("as"),
        ]);
        let read = |line| create.read_line(line).unwrap();
        assert_eq!(read("Reviewer as Bob"), json!({ "personality": "Reviewer", "name": "Bob" }));
        assert_eq!(
            read("Team as Code as Bob Smith"),
            json!({ "personality": "Team as Code", "name": "Bob Smith" })
        );
        assert_eq!(read("Reviewer"), json!({ "personality": "Reviewer" }), "no keyword, no name");
        assert_eq!(
            read("Reviewer as"),
            json!({ "personality": "Reviewer as" }),
            "nothing after it"
        );
        assert_eq!(
            read("Reviewer\tas\nBob"),
            json!({ "personality": "Reviewer", "name": "Bob" }),
            "whitespace of any kind around it"
        );
        assert_eq!(read("Reviewer asBob"), json!({ "personality": "Reviewer asBob" }), "no word");
    }

    /// Where the first parameter is a keyword's and optional, a line without the keyword gives it
    /// not, and what it says is too much; where an optional parameter stands before a keyword's,
    /// a line that begins with the keyword gives it the keyword - there is no word before it.
    #[test]
    fn a_keyword_is_found_only_where_it_stands_as_a_word_between_two() {
        let renamed = Parameters::new([Parameter::optional("to").introduced_by("as")]);
        assert_eq!(renamed.read_line("Bob").unwrap_err().to_string(), "it takes [as <to>]");
        let optional = Parameters::new([
            Parameter::optional("personality"),
            Parameter::optional("name").introduced_by("as"),
        ]);
        assert_eq!(optional.read_line("as Bob").unwrap(), json!({ "personality": "as Bob" }));
        let required = Parameters::new([
            Parameter::optional("personality"),
            Parameter::required("name").introduced_by("as"),
        ]);
        let refused = required.read_line("as Bob").unwrap_err();
        assert_eq!(refused.to_string(), "it takes [personality] as <name>");
    }

    /// A value is read as the type its parameter takes: a number or a boolean as one, which a
    /// value of another type is not.
    #[test]
    fn a_value_is_read_as_its_parameter_takes_it() {
        let parameters = Parameters::new([
            Parameter::required("count").taking(ValueSchema::number()),
            Parameter::optional("all").taking(ValueSchema::boolean()),
        ]);
        assert_eq!(parameters.read_line("3 true").unwrap(), json!({ "count": 3, "all": true }));
        assert_eq!(parameters.read_line("2.5").unwrap(), json!({ "count": 2.5 }));
        assert_eq!(
            parameters.read_line("three").unwrap_err().to_string(),
            "'three' is no number, which <count> takes"
        );
        assert_eq!(
            parameters.read_line("3 yes").unwrap_err().to_string(),
            "'yes' is no boolean, which <all> takes"
        );
        let listed = Parameters::new([
            Parameter::required("ask").taking(ValueSchema::array(ValueSchema::string()))
        ]);
        assert_eq!(
            listed.read_line("alice").unwrap_err(),
            LineError::NotInALine("ask".to_string())
        );
    }

    /// A line is refused where it gives arguments to what takes none, or leaves out a parameter
    /// that is required - with what is taken, as a line writes it.
    #[test]
    fn a_line_is_refused_where_it_does_not_fit_the_parameters() {
        assert_eq!(Parameters::default().read_line("  ").unwrap(), json!({}));
        let refused = Parameters::default().read_line("everyone").unwrap_err();
        assert_eq!(refused.to_string(), "it takes no arguments");
        let subagent =
            Parameters::new([Parameter::required("personality"), Parameter::required("brief")]);
        let missing = subagent.read_line("researcher").unwrap_err();
        assert_eq!(missing.to_string(), "it takes <personality> <brief>");
        let rename = Parameters::new([Parameter::required("to").introduced_by("as")]);
        assert_eq!(rename.read_line("Bob").unwrap_err().to_string(), "it takes as <to>");
        assert_eq!(rename.read_line("as Bob").unwrap(), json!({ "to": "Bob" }));
    }

    /// Each parameter is described by the text of its path, and what it holds below it; one
    /// described already keeps its text.
    #[test]
    fn the_parameters_are_described_by_their_paths() {
        let mut parameters = Parameters::new([
            Parameter::required("text"),
            Parameter::optional("ask")
                .taking(ValueSchema::array(ValueSchema::string()))
                .described("Whom"),
        ]);
        parameters.describe("ask_user", &mut |path| Ok::<_, ()>(format!("<{path}>"))).unwrap();
        let schema = serde_json::to_value(parameters.schema()).unwrap();
        assert_eq!(schema["properties"]["text"]["description"], "<ask_user.text>");
        assert_eq!(schema["properties"]["ask"]["description"], "Whom");
        assert_eq!(schema["properties"]["ask"]["items"]["description"], "<ask_user.ask.item>");
    }
}
