//! The `ask_user` component (issue 165): the tool `ask_user`, with which
//! an agent asks users of its channel and waits for their answers.
//!
//! The tool is the simplest one that asks: its arguments are its questions
//! and whom they are put to, and its result is the answers, which it gives
//! the model as they are. Asking, waiting and checking the answers are not
//! the tool's (see `Tool::questions`). Its questions are never
//! sensitive: their answers go to the model.

use crate::tool::{FixedTools, Invocation, Tool, ToolError, ToolOutput, ToolProvider, ToolResult};
use crate::turn::Turn;
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agent_body::prompt::{texts_of, writing_for_the_model};
use caelumora_api::component::{ComponentFacets, ComponentKind, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::operation::{self, described, tool_text, Operation};
use caelumora_domain::operation::{
    CallPresentation, Invokers, OperationDescription, Parameter, Parameters, ValueSchema,
};
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use caelumora_domain::question::{
    Addressee, Question, Questions, MAX_CHOICES, MAX_HEADER_CHARS, MAX_QUESTIONS,
};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

/// Questions put to users (issue 268): its `questions` as they were
/// put, and whom they wait for (`ask`); once answered, nothing beyond
/// the record of the answers every call that asked shows.
pub const QUESTIONS_PRESENTATION: CallPresentation = CallPresentation::new("questions");

pub const ASK_USER_KIND: &str = "ask_user";

pub const ASK_USER_TOOL_NAME: &str = "ask_user";

/// The tool `ask_user`.
#[derive(Debug)]
struct AskUserTool {
    description: OperationDescription,
}

/// The tools of the component, their texts from `prompts`, told the limits of a call.
///
/// # Errors
/// `PromptError` if one of them cannot be had.
fn tools(prompts: &PromptTexts) -> Result<FixedTools, PromptError> {
    let limits = context! {
        max_questions => MAX_QUESTIONS,
        max_choices => MAX_CHOICES,
        max_header_chars => MAX_HEADER_CHARS,
    };
    let choice = ValueSchema::object(
        vec![
            ("label", ValueSchema::string()),
            ("description", ValueSchema::string()),
            ("recommended", ValueSchema::boolean()),
        ],
        vec!["label"],
    );
    let question = ValueSchema::object(
        vec![
            ("header", ValueSchema::string()),
            ("question", ValueSchema::string()),
            ("choices", ValueSchema::array(choice)),
            ("multi_select", ValueSchema::boolean()),
        ],
        vec!["header", "question"],
    );
    let ask_user = AskUserTool {
        description: described(
            prompts,
            NAMESPACE,
            ASK_USER_KIND,
            OperationDescription {
                parameters: Parameters::new([
                    Parameter::required("questions").taking(ValueSchema::array(question)),
                    Parameter::required("ask").taking(ValueSchema::array(ValueSchema::string())),
                ]),
                summary: Some("Asks the users questions and waits for their answers.".to_string()),
                presentation: QUESTIONS_PRESENTATION,
                // A person asks others by writing to them.
                invokers: Invokers::Model,
                ..OperationDescription::new(OperationName::of_tool_name(ASK_USER_TOOL_NAME))
            },
            &limits,
        )?,
    };
    Ok(FixedTools::new(
        tool_text(prompts, NAMESPACE, ASK_USER_KIND, "description", &limits)?,
        vec![Arc::new(ask_user)],
    ))
}

/// The arguments of `ask_user`: the questions, and the handles of the users
/// to ask.
#[derive(Deserialize)]
struct AskUser {
    questions: Vec<Question>,
    ask: Vec<String>,
}

impl Operation for AskUserTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for AskUserTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        _turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        // The executor runs it only with its answers.
        let answers = invocation.answers.ok_or_else(|| {
            ToolError::ExecutionFailed("it ran without the answers to its questions".to_string())
        })?;
        // What users wrote: classified as the channel, as configured for none.
        Ok(serde_json::json!({
            "answered_by": answers.answered_by_name,
            "responses": answers.responses,
        })
        .into())
    }

    fn questions(&self, arguments: &Value) -> ToolResult<Option<Questions>> {
        let AskUser { questions, ask } = operation::arguments(self.description(), arguments)?;
        Ok(Some(Questions {
            questions,
            ask: ask.into_iter().map(Addressee::Handle).collect(),
            sensitive: false,
        }))
    }
}

pub fn register(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    kinds.register_async(
        writing_for_the_model(ComponentKind::new(ASK_USER_KIND).provides::<dyn ToolProvider>()),
        |_descriptor, context| async move {
            let texts = texts_of(&context).await?;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ToolProvider>(Arc::new(tools(&texts)?));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use crate::turn::TurnUnderWay;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::question::{GivenAnswers, Response};

    #[test]
    fn its_arguments_are_its_questions_put_to_the_handles_named() {
        let tool = testing::tool_named(&tools(&testing::prompts()).unwrap(), ASK_USER_TOOL_NAME);
        let params = serde_json::json!({
            "questions": [
                {
                    "header": "Database",
                    "question": "Which one?",
                    "choices": [
                        { "label": "Postgres", "recommended": true },
                        { "label": "SQLite" },
                    ],
                },
                { "header": "Name", "question": "What should it be called?" },
            ],
            "ask": ["@alice", "bob"],
        });
        let questions = tool.questions(&params).unwrap().expect("it asks");
        assert_eq!(questions.check(), Ok(()));
        assert_eq!(
            questions.ask,
            [Addressee::Handle("@alice".to_string()), Addressee::Handle("bob".to_string())]
        );
        assert!(!questions.sensitive, "the answers go to the model");
        assert!(
            questions.questions[0].choices[0].recommended
                && questions.questions[1].choices.is_empty()
        );

        let without_ask =
            serde_json::json!({ "questions": [{ "header": "Name", "question": "Who?" }] });
        assert!(
            matches!(tool.questions(&without_ask), Err(ToolError::InvalidParameter(_))),
            "`ask` is required"
        );
    }

    #[test]
    fn its_calls_are_presented_as_questions() {
        assert_eq!(
            testing::tool_named(&tools(&testing::prompts()).unwrap(), ASK_USER_TOOL_NAME)
                .description()
                .presentation,
            QUESTIONS_PRESENTATION
        );
    }

    #[tokio::test]
    async fn its_result_is_the_answers_as_given() {
        let tool = testing::tool_named(&tools(&testing::prompts()).unwrap(), ASK_USER_TOOL_NAME);
        let mut agent_channel = AgentChannel::default();
        let turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        let params = serde_json::json!({
            "questions": [
                { "header": "Name", "question": "Who?" },
                {
                    "header": "Ok",
                    "question": "Go on?",
                    "choices": [{ "label": "yes" }, { "label": "no" }],
                },
            ],
            "ask": ["@alice"],
        });
        let questions = tool.questions(&params).unwrap().expect("it asks");
        let answers = GivenAnswers {
            questions,
            answered_by: ActorId::None,
            answered_by_name: "alice".to_string(),
            responses: vec![
                Response::Text { text: "Kaya".to_string() },
                Response::Chosen { chosen: vec!["yes".to_string()], other: None },
            ],
        };

        let output = tool
            .execute(
                &Invocation { answers: Some(&answers), ..Invocation::by_model(&params) },
                &turn.view(),
            )
            .await
            .unwrap();
        assert_eq!(
            output.value,
            serde_json::json!({
                "answered_by": "alice",
                "responses": [
                    { "kind": "text", "text": "Kaya" },
                    { "kind": "chosen", "chosen": ["yes"] },
                ],
            })
        );
        assert!(
            output.classification.is_none(),
            "classified as the channel, like what users write"
        );
        assert!(matches!(
            tool.execute(&Invocation::by_model(&params), &turn.view()).await,
            Err(ToolError::ExecutionFailed(_))
        ));
    }
}
