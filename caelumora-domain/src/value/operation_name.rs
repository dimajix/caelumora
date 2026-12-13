//! What an operation is called (issues 560, 645): `OperationName`, its words from its group to
//! itself, by which a person types it as a command and a model is offered it as a tool, joined by
//! `_` - a variant of the identifiers.

use super::ValueError;
use std::mem;

/// What an operation's name looks like, in the error for one that does not.
const EXPECTED: &str = "words of lower case letters, digits and '-', separated by single spaces";

/// The name of an operation: its words, from its group to itself (`channel list`), each of lower
/// case letters, digits and `-`, separated by single spaces - so that it is written one way only,
/// and compared as written. A line typed begins with it if its words begin the line, whatever
/// whitespace runs between them there (`strip_from`). Written down as the string of its words,
/// and checked when read.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OperationName(String);

impl OperationName {
    /// `text` as an operation's name, as it is written.
    ///
    /// # Errors
    /// `ValueError` if it is empty, or anything but words of the characters above separated by
    /// single spaces.
    pub fn new(text: impl AsRef<str>) -> Result<Self, ValueError> {
        let text = text.as_ref();
        if text.is_empty() {
            return Err(ValueError::Empty { field: Self::FIELD });
        }
        let word = |word: &str| {
            !word.is_empty()
                && word.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        };
        if !text.split(' ').all(word) {
            return Err(ValueError::Malformed { field: Self::FIELD, expected: EXPECTED });
        }
        Ok(Self(text.to_string()))
    }

    /// A name the code itself gives, such as `/help`'s: taken unchecked, so that it needs no
    /// error that cannot happen. The commands of a set are checked as the set is made
    /// (`caelumora_api::command::CommandSet::new`).
    pub fn fixed(text: &'static str) -> Self {
        Self(text.to_string())
    }

    /// The name a tool was offered a model by, read into words (issue 645): in lower case, every
    /// run of characters other than ASCII letters, digits and `-` a space between two words, and a
    /// word begun where a lower case letter or a digit is followed by a capital, or where of a run
    /// of capitals the last begins a word in lower case - so that a name written in words joined by
    /// `_`, as the built-in tools' are, is offered to a model as it was
    /// (`OperationDescription::tool_name`): `load_skill` is `load skill`, `createIssue`
    /// `create issue`, `getHTTPStatus` `get http status`. A name of which no word is left, which no
    /// tool has, is the word `tool`.
    pub fn of_tool_name(name: &str) -> Self {
        Self::of_words(words_of(name))
    }

    /// The name of the tool `name` a remote side offers through the source `source` - an MCP or
    /// OpenAPI server's component, by its id - (issue 645): the source read into one word, its
    /// words joined by `-` (`tracker_api` is `tracker-api`), followed by the words of the tool's
    /// name read as `of_tool_name` reads them - so that two sources, whose ids are unique, give
    /// their tools names apart: `tracker-api api get` and `tracker api get`.
    pub fn of_remote_tool(source: &str, name: &str) -> Self {
        let source = words_of(source).join("-");
        let words = (!source.is_empty()).then_some(source).into_iter().chain(words_of(name));
        Self::of_words(words.collect())
    }

    /// The name of `words`, the word `tool` where there are none.
    fn of_words(words: Vec<String>) -> Self {
        match words.is_empty() {
            true => Self("tool".to_string()),
            false => Self(words.join(" ")),
        }
    }

    /// The name as written.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `other` begins with this name, word by word - itself too: `channel` begins
    /// `channel list`, `chan` begins neither.
    pub fn begins(&self, other: &OperationName) -> bool {
        let mut words = other.0.split(' ');
        self.0.split(' ').all(|word| words.next() == Some(word))
    }

    /// Whether `typed` - what of a command a user typed so far, as they may type it, in any case
    /// and with any whitespace between its words - is the beginning of this name (issue 579): its
    /// words are the name's, the last perhaps in part, unless whitespace ended it. `chan`,
    /// `Channel  sw`, `channel ` and `channel switch` begin `channel switch`; `switch` and `chan `
    /// do not.
    pub fn is_begun_by(&self, typed: &str) -> bool {
        let words: Vec<String> = typed.split_whitespace().map(str::to_lowercase).collect();
        let typed_words = words.join(" ");
        match typed.ends_with(char::is_whitespace) && !words.is_empty() {
            true => format!("{} ", self.0).starts_with(&format!("{typed_words} ")),
            false => self.0.starts_with(&typed_words),
        }
    }

    /// The rest of `line` - the arguments of the command, trimmed - if `line` begins with this
    /// name word by word, its words separated by any whitespace there: `/channel   list all`
    /// begins with `channel list` and leaves `all`.
    pub fn strip_from<'a>(&self, line: &'a str) -> Option<&'a str> {
        let mut rest = line.trim_start();
        for word in self.0.split(' ') {
            let after = rest.strip_prefix(word)?;
            if after.starts_with(|c: char| !c.is_whitespace()) {
                return None;
            }
            rest = after.trim_start();
        }
        Some(rest.trim_end())
    }
}

impl_value!([] OperationName, "operation name");

/// The words of a name written for a program (`OperationName::of_tool_name`), in lower case.
fn words_of(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if !(c.is_ascii_alphanumeric() || c == '-') {
            words.push(mem::take(&mut word));
            continue;
        }
        let previous = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1);
        let begins = c.is_ascii_uppercase()
            && match previous {
                Some(p) if p.is_ascii_lowercase() || p.is_ascii_digit() => true,
                Some(p) if p.is_ascii_uppercase() => next.is_some_and(char::is_ascii_lowercase),
                _ => false,
            };
        if begins {
            words.push(mem::take(&mut word));
        }
        word.push(c.to_ascii_lowercase());
    }
    words.push(word);
    words.into_iter().filter(|word| !word.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue 579: what is typed begins a name in any case and with any whitespace, a word typed in
    /// part as well; nothing begins it that is not its beginning.
    #[test]
    fn a_name_is_begun_by_what_is_typed_of_it() {
        let switch = OperationName::fixed("channel switch");
        for typed in ["", "chan", "Channel", "channel  sw", " channel switch", "channel "] {
            assert!(switch.is_begun_by(typed), "{typed:?}");
        }
        for typed in ["switch", "channel switches", "channelswitch", "channel x", "chan "] {
            assert!(!switch.is_begun_by(typed), "{typed:?}");
        }
    }

    #[test]
    fn an_operation_name_is_words_separated_by_single_spaces() {
        for name in ["help", "channel list", "create-agent", "agent create 2"] {
            assert_eq!(OperationName::new(name).unwrap().as_str(), name);
        }
        assert!(matches!(OperationName::new(""), Err(ValueError::Empty { .. })));
        for name in ["Help", "channel  list", " help", "help ", "channel\tlist", "/help", "zäh"] {
            assert!(
                matches!(OperationName::new(name), Err(ValueError::Malformed { .. })),
                "{name}"
            );
        }
        let read: OperationName =
            serde_json::from_value(serde_json::json!("channel list")).unwrap();
        assert_eq!(read.as_str(), "channel list");
        assert!(
            serde_json::from_value::<OperationName>(serde_json::json!("channel  list")).is_err()
        );
    }

    /// Issue 645: a tool's name is read into words, so that a name of words joined by `_` is
    /// offered to a model as it was; any other is made one, split where its case changes.
    #[test]
    fn a_tool_s_name_is_read_into_words() {
        let words = |name: &str| OperationName::of_tool_name(name).as_str().to_string();
        assert_eq!(words("load_skill"), "load skill");
        assert_eq!(words("tracker__create_issue"), "tracker create issue");
        assert_eq!(words("tracker.createIssue"), "tracker create issue");
        assert_eq!(words("getHTTPStatus"), "get http status");
        assert_eq!(words("HTTPServer"), "http server");
        assert_eq!(words("get2Things"), "get2 things");
        assert_eq!(words("ALLCAPS"), "allcaps");
        assert_eq!(words("my-api__get-v2"), "my-api get-v2");
        assert_eq!(words("größe"), "gr e");
        assert_eq!(words(" __ "), "tool");
        for name in ["load_skill", "tracker__create_issue", "Fetch Page", "a.b", "getHTTPStatus"] {
            let read = OperationName::of_tool_name(name);
            assert_eq!(OperationName::new(read.as_str()).ok(), Some(read), "a name: {name}");
        }
    }

    /// Issue 645: the built-in tools are offered to a model by the names they had.
    #[test]
    fn a_built_in_tool_keeps_its_name() {
        for name in [
            "load_skill",
            "list_skills",
            "create_skill",
            "run_command",
            "command_output",
            "kill_command",
            "read_file",
            "replace_in_file",
            "grep_files",
            "publish_file",
            "publish_artifact",
            "start_subagent",
            "fetch_page",
            "search_web",
            "generate_image",
            "write_note",
            "create_plan",
            "ask_user",
            "sleep",
            "stop",
        ] {
            assert_eq!(OperationName::of_tool_name(name).as_str().replace(' ', "_"), name);
        }
    }

    /// Issue 645: a remote side's tool is named by its source, read into one word, and its own
    /// words, so that two sources do not give two tools one name.
    #[test]
    fn a_remote_tool_is_named_by_its_source_and_its_name() {
        let name = |source: &str, tool: &str| {
            OperationName::of_remote_tool(source, tool).as_str().to_string()
        };
        assert_eq!(name("tracker", "createIssue"), "tracker create issue");
        assert_eq!(name("tracker_api", "get"), "tracker-api get");
        assert_eq!(name("tracker", "api_get"), "tracker api get");
        assert_eq!(name("trackerApi", "get"), "tracker-api get");
        assert_eq!(name("tracker", "__"), "tracker");
        assert_eq!(name("__", "get"), "get");
    }

    #[test]
    fn a_name_begins_the_names_its_words_begin() {
        let name = |text: &str| OperationName::new(text).unwrap();
        assert!(name("channel").begins(&name("channel list")));
        assert!(name("channel list").begins(&name("channel list")));
        assert!(!name("channel list").begins(&name("channel")));
        assert!(!name("chan").begins(&name("channel list")));
        assert!(!name("channel li").begins(&name("channel list")));
    }

    #[test]
    fn a_line_beginning_with_the_name_leaves_its_arguments() {
        let name = OperationName::new("channel list").unwrap();
        assert_eq!(name.strip_from("channel list"), Some(""));
        assert_eq!(name.strip_from("channel   list  all of them "), Some("all of them"));
        assert_eq!(name.strip_from("channel\tlist\nall"), Some("all"));
        assert_eq!(name.strip_from("channel lists"), None);
        assert_eq!(name.strip_from("channel"), None);
        assert_eq!(name.strip_from("channels list"), None);
        assert_eq!(OperationName::new("help").unwrap().strip_from("help wakeup"), Some("wakeup"));
    }
}
