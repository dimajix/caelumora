//! The `planning` component: the `create_plan` tool, and the planning
//! prompt that nudges the model towards it (extended planning).

use crate::tool::{FixedTools, Invocation, Tool, ToolError, ToolOutput, ToolProvider, ToolResult};
use crate::turn::Turn;
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agent_body::prompt::{
    texts_of, writing_for_the_model, ContextError, PositionParams, Prompt, PromptPosition,
    PromptProvider,
};
use caelumora_agent_body::situation::Situation;
use caelumora_api::component::{ComponentFacets, ComponentKind, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::operation::{arguments, described, tool_text, Operation};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::course::Steering;
use caelumora_domain::operation::{
    Access, Accesses, CallPresentation, Invokers, OperationDescription, Parameter, Parameters,
    ValueSchema,
};
use caelumora_domain::plan::{Plan, PlanId, PlanStep};
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

/// A plan (issue 263): its `summary` and its `steps`, numbered.
pub const PLAN_PRESENTATION: CallPresentation = CallPresentation::new("plan");

pub const PLANNING_KIND: &str = "planning";

pub const CREATE_PLAN_TOOL_NAME: &str = "create_plan";

/// The text of the prompt part contributed by `PlanningComponent`'s `PromptProvider` impl, nudging
/// the model towards `create_plan` for anything non-trivial, in the prompt catalogue. Composed by
/// `TurnContextProvider` once per turn - in the system prompt, alongside the personality's own,
/// unless its `position` says otherwise -, it stays for the whole turn (including once a plan is
/// being executed), which is harmless: the far more specific instructions of the plan's steps
/// dominate by then.
const PLANNING: &str = "agent_internal.planning";

/// When to use the tool `create_plan` (`CreatePlanTool`): the `PromptProvider` contributing the
/// text `PLANNING`, which the context provider collects with every other prompt part (issue 99).
#[derive(Debug)]
pub struct PlanningComponent {
    /// The texts of its prompt part.
    prompts: PromptTexts,
    /// Where its prompt part goes: in the system prompt unless configured otherwise.
    position: PromptPosition,
}

impl PlanningComponent {
    /// The prompt part at `position`, its text from `prompts`.
    pub(crate) fn new(position: PromptPosition, prompts: PromptTexts) -> Self {
        Self { prompts, position }
    }
}

/// The tool `create_plan`: available at every point in a turn (not phase-gated) and without
/// approval, as a tool without an effect outside the turn - whoever wants to see plans first sets
/// a rule of a place that asks for it (issue 13), and `describe` shows them the plan. `execute`
/// parses the plan and checks its size, and changes nothing of the turn: the turn adopts the plan
/// from the successful call as its step is collected - as its plan, or as steps added to the plan
/// in progress (`TurnUnderWay::collected`, issue 668).
#[derive(Debug)]
struct CreatePlanTool {
    description: OperationDescription,
}

/// The tools of the component, their texts from `prompts`, told how many steps a plan has at most.
///
/// # Errors
/// `PromptError` if one of them cannot be had.
fn tools(prompts: &PromptTexts) -> Result<FixedTools, PromptError> {
    // What its texts are told.
    let values = context! { max_steps => Plan::MAX_STEPS };
    let create_plan = CreatePlanTool {
        description: described(
            prompts,
            NAMESPACE,
            PLANNING_KIND,
            OperationDescription {
                parameters: Parameters::new([
                    Parameter::required("summary"),
                    Parameter::required("steps").taking(ValueSchema::array(ValueSchema::object(
                        [("description", ValueSchema::string())],
                        ["description"],
                    ))),
                ]),
                summary: Some("Adopts a plan of steps for the agent's turn.".to_string()),
                presentation: PLAN_PRESENTATION,
                accesses: Accesses::Declared(vec![Access::write("turn://plan")]),
                // The course of the model's own turn.
                invokers: Invokers::Model,
                ..OperationDescription::new(OperationName::of_tool_name(CREATE_PLAN_TOOL_NAME))
            },
            &values,
        )?,
    };
    Ok(FixedTools::new(
        tool_text(prompts, NAMESPACE, PLANNING_KIND, "description", &values)?,
        vec![Arc::new(create_plan)],
    ))
}

#[async_trait]
impl PromptProvider for PlanningComponent {
    fn position(&self) -> PromptPosition {
        self.position
    }

    async fn get_prompt(&self, _situation: &Situation<'_>) -> Result<Prompt, ContextError> {
        // A fixed text of the agents': nothing confidential (issue 168).
        let text =
            self.prompts.render(PLANNING, context! { create_plan => CREATE_PLAN_TOOL_NAME })?;
        Ok(Prompt::classified(text, Classification::PUBLIC))
    }
}

#[derive(Deserialize)]
struct CreatePlanArgs {
    summary: String,
    steps: Vec<CreatePlanStepArg>,
}

#[derive(Deserialize)]
struct CreatePlanStepArg {
    description: String,
}

/// The plan the arguments `args` of a call of `tool` describe. Arguments that do not describe one
/// are the model's to correct - `InvalidParameter`, not a failure of the tool (issue 82) - and
/// serde's message says what is wrong with them.
fn parse_plan(tool: &OperationDescription, args: &Value) -> ToolResult<Plan> {
    let args: CreatePlanArgs = arguments(tool, args)?;

    Ok(Plan {
        id: PlanId::new(),
        summary: args.summary,
        steps: args.steps.into_iter().map(|s| PlanStep { description: s.description }).collect(),
    })
}

impl Operation for CreatePlanTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for CreatePlanTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let incoming = parse_plan(self.description(), invocation.arguments)?;
        // A plan larger than a plan may be is the model's to correct; the
        // plan in play stays as it was (issue 412).
        let planned = turn.planned_steps();
        let steps = planned.unwrap_or(0) + incoming.steps.len();
        if steps > Plan::MAX_STEPS {
            return Err(ToolError::InvalidParameter(format!(
                "the plan would have {steps} steps, but a plan has at most {}: make the steps larger",
                Plan::MAX_STEPS
            )));
        }
        // What it answers tells nothing. The turn adopts the plan the successful call asks of its
        // course as its step is collected (`TurnUnderWay::collected`, issue 668).
        let status = if planned.is_some() { "steps_added" } else { "accepted" };
        let output = ToolOutput::of_turn(serde_json::json!({ "status": status }), turn);
        Ok(output.steer(Steering::Plan(incoming)))
    }

    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        let plan = parse_plan(self.description(), arguments)?;
        let steps = plan
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{}. {}", i + 1, s.description))
            .collect::<Vec<_>>()
            .join("\n");
        Ok(Some(format!("Proposed plan: {}\n{}", plan.summary, steps)))
    }
}

pub fn register(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    kinds.register_async(
        writing_for_the_model(
            ComponentKind::new(PLANNING_KIND)
                .params::<PositionParams>()
                .provides::<dyn ToolProvider>()
                .provides::<dyn PromptProvider>(),
        ),
        |descriptor, context| async move {
            let texts = texts_of(&context).await?;
            let position = PositionParams::position_of(&descriptor.params, PromptPosition::Start)?;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ToolProvider>(Arc::new(tools(&texts)?));
            facets.insert::<dyn PromptProvider>(Arc::new(PlanningComponent::new(position, texts)));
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
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolCallState, ToolResultStatus};
    use serde_json::json;

    /// The tool `create_plan`, as the component gives it.
    fn create_plan() -> Arc<dyn Tool> {
        testing::tool_named(&tools(&testing::prompts()).unwrap(), CREATE_PLAN_TOOL_NAME)
    }

    #[test]
    fn create_plan_tool_requires_no_approval() {
        assert!(!create_plan().description().requires_approval);
    }

    #[test]
    fn create_plan_calls_are_shown_as_a_plan() {
        assert_eq!(create_plan().description().presentation, PLAN_PRESENTATION);
    }

    /// A call of `create_plan` with `params` that succeeded, as a step holds it once it ran: asking
    /// the course to adopt its plan.
    fn succeeded(params: Value) -> ToolCallState {
        let plan = parse_plan(create_plan().description(), &params).expect("a plan");
        let call = ToolCall {
            id: Some("1".to_string()),
            arguments: params,
            ..make_tool_call(CREATE_PLAN_TOOL_NAME)
        };
        let result = ToolCallResult::of(
            &call,
            ToolResultStatus::Ok,
            String::new(),
            Classification::default(),
        );
        ToolCallState::answered(
            call,
            ToolCallResult { steering: Some(Steering::Plan(plan)), ..result },
        )
    }

    #[tokio::test]
    async fn create_plan_accepts_a_plan_and_changes_nothing_of_the_turn() {
        let create_plan = create_plan();
        let mut agent_channel = AgentChannel::default();
        let turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);

        let params = json!({
            "summary": "Investigate and fix the bug",
            "steps": [
                { "description": "Reproduce the issue" },
                { "description": "Apply and verify the fix" },
            ]
        });

        let result = create_plan
            .execute(&Invocation::by_model(&params), &turn.view())
            .await
            .expect("accepted");
        assert_eq!(result.value["status"], "accepted");
        let Some(Steering::Plan(plan)) = result.steering else { panic!("asks for its plan") };
        assert_eq!(plan.steps.len(), 2, "the plan it was given");
        assert!(turn.plan().is_none(), "adopted as its step is collected, not by the tool");
    }

    #[tokio::test]
    async fn create_plan_adds_steps_once_a_plan_is_planned() {
        let create_plan = create_plan();
        let mut agent_channel = AgentChannel::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        let params = json!({ "summary": "more", "steps": [ { "description": "second" } ] });
        let earlier =
            succeeded(json!({ "summary": "first", "steps": [ { "description": "first" } ] }));
        turn.register_calls(
            MessageId::new(),
            vec![earlier, ToolCallState::approved(make_tool_call("x"))],
        );

        let result = create_plan
            .execute(&Invocation::by_model(&params), &turn.view())
            .await
            .expect("accepted");
        assert_eq!(result.value["status"], "steps_added", "an earlier call of its step planned");
    }

    #[tokio::test]
    async fn create_plan_tool_execute_rejects_malformed_arguments() {
        let create_plan = create_plan();
        let mut agent_channel = AgentChannel::default();
        let turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);

        let result = create_plan.execute(&Invocation::by_model(&json!({})), &turn.view()).await;
        assert!(
            matches!(result, Err(ToolError::InvalidParameter(_))),
            "the model is asked to correct the call: {result:?}"
        );
        assert!(turn.plan().is_none());
    }

    #[tokio::test]
    async fn a_plan_has_at_most_its_number_of_steps_those_planned_included() {
        let create_plan = create_plan();
        let mut agent_channel = AgentChannel::default();
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        let steps = |n: usize| {
            json!({
                "summary": "work",
                "steps": (0..n)
                    .map(|i| json!({ "description": format!("step {i}") }))
                    .collect::<Vec<_>>(),
            })
        };

        let result = create_plan
            .execute(&Invocation::by_model(&steps(Plan::MAX_STEPS + 1)), &turn.view())
            .await;
        assert!(
            matches!(&result, Err(ToolError::InvalidParameter(m)) if m.contains("at most 20")),
            "the model is asked to correct the call: {result:?}"
        );

        // An earlier call of the step planned one step less than a plan may have.
        let earlier = succeeded(steps(Plan::MAX_STEPS - 1));
        turn.register_calls(
            MessageId::new(),
            vec![earlier, ToolCallState::approved(make_tool_call("x"))],
        );
        let result = create_plan.execute(&Invocation::by_model(&steps(2)), &turn.view()).await;
        assert!(
            matches!(result, Err(ToolError::InvalidParameter(_))),
            "added, it would have one too many: {result:?}"
        );
        create_plan
            .execute(&Invocation::by_model(&steps(1)), &turn.view())
            .await
            .expect("the last step it may have");
    }

    #[test]
    fn create_plan_tool_describe_renders_summary_and_steps() {
        let create_plan = create_plan();
        let params = json!({
            "summary": "Investigate and fix the bug",
            "steps": [
                { "description": "Reproduce the issue" },
                { "description": "Find the root cause" },
            ]
        });

        let description = create_plan
            .describe(&params)
            .expect("valid plan should describe")
            .expect("a plan is described");
        assert!(description.contains("Investigate and fix the bug"));
        assert!(description.contains("1. Reproduce the issue"));
        assert!(description.contains("2. Find the root cause"));
    }

    #[tokio::test]
    async fn create_plan_tool_contributes_the_planning_system_prompt() {
        let mut agent_channel = AgentChannel::default();
        let turn = TurnUnderWay::begun(Default::default(), &mut agent_channel);
        let prompt = PlanningComponent::new(PromptPosition::Start, testing::prompts())
            .get_prompt(&turn.situation())
            .await
            .expect("prompt should be available");
        assert_eq!(
            prompt.text,
            "[Planning]\nBefore responding, decide whether this request needs \
            research or multiple steps to complete. If it does, gather any information you need using \
            the available tools, then call `create_plan` once with a short summary and an ordered list \
            of the steps you will take to fulfill the request. For simple requests that need no research and no multiple \
            steps, skip `create_plan` entirely and just answer directly.\n",
            "under a title of its own (issue 249)"
        );
    }

    #[test]
    fn parse_plan_extracts_summary_and_steps() {
        let args = json!({
            "summary": "Investigate and fix the bug",
            "steps": [
                { "description": "Reproduce the issue" },
                { "description": "Find the root cause" },
                { "description": "Apply and verify the fix" },
            ]
        });

        let plan = parse_plan(create_plan().description(), &args)
            .expect("valid create_plan arguments should parse");
        assert_eq!(plan.summary, "Investigate and fix the bug");
        assert_eq!(plan.steps.len(), 3);
        assert_eq!(plan.steps[0].description, "Reproduce the issue");
        assert_eq!(plan.steps[2].description, "Apply and verify the fix");
    }

    #[test]
    fn parse_plan_rejects_malformed_arguments() {
        let args = json!({ "summary": "missing steps field" });

        assert!(
            matches!(
                parse_plan(create_plan().description(), &args),
                Err(ToolError::InvalidParameter(ref m)) if m.contains("steps")
            ),
            "serde names what is missing"
        );
    }

    /// Issue 667: `create_plan` writes the turn's plan.
    #[test]
    fn create_plan_writes_the_turns_plan() {
        let plan = Accesses::Declared(vec![Access::write("turn://plan")]);
        assert_eq!(create_plan().accesses(&json!({})), plan);
    }
}
