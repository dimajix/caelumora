//! The requests to invoke an operation of an agent that the channel's door admitted (issue 645):
//! what the kernel checks a call a person invoked against - who invoked it, of which agent, which
//! operation and with what arguments -, rather than take the agent side's word for it.

use super::ChannelLoop;
use caelumora_domain::actor::{ActorId, EventId};
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::tool::ToolCall;
use caelumora_domain::user::UserId;
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{self, PoisonError};

/// The most requests kept as admitted (`AdmittedInvocations`): one is taken as the agent's call of
/// it is admitted, which follows at once - unless the agent is busy meanwhile.
const ADMITTED_INVOCATIONS: usize = 256;

/// A person's request to invoke an operation of an agent, as the door admitted it (issue 645): the
/// event of the request, who asked, of which agent, the operation, and the arguments its
/// parameters read of the person's line (`read_arguments`).
#[derive(Debug)]
pub(super) struct AdmittedInvocation {
    pub(super) request: EventId,
    pub(super) by: UserId,
    pub(super) agent: ActorId,
    pub(super) operation: OperationDescription,
    pub(super) arguments: Value,
}

impl AdmittedInvocation {
    /// Whether `call` of the agent `agent`, made for the request `request` and said invoked by
    /// `by`, is the one this admitted: of its request, person and agent, of its operation, and
    /// with the arguments read of the person's line.
    fn is_made(&self, request: EventId, by: UserId, agent: ActorId, call: &ToolCall) -> bool {
        self.request == request
            && self.by == by
            && self.agent == agent
            && self.operation.is_tool_named(&call.function_name)
            && self.arguments == call.arguments
    }
}

/// The requests to invoke an operation of an agent the door admitted and no call was made of yet
/// (issue 645), one for each request, the oldest dropped beyond `ADMITTED_INVOCATIONS`.
#[derive(Debug, Default)]
pub(super) struct AdmittedInvocations(sync::Mutex<VecDeque<AdmittedInvocation>>);

impl AdmittedInvocations {
    /// Keeps `admitted`, in place of what was kept of its request before: a request admitted as it
    /// was sent is admitted again where the agent reads it back from the history.
    pub(super) fn admit(&self, admitted: AdmittedInvocation) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|kept| kept.request != admitted.request);
        if held.len() >= ADMITTED_INVOCATIONS {
            held.pop_front();
        }
        held.push_back(admitted);
    }

    /// Takes the one kept that `call` was made of (`AdmittedInvocation::is_made`); whether there
    /// was one.
    fn take(&self, request: EventId, by: UserId, agent: ActorId, call: &ToolCall) -> bool {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = held.iter().position(|kept| kept.is_made(request, by, agent, call));
        found.and_then(|at| held.remove(at)).is_some()
    }
}

impl ChannelLoop {
    /// Whether `call` of the agent `agent`, made for the request `request` - the event its work
    /// answers -, is one the person `by` was admitted to invoke there, with its arguments
    /// (`admit_command`): the request is taken, so that it is one call's alone (issue 645). The
    /// kernel's check that a call the agent side says a person invoked is theirs.
    pub(crate) fn take_invocation(
        &self,
        request: EventId,
        by: UserId,
        agent: ActorId,
        call: &ToolCall,
    ) -> bool {
        self.invocations.take(request, by, agent, call)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::value::operation_name::OperationName;
    use serde_json::json;

    /// Issue 645: a call is taken as the request admitted only where it is of that request, by its
    /// person, of its agent, of its operation and with the arguments read of the line - once.
    #[test]
    fn a_call_is_taken_only_as_admitted_and_once() {
        let invocations = AdmittedInvocations::default();
        let (request, by, agent) = (EventId::new(), UserId::new(), ActorId::Agent(AgentId::new()));
        let operation = OperationDescription::new(OperationName::fixed("run command"));
        let arguments = json!({ "command": "ls" });
        let admitted = || AdmittedInvocation {
            request,
            by,
            agent,
            operation: operation.clone(),
            arguments: arguments.clone(),
        };
        invocations.admit(admitted());
        invocations.admit(admitted());
        let call = ToolCall::new(None, "run_command", arguments.clone());
        let other = ToolCall { arguments: json!({ "command": "rm -r ." }), ..call.clone() };
        assert!(!invocations.take(request, by, agent, &other), "other arguments");
        let elsewhere = ActorId::Agent(AgentId::new());
        assert!(!invocations.take(request, by, elsewhere, &call), "another agent");
        let renamed = ToolCall { function_name: "run_other".to_string(), ..call.clone() };
        assert!(!invocations.take(request, by, agent, &renamed), "another tool");
        assert!(!invocations.take(request, UserId::new(), agent, &call), "another person");
        assert!(!invocations.take(EventId::new(), by, agent, &call), "another request");
        assert!(invocations.take(request, by, agent, &call), "as admitted");
        assert!(!invocations.take(request, by, agent, &call), "once, though admitted twice");
    }
}
