//! The threads an agent follows, as far as it has taken in (issue 602): changed by its own join or
//! leave of one, and what happens in one it does not follow is not for it. Its intake's
//! (`Intake`).

use crate::agent_channel::AgentChannel;
use caelumora_api::runtime::ActorRuntime;
use caelumora_domain::actor::{ActorEvent, Envelope};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::ThreadId;
use std::collections::BTreeSet;
use std::sync::{self, Arc};

/// The agent's own join or leave of a thread (issue 602), as it takes it in: what changes the
/// threads it follows (`Threads::follow`) - a join with where it was recorded, the identity of the
/// membership it begins (issue 659).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OwnChange {
    Joined(ThreadId, Option<Position>),
    Left(ThreadId),
}

/// The threads an agent follows, as far as it has taken in (issue 602): those its runtime named as
/// it was built - what its state held of others it gives up as it starts, its membership there
/// ended (issue 659) -, then changed as it takes in its own join or leave of a thread (`follow`).
/// What reaches it of a thread goes on that thread's branch from its join on up to its leave, also
/// what was delivered before its leave and waited to be taken in; the threads its runtime names
/// change already as the channel announces them.
#[derive(Debug)]
pub(super) struct Threads {
    /// Who the agent is, and the threads it takes part in as its channel announces them.
    runtime: Arc<dyn ActorRuntime>,
    followed: sync::Mutex<BTreeSet<ThreadId>>,
}

impl Threads {
    /// The threads of the agent of `runtime`, following `followed`.
    pub(super) fn new(runtime: Arc<dyn ActorRuntime>, followed: BTreeSet<ThreadId>) -> Self {
        Self { runtime, followed: sync::Mutex::new(followed) }
    }

    /// Whether `envelope` happens in a thread the agent does not follow (issue 602): of a thread
    /// (`Envelope::thread`), not of the whole channel, and not its own join of it, which it begins
    /// to follow (`own_change`). What reaches it so - late, after it was let go from the thread,
    /// or by name, read again from the history as it was before the channel admitted a nudge, a
    /// request to answer again or a command only of one taking part (issue 602) - it does not take
    /// in: everything it takes in goes on the branch of the thread it happens in.
    pub(super) fn is_unfollowed(&self, envelope: &Envelope) -> bool {
        let joins = matches!(self.own_change(envelope), Some(OwnChange::Joined(..)));
        let followed = |thread| self.lock_followed().contains(&thread);
        !joins && envelope.thread().is_some_and(|thread| !followed(thread))
    }

    /// The agent's own join or leave of a thread that `envelope` announces (issue 602): what
    /// changes the threads it follows (`follow`).
    pub(super) fn own_change(&self, envelope: &Envelope) -> Option<OwnChange> {
        let thread = envelope.context.thread_id;
        let (participant, change) = match envelope.event {
            ActorEvent::ParticipantJoined { participant, .. } => {
                (participant, OwnChange::Joined(thread, envelope.context.position))
            }
            ActorEvent::ParticipantLeft { participant, .. } => {
                (participant, OwnChange::Left(thread))
            }
            _ => return None,
        };
        (participant == self.runtime.actor_id()).then_some(change)
    }

    /// The thread the agent leaves by `change`, if it leaves one (issue 602): one it left and no
    /// longer takes part in (`ActorRuntime::threads`). A leave of the channel ends its actor, and
    /// one read back as it joins the channel again, of a thread it takes part in again, leaves
    /// nothing.
    pub(super) fn leaves(&self, change: Option<OwnChange>) -> Option<ThreadId> {
        match change {
            Some(OwnChange::Left(thread)) => {
                (!self.runtime.threads().contains(&thread)).then_some(thread)
            }
            _ => None,
        }
    }

    /// Follows its own join or leave of a thread, `change`, in `agent_channel` and in the threads
    /// it follows (issue 602): its branch of a thread it joined forks as its branch of the thread
    /// that one hangs at stood at its message (`ActorRuntime::origin_of`,
    /// `AgentChannel::join_thread`), its part there belonging to the membership the join began
    /// (issue 659), and its part and its branch of a thread it leaves go (`leaves`,
    /// `AgentChannel::leave_thread`), what it kept there for when it joins again.
    pub(super) fn follow(&self, agent_channel: &mut AgentChannel, change: OwnChange) {
        match change {
            OwnChange::Joined(thread, membership) => {
                agent_channel.join_thread(thread, self.runtime.origin_of(thread), membership);
                self.lock_followed().insert(thread);
            }
            OwnChange::Left(_) => {
                if let Some(thread) = self.leaves(Some(change)) {
                    self.lock_followed().remove(&thread);
                    agent_channel.leave_thread(thread);
                }
            }
        }
    }

    fn lock_followed(&self) -> sync::MutexGuard<'_, BTreeSet<ThreadId>> {
        self.followed.lock().unwrap_or_else(sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{agent_runtime, detached_participant};
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageId;
    use chrono::Utc;

    /// Issue 602: what happens in a thread the agent does not follow it does not take in - but its
    /// own join of the thread, and what happens in the whole channel.
    #[test]
    fn what_happens_in_a_thread_it_does_not_follow_is_not_for_it() {
        let (line, there, elsewhere) = (ThreadId::default(), ThreadId::new(), ThreadId::new());
        let agent = AgentId::new();
        let runtime = agent_runtime(detached_participant(agent).taking_part_also_in(there));
        let threads = Threads::new(Arc::clone(&runtime), runtime.threads());
        let in_thread = |thread_id, event| {
            Envelope::new(EventContext { thread_id, ..EventContext::default() }, event)
        };
        let said = || ActorEvent::CompleteMessageGenerated(make_message(MessageId::new()));
        assert!(!threads.is_unfollowed(&in_thread(line, said())), "its line");
        assert!(!threads.is_unfollowed(&in_thread(there, said())), "a further thread of its");
        assert!(threads.is_unfollowed(&in_thread(elsewhere, said())), "one it takes no part in");
        let name = "helper".to_string();
        let participant = runtime.actor_id();
        let its_join = ActorEvent::ParticipantJoined { participant, name, into_channel: false };
        assert!(!threads.is_unfollowed(&in_thread(elsewhere, its_join)), "but its join of it");
        let revoked = ActorEvent::MessageRevoked { message: MessageId::new(), at: Utc::now() };
        assert!(!threads.is_unfollowed(&in_thread(elsewhere, revoked)), "and the whole channel's");
    }

    /// Issue 602: its own join of a thread is followed, its part there begun; its own leave of one
    /// it no longer takes part in drops the thread from what it follows and from its state; a leave
    /// of a thread it takes part in - one read back as it joins the channel again - leaves nothing.
    #[test]
    fn its_join_is_followed_and_its_leave_lets_go_of_the_thread() {
        let (line, there) = (ThreadId::default(), ThreadId::new());
        let runtime = agent_runtime(detached_participant(AgentId::new()));
        let threads = Threads::new(Arc::clone(&runtime), runtime.threads());
        let mut agent_channel = AgentChannel::default();
        let said = Envelope::new(
            EventContext { thread_id: there, ..EventContext::default() },
            ActorEvent::CompleteMessageGenerated(make_message(MessageId::new())),
        );
        assert!(threads.is_unfollowed(&said), "not followed before its join");
        threads.follow(&mut agent_channel, OwnChange::Joined(there, Some(Position::START)));
        assert!(!threads.is_unfollowed(&said), "followed from its join");
        let membership = agent_channel.state().thread(there).and_then(|part| part.membership);
        assert_eq!(
            membership,
            Some(Position::START),
            "its part there begun, of the join's membership"
        );

        assert_eq!(threads.leaves(Some(OwnChange::Left(there))), Some(there), "it leaves it");
        threads.follow(&mut agent_channel, OwnChange::Left(there));
        assert!(threads.is_unfollowed(&said), "followed no longer");
        assert!(agent_channel.state().thread(there).is_none(), "nor held in its state");

        agent_channel.thread_mut(line);
        assert_eq!(threads.leaves(Some(OwnChange::Left(line))), None, "it still takes part there");
        threads.follow(&mut agent_channel, OwnChange::Left(line));
        assert!(agent_channel.state().thread(line).is_some(), "its part kept");
    }
}
