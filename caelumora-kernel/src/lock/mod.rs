//! `KernelExecutor`: the lock service's executor bound to the kernel, which the kernel's procedures
//! are carried out in.
//!
//! A procedure (`caelumora_locks::Procedure`) is a change that has to hold objects a key names
//! (`caelumora_domain::lock::Key`) against other such changes: the lifecycle of a session, a
//! channel, a thread or a shared project, a channel's classification, what a session is put into or
//! given, and who takes part where. A session's attributes are changed by one too, as that holds
//! the session against other processes. A procedure lies with the subject whose object it is about
//! (`session::procedure`, `project::procedure`), one across services in `caelumora_procedures`.
//!
//! Whether a change is one is decided by that conflict, not by what it changes: putting a session
//! into another project changes an attribute, and is a procedure since deleting the project
//! enumerates the sessions that lie in it. An attribute that conflicts only with another write of
//! it is kept apart by its revision, without a procedure.
//!
//! A procedure within a session reads the session as its caller before it locks anything
//! (`session::procedure::in_session::InSession`); the others ask, once refused, whether their
//! caller may read it, and answer as for one that is not there otherwise (`Procedure::refused`).
//! Code procedures share is shared as functions, and what every procedure within a session does -
//! reaching, locking and finding it - by the step type they are written as (`InSession`).

#[cfg(any(test, feature = "test-support"))]
pub mod testing;

use crate::kernel::Kernel;
use caelumora_locks::{Procedure, ProcedureError, ProcedureExecutor};
use std::sync::{Arc, Weak};
use std::time::Duration;

/// The executor of the kernel's procedures: the lock service's, bound to the kernel they are
/// carried out in. Made once by the `KernelBuilder` (`bind`, `Kernel::procedures`), and held by the
/// entry points (the frontends, a plugin's writer, whoever follows an event), never by a building
/// block of a procedure.
#[derive(Debug)]
pub struct KernelExecutor {
    executor: Arc<ProcedureExecutor>,
    /// The kernel it carries the procedures out in, which holds it.
    kernel: Weak<Kernel>,
}

/// The executor `executor` bound to `kernel`, which holds it: only the kernel binds one, so that
/// nobody carries its procedures out by a table of locks of their own.
pub(crate) fn bind(executor: Arc<ProcedureExecutor>, kernel: Weak<Kernel>) -> KernelExecutor {
    KernelExecutor { executor, kernel }
}

impl KernelExecutor {
    /// Carries `procedure` out in the kernel, in a task of its own, and answers what it ended with.
    /// Dropping the answer leaves the procedure to go on.
    ///
    /// # Errors
    /// As `ProcedureExecutor::run`; `ProcedureError::Gone` once the kernel is gone.
    pub async fn run<P: Procedure<Context = Kernel>>(
        &self,
        procedure: P,
    ) -> Result<P::Output, P::Error> {
        self.executor.run(self.kernel()?, procedure).await
    }

    /// Admits no procedure any more, waits for those under way, then carries out `last` in the
    /// kernel, all within `within`; `None` if that was not enough. Once the kernel is gone, no
    /// procedure of it is under way: it answers at once.
    ///
    /// # Errors
    /// What `last` fails with; `ProcedureError::Gone` once the kernel is gone.
    pub async fn shut_down<P: Procedure<Context = Kernel>>(
        &self,
        last: P,
        within: Duration,
    ) -> Option<Result<P::Output, P::Error>> {
        match self.kernel() {
            Ok(kernel) => self.executor.shut_down(kernel, last, within).await,
            Err(gone) => Some(Err(gone.into())),
        }
    }

    /// The kernel, for a procedure to be carried out in.
    ///
    /// # Errors
    /// `ProcedureError::Gone` once it is gone.
    fn kernel(&self) -> Result<Arc<Kernel>, ProcedureError> {
        self.kernel.upgrade().ok_or(ProcedureError::Gone)
    }
}

#[cfg(test)]
mod tests {
    use crate::kernel::Kernel;
    use crate::session::testing::test_kernel;
    use async_trait::async_trait;
    use caelumora_entity::compensation::CompensationLog;
    use caelumora_locks::{Conflict, Locks, Procedure, ProcedureError};
    use std::sync::Arc;
    use std::time::Duration;

    /// A procedure that locks nothing and does nothing.
    struct Nothing;

    #[async_trait]
    impl Procedure for Nothing {
        type Plan = ();
        type Output = ();
        type Error = ProcedureError;
        type Context = Kernel;

        async fn enumerate(&self, _: &Kernel, _: &mut Locks<'_>) -> Result<(), Conflict> {
            Ok(())
        }

        async fn carry_out(
            self,
            _: (),
            _: &Kernel,
            _: &Locks<'_>,
            _: &mut CompensationLog,
        ) -> Result<(), ProcedureError> {
            Ok(())
        }
    }

    /// Once the kernel is gone, its executor carries nothing out, and answers a shutdown at once.
    #[tokio::test]
    async fn the_executor_of_a_kernel_gone_answers_gone() {
        let kernel = test_kernel();
        let executor = Arc::clone(kernel.procedures());
        executor.run(Nothing).await.expect("carried out while the kernel is there");
        drop(kernel);

        let run = executor.run(Nothing).await;
        assert!(matches!(run, Err(ProcedureError::Gone)), "run once it is gone: {run:?}");
        let shut_down = executor.shut_down(Nothing, Duration::from_secs(5)).await;
        assert!(
            matches!(shut_down, Some(Err(ProcedureError::Gone))),
            "shut down once it is gone: {shut_down:?}"
        );
    }
}
