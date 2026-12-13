//! What the model is given as the result of a tool call (issues 15, 57): what the tool gave, marked
//! where the channel does not see it, or what happened instead and what to do next: a call that
//! did not run - denied, declined, never run as its turn ended (`Unrun`) -, one interrupted
//! (`Interruption`), withheld or forbidden.

use crate::prompt::NAMESPACE;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::course::{TurnEnd, Unrun, UnrunResults};
use caelumora_domain::operation::CallVisibility;
use caelumora_domain::prompt_catalogue::{context, PromptCatalogue, PromptError, PromptTexts};
use caelumora_domain::tool::ToolResultStatus;
use caelumora_domain::work::Work;
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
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
    visibility: CallVisibility,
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

/// What the model is given as the result of a call that does not run (issue 687), as `why` says:
/// denied, unapprovable - by nobody, at admission (issue 610) or by the approver (issue 14) -,
/// timed out, declined, unanswered as whom it asked left (issue 482), skipped by a user (issue
/// 276), never run as its turn ended (issue 148), not run as its agent was loaded again (issues
/// 75, 377) - never run then, the model decides -, or cut off while it ran (issue 20) - it may
/// have taken effect and is never run again, the model checks before it calls it again.
pub(super) fn unrun_result(prompts: &PromptTexts, why: &Unrun<'_>) -> String {
    let text = |key| result_text(prompts, key, ());
    let message = match why {
        Unrun::Denied => text("denied"),
        Unrun::Unapprovable => text("unapprovable"),
        Unrun::TimedOut => text("timed_out"),
        Unrun::Declined => text("declined"),
        Unrun::Unanswered => text("unanswered"),
        Unrun::Skipped { by } => result_text(prompts, "skipped", context! { by => *by }),
        Unrun::Abandoned(end) => prompts
            .render(&cause_key(end), ())
            .and_then(|cause| result_text(prompts, "abandoned", context! { cause })),
        Unrun::NotExecuted => text("not_executed"),
        Unrun::CutOff => text("cut_off"),
    };
    unsuccessful_result(why.status(), message)
}

/// The results of the calls of a step of `work` - a turn's - that do not run: worded by the texts
/// of `catalogue` in the variant the work's profile names (`unrun_result`) - its model's, or the
/// one a turn resumed was begun with (issue 57) -, and labelled as the work is now (`Work::label`),
/// since a fixed text is written as the turn (issue 168); as the turn runs and as it resumes alike.
pub(crate) fn unrun_results(catalogue: &Arc<PromptCatalogue>, work: &Work) -> UnrunResults {
    let texts = work.context.frame.profile.texts(catalogue);
    UnrunResults::new(work.label(), move |why| unrun_result(&texts, why))
}

/// The key of the text that says why a turn ended with calls that never ran (issue 148), as the
/// model is told it: the kernel's for a turn given up (`kernel.given_up_cause`), the agents'
/// otherwise.
fn cause_key(end: &TurnEnd<'_>) -> String {
    match end {
        TurnEnd::Committed { cancelled: true } => {
            format!("{NAMESPACE}.results.ended_because.cancelled")
        }
        TurnEnd::Committed { cancelled: false } => {
            format!("{NAMESPACE}.results.ended_because.ended")
        }
        TurnEnd::GivenUp(reason) => reason.cause_key(),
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
    use caelumora_domain::course::ToolStep;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::tool::testing::make_ready_call;
    use serde_json::json;

    /// `result` as the JSON it is written as.
    fn parse(result: &str) -> Value {
        serde_json::from_str(result).expect("a result is a JSON object")
    }

    #[test]
    fn denial_and_timeout_are_distinguishable() {
        let prompts = testing::prompts();
        let denied = unrun_result(&prompts, &Unrun::Denied);
        let timed_out = unrun_result(&prompts, &Unrun::TimedOut);
        assert_eq!(parse(&denied)["status"], "denied");
        assert_eq!(parse(&timed_out)["status"], "timed_out");
        assert!(denied.contains("Do not repeat it"));
        // Nobody could decide on it: denied, and told so (issues 14, 610).
        let unapprovable = unrun_result(&prompts, &Unrun::Unapprovable);
        assert_eq!(parse(&unapprovable)["status"], "denied");
        assert!(unapprovable.contains("No one here can approve"), "{unapprovable}");
        assert!(timed_out.contains("ask the user whether to try again"));
    }

    /// Issue 168: a call that does not run is labelled as its turn, not as its channel - one that
    /// has seen nothing but what is public.
    #[test]
    fn a_call_that_does_not_run_is_labelled_as_its_turn() {
        let work = Work { seen: Some(Classification::PUBLIC), ..Work::default() };
        assert_ne!(work.classification, Classification::PUBLIC, "its channel is above");
        let mut step = ToolStep::new(MessageId::new(), vec![make_ready_call("ready")]);
        step.resume(&unrun_results(&testing::catalogue(), &work));
        let result = step.calls()[0].result().expect("answered");
        assert_eq!(result.classification, Classification::PUBLIC);
    }

    #[test]
    fn a_result_the_channel_does_not_see_is_marked_for_the_model() {
        let value = json!({"secret": 42});
        let public =
            successful_result(&testing::prompts(), value.clone(), CallVisibility::SHOWN).unwrap();
        assert_eq!(parse(&public), value, "passed on unchanged");

        let hidden = parse(
            &successful_result(&testing::prompts(), value.clone(), CallVisibility::CALL_ONLY)
                .unwrap(),
        );
        assert_eq!(hidden["result"], value);
        assert!(hidden["note"].as_str().unwrap().contains("Do not quote or reveal it"));
        let without_result = parse(
            &successful_result(&testing::prompts(), value.clone(), CallVisibility::WITHOUT_RESULT)
                .unwrap(),
        );
        assert_eq!(without_result, hidden, "the result is what counts, not the arguments");
    }

    #[test]
    fn a_result_that_is_text_is_given_as_text() {
        let text = json!("1. Collect.\n2. Group.");
        assert_eq!(
            successful_result(&testing::prompts(), text.clone(), CallVisibility::SHOWN).unwrap(),
            "1. Collect.\n2. Group.",
            "not a JSON string"
        );
        let hidden =
            successful_result(&testing::prompts(), text, CallVisibility::CALL_ONLY).unwrap();
        assert!(
            hidden.starts_with("1. Collect.\n2. Group.\n\n[")
                && hidden.contains("Do not quote or reveal it"),
            "{hidden}"
        );
    }
}
