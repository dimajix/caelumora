//! The follower of the kernel (issues 593, 598): an entry point that carries out, for the running
//! sessions, what follows from events outside any procedure - the running channels following
//! whether their agents exist (`participant::Follow`), and a thread whose delegation was let go
//! closed with the agent it owns (`thread::Close`) -, which every program that runs sessions starts
//! with its kernel: without it, a deleted agent keeps running in the channels of a
//! running session until the session starts again, and a sub-agent nobody ends stays.
//!
//! A user's deletion is not followed (issue 649): a user acts only through a frontend, which shuts
//! a deleted record out - the REST server at the latest as it renews the user's token, the terminal
//! as it starts -, while an agent acts on its own in every channel it takes part in. One thing of a
//! deleted user goes on in a running channel until it starts again: its actor answers approvals by
//! the user's standing rules (`UserActor::answer_by_rule`). That is accepted: no API deletes a
//! user, only an operator in the store, and rarely while a session of theirs runs.

use super::participant::Follow;
use super::thread::Close;
use crate::kernel::Kernel;
use crate::lock::KernelExecutor;
use crate::session::{SessionError, SessionLoop, SessionRegister};
use caelumora_domain::agent::Agent;
use caelumora_domain::channel::{self, Channel, ChannelId, ThreadId};
use caelumora_domain::event::{EntityChange, GlobalEvent};
use caelumora_domain::session::SessionId;
use caelumora_locks::Procedure;
use caelumora_security::SecurityContext;
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;
use tokio_util::task::AbortOnDropHandle;
use tracing::warn;

/// Follows, for the whole kernel, what the running sessions are to follow: carries out a `Follow`
/// for every agent deleted or restored, and a `thread::Close` in the kernel's name for every
/// delegation let go in a running session (issue 598) - a consequence of what its giver did with
/// its own sub-agent; a session stopped meanwhile closes it as it starts
/// (`close_delegations_let_go`). Each in a task of its own, so that it misses no event while one
/// waits. After it lost events, it follows every running session again: each its agents, and each
/// thread of theirs whose delegation is let go. Stops receiving when dropped; a procedure under way
/// ends by itself.
pub struct SessionFollower {
    _following: AbortOnDropHandle<()>,
}

impl SessionFollower {
    /// Follows the sessions `kernel` runs, from now on: holding its register of sessions and its
    /// executor, which know the kernel weakly, so that it keeps no kernel alive.
    pub fn spawn(kernel: &Arc<Kernel>) -> Self {
        let sessions = Arc::clone(kernel.session_register());
        let procedures = Arc::clone(kernel.procedures());
        let mut events = kernel.event_bus().subscribe_all().into_receiver();
        let following = tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(event) => follow(&sessions, &procedures, &event),
                    Err(RecvError::Lagged(lost)) => {
                        warn!("The follower lost {lost} events and follows every session again");
                        let again = follow_again(Arc::clone(&sessions), Arc::clone(&procedures));
                        tokio::spawn(again);
                    }
                    // Not while the kernel holds the bus.
                    Err(RecvError::Closed) => return,
                }
            }
        });
        Self { _following: AbortOnDropHandle::new(following) }
    }
}

/// Carries out by `procedures` what `event` asks to be followed in the sessions `sessions` runs,
/// if anything: an agent deleted or restored, a delegation let go in a running session.
fn follow(sessions: &SessionRegister, procedures: &Arc<KernelExecutor>, event: &GlobalEvent) {
    if let Some((agent, EntityChange::Deleted | EntityChange::Restored)) = event.about::<Agent>() {
        carry_out(procedures, Follow::agent(agent), format!("following agent {agent}"));
    }
    if let Some(((session, channel), change)) = event.about::<Channel>() {
        let thread = change.data::<ThreadId>(channel::DELEGATION_LET_GO);
        if let Some(thread) = thread.filter(|_| sessions.running(session).is_some()) {
            close(procedures, session, channel, thread);
        }
    }
}

/// Follows by `procedures` every running session of `sessions` again, as after events were lost:
/// its agents, and each thread of its running channels whose delegation is let go.
async fn follow_again(sessions: Arc<SessionRegister>, procedures: Arc<KernelExecutor>) {
    for session in sessions.running_ids() {
        carry_out(&procedures, Follow::session(session), format!("following session {session}"));
        let Some(running) = sessions.running(session) else { continue };
        close_delegations_let_go(&procedures, &running).await;
    }
}

/// Closes by `procedures`, each in a task of its own, every thread of the running channels of
/// `session` whose delegation is let go, with the agent it owns, in the kernel's name: what the
/// follower closes as each is announced, for a session it could not follow then - after it lost
/// events, and as the session starts, whose channels announced it as they were built, before the
/// session ran (`session::procedure::started`).
pub(crate) async fn close_delegations_let_go(
    procedures: &Arc<KernelExecutor>,
    session: &SessionLoop,
) {
    for channel in session.channels() {
        for thread in channel.delegations_let_go().await {
            close(procedures, session.id(), channel.id(), thread);
        }
    }
}

/// Closes `thread` of `channel` in `session` with the agent it owns, in the kernel's name.
fn close(
    procedures: &Arc<KernelExecutor>,
    session: SessionId,
    channel: ChannelId,
    thread: ThreadId,
) {
    let closing = Close::new(&SecurityContext::system(), session, channel, thread);
    carry_out(procedures, closing, format!("closing thread {thread} of channel {channel}"));
}

/// Carries `procedure` out in a task of its own, logging what it fails with as `what` it was.
fn carry_out<P>(procedures: &Arc<KernelExecutor>, procedure: P, what: String)
where
    P: Procedure<Error = SessionError, Context = Kernel> + 'static,
{
    let procedures = Arc::clone(procedures);
    tokio::spawn(async move {
        if let Err(error) = procedures.run(procedure).await {
            warn!("The follower failed {what}: {error:#}");
        }
    });
}
