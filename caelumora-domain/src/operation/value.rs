//! The schema of a value an operation takes (issue 645): its type and description, and of an
//! object or an array what it holds, as JSON Schema writes it for a model (`ValueSchema`) - built,
//! described by the texts of the prompt catalogue, or read of a JSON Schema a remote side gives -,
//! and the language a string is written in (`ArgumentLanguage`).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::ptr;

/// What the value of a parameter is (issue 645): its type and description, and of an object or an
/// array what it holds, as JSON Schema writes it for a model. An operation's own parameters are
/// `Parameters`, each taking one of these.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ValueSchema {
    Object {
        properties: HashMap<String, ValueSchema>,
        // Left out when empty, so it must be read as empty when missing.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        required: Vec<String>,
    },
    String {
        #[serde(skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        /// The language the value is written in, if it is one (issue 247): what a rule derived
        /// from a call compares it by. The model is not told of it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<ArgumentLanguage>,
    },
    Number {
        #[serde(skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
    Array {
        items: Box<ValueSchema>,
        #[serde(skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
    Boolean {
        #[serde(skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
}

/// How many references a reading of a JSON Schema follows in all
/// (`ValueSchema::from_json_schema`): definitions that refer to each other are read again on
/// every way to them, which a document of many could make without end.
const MAX_REFERENCES: usize = 1000;

/// One reading of a JSON Schema into `ValueSchema` (`ValueSchema::from_json_schema`): the
/// document its references point into, the schemas on the way to what is read - so that one of
/// them again is cut, as a reference back -, and how many references it may follow yet.
struct SchemaReading<'a> {
    document: &'a Value,
    following: Vec<&'a Value>,
    left: usize,
}

impl<'a> SchemaReading<'a> {
    /// The value `schema` describes, `written` - a description written where it is referred to -
    /// in the place of its own.
    fn of(&mut self, schema: &'a Value, written: Option<&str>) -> ValueSchema {
        let Some(obj) = schema.as_object() else {
            return ValueSchema::unrecognized(written.map(str::to_string));
        };
        if let Some(reference) = obj.get("$ref").and_then(Value::as_str) {
            let written = written.or_else(|| obj.get("description").and_then(Value::as_str));
            let target = reference.strip_prefix('#').and_then(|p| self.document.pointer(p));
            let back = |target: &&Value| self.following.iter().any(|on| ptr::eq(*on, *target));
            let Some(target) = target.filter(|target| !back(target) && self.left > 0) else {
                return ValueSchema::unrecognized(ValueSchema::description_of(obj, written));
            };
            self.left -= 1;
            self.following.push(target);
            let read = self.of(target, written);
            self.following.pop();
            return read;
        }
        let description = ValueSchema::description_of(obj, written);
        match ValueSchema::type_of(obj) {
            Some("object") => {
                let properties = obj
                    .get("properties")
                    .and_then(Value::as_object)
                    .map(|props| props.iter().map(|(k, v)| (k.clone(), self.of(v, None))).collect())
                    .unwrap_or_default();
                let required = obj
                    .get("required")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                ValueSchema::Object { properties, required }
            }
            Some("array") => {
                let items = obj
                    .get("items")
                    .filter(|items| items.is_object())
                    .map(|items| self.of(items, None))
                    .unwrap_or_else(|| ValueSchema::string().described("Array item"));
                ValueSchema::Array { items: Box::new(items), description }
            }
            Some("string") => ValueSchema::String { description, language: None },
            Some("number") | Some("integer") => ValueSchema::Number { description },
            Some("boolean") => ValueSchema::Boolean { description },
            _ => ValueSchema::unrecognized(description),
        }
    }
}

/// A language an argument of a tool is written in (issue 247), whose meaning a pattern cannot
/// tell: a rule compares it as the language reads it (`ArgumentMatcher`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArgumentLanguage {
    /// A bash command line.
    Shell,
}

/// The value of a parameter: built as a schema - of which type, and for an object which properties
/// there are and which are required -, and described apart from it (issue 57): one by one
/// (`described`), or all it holds by their paths, from where the texts of a tool are kept
/// (`describe`); or read, descriptions included, of a JSON Schema a remote side gives
/// (`from_json_schema`).
impl ValueSchema {
    pub fn string() -> Self {
        Self::String { description: None, language: None }
    }

    /// A string that is a bash command line.
    pub fn shell() -> Self {
        Self::String { description: None, language: Some(ArgumentLanguage::Shell) }
    }

    pub fn number() -> Self {
        Self::Number { description: None }
    }

    pub fn boolean() -> Self {
        Self::Boolean { description: None }
    }

    pub fn array(items: ValueSchema) -> Self {
        Self::Array { items: Box::new(items), description: None }
    }

    pub fn object(
        properties: impl IntoIterator<Item = (impl Into<String>, ValueSchema)>,
        required: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self::Object {
            properties: properties.into_iter().map(|(k, v)| (k.into(), v)).collect(),
            required: required.into_iter().map(|s| s.into()).collect(),
        }
    }

    /// The value `schema` describes - a JSON Schema, as MCP and OpenAPI write a tool's input
    /// (issue 252) -, its references (`$ref`) resolved in `document`: the JSON Schema of an MCP
    /// tool's input itself, the whole document of an OpenAPI service. As well as they can be: an
    /// object by its properties and what of them is required, a string, a number or an integer, an
    /// array and a boolean by their `type` - one of a list beside `"null"` -, each but the object
    /// with its `description`, followed by the values of its `enum` and its `pattern`, so that the
    /// model learns what a value may be; a description written beside a reference takes the place
    /// of the one where it points, not of those. A schema that is no object, has no `type` among
    /// these (`oneOf`, several types), or refers to what `document` does not hold - a fragment is
    /// read as written, not percent-decoded -, back to where it began, or past
    /// `MAX_REFERENCES` followed in all, becomes a string with its own description, or else one
    /// described as unrecognized, since `ValueSchema` models no more of JSON Schema; the
    /// entries of an array whose `items` is no schema, strings described as such.
    pub fn from_json_schema(schema: &Value, document: &Value) -> Self {
        let mut reading = SchemaReading { document, following: vec![schema], left: MAX_REFERENCES };
        reading.of(schema, None)
    }

    /// The one type `obj` names: its `type`, or the one of a list of them beside `"null"`, which
    /// says that a value may be missing; `None` for none, or several.
    fn type_of(obj: &Map<String, Value>) -> Option<&str> {
        match obj.get("type")? {
            Value::String(name) => Some(name),
            Value::Array(names) => {
                let mut named = names.iter().filter_map(Value::as_str).filter(|n| *n != "null");
                let first = named.next();
                named.next().map_or(first, |_| None)
            }
            _ => None,
        }
    }

    /// What `obj` says of its value: `written` - a description written where it is referred to -
    /// or else its own `description`, ended as a sentence, then the values of its `enum` and its
    /// `pattern`; `None` where there is none of them.
    fn description_of(obj: &Map<String, Value>, written: Option<&str>) -> Option<String> {
        let text = written.or_else(|| obj.get("description").and_then(Value::as_str)).map(|text| {
            let text = text.trim_end();
            match text.ends_with(['.', '!', '?', ':']) {
                true => text.to_string(),
                false => format!("{text}."),
            }
        });
        let values = obj.get("enum").and_then(Value::as_array).map(|values| {
            let values: Vec<String> = values
                .iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                .collect();
            format!("One of: {}.", values.join(", "))
        });
        let pattern = obj.get("pattern").and_then(Value::as_str).map(|p| format!("Matching: {p}"));
        let parts: Vec<String> = [text, values, pattern].into_iter().flatten().collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    }

    /// A string, as what is not recognized is offered: with `description`, or described as
    /// unrecognized.
    fn unrecognized(description: Option<String>) -> Self {
        let description =
            description.unwrap_or_else(|| "Unrecognized parameter schema".to_string());
        Self::String { description: Some(description), language: None }
    }

    /// The value, described by `text`. An object has no description of its own - what it holds is
    /// described - and stays as it is.
    pub fn described(mut self, text: impl Into<String>) -> Self {
        if let Some(description) = self.description_mut() {
            *description = Some(text.into());
        }
        self
    }

    /// Describes every value below `path` that is not described yet by
    /// what `text` answers for its path: `<path>.<name>` for a property of an object, the path of a
    /// list for each of its entries' properties if they are objects, and
    /// `<path>.item` for an entry otherwise -
    /// `ask_user.questions.choices.label`, `ask_user.ask.item`. One
    /// described already (`described`) keeps its description: a text that
    /// several tools share.
    ///
    /// # Errors
    /// The first error `text` answers.
    fn describe<E>(
        &mut self,
        path: &str,
        text: &mut impl FnMut(&str) -> Result<String, E>,
    ) -> Result<(), E> {
        match self {
            ValueSchema::Object { properties, .. } => {
                for (name, property) in properties {
                    let path = format!("{path}.{name}");
                    property.describe_at(&path, text)?;
                }
                Ok(())
            }
            ValueSchema::Array { items, .. } => match items.as_mut() {
                ValueSchema::Object { .. } => items.describe(path, text),
                item => item.describe_at(&format!("{path}.item"), text),
            },
            _ => Ok(()),
        }
    }

    /// Describes this value by the text of `path` unless it is described, and what it holds below
    /// it.
    pub(super) fn describe_at<E>(
        &mut self,
        path: &str,
        text: &mut impl FnMut(&str) -> Result<String, E>,
    ) -> Result<(), E> {
        if let Some(description @ None) = self.description_mut() {
            *description = Some(text(path)?);
        }
        self.describe(path, text)
    }

    /// Its description, `None` for an object, which has none.
    fn description_mut(&mut self) -> Option<&mut Option<String>> {
        match self {
            ValueSchema::Object { .. } => None,
            ValueSchema::String { description, .. }
            | ValueSchema::Number { description }
            | ValueSchema::Array { description, .. }
            | ValueSchema::Boolean { description } => Some(description),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_parameter_is_described_by_its_path() {
        let choice = ValueSchema::object([("label", ValueSchema::string())], ["label"]);
        let question = ValueSchema::object(
            [("header", ValueSchema::string()), ("choices", ValueSchema::array(choice))],
            ["header"],
        );
        let mut value = ValueSchema::object(
            [
                ("questions", ValueSchema::array(question)),
                ("ask", ValueSchema::array(ValueSchema::string())),
                ("all", ValueSchema::boolean()),
                ("level", ValueSchema::string().described("shared")),
            ],
            ["questions"],
        );
        let mut asked = Vec::new();
        value
            .describe("ask_user", &mut |path: &str| -> Result<String, ()> {
                asked.push(path.to_string());
                Ok(format!("<{path}>"))
            })
            .unwrap();
        asked.sort();
        assert_eq!(
            asked,
            [
                "ask_user.all",
                "ask_user.ask",
                "ask_user.ask.item",
                "ask_user.questions",
                "ask_user.questions.choices",
                "ask_user.questions.choices.label",
                "ask_user.questions.header",
            ],
            "a list of objects is described by its own path and its entries' properties; of other entries by `.item`"
        );
        let described = serde_json::to_value(&value).unwrap();
        assert_eq!(
            described["properties"]["questions"]["items"]["properties"]["choices"]["items"]
                ["properties"]["label"]["description"],
            "<ask_user.questions.choices.label>"
        );
        assert_eq!(described["properties"]["ask"]["items"]["description"], "<ask_user.ask.item>");
        assert_eq!(
            described["properties"]["level"]["description"], "shared",
            "one described already keeps its description"
        );

        let failed = ValueSchema::object([("a", ValueSchema::string())], ["a"])
            .describe("t", &mut |path: &str| Err(path.to_string()));
        assert_eq!(failed, Err("t.a".to_string()), "the first text that cannot be had");
    }

    #[test]
    fn a_parameter_is_described_one_by_one_and_an_object_has_no_description() {
        assert_eq!(
            ValueSchema::string().described("a channel"),
            ValueSchema::String { description: Some("a channel".to_string()), language: None }
        );
        let object = ValueSchema::object([("a", ValueSchema::number())], ["a"]);
        assert_eq!(object.clone().described("ignored"), object);
    }

    #[test]
    fn an_object_without_required_properties_is_read_back_as_written() {
        let value = ValueSchema::Object {
            properties: HashMap::from([(
                "channel".to_string(),
                ValueSchema::string().described("a channel"),
            )]),
            required: Vec::new(),
        };
        let json = serde_json::to_string(&value).unwrap();
        assert!(!json.contains("required"), "an empty list is left out");
        assert_eq!(serde_json::from_str::<ValueSchema>(&json).unwrap(), value);
    }

    #[test]
    fn boolean_and_array_round_trip_through_json() {
        let value = ValueSchema::object(
            vec![
                ("enabled", ValueSchema::boolean().described("Whether the feature is enabled")),
                (
                    "tags",
                    ValueSchema::array(ValueSchema::string().described("A tag"))
                        .described("List of tags"),
                ),
            ],
            vec!["enabled"],
        );

        let json = serde_json::to_value(&value).unwrap();
        let round_tripped: ValueSchema = serde_json::from_value(json).unwrap();
        assert_eq!(value, round_tripped);

        match round_tripped {
            ValueSchema::Object { properties, .. } => {
                assert!(matches!(properties.get("enabled"), Some(ValueSchema::Boolean { .. })));
                assert!(matches!(properties.get("tags"), Some(ValueSchema::Array { .. })));
            }
            _ => panic!("Expected Object"),
        }
    }

    #[test]
    fn schema_conversion_recognizes_basic_types() {
        let schema = json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Search query" },
                "limit": { "type": "number" },
                "verbose": { "type": "boolean" },
                "tags": { "type": "array", "items": { "type": "string" } }
            },
            "required": ["query"]
        });

        let value = ValueSchema::from_json_schema(&schema, &schema);
        match value {
            ValueSchema::Object { properties, required } => {
                assert_eq!(required, vec!["query".to_string()]);
                assert!(matches!(properties.get("query"), Some(ValueSchema::String { .. })));
                assert!(matches!(properties.get("limit"), Some(ValueSchema::Number { .. })));
                assert!(matches!(properties.get("verbose"), Some(ValueSchema::Boolean { .. })));
                assert!(matches!(properties.get("tags"), Some(ValueSchema::Array { .. })));
            }
            _ => panic!("Expected Object"),
        }
    }

    #[test]
    fn schema_conversion_falls_back_to_string_for_unrecognized_schema() {
        let schema = json!({ "oneOf": [{ "type": "string" }, { "type": "number" }] });
        let value = ValueSchema::from_json_schema(&schema, &schema);
        assert!(matches!(value, ValueSchema::String { .. }));
    }

    /// Issue 252: a reference is read where it points - into the schema itself, as MCP writes
    /// it, or into the whole document, as OpenAPI does -, a description written beside it in the
    /// place of the one there but not of its allowed values; one that points nowhere, to what is no
    /// schema, or back to where it began, is cut.
    #[test]
    fn references_are_read_where_they_point_and_cut_where_they_lead_back() {
        let schema = json!({
            "type": "object",
            "properties": {
                "owner": { "$ref": "#/$defs/user" },
                "mode": { "$ref": "#/$defs/mode", "description": "How it runs" },
                "slashed": { "$ref": "#/$defs/a~1b" },
                "lost": { "$ref": "#/$defs/missing" },
                "far": { "$ref": "https://example.com/schema" },
                "plain": { "$ref": "#/$defs/plain" },
                "itself": { "$ref": "#" }
            },
            "$defs": {
                "user": { "type": "string", "description": "Who owns it" },
                "mode": { "type": "string", "enum": ["fast", "safe"], "description": "The mode" },
                "a/b": { "type": "boolean" },
                "plain": "no schema"
            }
        });
        let ValueSchema::Object { properties, .. } =
            ValueSchema::from_json_schema(&schema, &schema)
        else {
            panic!("an object");
        };
        let unrecognized = ValueSchema::string().described("Unrecognized parameter schema");
        assert_eq!(properties["owner"], ValueSchema::string().described("Who owns it."));
        assert_eq!(
            properties["mode"],
            ValueSchema::string().described("How it runs. One of: fast, safe."),
            "the description beside it, the values where it points"
        );
        assert_eq!(properties["slashed"], ValueSchema::boolean(), "a pointer's escapes read");
        assert_eq!(properties["lost"], unrecognized);
        assert_eq!(properties["far"], unrecognized, "only into the document");
        assert_eq!(properties["plain"], unrecognized, "no schema");
        assert_eq!(properties["itself"], unrecognized, "back to the schema itself");

        let document = json!({ "components": { "schemas": {
            "Timesheet": { "type": "object", "properties": {
                "project": { "type": "integer", "description": "Project ID" },
                "next": { "$ref": "#/components/schemas/Link" }
            } },
            "Link": { "type": "object", "properties": {
                "to": { "$ref": "#/components/schemas/Timesheet" }
            } }
        } } });
        let body = &document["components"]["schemas"]["Timesheet"];
        let link = ValueSchema::object([("to", unrecognized.clone())], Vec::<String>::new());
        let expected = ValueSchema::object(
            [("project", ValueSchema::number().described("Project ID.")), ("next", link)],
            Vec::<String>::new(),
        );
        assert_eq!(
            ValueSchema::from_json_schema(body, &document),
            expected,
            "of the document, cut where two definitions lead back to each other"
        );
    }

    /// Issue 252: definitions that refer to each other are read again on every way to them, which
    /// is bounded: a reading follows at most `MAX_REFERENCES` references.
    #[test]
    fn a_reading_follows_a_bounded_number_of_references() {
        // Each definition refers twice to the next: 2^30 ways to the last.
        let defs: Map<String, Value> = (0..30)
            .map(|n| {
                let next = json!({ "$ref": format!("#/$defs/d{}", n + 1) });
                let schema = json!({ "type": "object", "properties": { "a": next, "b": next } });
                (format!("d{n}"), schema)
            })
            .collect();
        let schema = json!({ "$ref": "#/$defs/d0", "$defs": defs });
        let read = ValueSchema::from_json_schema(&schema, &schema);
        assert!(matches!(read, ValueSchema::Object { .. }), "read as far as it may follow");
    }

    /// Issue 252: a type beside `"null"` is the type, allowed values are told the model, and an
    /// array whose `items` is no schema holds strings - as Kimai writes its lists of ids.
    #[test]
    fn a_type_of_a_list_allowed_values_and_items_that_are_no_schema_are_read_as_well_as_they_can() {
        let schema = json!({
            "type": "object",
            "properties": {
                "name": { "type": ["string", "null"], "description": "Its name" },
                "either": { "type": ["string", "integer"] },
                "order": { "type": "string", "enum": ["ASC", "DESC"], "description": "The order." },
                "user": { "type": "string", "pattern": "\\d+|all" },
                "users[]": { "type": "array", "items": [] }
            }
        });
        let ValueSchema::Object { properties, .. } =
            ValueSchema::from_json_schema(&schema, &schema)
        else {
            panic!("an object");
        };
        assert_eq!(properties["name"], ValueSchema::string().described("Its name."));
        let unrecognized = ValueSchema::string().described("Unrecognized parameter schema");
        assert_eq!(properties["either"], unrecognized, "several types");
        let order = ValueSchema::string().described("The order. One of: ASC, DESC.");
        assert_eq!(properties["order"], order);
        assert_eq!(properties["user"], ValueSchema::string().described("Matching: \\d+|all"));
        let items = ValueSchema::string().described("Array item");
        assert_eq!(properties["users[]"], ValueSchema::array(items));
    }
}
