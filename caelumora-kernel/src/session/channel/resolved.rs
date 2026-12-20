//! `ResolvedParticipant`: a participant as a document names it, resolved to what it is in this
//! instance - what its actor is built from, and what its context and clearances follow from.

use crate::agent::{AgentController, LivePersonality};
use crate::session::actor::AgentKinds;
use crate::user::UserController;
use caelumora_api::actor::Threads;
use caelumora_domain::actor::ActorId;
use caelumora_domain::approval::Approver;
use caelumora_domain::channel::{Channel, ChannelId, InternalActor, ThreadId};
use caelumora_domain::role::RoleId;
use caelumora_domain::session::SessionId;
use caelumora_security::SecurityContext;
use std::iter;
use std::sync::Arc;

/// A participant as a document names it (`Participant`), resolved to what it is in this instance
/// (`ResolvedKind`), with the place it takes part in: a channel of a session, or the session alone,
/// as it is taken in without a channel.
///
/// Its actor is built from it, and its context and clearances follow from it. `ActorDirectory`
/// resolves it, and `Participation` is asked whether it may take part there.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedParticipant {
    kind: ResolvedKind,
    session_id: SessionId,
    /// `None` for one taken into the session alone.
    channel_id: Option<ChannelId>,
}

/// What a participant is resolved to: the instance's controller of its user or agent (issue 121) -
/// or, for an internal actor of the channel (issue 420), the approver itself, or the thread a
/// delegate delegates into (issue 557). An agent comes with its personality as it lives
/// (`LivePersonality`, issue 406), whose kind says how its actor is built (issue 179,
/// `AgentKinds`). What it is cleared for follows from it as well
/// (`ResolvedParticipant::clearances`).
#[derive(Debug, Clone)]
pub(crate) enum ResolvedKind {
    User(Arc<UserController>),
    Agent(Arc<AgentController>, Arc<LivePersonality>),
    Approver(Approver),
    Delegate(ThreadId),
}

impl ResolvedParticipant {
    /// What `kind` is, taking part in channel `channel_id` of session `session_id`, or in the
    /// session alone without one.
    pub fn new(kind: ResolvedKind, session_id: SessionId, channel_id: Option<ChannelId>) -> Self {
        Self { kind, session_id, channel_id }
    }

    /// `internal`, an internal actor of channel `channel_id` of session
    /// `session_id` (issue 420): what its actor is built from, nothing to
    /// resolve.
    pub(crate) fn internal(
        internal: &InternalActor,
        session_id: SessionId,
        channel_id: ChannelId,
    ) -> Self {
        let kind = match internal {
            InternalActor::Approver(approver) => ResolvedKind::Approver(approver.clone()),
        };
        Self { kind, session_id, channel_id: Some(channel_id) }
    }

    /// The delegate of `thread`, of channel `channel_id` of session `session_id` (issue 557): an
    /// internal actor of the channel, which nothing lists - the thread it delegates into is what
    /// its actor is built from.
    pub(crate) fn delegate(thread: ThreadId, session_id: SessionId, channel_id: ChannelId) -> Self {
        Self { kind: ResolvedKind::Delegate(thread), session_id, channel_id: Some(channel_id) }
    }

    /// Whether it takes part in several threads of its channel (issue 602): an agent as its kind is
    /// registered with `kinds` - none of a kind the program runs no agent of -, anyone else.
    pub(crate) fn takes_part_in_several_threads(&self, kinds: &AgentKinds) -> bool {
        match &self.kind {
            ResolvedKind::Agent(_, personality) => {
                kinds.threads(personality.load().kind) == Some(Threads::Several)
            }
            ResolvedKind::User(_) | ResolvedKind::Approver(_) | ResolvedKind::Delegate(_) => true,
        }
    }

    /// What its actor is built from.
    pub(crate) fn kind(&self) -> &ResolvedKind {
        &self.kind
    }

    /// The session it takes part in.
    pub(super) fn session_id(&self) -> SessionId {
        self.session_id
    }

    /// The channel it takes part in; `None` for one taken into the session alone.
    pub(super) fn channel_id(&self) -> Option<ChannelId> {
        self.channel_id
    }

    pub(crate) fn actor_id(&self) -> ActorId {
        match &self.kind {
            ResolvedKind::User(user) => ActorId::User(user.id()),
            ResolvedKind::Agent(agent, _) => ActorId::Agent(agent.id()),
            ResolvedKind::Approver(approver) => ActorId::Approver(approver.id),
            ResolvedKind::Delegate(thread) => ActorId::Delegate(*thread),
        }
    }

    /// The context the participant acts in: a user's own, an agent's with its owner's rights and
    /// roles, limited by its personality's (issue 179) - as the controllers hold them now (issues
    /// 304, 306). None for an internal actor of the channel.
    pub(super) fn context(&self) -> Option<SecurityContext> {
        match &self.kind {
            ResolvedKind::User(user) => Some(user.security_context()),
            ResolvedKind::Agent(agent, personality) => {
                Some(agent.security_context(personality.load().limiting_roles()))
            }
            ResolvedKind::Approver(_) | ResolvedKind::Delegate(_) => None,
        }
    }

    /// The context the participant acts in, in `channel`, for `initiator` (issue 516): a user's
    /// own, an agent's with its owner's rights and roles, limited by its personality, as the
    /// controllers hold them now, the approver's and a delegate's - internal actors of the
    /// channel - answered for by the channel's owner (`SecurityContext::of_approver`,
    /// `of_delegate`). For a user and an agent it is the context `context` gives, made the same
    /// way here, since only the internal actors need the channel: a change of one is made in both.
    pub(crate) fn context_in(&self, channel: &Channel, initiator: ActorId) -> SecurityContext {
        let own = match &self.kind {
            ResolvedKind::User(user) => user.security_context(),
            ResolvedKind::Agent(agent, personality) => {
                agent.security_context(personality.load().limiting_roles())
            }
            ResolvedKind::Approver(approver) => SecurityContext::of_approver(approver, channel),
            ResolvedKind::Delegate(thread) => SecurityContext::of_delegate(*thread, channel),
        };
        SecurityContext { initiator_id: initiator, ..own }
    }

    /// The sets of roles the participant has to be cleared by, each of them
    /// (issues 133, 179): a user's own; an agent's owner's - it must not
    /// see more than the person responsible for it - and, if its
    /// personality limits it, those roles too, which narrow the owner's and
    /// never widen them. None for an internal actor of the channel.
    pub(super) fn clearances(&self) -> Vec<Vec<RoleId>> {
        let Some(context) = self.context() else { return Vec::new() };
        iter::once(context.roles).chain(context.limiting_roles).collect()
    }
}
