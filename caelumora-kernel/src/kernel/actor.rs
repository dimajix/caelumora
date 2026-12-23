//! `ParticipantRuntime`: what the actor of a participant runs with in its channel (issue 69), made
//! by the kernel of the participant, and asking the kernel in its name.

#[cfg(any(test, feature = "test-support"))]
use super::ActingKind;
use super::{Acting, ChannelRuntime, Kernel};
use crate::session::actor::OutboxManager;
use crate::session::attachment::AttachmentManager;
use crate::session::channel::{ChannelController, ChannelLoop};
use crate::session::command::CommandExecutor;
use crate::session::SessionController;
use arc_swap::ArcSwap;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::approval::ApprovalRule;
use caelumora_domain::channel::{Channel, ChannelId, ThreadId, ThreadOrigin};
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreResult;
use caelumora_security::{AccessPolicy, SecurityContext};
use std::collections::BTreeSet;
use std::sync::Arc;

/// What a participant's actor runs with (issue 69): the context it acts in, built by the kernel at
/// every call from what it holds of the participant (`acting_for`, issue 516), and access to what
/// concerns this actor alone - the controllers of its session and its channel, its channel's
/// events, the access policy and the managers the kernel's actors use. It is made for one
/// participant (`ChannelRuntime::participant_runtime`) and hands out nothing about others. The
/// actors of the kernel - the user's and the approver's - hold it; an agent's actor, on the agent
/// side, is given the `ActorRuntime` of its agent (`AgentRuntime`), which answers what only an
/// agent asks - its state, its session to read, what the kernel decides of its work - and asks this
/// runtime for the rest. What is the kernel's alone - the controllers, the commands of the session,
/// the channel's loop - is `pub(crate)`.
#[derive(Debug, Clone)]
pub struct ParticipantRuntime {
    pub(super) runtime: ChannelRuntime,
    pub(super) actor: ActorId,
    pub(super) session_id: SessionId,
    pub(super) channel_id: ChannelId,
    /// The threads of its channel the actor takes part in (issues 557, 602): shared with the
    /// channel, which changes them as it takes the actor into a further thread or lets it go from
    /// one (`ChannelActor::threads`), and read as they are now.
    pub(super) threads: Arc<ArcSwap<BTreeSet<ThreadId>>>,
    /// In whose name it acts, which the kernel builds into a context at every call (issue 516).
    pub(super) acting: Acting,
}

impl ParticipantRuntime {
    /// The context the actor acts in now, for `initiator` - who began the chain it answers, for the
    /// record, never for rights (issue 516): built by the kernel at every call, from what it holds
    /// of the actor (`Acting`), never handed in by the actor.
    pub(crate) fn acting_for(&self, initiator: ActorId) -> SecurityContext {
        self.acting.context_for(initiator)
    }

    /// The threads of its channel the actor takes part in now (issues 557, 602).
    pub(crate) fn threads(&self) -> BTreeSet<ThreadId> {
        BTreeSet::clone(&self.threads.load())
    }

    /// Where the thread `thread` of its channel hangs (issue 602): the message of another thread it
    /// was opened at; `None` for its line, a thread the channel does not hold open, or once the
    /// channel is gone.
    pub(crate) fn origin_of(&self, thread: ThreadId) -> Option<ThreadOrigin> {
        self.channel_loop()?.origin_of(thread)
    }

    /// In whose name the actor acts, as the kernel holds it.
    pub fn acting(&self) -> &Acting {
        &self.acting
    }

    /// The kernel of the process the participant runs in, which the runtime of its agent answers by
    /// (`AgentRuntime`).
    pub(super) fn kernel(&self) -> &Arc<Kernel> {
        &self.runtime.kernel
    }

    /// The access policy of the process - the kernel's alone, as its other policy and its secrets
    /// are: what an actor of the agent side needs decided it asks its `ActorRuntime` (issue 516).
    pub(crate) fn access_policy(&self) -> &Arc<dyn AccessPolicy> {
        self.runtime.kernel.access_policy()
    }

    /// The rules of the system that decide calls (`AppConfig::approvals`, issue 13) - the kernel's,
    /// as its access policy is.
    pub(crate) fn approval_rules(&self) -> &Arc<[ApprovalRule]> {
        self.runtime.kernel.approval_rules()
    }

    /// Where the actor's outbox is kept across its runs (issue 386).
    pub(crate) fn outbox_manager(&self) -> &Arc<OutboxManager> {
        self.runtime.kernel.outbox_manager()
    }

    /// The owner of attachments (issue 282): what a user's message names of what they uploaded,
    /// what a model is given along.
    pub(crate) fn attachment_manager(&self) -> &Arc<AttachmentManager> {
        self.runtime.kernel.attachment_manager()
    }

    /// The controller of the actor's session: what its agent's tool calls
    /// are guarded by, beside the channel's (issue 13). Held for as long as
    /// the actor runs, unlike its channel: the guard must not lapse.
    pub(crate) fn session_controller(&self) -> &Arc<SessionController> {
        self.runtime.session_controller()
    }

    /// The controller of the actor's channel (issue 374), held as the
    /// session's is: what the actor reads its channel by, and what its
    /// agent's tool calls are guarded by.
    pub(crate) fn channel_controller(&self) -> &Arc<ChannelController> {
        self.runtime.channel_controller()
    }

    /// The commands of the actor's session: what a person's line issues through their actor; an
    /// agent's model invokes them through its work (issue 645).
    pub(crate) fn command_executor(&self) -> &Arc<CommandExecutor> {
        self.runtime.command_executor()
    }

    /// The attributes of the agent `id`, as stored - what is asked of an
    /// agent named in an event (`AgentController::security_attributes`).
    ///
    /// # Errors
    /// `StoreError::NotFound` if the agent no longer exists, or whatever
    /// else the store reports.
    pub(crate) async fn agent_attributes(&self, id: AgentId) -> StoreResult<SecurityAttributes> {
        let system = SecurityContext::system();
        let agent = self.runtime.kernel.agent_manager().controller(&system, id).await?;
        Ok(agent.security_attributes())
    }

    /// The actor's channel as it stands, read from its controller - as it stood last once the
    /// channel is gone (issue 374): what its classification is read from, and what an operation in
    /// the channel is given as the channel's properties (`AttachmentManager::copy`).
    pub(crate) fn channel(&self) -> Arc<Channel> {
        self.channel_controller().load()
    }

    /// The channel the actor is in, or `None` while the channel is still being built or once it
    /// is gone - for the user's and the approver's actors, which act for a person as the frontends
    /// do, for the views, and for the runtime of an agent, which answers what the agent asks of
    /// its channel (`AgentRuntime`, issue 370): the loop's public API acts in a user's name too.
    pub(crate) fn channel_loop(&self) -> Option<Arc<ChannelLoop>> {
        self.runtime.channel_loop()
    }
}

/// What the tests do with a participant's runtime past its own API: make one acting in a context
/// they give it and one whose actor takes part in a further thread, and change its session.
#[cfg(any(test, feature = "test-support"))]
impl ParticipantRuntime {
    /// The controller of the session its channel lies in, as it reads it (`session_controller`):
    /// what a test changes of the session where no channel runs.
    pub fn session_controller_of(&self) -> Arc<SessionController> {
        Arc::clone(self.session_controller())
    }

    /// This runtime, acting in `context` whatever its actor and its initiator are: for a test
    /// that gives the work of an actor the rights it needs without making it a participant
    /// (issue 516).
    pub fn acting_as(self, context: SecurityContext) -> Self {
        Self { acting: Acting(ActingKind::Given(context)), ..self }
    }

    /// This runtime, its actor taking part in `thread` as well: for a test of an actor in several
    /// threads (issue 602) that runs in no channel, which would take it in.
    pub fn taking_part_also_in(self, thread: ThreadId) -> Self {
        self.threads.rcu(|threads| {
            let mut threads = BTreeSet::clone(threads);
            threads.insert(thread);
            threads
        });
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{participant_runtime_in, Script, ScriptedAgents, World, STAFF};

    /// Decision 3 of issue 516: an agent's runtime acts with its owner's rights as they are at
    /// each call, not as they were when it was made - a role taken from her between two calls of
    /// one piece of work is gone for the second.
    #[tokio::test]
    async fn an_agent_s_runtime_acts_with_its_owner_s_roles_as_they_are_at_each_call() {
        let world =
            World::with(Vec::new(), vec![Arc::new(ScriptedAgents(Script::Hangs))], |_| Ok(()))
                .await;
        let personality = world.personality("plain", None, &[]).await;
        let helper = world.agent("helper", world.alice, &personality).await;
        let session = world.shared_session(&[helper], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let runtime = participant_runtime_in(&main, ActorId::Agent(helper));
        let bob = ActorId::User(world.bob);

        let context = runtime.acting_for(bob);
        assert_eq!(
            (context.caller_id, context.principal_id, context.initiator_id),
            (ActorId::Agent(helper), ActorId::User(world.alice), bob),
            "as its owner's agent, for who asked"
        );
        assert_eq!(context.roles, [*STAFF], "with her roles");
        world.take_roles(world.alice).await;
        assert!(runtime.acting_for(bob).roles.is_empty(), "not any more, at the next call");
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }
}
