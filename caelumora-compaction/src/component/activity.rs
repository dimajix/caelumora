//! The operation `compact` of `compaction` (issues 284, 645), and the activity it is invoked by:
//! the agent compacts its context on its own once its context fills `threshold` of its model's
//! context size.
//!
//! How full the context is, is measured by the calls made on it and estimated beyond them
//! (`Branch::token_positions`); only once a call made on the branch measured it, not
//! right after a compaction, whose branch no call measured yet. A model that reports no context
//! size gives nothing to measure against: its agent does not compact on its own, which the
//! component says once.
//!
//! The operation is no tool its model is offered: it is a person's (`Invokers::Person`), who
//! invokes it as `/compact`, and the agent itself invokes it as its activity (`Invoker::Agent`),
//! which is always admitted. It writes the agent's transcript (`turn://transcript`): a call of it
//! is given the branch it replaces the start of (`Turn::branch`), and runs alone.

use super::{nothing_to_compact, CompactionComponent, COMPACT_SUMMARY};
use async_trait::async_trait;
use caelumora_agent_body::situation::Situation;
use caelumora_agent_internal::activity::ActivityProvider;
use caelumora_agent_internal::tool::{Invocation, Tool, ToolError, ToolOutput, ToolResult};
use caelumora_agent_internal::turn::{Turn, TRANSCRIPT};
use caelumora_api::operation::Operation;
use caelumora_domain::agent::Branch;
use caelumora_domain::operation::{Access, Accesses, Invokers, OperationDescription};
use caelumora_domain::value::operation_name::OperationName;
use serde_json::Value;
use std::sync::Arc;

/// What the agent is told it does as it compacts on its own.
const ACTIVITY: &str = "compacting its context";

/// The name of the operation.
const COMPACT_NAME: &str = "compact";

/// The operation `compact` (issue 645): compacts the context of the agent of the turn it is
/// carried out in, on the branch it is given (`Turn::branch`), and tells what it did - also that
/// there was nothing to compact. What replaces the start of the branch comes with its output.
#[derive(Debug)]
pub(super) struct Compact {
    description: OperationDescription,
    /// What compacts the context, and when it is due.
    compaction: Arc<CompactionComponent>,
}

impl Compact {
    /// The operation, compacting with `compaction`.
    pub(super) fn new(compaction: Arc<CompactionComponent>) -> Self {
        let description = OperationDescription {
            summary: Some(COMPACT_SUMMARY.to_string()),
            // Not the model's: the agent compacts as it is due (its activity, always admitted).
            invokers: Invokers::Person,
            accesses: Accesses::Declared(vec![Access::write(TRANSCRIPT)]),
            ..OperationDescription::new(OperationName::fixed(COMPACT_NAME))
        };
        Self { description, compaction }
    }
}

impl Operation for Compact {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for Compact {
    async fn execute(&self, _: &Invocation<'_>, turn: &Turn<'_>) -> ToolResult<ToolOutput> {
        let failed = |reason: String| {
            ToolError::ExecutionFailed(format!(
                "{} could not compact its context: {reason}",
                turn.agent_name()
            ))
        };
        let branch = turn.branch().ok_or_else(|| failed("it was given no branch".to_string()))?;
        let compacted =
            self.compaction.compact(turn, branch).await.map_err(|e| failed(e.to_string()))?;
        // Told in words derived from the transcript's numbers: as the turn's label.
        Ok(match compacted {
            Some((told, replacement)) => {
                ToolOutput::of_turn(Value::String(told), turn).replace(replacement)
            }
            None => ToolOutput::of_turn(Value::String(nothing_to_compact(turn.agent_name())), turn),
        })
    }
}

impl ActivityProvider for Compact {
    fn activity(&self) -> &str {
        ACTIVITY
    }

    fn is_due(&self, situation: &Situation<'_>, branch: &Branch<'_>) -> bool {
        self.compaction.is_due(situation, branch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::testing::{component, nothing, Before};
    use crate::testing::{heard, two_calls, Scripted};
    use crate::CompactionError;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_agent_internal::testing::workspace_turn;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{CallMeasures, Message, MessageId, MessageRole};
    use caelumora_kernel::workspace::testing::session_with_workspace;

    /// The operation, with `strategy`.
    fn compact(strategy: &Arc<Scripted>) -> Compact {
        Compact::new(Arc::new(component(strategy)))
    }

    /// What compacting on its own tells, after `before`, with `strategy`.
    async fn carry_out(strategy: Scripted, before: Before) -> ToolResult<String> {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        agent_channel
            .record_heard(ThreadId::line(world.session.channels()[0].id()), vec![heard("u1")]);
        let activity = compact(&Arc::new(strategy));
        let mut turn = workspace_turn(&world, &mut agent_channel);
        before(&mut turn, world.agent);
        turn.carry_out_activity(&activity).await
    }

    #[tokio::test]
    async fn compacting_on_its_own_tells_what_it_did_and_why_it_failed() {
        let compacted = carry_out(Scripted::default(), two_calls).await;
        assert_eq!(
            compacted.ok().as_deref(),
            Some("Jonathan compacted its context: 3 messages replaced, 2 kept as they were.")
        );
        let nothing = carry_out(Scripted::default(), nothing).await;
        assert!(
            matches!(nothing, Ok(ref said) if said.contains("found nothing to compact")),
            "{nothing:?}"
        );
        let failed =
            carry_out(Scripted::failing(|| CompactionError::ModelUnreachable), two_calls).await;
        assert!(
            matches!(
                failed,
                Err(ToolError::ExecutionFailed(ref reason))
                    if reason
                        == "Jonathan could not compact its context: its model could not be asked"
            ),
            "{failed:?}"
        );
    }

    /// Issue 645: the operation works on the branch its view is given; given none - a view that
    /// is no activity's - it fails rather than compacting what it cannot read.
    #[tokio::test]
    async fn it_works_on_the_branch_it_is_given_and_fails_without_one() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        agent_channel
            .record_heard(ThreadId::line(world.session.channels()[0].id()), vec![heard("u1")]);
        let mut turn = workspace_turn(&world, &mut agent_channel);
        two_calls(&mut turn, world.agent);
        let without = turn.call(&compact(&Arc::new(Scripted::default())), &Value::Null, None).await;
        assert!(
            matches!(
                without,
                Err(ToolError::ExecutionFailed(ref reason)) if reason.ends_with("given no branch")
            ),
            "{without:?}"
        );
        let given = turn.carry_out_activity(&compact(&Arc::new(Scripted::default()))).await;
        assert!(
            matches!(given, Ok(ref said) if said.contains("compacted its context")),
            "carried out as an activity, on the turn's branch: {given:?}"
        );
    }

    #[tokio::test]
    async fn it_is_due_once_a_call_measured_the_context_that_full() {
        let world = session_with_workspace().await;
        let activity = compact(&Arc::new(Scripted::default()));
        let mut agent_channel = AgentChannel::default();
        agent_channel
            .record_heard(ThreadId::line(world.session.channels()[0].id()), vec![heard("hello")]);
        let mut turn = workspace_turn(&world, &mut agent_channel);
        assert!(!activity.is_due(&turn.situation(), &turn.branch()), "nothing measured");

        let call = |prompt: u64, size: Option<u64>| Message {
            sender_id: ActorId::Agent(world.agent),
            role: MessageRole::Assistant,
            content: Some("x".to_string()),
            measures: Some(CallMeasures {
                prompt_tokens: Some(prompt),
                completion_tokens: Some(1),
                context_size: size,
                ..CallMeasures::default()
            }),
            classification: Classification::PUBLIC,
            ..make_message(MessageId::new())
        };
        turn.record_said(call(700, Some(1000)));
        assert!(!activity.is_due(&turn.situation(), &turn.branch()), "701 of 1000");
        turn.record_said(call(800, Some(1000)));
        assert!(activity.is_due(&turn.situation(), &turn.branch()), "801 of 1000");
        turn.record_said(call(900, None));
        assert!(
            !activity.is_due(&turn.situation(), &turn.branch()),
            "nothing to measure against without a size"
        );
    }
}
