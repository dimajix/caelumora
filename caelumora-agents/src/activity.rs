//! What an agent does of its own accord within a turn, before a model call (issues 284, 464, 645),
//! as a facet of its components - compacting its context -: when an operation of its component is
//! due, which the agent then invokes itself.
//!
//! The actor asks its activities before every call of its model whether one is due, and carries out
//! the first one due in the state `Busy`, telling the channel that it does so (`ActivityStarted`)
//! and what came of it (`ActivityFinished`); then it asks again, until none is due, and makes the
//! call. Each is tried at most once before a call (`Loop::try_activity`). What it carries out is
//! the activity's operation (`ActivityProvider::operation`), a `Tool`, invoked by the agent
//! (`Invoker::Agent`) without arguments (`carry_out`): not through the tool executor - nobody is
//! asked, and it is no call of the agent's model -, on the view of its turn and the branch of the
//! agent's transcript it works on (`Turn::branch`). It changes nothing (issue 667): what it
//! changes - how it replaces the start of its branch - comes with its output, which the actor
//! takes over as a call's (`TurnUnderWay::take_activity_output`); where the agent goes on after
//! it - its next call - is the actor's.

use crate::situation::Situation;
use crate::tool::{Invocation, Tool, ToolOutput, ToolResult};
use crate::turn::TurnUnderWay;
use caelumora_domain::agent::Branch;
use caelumora_domain::operation::Invoker;
use serde_json::Value;
use std::fmt::Debug;

/// When a component's operation is due of the agent's own accord, before a model call (issue
/// 284) - compacting its context -, and which operation that is (issue 645). An agent has any
/// number.
pub trait ActivityProvider: Send + Sync + Debug {
    /// What it does, as its channel is told it begins - "compacting its context".
    fn activity(&self) -> &str;

    /// Whether it is due before the next model call of `situation`, on `branch`.
    fn is_due(&self, situation: &Situation<'_>, branch: &Branch<'_>) -> bool;

    /// The operation the agent invokes once it is due: one of its component's, which takes no
    /// arguments and works on the turn's branch (`Turn::branch`). Its output's value, in words, is
    /// what came of it; failed, the turn ends, given up as failed.
    fn operation(&self) -> &dyn Tool;
}

/// Carries `activity` out in `turn`: its operation invoked by the agent, without arguments, on the
/// view of the turn and the branch it runs on - what came of it, which the actor takes over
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
    activity.operation().execute(&invocation, &view).await
}
