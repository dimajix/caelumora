//! A tool call as the full-screen terminal shows it (issue 586): one entry of what was printed -
//! a head telling who calls what and how it ended, and below it, folded until the user unfolds
//! it, what its result's presentation shows of the call and its result.
//!
//! The terminal knows the presentation `shell`, whose result it reads as the `ProcessState` the
//! tool gave its model, and `subagent`, whose result it reads as what was done with a sub-agent
//! (`SubAgentTold`, issue 690); every other is shown as `default` - and so is a call before its
//! result came, and one whose result is no such thing, one that failed or was refused.

use super::styled::{of_channel, Look, Voice};
use crate::screen::words::{arguments, operation, outcome, owner_only, Called};
use caelumora_api::workspace::shell::{process_state, SHELL_PRESENTATION};
use caelumora_domain::channel::ChannelId;
use caelumora_domain::operation::CallPresentation;
use caelumora_domain::tool::{ToolCall, ToolCallResult};
use caelumora_domain::value::name::Name;
use caelumora_subagents::command::{self as subagents, SubAgentTold};
use ratatui::text::{Line, Span};
use serde_json::Value;

/// How far what a call unfolds to is indented under its head.
const INDENT: &str = "      ";

/// A tool call of a channel, shown with its result once it came: its head and how it ended, and
/// what it unfolds to - folded until the user unfolds it -, the lines it is drawn as kept with it.
#[derive(Debug)]
pub(super) struct ShownCall {
    /// The channel it was called in.
    channel_id: ChannelId,
    /// The channel it is told of, where it was printed while the user talked in another.
    elsewhere: Option<Name>,
    /// Who calls it, by name.
    sender: String,
    /// The voice its caller is drawn in.
    voice: Voice,
    /// The person on whose word it is called, by name (issue 645).
    on_word_of: Option<String>,
    call: ToolCall,
    /// How it ended, once it did.
    result: Option<ToolCallResult>,
    /// Whether it shows what it unfolds to.
    unfolded: bool,
    /// The lines it is drawn as, as it stands.
    lines: Vec<Line<'static>>,
}

impl ShownCall {
    /// `call` of the channel `channel_id`, called by `sender` in their `voice` and told of as
    /// `elsewhere` where the user talks in another; folded, without a result yet.
    pub(super) fn new(
        channel_id: ChannelId,
        elsewhere: Option<Name>,
        sender: String,
        voice: Voice,
        call: ToolCall,
    ) -> Self {
        let mut shown = Self {
            channel_id,
            elsewhere,
            sender,
            voice,
            on_word_of: None,
            call,
            result: None,
            unfolded: false,
            lines: Vec::new(),
        };
        shown.lines = shown.drawn();
        shown
    }

    /// It, called on the word of the person `on_word_of` names (issue 645), if any.
    pub(super) fn on_word_of(mut self, on_word_of: Option<String>) -> Self {
        self.on_word_of = on_word_of;
        self.lines = self.drawn();
        self
    }

    /// Whether `result`, of the channel `channel_id`, is how this call ended: the call waits for
    /// its result and has its id.
    pub(super) fn is_ended_by(&self, channel_id: ChannelId, result: &ToolCallResult) -> bool {
        self.result.is_none()
            && self.channel_id == channel_id
            && self.call.id.is_some()
            && self.call.id == result.id
    }

    /// Takes in how it ended, `result`.
    pub(super) fn end(&mut self, result: ToolCallResult) {
        self.result = Some(result);
        self.lines = self.drawn();
    }

    /// Whether it has anything to unfold.
    pub(super) fn folds(&self) -> bool {
        !self.unfolds_to().is_empty()
    }

    /// Whether it shows what it unfolds to.
    pub(super) fn is_unfolded(&self) -> bool {
        self.unfolded
    }

    /// Unfolds it, or folds it, as `unfolded` says; answers whether that changed what it shows -
    /// not for one that has nothing to unfold.
    pub(super) fn unfold(&mut self, unfolded: bool) -> bool {
        if self.unfolded == unfolded || !self.folds() {
            return false;
        }
        self.unfolded = unfolded;
        self.lines = self.drawn();
        true
    }

    /// The lines it is drawn as: its head, what it unfolds to where it is unfolded, and how it
    /// ended.
    pub(super) fn lines(&self) -> &[Line<'static>] {
        &self.lines
    }

    /// The lines it is drawn as now, told of its channel where that is another.
    fn drawn(&self) -> Vec<Line<'static>> {
        let body = self.unfolds_to();
        let marker = match (body.is_empty(), self.unfolded) {
            (true, _) => "  ",
            (false, false) => "▸ ",
            (false, true) => "▾ ",
        };
        let mut lines = vec![self.head(marker)];
        if self.unfolded {
            lines.extend(body);
        }
        lines.extend(self.result.as_ref().map(ending_line));
        match &self.elsewhere {
            Some(channel) => of_channel(channel, lines),
            None => lines,
        }
    }

    /// The line that tells that its sender, in their voice, calls its tool - by what the tool says
    /// the call does, else by what it is called with -, and what of it only the agent's owner sees
    /// (`owner_only`, issue 651), led by `marker`.
    fn head(&self, marker: &str) -> Line<'static> {
        let mut spans = vec![
            Span::styled(marker.to_string(), Look::Secondary),
            Span::styled(self.sender.clone(), Look::Worker(self.voice)),
            Span::styled(" → ", Look::Secondary),
            Span::styled(operation(&self.call.function_name), Look::Tool),
        ];
        if let Some(person) = &self.on_word_of {
            spans.push(Span::styled(format!(" on {person}'s word"), Look::Secondary));
        }
        match Called::of(&self.call).on_one_line() {
            Called::Described(description) => spans.push(Span::raw(format!(" {description}"))),
            Called::Bare => {}
            Called::NotShown => {
                spans.push(Span::styled(" (arguments not shown)", Look::Secondary));
            }
            Called::With(arguments) => {
                spans.push(Span::styled(format!(" {arguments}"), Look::Secondary));
            }
        }
        if let Some(owners) = owner_only(&self.call) {
            spans.push(Span::styled(format!(" ({owners}: owner only)"), Look::Secondary));
        }
        Line::from(spans)
    }

    /// What it unfolds to, as its result's presentation shows it where the terminal knows it and
    /// it can (`PRESENTATIONS`), else as `default`.
    fn unfolds_to(&self) -> Vec<Line<'static>> {
        let result = self.result.as_ref();
        result
            .and_then(|result| {
                PRESENTATIONS
                    .iter()
                    .find(|(presentation, _)| *presentation == result.presentation)
                    .and_then(|(_, show)| show(&self.call, result))
            })
            .unwrap_or_else(|| default(&self.call, result))
    }
}

/// How a presentation shows a call that ended, unfolded, where it can.
type Presenter = fn(&ToolCall, &ToolCallResult) -> Option<Vec<Line<'static>>>;

/// The presentations the terminal knows beside `default`, by name, as the web UI keeps its own:
/// each shows a call and its result where it can, and leaves it to `default` where not.
const PRESENTATIONS: [(CallPresentation, Presenter); 2] =
    [(SHELL_PRESENTATION, shell), (subagents::PRESENTATION, subagent)];

/// The line that tells how the call of `result` ended (`outcome`) - as `Look::Secondary`, as
/// `Look::Failed` where it failed -, shown under its call or alone where its call was not shown.
pub(super) fn ending_line(result: &ToolCallResult) -> Line<'static> {
    let (told, failed) = outcome(result);
    let look = if failed { Look::Failed } else { Look::Secondary };
    Line::styled(format!("    ⎿ {} {told}", operation(&result.tool_name)), look)
}

/// The presentation `default`, unfolded: what the tool of `call` says it does, its arguments and
/// its result, whole.
fn default(call: &ToolCall, result: Option<&ToolCallResult>) -> Vec<Line<'static>> {
    let mut body = Vec::new();
    if let Some(description) = &call.description {
        body.extend(rows(description, Look::Plain));
    }
    if let Some(arguments) = arguments(call) {
        let written = serde_json::to_string_pretty(arguments).unwrap_or_default();
        body.extend(rows(&written, Look::Secondary));
    }
    if let Some(result) = result.filter(|result| !result.content.trim().is_empty()) {
        body.extend(rows(&result.content, Look::Plain));
    }
    body
}

/// The presentation `shell` (issue 251), unfolded, of a call whose result is the state of its
/// process (`process_state`) - none for one that failed or answered something else: what its tool
/// says the call does, where that runs over more than a line - which the head shows on one -, and
/// what the process printed, earlier output dropped first said so.
fn shell(call: &ToolCall, result: &ToolCallResult) -> Option<Vec<Line<'static>>> {
    let state = process_state(result)?;
    let mut body = Vec::new();
    if let Some(description) = call.description.as_deref().filter(|text| text.contains('\n')) {
        body.extend(rows(description, Look::Plain));
    }
    if state.truncated {
        body.push(Line::styled(format!("{INDENT}… earlier output dropped"), Look::Secondary));
    }
    body.extend(rows(&state.output, Look::Plain));
    Some(body)
}

/// The presentation `subagent` (issue 690), unfolded, of a call that started, asked or ended a
/// sub-agent (`SubAgentTold`) - none for one that failed or answered something else -: what it gave
/// the sub-agent, its brief or its text, where it gave any; how it ended its head tells.
fn subagent(call: &ToolCall, result: &ToolCallResult) -> Option<Vec<Line<'static>>> {
    SubAgentTold::of_result(result)?;
    let given = arguments(call).and_then(|given| given.get("brief").or_else(|| given.get("text")));
    Some(given.and_then(Value::as_str).map(|given| rows(given, Look::Plain)).unwrap_or_default())
}

/// The rows of `text`, indented under the head, in `look`.
fn rows(text: &str, look: Look) -> Vec<Line<'static>> {
    text.lines().map(|row| Line::styled(format!("{INDENT}{row}"), look)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::ToolResultStatus;
    use caelumora_domain::workspace::testing::make_process_state;
    use caelumora_domain::workspace::{ProcessState, ProcessStatus};
    use serde_json::json;

    /// `call` of the channel `channel_id`, called by "helper".
    fn called(channel_id: ChannelId, call: ToolCall) -> ShownCall {
        ShownCall::new(channel_id, None, "helper".to_string(), Voice::Other(0), call)
    }

    fn texts(lines: &[Line<'static>]) -> Vec<String> {
        lines.iter().map(|line| line.to_string()).collect()
    }

    /// A call of `shell`, `ls -la` run in the workspace.
    fn running_ls() -> ToolCall {
        ToolCall {
            arguments: json!({ "command": "ls -la" }),
            presentation: SHELL_PRESENTATION,
            description: Some("Run in the workspace:\nls -la".to_string()),
            ..make_tool_call("run_command")
        }
    }

    /// The result of `call` that says `content`, ended as `status`.
    fn ended(call: &ToolCall, status: ToolResultStatus, content: &str) -> ToolCallResult {
        ToolCallResult::of(call, status, content.to_string(), Default::default())
    }

    /// Issue 651: a call is headed with what of it only its agent's owner sees, which whoever may
    /// read the agent's context is given - and with nothing more where the channel sees all of it.
    #[test]
    fn a_call_is_headed_with_what_of_it_only_the_owner_sees() {
        use caelumora_domain::operation::CallVisibility;
        let head = |visibility| {
            let call = ToolCall { visibility, arguments: json!({}), ..make_tool_call("recall") };
            texts(called(ChannelId::new(), call).lines())
        };
        assert_eq!(head(CallVisibility::SHOWN), ["  helper → recall"]);
        assert_eq!(head(CallVisibility::HIDDEN), ["  helper → recall (call: owner only)"]);
        assert_eq!(
            head(CallVisibility::WITHOUT_RESULT),
            ["  helper → recall (result: owner only)"]
        );
    }

    /// A call of `shell` is headed by its command, ends by where its process stands and how much it
    /// printed, and unfolds to what it printed.
    #[test]
    fn a_shell_call_unfolds_to_what_its_process_printed() {
        let call = running_ls();
        let mut shown = called(ChannelId::new(), call.clone());
        assert_eq!(
            texts(shown.lines()),
            ["▸ helper → run command Run in the workspace:⏎ls -la"],
            "its description and arguments to unfold, before it ended, as `default`"
        );
        let state = ProcessState {
            exit_code: Some(0),
            truncated: true,
            ..make_process_state(ProcessStatus::Completed)
        };
        shown.end(ended(&call, ToolResultStatus::Ok, &serde_json::to_string(&state).unwrap()));
        assert_eq!(
            texts(shown.lines()),
            [
                "▸ helper → run command Run in the workspace:⏎ls -la",
                "    ⎿ run command exit code 0, 2 lines"
            ],
            "folded"
        );
        assert!(shown.unfold(true));
        assert_eq!(
            texts(shown.lines()),
            [
                "▾ helper → run command Run in the workspace:⏎ls -la",
                "      Run in the workspace:",
                "      ls -la",
                "      … earlier output dropped",
                "      a",
                "      b",
                "    ⎿ run command exit code 0, 2 lines"
            ]
        );
        assert!(!shown.unfold(true), "unfolded already");
        assert!(shown.unfold(false) && !shown.is_unfolded());
    }

    /// A call of `shell` that failed, or answered what is no process's state, or whose result is
    /// presented otherwise, is shown as `default`; a call with nothing to unfold has nothing to
    /// unfold.
    #[test]
    fn what_is_no_process_s_state_is_shown_as_default() {
        let call = running_ls();
        let mut shown = called(ChannelId::new(), call.clone());
        shown.end(ended(&call, ToolResultStatus::Failed, "no shell here"));
        assert!(shown.unfold(true));
        assert_eq!(
            texts(shown.lines()),
            [
                "▾ helper → run command Run in the workspace:⏎ls -la",
                "      Run in the workspace:",
                "      ls -la",
                "      {",
                "        \"command\": \"ls -la\"",
                "      }",
                "      no shell here",
                "    ⎿ run command failed: no shell here"
            ]
        );

        let state = serde_json::to_string(&make_process_state(ProcessStatus::Running)).unwrap();
        let presented_otherwise = ToolCallResult {
            presentation: CallPresentation::DEFAULT,
            ..ended(&call, ToolResultStatus::Ok, &state)
        };
        let mut shown = called(ChannelId::new(), call.clone());
        shown.end(presented_otherwise);
        assert!(shown.unfold(true));
        assert_eq!(
            shown.lines().last().map(ToString::to_string).as_deref(),
            Some(format!("    ⎿ run command answered: {state}").as_str()),
            "by the presentation of its result, not of its call"
        );

        let bare = ToolCall { arguments: json!({}), ..make_tool_call("stop") };
        let mut shown = called(ChannelId::new(), bare.clone());
        shown.end(ended(&bare, ToolResultStatus::Ok, ""));
        assert!(!shown.unfold(true), "nothing to unfold");
        assert_eq!(texts(shown.lines()), ["  helper → stop", "    ⎿ stop answered"]);
    }

    /// A call is ended by the result of its channel and its id, once.
    #[test]
    fn a_call_is_ended_by_the_result_of_its_channel_and_id() {
        let (channel, other) = (ChannelId::new(), ChannelId::new());
        let call = make_tool_call("look");
        let mut shown = called(channel, call.clone());
        let result = ended(&call, ToolResultStatus::Ok, "seen");
        assert!(!shown.is_ended_by(other, &result), "another channel's");
        let another = ToolCallResult { id: Some("call_9".to_string()), ..result.clone() };
        assert!(!shown.is_ended_by(channel, &another), "another call's");
        assert!(shown.is_ended_by(channel, &result));
        shown.end(result.clone());
        assert!(!shown.is_ended_by(channel, &result), "ended once");
    }

    /// A call printed while the user talks in another channel is told of its own.
    #[test]
    fn a_call_elsewhere_is_told_of_its_channel() {
        let side = Name::new("side").unwrap();
        let shown = ShownCall::new(
            ChannelId::new(),
            Some(side),
            "helper".to_string(),
            Voice::Other(0),
            ToolCall { arguments: json!({}), ..make_tool_call("stop") },
        );
        assert_eq!(texts(shown.lines()), ["[side]   helper → stop"]);
    }
}
