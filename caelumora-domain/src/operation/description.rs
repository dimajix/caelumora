//! What an operation says of itself (issue 645): `OperationDescription`, one for a tool and a
//! command alike - its name and short forms, its texts for a person and for a model, what it takes,
//! and how its calls are approved, shown and classified.

use super::{Accesses, CallPresentation, CallVisibility, Invokers, Parameters};
use crate::confidentiality::Classification;
use crate::tool::ToolCall;
use crate::value::operation_name::OperationName;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::iter;
use std::ops::Not;
use uuid::Uuid;

/// An operation as it is offered (issue 645): to a model as a tool - by `tool_name`, told
/// `told_a_model` -, to a person as a command - by its name and its short forms, told its `summary`
/// (`help_line`). What a backend sends a model is its tool name, its text and its parameters; the
/// rest it is not told. The record of what a model was offered keeps all of it, as it was then
/// (issues 137, 194).
///
/// Of its two texts at least one is meant to be set: the `summary` of a command, the
/// `instructions` of a tool, both where it is offered to both. Each surface is told the other's
/// where its own is missing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OperationDescription {
    /// Its words, from its group to itself (`channel list`), as a person types it; a model is
    /// offered them joined by `_` (`tool_name`).
    pub name: OperationName,
    /// The other names a line finds it by, its short forms (issue 560); none unless named. What is
    /// recorded of it is its `name`, whichever it was issued by.
    #[serde(default)]
    pub aliases: Vec<OperationName>,
    /// What it does in one sentence, for a person: in `/help`, in completion, in the web UI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// What a model is told of it - what it does, when to use it -, from the texts of the prompt
    /// catalogue in the variant of the agent's model (issue 57), or as a remote side describes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// What it takes, in its order (issues 583, 645); none unless named.
    #[serde(default)]
    pub parameters: Parameters,
    /// Whether a call of it needs a person's approval (issue 13); no unless named.
    #[serde(default)]
    pub requires_approval: bool,
    /// Who sees its calls. Approvers see the arguments of a call that needs approval regardless:
    /// they cannot decide otherwise.
    #[serde(default, skip_serializing_if = "CallVisibility::is_shown")]
    pub visibility: CallVisibility,
    /// How its results are classified where they do not classify themselves (issue 133) -
    /// configured with the tool, e.g. for an MCP server. `None`: as the channel the call is made
    /// in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classification: Option<Classification>,
    /// How frontends show its calls.
    #[serde(default, skip_serializing_if = "CallPresentation::is_default")]
    pub presentation: CallPresentation,
    /// Whether its calls are heard by the channel's participants with their results - a public
    /// act, its effect in the channel - or are the work of whoever made them (issue 652): work
    /// unless declared. Stamped on each call as `visibility` is (`ToolCall::heard`).
    #[serde(default, skip_serializing_if = "Not::not")]
    pub heard: bool,
    /// What its calls read and write (issue 667), unless the tool says better of a call
    /// (`Tool::accesses`): nothing known by default, so that a call conflicts with every other.
    #[serde(default, skip_serializing_if = "Accesses::is_unknown")]
    pub accesses: Accesses,
    /// Who may invoke it (`Invokers`): anyone unless named - the model alone, a person alone.
    #[serde(default, skip_serializing_if = "Invokers::is_anyone")]
    pub invokers: Invokers,
}

impl OperationDescription {
    /// The operation `name`, which says nothing yet and takes nothing: no short forms, no texts,
    /// no parameters, asking nobody, shown, classified as its channel, presented and accessing as
    /// by default, its calls work, for everyone and invoked by anyone - each to be set where it
    /// differs (`OperationDescription { summary, ..OperationDescription::new(name) }`).
    pub fn new(name: OperationName) -> Self {
        Self {
            name,
            aliases: Vec::new(),
            summary: None,
            instructions: None,
            parameters: Parameters::default(),
            requires_approval: false,
            visibility: CallVisibility::SHOWN,
            classification: None,
            presentation: CallPresentation::DEFAULT,
            heard: false,
            accesses: Accesses::Unknown,
            invokers: Invokers::Anyone,
        }
    }

    /// Stamps `call` as it declares its calls (issues 54, 133, 652): who sees them, how they are
    /// shown and whether they are heard - what its call and the call's result are published by,
    /// as applied at the time of the call.
    pub fn stamp(&self, call: &mut ToolCall) {
        call.visibility = self.visibility;
        call.presentation = self.presentation;
        call.heard = self.heard;
    }

    /// A call of it with `arguments`, by the name a model calls it by (`tool_name`), with an id of
    /// its own, stamped as it declares its calls (`stamp`): what a command records a person's call
    /// of it as (issue 690).
    pub fn call(&self, arguments: Value) -> ToolCall {
        let id = Some(Uuid::new_v4().to_string());
        let mut call = ToolCall::new(id, self.tool_name(), arguments);
        self.stamp(&mut call);
        call
    }

    /// The name a model is offered it by, and gives its calls: its words joined by `_` -
    /// `channel list` is `channel_list`. One name gives one tool name, since no word of a name
    /// holds `_`.
    pub fn tool_name(&self) -> String {
        self.name.as_str().replace(' ', "_")
    }

    /// Whether a model calls it by `tool_name` (`tool_name`): its words joined by `_`, compared
    /// word by word without making the name.
    pub fn is_tool_named(&self, tool_name: &str) -> bool {
        let mut called = tool_name.split('_');
        self.name.as_str().split(' ').all(|word| called.next() == Some(word))
            && called.next().is_none()
    }

    /// What a model is told of it: its `instructions`, else its `summary`, else nothing.
    pub fn told_a_model(&self) -> &str {
        self.instructions.as_deref().or(self.summary.as_deref()).unwrap_or_default()
    }

    /// What a person is told of it: its `summary`, else its `instructions`, else nothing.
    fn told_a_person(&self) -> &str {
        self.summary.as_deref().or(self.instructions.as_deref()).unwrap_or_default()
    }

    /// The rest of `line` - its arguments, trimmed - if `line` begins with its name or one of its
    /// aliases (`OperationName::strip_from`).
    pub fn strip_from<'a>(&self, line: &'a str) -> Option<&'a str> {
        self.names().find_map(|name| name.strip_from(line))
    }

    /// How the operation is told in a list of commands: its signature, its short forms and what it
    /// does - "`/participant add <name>` (also `/add`) — Brings the user or agent named ...".
    pub fn help_line(&self) -> String {
        self.told(None)
    }

    /// How a command an agent carries out (issue 269) is told in a list of commands: as
    /// `help_line`, the agent named - "`/compact @agent` — Compacts the agent's context ...".
    pub fn agent_help_line(&self) -> String {
        self.told(Some("@agent"))
    }

    /// How the operation is told, `addressee` named after its name where it has one: its
    /// signature, its short forms - " (also `/add`)" - and what it does.
    fn told(&self, addressee: Option<&str>) -> String {
        let usage = self.parameters.usage();
        let words: Vec<&str> = addressee.into_iter().chain(usage.as_deref()).collect();
        let signature = match words.is_empty() {
            true => format!("/{}", self.name),
            false => format!("/{} {}", self.name, words.join(" ")),
        };
        let aliases: Vec<String> = self.aliases.iter().map(|alias| format!("`/{alias}`")).collect();
        let also = match aliases.is_empty() {
            true => String::new(),
            false => format!(" (also {})", aliases.join(", ")),
        };
        format!("`{signature}`{also} — {}", self.told_a_person())
    }

    /// Whether a name of one - its name or an alias - begins a name of the other
    /// (`OperationName::begins`): a line beginning with the longer could not be told from one
    /// beginning with the shorter.
    pub fn collides_with(&self, other: &OperationDescription) -> bool {
        self.names().any(|mine| other.names().any(|its| mine.begins(its) || its.begins(mine)))
    }

    /// Its name and its aliases.
    pub fn names(&self) -> impl Iterator<Item = &OperationName> {
        iter::once(&self.name).chain(&self.aliases)
    }

    /// Whether `name` is its name or one of its aliases.
    pub fn is_named(&self, name: &OperationName) -> bool {
        self.names().any(|own| own == name)
    }
}

/// Of `operations`, in their order, those a line can tell apart (`collides_with`) from every one
/// of `taken` and from each of them kept before: where operations collide that come from sides
/// which cannot see one another - an agent's tools beside each other or beside its commands, an
/// agent's commands beside the session's (issues 37, 645) -, the one there first stands, and the
/// other is left out, rather than refused as a mistake of one configuration is (`CommandSet`).
/// What is left out is reported, for the caller to tell of where it is told once. `described`
/// gives what each is described by.
pub fn told_apart<T>(
    taken: &[OperationDescription],
    operations: impl IntoIterator<Item = T>,
    described: impl Fn(&T) -> &OperationDescription,
) -> ToldApart<T> {
    let mut told = ToldApart { kept: Vec::new(), left_out: Vec::new() };
    for operation in operations {
        let candidate = described(&operation);
        let before = taken.iter().chain(told.kept.iter().map(&described));
        match before.into_iter().find(|before| before.collides_with(candidate)) {
            Some(before) => told
                .left_out
                .push(LeftOut { name: candidate.name.clone(), hidden_by: before.name.clone() }),
            None => told.kept.push(operation),
        }
    }
    told
}

/// Operations told apart (`told_apart`): those `kept`, in their order, and those `left_out`.
#[derive(Debug)]
pub struct ToldApart<T> {
    pub kept: Vec<T>,
    pub left_out: Vec<LeftOut>,
}

/// An operation left out where operations are told apart (`told_apart`): its `name`, and the name
/// of the one there first that a line could not tell it from, which hides it.
#[derive(Debug)]
pub struct LeftOut {
    pub name: OperationName,
    pub hidden_by: OperationName,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::Parameter;

    fn named(name: &str, aliases: &[&str]) -> OperationDescription {
        OperationDescription {
            aliases: aliases.iter().map(|a| OperationName::new(a).unwrap()).collect(),
            ..OperationDescription::new(OperationName::new(name).unwrap())
        }
    }

    /// Issues 37, 645: of operations that collide, the one there first stands - one taken, or one
    /// kept before -, the other left out and reported; operations told apart all stand, in their
    /// order.
    #[test]
    fn of_operations_that_collide_the_first_stands() {
        let taken = [named("help", &[])];
        let operations = [named("helper", &[]), named("list", &["ls"]), named("list skills", &[])];
        let told = told_apart(&taken, operations, |o| o);
        let names: Vec<_> = told.kept.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["helper", "list"]);
        let left_out: Vec<_> =
            told.left_out.iter().map(|l| (l.name.as_str(), l.hidden_by.as_str())).collect();
        assert_eq!(left_out, [("list skills", "list")], "each beside the one it collides with");
        assert_eq!(told_apart(&[], [named("help", &[])], |o| o).kept.len(), 1);
    }

    /// Issue 645: a model is offered an operation by its words joined by `_`.
    #[test]
    fn a_model_is_offered_an_operation_by_its_words_joined() {
        assert_eq!(named("channel list", &[]).tool_name(), "channel_list");
        assert_eq!(named("load skill", &[]).tool_name(), "load_skill");
        assert_eq!(named("help", &[]).tool_name(), "help");
        let load = named("load skill", &[]);
        assert!(load.is_tool_named("load_skill"));
        for other in ["load", "load_skill_now", "load skill", "", "load_skills"] {
            assert!(!load.is_tool_named(other), "{other:?}");
        }
    }

    /// Issue 645: a person is told its summary, a model its instructions; each the other where its
    /// own is missing.
    #[test]
    fn a_person_is_told_its_summary_and_a_model_its_instructions() {
        let both = OperationDescription {
            summary: Some("Lists them.".to_string()),
            instructions: Some("List them when asked.".to_string()),
            ..named("channel list", &[])
        };
        assert_eq!(both.told_a_person(), "Lists them.");
        assert_eq!(both.told_a_model(), "List them when asked.");
        let summarised = OperationDescription { instructions: None, ..both.clone() };
        assert_eq!(summarised.told_a_model(), "Lists them.");
        let instructed = OperationDescription { summary: None, ..both };
        assert_eq!(instructed.told_a_person(), "List them when asked.");
        assert_eq!(named("help", &[]).told_a_person(), "");
    }

    /// A command is told in a list by its signature, its short forms and what it does; one an
    /// agent carries out with the agent named.
    #[test]
    fn a_command_is_told_by_its_signature_short_forms_and_summary() {
        let described = |parameters: Parameters, aliases: &[&str]| OperationDescription {
            summary: Some("Brings someone in.".to_string()),
            parameters,
            ..named("participant add", aliases)
        };
        let plain = described(Parameters::default(), &[]);
        assert_eq!(plain.help_line(), "`/participant add` — Brings someone in.");
        assert_eq!(plain.agent_help_line(), "`/participant add @agent` — Brings someone in.");
        let full = described(Parameters::new([Parameter::required("name")]), &["add", "in"]);
        let also = "(also `/add`, `/in`) — Brings someone in.";
        assert_eq!(full.help_line(), format!("`/participant add <name>` {also}"));
        assert_eq!(full.agent_help_line(), format!("`/participant add @agent <name>` {also}"));
    }

    #[test]
    fn a_command_is_found_by_its_name_and_its_aliases() {
        let add = named("participant add", &["add"]);
        assert_eq!(add.strip_from("participant add Bob Smith"), Some("Bob Smith"));
        assert_eq!(add.strip_from("add  Bob"), Some("Bob"));
        assert_eq!(add.strip_from("participant"), None);
        assert_eq!(add.strip_from("adds Bob"), None);
        assert!(add.is_named(&OperationName::new("add").unwrap()), "by a short form");
        assert!(!add.is_named(&OperationName::new("participant").unwrap()), "not by its group");
    }

    #[test]
    fn commands_collide_where_a_name_of_one_begins_a_name_of_the_other() {
        let add = named("participant add", &["add"]);
        assert!(add.collides_with(&named("participant", &[])));
        assert!(add.collides_with(&named("participant add", &[])));
        assert!(add.collides_with(&named("nudge", &["add"])));
        assert!(add.collides_with(&named("add more", &[])));
        assert!(!add.collides_with(&named("participant nudge", &["nudge"])));
        assert!(!add.collides_with(&named("adder", &[])));
    }

    /// What a record keeps of an operation is read back as it was written: a tool's, which says
    /// nothing of short forms or a summary, and a command's.
    #[test]
    fn an_operation_is_read_back_as_written() {
        let tool = OperationDescription {
            instructions: Some("Loads a skill.".to_string()),
            parameters: Parameters::new([Parameter::required("name")]),
            requires_approval: true,
            ..named("load skill", &[])
        };
        let json = serde_json::to_value(&tool).unwrap();
        assert_eq!(json["name"], "load skill");
        assert!(json.get("summary").is_none(), "{json}");
        assert_eq!(serde_json::from_value::<OperationDescription>(json).unwrap(), tool);
        let command = OperationDescription {
            summary: Some("Wakes them.".to_string()),
            ..named("agent wakeup", &["wakeup"])
        };
        let json = serde_json::to_value(&command).unwrap();
        assert_eq!(serde_json::from_value::<OperationDescription>(json).unwrap(), command);
    }
}
