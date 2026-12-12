//! Who invoked a call of an operation (issue 645): its agent's model, a person by a command, or
//! the agent of its own accord.

use crate::actor::ActorId;
use serde::{Deserialize, Serialize};

/// Who invoked a call (issue 645): its agent's model - every call until a person may invoke an
/// agent's operation -, a person by a command, or the agent of its own accord, as an activity is
/// due. Kept with the call (`ToolCall::invoker`), so that what the call does and how it is told
/// may follow who asked for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Invoker {
    /// The model of the agent whose call it is.
    #[default]
    Model,
    /// The person who asked for it by a command.
    Person(ActorId),
    /// The agent itself, of its own accord.
    Agent,
}

impl Invoker {
    /// Whether the agent's model invoked it - a call as every call was before a person could
    /// invoke one.
    pub fn is_model(&self) -> bool {
        *self == Invoker::Model
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::user::UserId;

    /// A call is the model's unless it says otherwise, and says who else invoked it.
    #[test]
    fn an_invoker_is_the_model_unless_named() {
        assert_eq!(Invoker::default(), Invoker::Model);
        let alice = ActorId::User(UserId::new());
        let written = serde_json::to_value(Invoker::Person(alice)).unwrap();
        assert_eq!(written, serde_json::json!({ "person": alice }));
        assert_eq!(serde_json::from_value::<Invoker>(written).unwrap(), Invoker::Person(alice));
        assert_eq!(serde_json::to_value(Invoker::Agent).unwrap(), serde_json::json!("agent"));
    }
}
