//! A call of a tool as it is recorded (`ToolCall`), how it ended (`ToolCallResult`,
//! `ToolResultStatus`) with what its tool gave its model (`ToolContent`), and where it stands while
//! its turn runs (`ToolCallState`, `ToolCallStatus`).

use crate::actor::ActorEvent;
use crate::approval::{Approval, ApprovalDecision};
use crate::confidentiality::Classification;
use crate::content::ContentRef;
use crate::context::KnowledgeRef;
use crate::course::Steering;
use crate::inquiry::InquiryId;
use crate::operation::{Accesses, CallPresentation, CallVisibility, Invoker};
use crate::question::{GivenAnswers, Questions};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ops::Not;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: Option<String>,
    pub function_name: String,
    /// `Null` where the call was published without its arguments.
    pub arguments: Value,
    /// The labels of the tool at the time of the call, stamped by the agent:
    /// what applied then counts, even if the tool changes later.
    #[serde(default, skip_serializing_if = "CallVisibility::is_shown")]
    pub visibility: CallVisibility,
    #[serde(default, skip_serializing_if = "CallPresentation::is_default")]
    pub presentation: CallPresentation,
    /// What its tool says the call does, in words for a person - put to whoever decides on it,
    /// and shown with it -, stamped by the agent as it admits the call (issue 586), and on a
    /// person's call by the command they make it with (`run_description` of `/workspace run`,
    /// issue 587). `None` where the tool says nothing of a call beyond its arguments, where it was
    /// answered before it was described, and where the arguments it is made from are withheld
    /// (`withhold_arguments`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Who invoked it (issue 645): its agent's model unless named - a person who had the agent
    /// call one of its operations, or who made a call of their own (`/workspace run`), as the
    /// kernel marks it (`UserActor::send_call`). A model is given a call it did not make in words
    /// (`calls_in_words`).
    #[serde(default, skip_serializing_if = "Invoker::is_model")]
    pub invoker: Invoker,
    /// Whether it is heard by the channel's participants with its result - a public act - or is
    /// the work of whoever made it (issue 652): as its operation declares it
    /// (`OperationDescription::heard`), stamped where its visibility is.
    #[serde(default, skip_serializing_if = "Not::not")]
    pub heard: bool,
}

impl ToolCall {
    /// A call of `function_name` with `arguments`, under `id` if it has one, invoked by its model:
    /// shown, presented as by default and work until it is stamped by what it is made with - an
    /// agent's call as the agent admits it, with what its tool declares; a person's by the command
    /// they make it with (`/workspace run`).
    pub fn new(id: Option<String>, function_name: impl Into<String>, arguments: Value) -> Self {
        Self {
            id,
            function_name: function_name.into(),
            arguments,
            visibility: CallVisibility::default(),
            presentation: CallPresentation::default(),
            description: None,
            invoker: Invoker::Model,
            heard: false,
        }
    }

    /// Withholds its arguments, and the description made of them, where they are not to be shown.
    pub fn withhold_arguments(&mut self) {
        self.arguments = Value::Null;
        self.description = None;
    }
}

/// How a tool call ended (issue 15). Everything but `Ok` means the tool did
/// not produce a result, and the model is told why in a form it can act on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolResultStatus {
    /// The tool ran; `content` is its result.
    #[default]
    Ok,
    /// A user declined the call.
    Denied,
    /// The `AccessPolicy` does not permit the call.
    Forbidden,
    /// No approval arrived in time.
    TimedOut,
    /// A person declined to answer the questions of the call (issue 165):
    /// the tool did not run.
    Declined,
    /// The tool rejected the arguments.
    InvalidArguments,
    /// The tool ran and failed.
    Failed,
    /// The tool never ran: the turn that made the call ended first (issue
    /// 148), or the server restarted or the session was stopped before it
    /// ran (issues 75, 377).
    NotExecuted,
    /// The tool ran, but was interrupted before it ended: the turn that made the call was
    /// cancelled or stopped meanwhile (issue 161), a user interrupted it (issue 276), or its agent
    /// was cut off while it ran (issue 20). What it did before is done; whether it took effect is
    /// unknown.
    Interrupted,
    /// No tool of that name exists.
    UnknownTool,
    /// The tool ran, but its result is classified so that it may not flow
    /// into the channel (issue 133); the model is told so instead.
    Withheld,
}

impl ToolResultStatus {
    pub fn is_ok(&self) -> bool {
        *self == ToolResultStatus::Ok
    }

    /// The status as the content of a result the tool did not give, with the `message` that says
    /// what happened and what to do next where there is one: `{"status": …, "message": …}`, else
    /// `{"status": …}`.
    pub fn as_content(self, message: Option<&str>) -> String {
        let mut content = serde_json::json!({ "status": self });
        if let Some(message) = message {
            content["message"] = message.into();
        }
        content.to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallResult {
    pub id: Option<String>,
    pub tool_name: String,
    /// What the model is given of the result in words (issue 586), beside its tool and its call's
    /// id and what it gave and showed (`files`, `shown`): the tool's output, or for any other
    /// status a JSON object of the `status` and, where it can be had, a `message`; the status
    /// alone where only how the call ended is given (`ToolResultStatus::as_content`,
    /// `Message::names_only`), and empty where the result is not published
    /// (`Message::published`).
    pub content: String,
    /// Omitted when `Ok`.
    #[serde(default, skip_serializing_if = "ToolResultStatus::is_ok")]
    pub status: ToolResultStatus,
    /// Who sees it: the call's flags; `content` is empty where it was
    /// published without its result.
    #[serde(default, skip_serializing_if = "CallVisibility::is_shown")]
    pub visibility: CallVisibility,
    /// How the result is presented (issue 586): its call's, stamped by `of` as `visibility` is.
    #[serde(default, skip_serializing_if = "CallPresentation::is_default")]
    pub presentation: CallPresentation,
    /// Who invoked its call (issue 645): its call's, stamped by `of` as `visibility` is, so that a
    /// result is told a model as its call is where they are kept apart (`calls_in_words`).
    #[serde(default, skip_serializing_if = "Invoker::is_model")]
    pub invoker: Invoker,
    /// Whether it is heard with its call (issue 652): its call's, stamped by `of` as `visibility`
    /// is.
    #[serde(default, skip_serializing_if = "Not::not")]
    pub heard: bool,
    /// How sensitive `content` is and for whom (issue 133): as the tool
    /// classified its result, else as the tool is configured, else as the
    /// channel. Never above the channel: what may not flow into it is
    /// withheld.
    pub classification: Classification,
    /// When the tool started and finished running - or was interrupted
    /// (issue 161) - only for a call that ran, not for one a decision or a
    /// check answered. Stored with the
    /// history; published with the call, even where its result is
    /// withheld: when it ran is the call's, not the result's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
    /// The questions the call asked and how they were answered or declined
    /// (issue 165), for the record - kept with the history and the
    /// transcript, published as `content` is, never given to the model,
    /// which learns of them only what the tool put into `content`. `None`
    /// for a call that asked nothing, or sensitive questions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<GivenAnswers>,
    /// Who approved or denied the call, if it needed approval (issue 419):
    /// whose answers decided it, each with the rule that answered for them,
    /// if one did, and when; empty where it timed out or nobody may approve.
    /// Whether it was approved says `status`. For the record, as `answers`,
    /// and never given to the model; published with the call even where
    /// its result is withheld, since every user was told the decision.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<ApprovalDecision>,
    /// What the tool gave its model besides `content` (issue 282): seen, not said - no attachment
    /// of the message, heard by no other agent, published as `content` is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ContentRef>,
    /// The attachments the call showed its model again, heard before - their references, not their
    /// content kept again (issue 282); published as `content` is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown: Vec<ContentRef>,
    /// What the tool read or wrote for the result its model was given (issue 538) - a file of a
    /// workspace by its place, the history of a channel of a session -, so that the transcript
    /// holds what the agent knows, as a `TranscriptEntry::Given` does; recorded with the turn as
    /// well. Never given to the model, nor published (`Message::published`): who may read what the
    /// agent saw reads it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knowledge: Vec<KnowledgeRef>,
    /// What the call asks of its turn's course (issue 668), where it succeeded and its tool asks
    /// anything (`ToolOutput::steer`): kept with the call in its turn's tool step, and read by the
    /// course as the step is collected - no part of the step's tool message, so never given to the
    /// model, nor recorded in the channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steering: Option<Steering>,
}

impl ToolCallResult {
    /// How `call` ended: `status`, and `content` for the model, classified
    /// `classification`. Carries the call's id, tool, flags and presentation, so that the
    /// result is published by what applied to the call, and shown as it was.
    pub fn of(
        call: &ToolCall,
        status: ToolResultStatus,
        content: String,
        classification: Classification,
    ) -> Self {
        Self {
            id: call.id.clone(),
            tool_name: call.function_name.clone(),
            content,
            status,
            visibility: call.visibility,
            presentation: call.presentation,
            invoker: call.invoker,
            heard: call.heard,
            classification,
            started_at: None,
            finished_at: None,
            answers: None,
            decisions: Vec::new(),
            files: Vec::new(),
            shown: Vec::new(),
            knowledge: Vec::new(),
            steering: None,
        }
    }
}

/// What a tool gives its model besides its value (issues 512, 547), before it is kept as the
/// result's (`ToolCallResult::files`): a file by its name and its bytes, kept as they are, whatever
/// they are (issue 552). What it is, its bytes tell, never the name nor the tool.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolContent {
    pub name: String,
    pub bytes: Bytes,
}

/// A tool call of the current step of a turn, and where it stands (issue
/// 165): kept with the turn, so that a step resumes after a restart.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallState {
    pub tool_call: ToolCall,
    /// Changed by the transitions of its step alone (`ToolStep`, issue 687), read by `status`.
    pub(crate) status: ToolCallStatus,
    /// Who decided its approval, once it was decided (issue 419): kept from
    /// the decision on, whatever the call waits for next, and taken into its
    /// result as it ends.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) decisions: Vec<ApprovalDecision>,
    /// What it reads and writes (issue 667), as its tool said of it as it was admitted
    /// (`Tool::accesses`): no call runs before an earlier one it conflicts with has ended. Left out
    /// where nothing is known - so also in a call stored before it was kept -, and then it
    /// conflicts with every call.
    #[serde(default, skip_serializing_if = "Accesses::is_unknown")]
    pub accesses: Accesses,
}

/// Where a tool call stands in its life - not how it ended, which its
/// result says (`ToolResultStatus`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[expect(
    clippy::large_enum_variant,
    reason = "kept once per call of a step; boxing the result would only cost an allocation"
)]
pub enum ToolCallStatus {
    /// A person decides whether it may run (issue 13), shown the call and its description, as
    /// `approval` asks. `id` is the approval's, from the agent's request to the decision (issue
    /// 81). Approved, it asks its `questions`, if it has any (issue 165).
    WaitingApproval {
        id: InquiryId,
        approval: Approval,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        questions: Option<Questions>,
    },
    /// A person gives the answers it runs with (issue 165); `id` is the
    /// questions', from the agent's request to the answer.
    WaitingAnswers { id: InquiryId, questions: Questions },
    /// It may run, with the `answers` to its questions if it asked any.
    /// They are never stored: a call ready when its turn is resumed after a
    /// restart is not run, but answered as not executed.
    Ready {
        #[serde(skip)]
        answers: Option<GivenAnswers>,
    },
    /// It runs since `started_at`, with the `answers` it was started with (issue 20): stored so
    /// before it starts, and until its end is taken over - held behind an earlier call that runs
    /// beside it (issue 667) -, so that a call found so as its turn is resumed - its agent cut off
    /// while it ran, or after it ended - is told as one that ran and may have taken effect, not as
    /// one that did not run.
    /// The answers are not stored, as those of a call ready to run are not: one cut off while it
    /// ran is resumed without the record of them.
    Running {
        started_at: DateTime<Utc>,
        #[serde(skip)]
        answers: Option<GivenAnswers>,
    },
    /// It ended - ran, or was answered before it ran - with its one result
    /// (issue 100).
    Finished(ToolCallResult),
}

impl ToolCallState {
    /// `tool_call`, waiting for a person's decision as `approval` asks
    /// (`ToolCallStatus::WaitingApproval`), and then to ask `questions`.
    pub fn pending(tool_call: ToolCall, approval: Approval, questions: Option<Questions>) -> Self {
        Self {
            tool_call,
            status: ToolCallStatus::WaitingApproval { id: InquiryId::new(), approval, questions },
            decisions: Vec::new(),
            accesses: Accesses::Unknown,
        }
    }

    /// `tool_call`, waiting for the answers to `questions` (`ToolCallStatus::WaitingAnswers`).
    pub fn asking(tool_call: ToolCall, questions: Questions) -> Self {
        Self {
            tool_call,
            status: ToolCallStatus::WaitingAnswers { id: InquiryId::new(), questions },
            decisions: Vec::new(),
            accesses: Accesses::Unknown,
        }
    }

    /// `tool_call`, to be run as it is.
    pub fn approved(tool_call: ToolCall) -> Self {
        let status = ToolCallStatus::Ready { answers: None };
        Self { tool_call, status, decisions: Vec::new(), accesses: Accesses::Unknown }
    }

    /// `tool_call`, answered with `result` before it ran: it is not run.
    pub fn answered(tool_call: ToolCall, result: ToolCallResult) -> Self {
        let status = ToolCallStatus::Finished(result);
        Self { tool_call, status, decisions: Vec::new(), accesses: Accesses::Unknown }
    }

    /// It, approved by `agreement` before anyone was asked: the person who invoked it answers for
    /// its agent, and agreed by invoking it (issue 645) - kept as who decided its approval is.
    pub fn agreed_to(self, agreement: ApprovalDecision) -> Self {
        Self { decisions: vec![agreement], ..self }
    }

    /// It, reading and writing what `accesses` names (issue 667).
    pub fn touching(self, accesses: Accesses) -> Self {
        Self { accesses, ..self }
    }

    /// Ends it with `result`, its one result (issue 100), which keeps the record of the answers it
    /// was to run with (issue 165), if it had any - unless they are sensitive
    /// (`GivenAnswers::record`) -, of who approved it (issue 419), and of when it started if it was
    /// running and `result` does not say: what is told as having run is what has a start (issue
    /// 145).
    pub(crate) fn finish(&mut self, mut result: ToolCallResult) {
        let answers = match &self.status {
            ToolCallStatus::Ready { answers } => answers.as_ref(),
            ToolCallStatus::Running { started_at, answers } => {
                result.started_at = result.started_at.or(Some(*started_at));
                answers.as_ref()
            }
            ToolCallStatus::WaitingApproval { .. }
            | ToolCallStatus::WaitingAnswers { .. }
            | ToolCallStatus::Finished(_) => None,
        };
        if let Some(answers) = answers {
            result.answers = answers.record();
        }
        result.decisions = self.decisions.clone();
        self.status = ToolCallStatus::Finished(result);
    }

    /// Where it stands.
    pub fn status(&self) -> &ToolCallStatus {
        &self.status
    }

    /// Its result, once it ended.
    pub fn result(&self) -> Option<&ToolCallResult> {
        match &self.status {
            ToolCallStatus::Finished(result) => Some(result),
            _ => None,
        }
    }

    /// Whether it ended.
    pub fn is_finished(&self) -> bool {
        self.result().is_some()
    }

    /// The approval it waits for, if it does.
    pub fn approval_id(&self) -> Option<InquiryId> {
        match &self.status {
            ToolCallStatus::WaitingApproval { id, .. } => Some(*id),
            _ => None,
        }
    }

    /// The questions it waits for the answers to, if it does.
    pub fn question_id(&self) -> Option<InquiryId> {
        match &self.status {
            ToolCallStatus::WaitingAnswers { id, .. } => Some(*id),
            _ => None,
        }
    }

    /// The event that withdraws the ask it waits for, if it waits for people: its approval,
    /// withdrawn of the approvers; its questions, closed for those they were shown to.
    pub fn withdrawal(&self) -> Option<ActorEvent> {
        match &self.status {
            ToolCallStatus::WaitingApproval { id, .. } => {
                Some(ActorEvent::InquiryWithdrawn { id: *id })
            }
            ToolCallStatus::WaitingAnswers { id, questions } => {
                Some(ActorEvent::InquiryClosed { id: *id, shown_to: questions.shown_to() })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::ToolMatcher;
    use crate::tool::testing::{make_tool_call, make_tool_description};

    #[test]
    fn a_result_is_written_without_its_status_when_ok_and_read_back() {
        let result: ToolCallResult = serde_json::from_value(serde_json::json!({
            "id": "1",
            "tool_name": "echo",
            "content": "hi",
            "classification": {"level": "internal"},
        }))
        .unwrap();
        assert_eq!(result.status, ToolResultStatus::Ok);
        assert!(!serde_json::to_string(&result).unwrap().contains("status"), "Ok is not written");

        let denied = ToolCallResult { status: ToolResultStatus::Denied, ..result };
        assert!(serde_json::to_string(&denied).unwrap().contains("\"status\":\"denied\""));
    }

    /// A call agreed to by the person who invoked it (issue 645) keeps them as who approved it,
    /// into its result as it ends.
    #[test]
    fn a_call_agreed_to_keeps_who_agreed_into_its_result() {
        use crate::actor::ActorId;
        use crate::user::UserId;
        let call = make_tool_call("echo");
        let alice = ActorId::User(UserId::new());
        let agreement = ApprovalDecision {
            by: alice,
            name: "alice".to_string(),
            by_rule: None,
            at: Utc::now(),
        };
        let mut state = ToolCallState::approved(call.clone()).agreed_to(agreement.clone());
        let result =
            ToolCallResult::of(&call, Default::default(), String::new(), Default::default());
        state.finish(result);
        let ToolCallStatus::Finished(result) = state.status() else { panic!("it ended") };
        assert_eq!(result.decisions, vec![agreement], "she approved it");
    }

    /// A call its model invoked is written without its invoker, and one stored without it is read
    /// back as its model's; one a person invoked keeps who.
    #[test]
    fn a_call_is_its_models_unless_it_names_its_invoker() {
        use crate::user::UserId;
        let call = make_tool_call("echo");
        let written = serde_json::to_value(&call).unwrap();
        assert!(written.get("invoker").is_none(), "the model is not written: {written}");
        let read: ToolCall = serde_json::from_value(written).unwrap();
        assert_eq!(read.invoker, Invoker::Model);
        let alice = UserId::new();
        let asked = ToolCall { invoker: Invoker::Person(alice), ..call };
        let read: ToolCall = serde_json::from_value(serde_json::to_value(&asked).unwrap()).unwrap();
        assert_eq!(read.invoker, Invoker::Person(alice));
    }

    #[test]
    fn a_call_state_is_read_back_as_written() {
        let call = ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({}),
            description: Some("Delete it?".to_string()),
            ..make_tool_call("delete")
        };
        let waiting = ToolCallState::pending(
            call.clone(),
            Approval {
                explicit: true,
                suggested: Some(ToolMatcher::proposed(
                    &make_tool_description(&call.function_name),
                    &call.arguments,
                )),
            },
            None,
        );
        let read: ToolCallState =
            serde_json::from_str(&serde_json::to_string(&waiting).unwrap()).unwrap();
        assert_eq!(read.approval_id(), waiting.approval_id());
        assert!(matches!(
            read.status(),
            ToolCallStatus::WaitingApproval { approval: Approval { explicit: true, .. }, .. }
        ));
        assert_eq!(read.tool_call.description.as_deref(), Some("Delete it?"), "with its call");
        let ready: ToolCallState = serde_json::from_str(
            &serde_json::to_string(&ToolCallState::approved(call.clone())).unwrap(),
        )
        .unwrap();
        assert!(matches!(ready.status(), ToolCallStatus::Ready { answers: None }));
    }

    /// Issue 668: what a call asks of its course is stored with its result, read back as it was -
    /// a plan, the turn's end -, and not written where it asks nothing.
    #[test]
    fn what_a_call_asks_of_its_course_is_stored_with_its_result() {
        use crate::course::{Landing, Steering};
        use crate::plan::{Plan, PlanId, PlanStep};
        let ended = |steering| ToolCallResult {
            steering,
            ..ToolCallResult::of(
                &make_tool_call("t"),
                ToolResultStatus::Ok,
                "{}".to_string(),
                Default::default(),
            )
        };
        let read = |result: &ToolCallResult| -> ToolCallResult {
            serde_json::from_value(serde_json::to_value(result).unwrap()).unwrap()
        };
        let steps = vec![PlanStep { description: "first".to_string() }];
        let plan = Plan { id: PlanId::new(), summary: "work".to_string(), steps };
        let Some(Steering::Plan(stored)) = read(&ended(Some(Steering::Plan(plan)))).steering else {
            panic!("a plan")
        };
        assert_eq!((stored.summary.as_str(), stored.steps.len()), ("work", 1));
        let end = read(&ended(Some(Steering::End { then: Landing::Asleep }))).steering;
        assert!(matches!(end, Some(Steering::End { then: Landing::Asleep })), "{end:?}");
        let plain = serde_json::to_value(ended(None)).unwrap();
        assert!(plain.get("steering").is_none(), "nothing asked is not written");
    }

    /// A status is written as the content of a result the tool did not give, with its message
    /// where there is one.
    #[test]
    fn a_status_is_written_as_a_result_s_content() {
        let denied = ToolResultStatus::Denied;
        assert_eq!(
            denied.as_content(Some("declined")),
            r#"{"message":"declined","status":"denied"}"#
        );
        assert_eq!(denied.as_content(None), r#"{"status":"denied"}"#);
    }

    /// Issue 586: a result is presented as its call, written with the presentation unless it is
    /// `default`.
    #[test]
    fn a_result_is_presented_as_its_call() {
        let ended = |call: &ToolCall| {
            ToolCallResult::of(call, ToolResultStatus::Ok, "{}".to_string(), Default::default())
        };
        let shell = CallPresentation::new("shell");
        let result = ended(&ToolCall { presentation: shell, ..make_tool_call("run_command") });
        assert_eq!(result.presentation, shell);
        assert_eq!(serde_json::to_value(&result).unwrap()["presentation"], "shell");
        let plain = serde_json::to_value(ended(&make_tool_call("look"))).unwrap();
        assert!(plain.get("presentation").is_none(), "`default` is not written");
        let read: ToolCallResult = serde_json::from_value(plain).unwrap();
        assert_eq!(read.presentation, CallPresentation::DEFAULT);
    }
}
