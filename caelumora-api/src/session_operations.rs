//! The operations of a session (issue 645): the one interface by which whoever issues them lists
//! the session's operations and finds the one a line begins (`SessionOperationsReader`), and has
//! the kernel carry one out (`SessionOperationsWriter`). The kernel finds them among the session's
//! commands and asks, for each, whether the issuer may invoke it (`Invokers`), see it in the
//! channel (`ShowCommand`) and run it (`ExecuteCommand`).

use crate::command::CommandResult;
use async_trait::async_trait;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::value::operation_name::OperationName;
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
/// library being trusted for its honesty (issue 516).
#[async_trait]
pub trait SessionOperationsWriter: Send + Sync {
    /// Carries out the operation named `operation` - by its name, not an alias - with `arguments`,
    /// the object its parameters name, in `thread` of the issuer's channel, and answers the
    /// command's output and whom it is for, which whoever invoked it tells.
    ///
    /// # Errors
    /// `CommandError::Unknown` for one the issuer may not invoke or see, or where an agent invokes
    /// it in a thread it takes no part in; `Forbidden` if they may see but not run it; otherwise
    /// whatever the operation reports.
    async fn invoke(
        &self,
        operation: &OperationName,
        arguments: &Value,
        thread: ThreadId,
    ) -> CommandResult<CommandOutput>;
}
