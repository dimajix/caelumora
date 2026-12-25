//! The operations of a session (issue 645): the one interface by which whoever issues them lists
//! the session's operations and finds the one a line begins (`SessionOperationsReader`), and has
//! the kernel carry one out (`SessionOperationsWriter`). The kernel finds them among the session's
//! commands and asks, for each, whether the issuer may invoke it (`Invokers`), see it in the
//! channel (`ShowCommand`) and run it (`ExecuteCommand`).

use crate::command::CommandResult;
use async_trait::async_trait;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::command::CommandOutput;
use caelumora_domain::message::MessageId;
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::value::operation_name::OperationName;
use caelumora_domain::work::TurnId;
use serde_json::Value;

/// What an issuer reads of the operations of its session (issue 645).
#[async_trait]
pub trait SessionOperationsReader: Send + Sync {
    /// The session's operations its issuer may invoke (`Invokers`) and see in the channel
    /// (`ShowCommand`), sorted by name.
    async fn operations(&self) -> Vec<OperationDescription>;

    /// The operation of them that `line` begins with - by its name or an alias - and the rest of
    /// the line, its arguments, if the issuer may invoke and see it: one they may not see is
    /// unknown to them, and the line is answered as one no operation begins.
    async fn begun_by<'l>(&self, line: &'l str) -> Option<(OperationDescription, &'l str)>;
}

/// What an issuer has the kernel carry out the operations of its session by (issue 645): in the
/// issuer's context, reading as the issuer reads, as it is called - the session keeps nothing a
/// turn changes until it completes. Whether an agent's call needed and got approval is decided on
/// its side before it invokes, as for every tool: the writer carries out what it is asked to, a
/// plugin of the agent side being trusted for its honesty.
#[async_trait]
pub trait SessionOperationsWriter: Send + Sync {
    /// Carries out the operation named `operation` - by its name, not an alias - with `arguments`,
    /// the object its parameters name, where `invoked` says - in its thread of the issuer's
    /// channel, as the call it names, if a model made it -, and answers the command's output and
    /// whom it is for, which whoever invoked it tells.
    ///
    /// # Errors
    /// `CommandError::Unknown` for one the issuer may not invoke or see, or where an agent invokes
    /// it in a thread it takes no part in; `Forbidden` if they may see but not run it; `Failed` for
    /// a model's invocation without its call, or a person's with one; otherwise whatever the
    /// operation reports.
    async fn invoke(
        &self,
        operation: &OperationName,
        arguments: &Value,
        invoked: InvokedIn,
    ) -> CommandResult<CommandOutput>;
}

/// Where an operation of the session is invoked (issue 690): the thread of the issuer's channel
/// and, for a model's call, the turn's call - what an operation hangs what it does at, as an
/// agent's tool knows it from its turn.
#[derive(Debug, Clone, Copy)]
pub struct InvokedIn {
    pub thread: ThreadId,
    /// The turn's call where a model invokes it, `None` where a person does: what the kernel
    /// refuses to mix up (`CommandError::Failed`).
    pub turn_call: Option<TurnCall>,
}

/// The call of an operation an agent's turn made for its model (issue 690): the message that
/// carries it and the turn that made it.
#[derive(Debug, Clone, Copy)]
pub struct TurnCall {
    pub message: MessageId,
    pub turn: TurnId,
}
