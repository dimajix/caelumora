//! Who invoked a call of an operation, and who may (issue 645): its agent's model, a person by a
//! command, or the agent of its own accord (`Invoker`); anyone, or the model or a person alone
//! (`Invokers`).

use crate::user::UserId;
use serde::{Deserialize, Serialize};

/// Who invoked a call (issue 645): its agent's model - the default -, a person by a command, or the
/// agent of its own accord, as an activity is due. Kept with the call (`ToolCall::invoker`), so
/// that what the call does and how it is told may follow who asked for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Invoker {
    /// The model of the agent whose call it is.
    #[default]
    Model,
    /// The person who asked for it by a command: a user - whoever answers for something is a
    /// person, so that no agent's call is ever taken for a person's agreement.
    Person(UserId),
    /// The agent itself, of its own accord.
    Agent,
}

impl Invoker {
    /// Whether the agent's model invoked it, the default.
    pub(crate) fn is_model(&self) -> bool {
        *self == Invoker::Model
    }
}

/// Who may invoke an operation (issue 645): anyone - the default -, its agent's model alone, or a
/// person alone. An operation bound to one invoker by its nature says so: the course of the
/// model's own turn - its end, its plan, a pause - is the model's, and so is a tool that reaches
/// an effect a person reaches in their own name, or that names what it reaches by the agent's
/// transcript; what only shows a person what the agent keeps is a person's. The agent itself
/// invokes only the operation of an activity of its own (`ActivityProvider`), which any operation
/// admits. A model is offered only what it may invoke, and a call of what its invoker may not
/// invoke is answered as one of an unknown tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Invokers {
    /// The model and a person alike.
    #[default]
    Anyone,
    /// The agent's model alone.
    Model,
    /// A person alone.
    Person,
}

impl Invokers {
    /// Whether `invoker` may invoke the operation: the agent itself always, the model and a person
    /// where it is theirs.
    pub fn admits(&self, invoker: &Invoker) -> bool {
        match invoker {
            Invoker::Agent => true,
            Invoker::Model => matches!(self, Invokers::Anyone | Invokers::Model),
            Invoker::Person(_) => self.admits_persons(),
        }
    }

    /// Whether a person may invoke it: what a person's line may name (issue 645).
    pub fn admits_persons(&self) -> bool {
        matches!(self, Invokers::Anyone | Invokers::Person)
    }

    /// Whether anyone may invoke it, the default.
    pub(crate) fn is_anyone(&self) -> bool {
        *self == Invokers::Anyone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call is the model's unless it says otherwise, and says who else invoked it.
    #[test]
    fn an_invoker_is_the_model_unless_named() {
        assert_eq!(Invoker::default(), Invoker::Model);
        let alice = UserId::new();
        let written = serde_json::to_value(Invoker::Person(alice)).unwrap();
        assert_eq!(written, serde_json::json!({ "person": alice }));
        assert_eq!(serde_json::from_value::<Invoker>(written).unwrap(), Invoker::Person(alice));
        assert_eq!(serde_json::to_value(Invoker::Agent).unwrap(), serde_json::json!("agent"));
    }

    /// An operation is anyone's unless it says whose it is, and the agent itself invokes any.
    #[test]
    fn an_operation_admits_whom_it_is_for_and_the_agent_itself() {
        let alice = Invoker::Person(UserId::new());
        let admitted = |invokers: Invokers| {
            [Invoker::Model, alice, Invoker::Agent].map(|invoker| invokers.admits(&invoker))
        };
        assert_eq!(Invokers::default(), Invokers::Anyone);
        assert_eq!(admitted(Invokers::Anyone), [true, true, true]);
        assert_eq!(admitted(Invokers::Model), [true, false, true], "the model's alone");
        assert_eq!(admitted(Invokers::Person), [false, true, true], "a person's alone");
        assert_eq!(serde_json::to_value(Invokers::Person).unwrap(), serde_json::json!("person"));
    }
}
