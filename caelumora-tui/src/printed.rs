//! What the terminal prints of the channels it follows and of itself, by its meaning, which each
//! way of drawing shows its own way (issue 569).

use caelumora_domain::actor::ActorId;
use caelumora_domain::approval::Approval;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::content::ContentRef;
use caelumora_domain::inquiry::Asked;
use caelumora_domain::message::Message;
use caelumora_domain::question::Questions;
use caelumora_domain::text::shortened;
use caelumora_domain::tool::{ToolCall, ToolCallResult};
use caelumora_domain::value::name::Name;
use std::ops::Range;

/// One thing the terminal prints: what was said, asked or told, not yet how it looks - so that a
/// way of drawing for a screen reader can say in words what another shows by colour.
#[derive(Debug, Clone)]
pub(crate) enum Printed {
    /// What a participant said.
    Said {
        /// Who said it.
        sender: Sender,
        /// What they said.
        said: Said,
        /// In which kind of message.
        saying: Saying,
    },
    /// That an agent began to answer.
    Answering {
        /// The agent, by name.
        sender: String,
    },
    /// A tool a participant calls, with its arguments - `Null` where they are not shown.
    ToolCall {
        /// The channel it is called in, whose result it is joined by.
        channel_id: ChannelId,
        /// Who calls it.
        sender: Sender,
        /// The person on whose word it is called, by name: the call is theirs, made by its agent
        /// (`ToolCall::invoker`, issue 645). `None` for the agent's own call, for a person's call
        /// of their own, and for a person who takes part no longer.
        on_word_of: Option<String>,
        /// The call.
        call: Box<ToolCall>,
    },
    /// How a tool call ended, with its result - empty where it is not shown.
    ToolResult {
        /// The channel it was called in.
        channel_id: ChannelId,
        /// How it ended.
        result: Box<ToolCallResult>,
    },
    /// An approval requested, with how to answer it.
    Approval {
        /// The approval.
        approval: Box<Asked<Approval>>,
        /// The name of whom its call was made on request of (`Asked::on_request_of`), if not of
        /// its agent's own accord.
        requester: Option<String>,
    },
    /// Questions a tool asks, with how to answer them if they are put to the user.
    Questions {
        /// The questions.
        asked: Box<Asked<Questions>>,
        /// Whether they are put to the user.
        put_to_user: bool,
        /// The name of whom their call was made on request of (`Asked::on_request_of`), if not
        /// of its agent's own accord.
        requester: Option<String>,
    },
    /// What the terminal tells of itself and of the channels it follows: which one it talks in,
    /// that one is followed no more, that an approval ended.
    Notice(String),
    /// What went wrong, as the user may be told it.
    Error {
        /// How it went wrong.
        kind: ErrorKind,
        /// What went wrong.
        message: String,
    },
    /// That the terminal missed what a channel showed, so many events of it: what it knows it read
    /// anew.
    Missed {
        /// How many events were missed.
        events: u64,
    },
    /// What a command answered: a list asked for, what the channel or an agent replied.
    Output(String),
    /// What `/help` answered: the commands the user can type, each set in backticks before what it
    /// does, as `OperationDescription::help_line` writes it (issue 578).
    Help(String),
    /// A line as it is: what happened in a channel, who answers there, that the user pressed
    /// Ctrl-C, what a command of the terminal could not find or do.
    Plain(String),
    /// What `printed` tells of the channel `channel` while the user talks in another.
    Elsewhere {
        /// The channel it is of.
        channel: Name,
        /// What is told of it.
        printed: Box<Printed>,
    },
}

/// Whose something printed is: a participant, by name, and whether that is the user - whose own
/// lines a way of drawing may set apart from the others' (issue 578).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sender {
    /// The participant's name.
    pub(crate) name: String,
    /// Whether the participant is the user.
    pub(crate) user: bool,
}

impl Sender {
    /// Who sent `message`, the user being `me`.
    pub(crate) fn of(message: &Message, me: ActorId) -> Self {
        Self { name: message.sender_name.clone(), user: message.sender_id == me }
    }
}

/// What a message says: its words and what it carries.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Said {
    /// Its words, if it has any.
    pub(crate) words: Option<Words>,
    /// What it carries.
    pub(crate) attachments: Vec<ContentRef>,
}

/// The words of a message, with where they mention a participant.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Words {
    /// The words as they were said.
    pub(crate) text: String,
    /// Where in `text` a participant is mentioned, in the order they stand.
    pub(crate) mentions: Vec<Range<usize>>,
}

/// The kind of message something was said in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Saying {
    /// A message complete, of an answer or of a person.
    Complete,
    /// A step of a plan under way, not the answer itself.
    Step,
    /// A message changed by its author.
    Edited,
}

/// How something went wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrorKind {
    /// It failed: an operation of the user's, or an agent's answer.
    Failed,
    /// The channel did not let in what the user sent (issue 304).
    Rejected,
    /// The actor it went to did not take what the user sent (issue 567).
    Refused,
}

impl Printed {
    /// `printed` of the channel `channel`, told while the user talks in another.
    pub(crate) fn elsewhere(channel: &Name, printed: Vec<Printed>) -> Vec<Printed> {
        let of =
            |printed| Printed::Elsewhere { channel: channel.clone(), printed: Box::new(printed) };
        printed.into_iter().map(of).collect()
    }
}

/// How many characters of what was said `beginning` shows.
const SHOWN: usize = 60;

/// The beginning of `content`, on one line: its first line that is not blank, cut to `SHOWN`
/// characters - what is shown of what was said where it is listed.
pub(crate) fn beginning(content: &str) -> String {
    let line = content.lines().find(|line| !line.trim().is_empty()).unwrap_or_default().trim();
    shortened(line, SHOWN, "…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_said_last_is_shown_by_its_first_line_and_its_beginning() {
        assert_eq!(beginning("\n  hello\nthere"), "hello");
        let long = "ä".repeat(70);
        assert_eq!(beginning(&long), format!("{}…", "ä".repeat(60)));
    }
}
