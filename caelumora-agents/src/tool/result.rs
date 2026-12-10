//! What the model is given as the result of a tool call (issues 15, 57): what the tool gave, marked
//! where the channel does not see it, or what happened instead and what to do next - a call
//! declined, timed out, interrupted (`Interruption`), never run as its turn ended (`TurnEnd`),
//! withheld or forbidden.

use crate::prompt::NAMESPACE;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use caelumora_domain::tool::{ToolResultStatus, ToolVisibility};
use caelumora_domain::turn::GivenUpReason;
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;
use tracing::error;

/// The text `key` of `prompts` for the result of a tool call (issue 57),
/// rendered with `values`.
pub(super) fn result_text(
    prompts: &PromptTexts,
    key: &str,
    values: impl Serialize,
) -> Result<String, PromptError> {
    prompts.render(&format!("{NAMESPACE}.results.{key}"), values)
}

/// What the model is given as the result of a tool call that produced none
/// (issue 15): a small JSON object with the `status` and a `message` that
/// says what happened and what to do next, e.g.
/// `{"status":"denied","message":"The user declined ..."}`. Successful
/// results are passed on unchanged. A `message` that cannot be had is
/// logged, and the model is given the status alone: what happened, if not
/// what to do next - the call is answered all the same.
pub(super) fn unsuccessful_result(
    status: ToolResultStatus,
    message: Result<String, PromptError>,
) -> String {
    match message {
        Ok(message) => status.as_content(Some(&message)),
        Err(e) => {
            error!("The model is told only the status '{status:?}' of a tool call: {e}");
            status.as_content(None)
        }
    }
}

/// What the model is given as the result of a call that succeeded: the
/// tool's `value` - marked as the agent's alone, by the text of `prompts`,
/// if the channel does not see it (issue 66), i.e. if the call's result is
/// its owner's (`Visibility::Owner`). The answer text is always published,
/// so a result the channel does not see is worthless redacted if the model
/// quotes it. A value that is text - a skill loaded, the text of a remote
/// tool - is given as the text it is (issue 22), not as a JSON string; any
/// other as JSON.
///
/// # Errors
/// `PromptError` if the mark is needed and cannot be had: the result is
/// not to be given without it.
pub fn successful_result(
    prompts: &PromptTexts,
    value: Value,
    visibility: ToolVisibility,
) -> Result<String, PromptError> {
    if visibility.result.is_channel() {
        return Ok(match value {
            Value::String(text) => text,
            value => value.to_string(),
        });
    }
    let owners = result_text(prompts, "owners", ())?;
    Ok(match value {
        Value::String(text) => format!("{text}\n\n[{owners}]"),
        value => serde_json::json!({ "result": value, "note": owners }).to_string(),
    })
}

/// The result for a call a user declined.
pub(crate) fn denied_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::Denied, result_text(prompts, "denied", ()))
}

/// The result for a call nobody approved in time.
pub(crate) fn timed_out_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::TimedOut, result_text(prompts, "timed_out", ()))
}

/// The result for a call whose questions a person declined to answer
/// (issue 165), by saying so or by writing a message instead.
pub(crate) fn declined_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::Declined, result_text(prompts, "declined", ()))
}

/// The result for a call whose questions nobody asked is left to answer
/// (issue 482): those asked left the channel, and it was not executed.
pub(crate) fn unanswered_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::NotExecuted, result_text(prompts, "unanswered", ()))
}

/// The result for a call that was approved but had not started when its agent was loaded again
/// (issue 75): the server or the session stopped before the call ran (issue 377). Never run then -
/// the model decides.
pub(crate) fn not_executed_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::NotExecuted, result_text(prompts, "not_executed", ()))
}

/// The result for a call that was running when its agent was cut off - the server stopped or
/// crashed - (issue 20), found so as its turn is resumed: it may have taken effect, and is never
/// run again - the model checks before it calls it again.
pub(crate) fn cut_off_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::Interrupted, result_text(prompts, "cut_off", ()))
}

/// The result for a call that was running when its turn was cancelled or
/// given up (issue 161): it was interrupted, and what it did before stays
/// done. The executor cannot tell how far it got - the model checks before
/// it calls it again.
fn interrupted_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::Interrupted, result_text(prompts, "interrupted", ()))
}

/// Why a running call is broken off (issues 161, 276), which decides what
/// the model is told of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Interruption {
    /// Its turn was cancelled or given up: no further call of the step runs.
    TurnEnded,
    /// Its channel stopped (issue 377): the turn is kept, to be resumed;
    /// the calls of the step still to run are not run then (issue 75).
    Stopped,
    /// A user, called so, interrupted this call alone: the turn goes on.
    ByUser(String),
}

impl Interruption {
    /// The result of a call interrupted so, `after` it ran so long, worded
    /// by `prompts`.
    pub(super) fn result(&self, prompts: &PromptTexts, after: Duration) -> String {
        let seconds = format!("{:.1}", after.as_secs_f64());
        match self {
            Self::TurnEnded => interrupted_result(prompts),
            Self::Stopped => unsuccessful_result(
                ToolResultStatus::Interrupted,
                result_text(prompts, "interrupted_stopped", context! { seconds }),
            ),
            Self::ByUser(by) => unsuccessful_result(
                ToolResultStatus::Interrupted,
                result_text(prompts, "interrupted_by_user", context! { by, seconds }),
            ),
        }
    }
}

/// The result for a call that a user, `by`, interrupted before it ran
/// (issue 276): it was not run, and the turn goes on.
pub(crate) fn skipped_result(prompts: &PromptTexts, by: &str) -> String {
    unsuccessful_result(
        ToolResultStatus::NotExecuted,
        result_text(prompts, "skipped", context! { by }),
    )
}

/// The result for a call that had no result when its turn ended (issue
/// 148): it never ran, because of what the text `cause` of `prompts` says -
/// "the turn ended before it ran, because it was cancelled" (`TurnEnd`).
pub(crate) fn abandoned_result(prompts: &PromptTexts, cause: &TurnEnd) -> String {
    let message = prompts
        .render(&cause.key(), ())
        .and_then(|cause| result_text(prompts, "abandoned", context! { cause }));
    unsuccessful_result(ToolResultStatus::NotExecuted, message)
}

/// Why a turn ended with calls that never ran (issue 148), as the model is
/// told it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TurnEnd<'a> {
    /// It was taken over as it stood, cancelled or not.
    Committed { cancelled: bool },
    /// It was given up for its reason.
    GivenUp(&'a GivenUpReason),
}

impl TurnEnd<'_> {
    /// The key of the text that says why: the kernel's for a turn given up
    /// (`kernel.given_up_cause`), the agents' otherwise.
    fn key(&self) -> String {
        match self {
            TurnEnd::Committed { cancelled: true } => {
                format!("{NAMESPACE}.results.ended_because.cancelled")
            }
            TurnEnd::Committed { cancelled: false } => {
                format!("{NAMESPACE}.results.ended_because.ended")
            }
            TurnEnd::GivenUp(reason) => reason.cause_key(),
        }
    }
}

/// The result for a call whose result is classified `classification`, which
/// may not flow into the channel (issue 133). The model is told the
/// classification, so that it can tell the user why, and not to look for
/// the result elsewhere.
pub(super) fn withheld_result(prompts: &PromptTexts, classification: &Classification) -> String {
    unsuccessful_result(
        ToolResultStatus::Withheld,
        result_text(prompts, "withheld", context! { classification => classification.to_string() }),
    )
}

/// The result for a call the policy does not permit. Deliberately without the
/// reason: telling the model why describes the policy to something that may
/// try to route around it. The reason is in the log.
pub(super) fn forbidden_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::Forbidden, result_text(prompts, "forbidden", ()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use serde_json::json;

    /// `result` as the JSON it is written as.
    fn parse(result: &str) -> Value {
        serde_json::from_str(result).expect("a result is a JSON object")
    }

    #[test]
    fn denial_and_timeout_are_distinguishable() {
        assert_eq!(parse(&denied_result(&testing::prompts()))["status"], "denied");
        assert_eq!(parse(&timed_out_result(&testing::prompts()))["status"], "timed_out");
        assert!(denied_result(&testing::prompts()).contains("Do not repeat it"));
        assert!(timed_out_result(&testing::prompts()).contains("ask the user whether to try again"));
    }

    #[test]
    fn a_result_the_channel_does_not_see_is_marked_for_the_model() {
        let value = json!({"secret": 42});
        let public =
            successful_result(&testing::prompts(), value.clone(), ToolVisibility::SHOWN).unwrap();
        assert_eq!(parse(&public), value, "passed on unchanged");

        let hidden = parse(
            &successful_result(&testing::prompts(), value.clone(), ToolVisibility::CALL_ONLY)
                .unwrap(),
        );
        assert_eq!(hidden["result"], value);
        assert!(hidden["note"].as_str().unwrap().contains("Do not quote or reveal it"));
        let without_result = parse(
            &successful_result(&testing::prompts(), value.clone(), ToolVisibility::WITHOUT_RESULT)
                .unwrap(),
        );
        assert_eq!(without_result, hidden, "the result is what counts, not the arguments");
    }

    #[test]
    fn a_result_that_is_text_is_given_as_text() {
        let text = json!("1. Collect.\n2. Group.");
        assert_eq!(
            successful_result(&testing::prompts(), text.clone(), ToolVisibility::SHOWN).unwrap(),
            "1. Collect.\n2. Group.",
            "not a JSON string"
        );
        let hidden =
            successful_result(&testing::prompts(), text, ToolVisibility::CALL_ONLY).unwrap();
        assert!(
            hidden.starts_with("1. Collect.\n2. Group.\n\n[")
                && hidden.contains("Do not quote or reveal it"),
            "{hidden}"
        );
    }
}
