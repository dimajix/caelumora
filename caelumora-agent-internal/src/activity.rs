//! What an agent does of its own accord within a turn, before a model call (issues 284, 464, 645),
//! as a facet of its components - compacting its context -: an operation of its component, which
//! the agent invokes itself once it is due.
//!
//! The actor asks its activities before every call of its model whether one is due, and carries out
//! the first one due in the state `Busy`, telling the channel that it does so (`ActivityStarted`)
//! and what came of it (`ActivityFinished`); then it asks again, until none is due, and makes the
//! call. Each is tried at most once before a call (`Loop::try_activity`). An activity is itself the
//! operation it carries out, a `Tool`, invoked by the agent (`Invoker::Agent`) without arguments
//! (`carry_out`): not through the tool executor - nobody is asked, it is no call of the agent's
//! model, and no call is recorded -, on the view of its turn with the branch of the agent's
//! transcript it works on (`Turn::branch`). It changes nothing (issue 667): what it changes - how
//! it replaces the start of its branch - comes with its output, which the actor takes over
//! (`TurnUnderWay::take_activity_output`); where the agent goes on after it - its next call - is
//! the actor's. What it fails with is told the channel by its reason (`ActivityFailed`), as what
//! the agent did of its own accord, not as a model is told a call's failure.

use crate::tool::{Invocation, Tool, ToolError, ToolOutput, ToolResult};
use crate::turn::TurnUnderWay;
use caelumora_agent_body::situation::Situation;
use caelumora_domain::agent::Branch;
use caelumora_domain::operation::Invoker;
use serde_json::Value;

/// An operation of a component the agent invokes of its own accord, before a model call (issues
/// 284, 645) - compacting its context -: what it does, and when it is due. It takes no arguments
/// and works on the turn's branch (`Turn::branch`); its output's value, in words, is what came of
/// it, and failed, the turn ends, given up as failed. An agent has any number.
pub trait ActivityProvider: Tool {
    /// What it does, as its channel is told it begins - "compacting its context".
    fn activity(&self) -> &str;

    /// Whether it is due before the next model call of `situation`, on `branch`.
    fn is_due(&self, situation: &Situation<'_>, branch: &Branch<'_>) -> bool;
}

/// Why an activity was not carried out (issue 645): its operation failed, or what it brought could
/// not be taken over - told the channel by the failure's reason (`ToolError::reason`), as what the
/// agent did of its own accord, not as a model is told a call's failure.
#[derive(Debug, thiserror::Error)]
#[error("{}", .0.reason())]
pub(crate) struct ActivityFailed(#[source] pub(crate) ToolError);

/// Carries `activity` out in `turn`: invoked by the agent, without arguments, on the view of the
/// turn and the branch it runs on - what came of it, which the actor takes over
/// (`TurnUnderWay::take_activity_output`).
///
/// # Errors
/// What the operation fails with.
pub(crate) async fn carry_out(
    activity: &dyn ActivityProvider,
    turn: &TurnUnderWay<'_>,
) -> ToolResult<ToolOutput> {
    let branch = turn.branch();
    let view = turn.view().on_branch(&branch);
    let invocation = Invocation { arguments: &Value::Null, answers: None, invoker: Invoker::Agent };
    activity.execute(&invocation, &view).await
}
