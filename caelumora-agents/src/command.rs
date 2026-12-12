//! The kind of the commands an agent carries out itself (issues 269, 583) - `/skill`, `/compact` -,
//! which its components contribute: an agent's, beside the channel's commands
//! (`caelumora_kernel::command`), which the kernel keeps (issue 370). Who may ask an agent for one
//! is decided at its channel's door (issue 516).

use crate::turn::{Turn, TurnChanges};
use async_trait::async_trait;
use caelumora_api::command::CommandResult;
use caelumora_api::operation::Operation;
use caelumora_domain::agent::{Branch, BranchReplacement};
use caelumora_domain::command::CommandOutput;
use caelumora_domain::context::KnowledgeRef;
use caelumora_domain::message::Message;
use serde_json::Value;

/// A command an agent carries out itself (issues 269, 583) - `/skill`, `/compact` -, of agents run
/// here and elsewhere alike: given the view of the turn the agent carries it out in, as a tool's
/// call is given the view of its turn, and the branch of the agent's transcript the turn runs on.
/// What it changes it brings with its output (issue 667), which the agent takes over when it
/// succeeded and drops when it did not. Whom it was asked by is the turn's initiator. Its
/// components contribute it through `CommandProvider<dyn AgentCommand>`.
#[async_trait]
pub trait AgentCommand: Operation {
    /// Carries the command out with `args`, the arguments the rest of the input line after its name
    /// and the agent's handle gives it, read by its parameters (`read_arguments`) - reading its
    /// turn through `turn`, and working on `branch`, the agent's transcript, if it changes it
    /// (`/compact`). Each argument is there by its name, one not given left out, a required one
    /// always; what they name the command finds itself.
    ///
    /// # Errors
    /// As `ChannelCommand::execute`; a refusal that holds no `Refused` - a plugin's, told as a
    /// text - as `CommandError::PermissionDenied` (issue 596).
    async fn execute(
        &self,
        args: &Value,
        turn: &Turn<'_>,
        branch: &Branch<'_>,
    ) -> CommandResult<AgentCommandOutput>;
}

/// What a command of an agent brings (issue 667): what it answers, what it changes of its turn,
/// and how it replaces the start of its branch, if it does - which the agent takes over as it
/// succeeded. A command turn says no answer: an attachment a command puts aside goes with none.
#[derive(Debug)]
pub struct AgentCommandOutput {
    pub said: CommandOutput,
    pub changes: TurnChanges,
    pub replacement: Option<BranchReplacement>,
}

/// An answer that changes nothing.
impl From<CommandOutput> for AgentCommandOutput {
    fn from(said: CommandOutput) -> Self {
        Self { said, changes: TurnChanges::default(), replacement: None }
    }
}

impl AgentCommandOutput {
    /// The output with `message` given the agent to read, as the knowledge `knowledge` if it is.
    pub fn give(mut self, message: Message, knowledge: Option<KnowledgeRef>) -> Self {
        self.changes.give(message, knowledge);
        self
    }

    /// The output replacing the start of the agent's branch as `replacement` says.
    pub fn replace(mut self, replacement: BranchReplacement) -> Self {
        self.replacement = Some(replacement);
        self
    }
}
