//! Sub-agents as their giver starts, asks and ends them (issues 558, 690), a person or an agent's
//! model, in the giver's context, each operation of the kernel checking itself: the giver gives,
//! whom it acts for owns what it starts. Starting a sub-agent is a procedure of its own (issue
//! 593): an agent made (`AgentManager`), a thread founded with it that owns it
//! (`session::procedure::thread::open`), a brief delegated into it (`ChannelLoop::delegate`);
//! ending it is closing its thread, with the agent it owns (`session::procedure::thread::Close`) -
//! made of the kernel's building blocks, within the limits the operator set (`SubAgentsConfig`).

use crate::names;
use anyhow::Error;
use async_trait::async_trait;
use caelumora_api::reader::ViewError;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{AgentId, PersonalityId};
use caelumora_domain::channel::{ChannelId, Circle, ThreadId, ThreadOrigin};
use caelumora_domain::lock::Key;
use caelumora_domain::scope::Scope;
use caelumora_domain::store::StoreError;
use caelumora_domain::value::name::{named, Name};
use caelumora_domain::work::TurnId;
use caelumora_entity::compensation::CompensationLog;
use caelumora_kernel::agent::{AgentError, AgentManager, AgentSpec};
use caelumora_kernel::error::{refusal, user_message};
use caelumora_kernel::kernel::Kernel;
use caelumora_kernel::session::channel::{ChannelError, ChannelLoop, ThreadSpec};
use caelumora_kernel::session::procedure::{thread, SessionAt};
use caelumora_kernel::session::view::Views;
use caelumora_kernel::session::{SessionError, SessionLoop};
use caelumora_locks::{Conflict, Locks, Procedure, ProcedureError};
use caelumora_security::SecurityContext;
use serde::Deserialize;
use std::sync::Arc;
use tracing::{info, warn};

/// How often a name is drawn again when another agent of the channel's scope took it meanwhile.
const NAMINGS: usize = 3;

/// The plugin's section of the configuration (`plugins.subagents`, issue 597): how many sub-agents
/// may be open at once in a tree - an agent and all that descend from it -, and how deep they may
/// lie - 1 for sub-agents that start none of their own. Set by the operator and checked here, on
/// the kernel's side, for every giver.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SubAgentsConfig {
    pub(crate) max_open: usize,
    pub(crate) max_depth: usize,
}

impl Default for SubAgentsConfig {
    fn default() -> Self {
        Self { max_open: 5, max_depth: 1 }
    }
}

/// A sub-agent of its giver (issue 690): the thread that owns it, the agent, and the name it was
/// given, by which a person names it.
#[derive(Debug, Clone)]
pub(crate) struct SubAgent {
    pub(crate) thread: ThreadId,
    pub(crate) agent: AgentId,
    pub(crate) name: Name,
}

/// What starting, asking or ending a sub-agent fails with (issues 558, 690).
#[derive(Debug, thiserror::Error)]
pub(crate) enum SubAgentError {
    /// No personality of that name the giver may start an agent of.
    #[error("no personality '{0}' to start a sub-agent of")]
    UnknownPersonality(String),
    /// A personality whose agents would be cleared wider than the giver (issue 597).
    #[error("'{0}' is cleared wider than whoever would start it, so it cannot be its sub-agent")]
    ClearedWider(String),
    /// What was named - a name or a thread - names no sub-agent of the giver's.
    #[error("'{0}' names no sub-agent of yours")]
    NoSubAgent(String),
    /// A sub-agent asked or ended from another thread than the one it was started in (issue 690):
    /// what it answers is given back there.
    #[error("the sub-agent {0} was started in another thread: ask or end it there")]
    NotWhereStarted(Name),
    /// A sub-agent given a brief in the turn that asks it again (issue 616): its answer cannot come
    /// before that turn ends.
    #[error("the sub-agent {0} was given a brief in this turn already")]
    BriefedInTurn(Name),
    /// As many sub-agents open in the giver's tree as allowed, the number allowed (issue 597).
    #[error("as many sub-agents are open as allowed, {0}: end one, or wait for one to end")]
    TooMany(usize),
    /// The giver is a sub-agent as deep as allowed, the depth allowed (issue 597).
    #[error("sub-agents are started no deeper than {0}")]
    TooDeep(usize),
    /// What the kernel refused the giver, worded as users are told it - not by which rule.
    #[error("{0}")]
    Forbidden(String),
    /// What the kernel failed with, worded as users are told it; what may not be shown is logged.
    #[error("{0}")]
    Failed(String),
}

pub(crate) type SubAgentResult<T> = Result<T, SubAgentError>;

/// Sub-agents as the giver starts, asks and ends them: in the context of its views, which it reads
/// by, in its channel `channel` of the running session `session`, with the agents' manager the
/// kernel provides, within `limits`.
#[derive(Clone)]
pub(crate) struct SubAgents {
    views: Views,
    session: Arc<SessionLoop>,
    channel: ChannelId,
    agents: Arc<AgentManager>,
    limits: SubAgentsConfig,
}

impl SubAgents {
    /// Sub-agents of the giver whose views of the session are `views` - who acts in their context
    /// and reads by them -, in its channel `channel` of the running session `session`, making and
    /// deleting agents by `agents`, starting them within `limits`.
    pub(crate) fn new(
        views: Views,
        session: Arc<SessionLoop>,
        channel: ChannelId,
        agents: Arc<AgentManager>,
        limits: SubAgentsConfig,
    ) -> Self {
        Self { views, session, channel, agents, limits }
    }

    /// The giver's context: that of its views, so that it acts in the name it reads in.
    fn context(&self) -> &SecurityContext {
        self.views.context()
    }

    /// Starts an agent of the personality `personality` on `brief`, given by `turn` - the giver's,
    /// where a model gives it -, in a thread of its own opened at `origin`; returns it at once.
    /// What comes of the brief is given back to read where the thread was opened. One procedure,
    /// carried out in a task of the executor's, so that a giver that stops while it runs leaves no
    /// sub-agent half started (TOOLS.md, *Running tool calls*).
    ///
    /// # Errors
    /// `UnknownPersonality`; `ClearedWider` if the personality's agents would be cleared wider than
    /// the giver, `TooDeep` if the giver is a sub-agent as deep as allowed, `TooMany` if as many
    /// sub-agents are open in its tree as allowed (issue 597); or `Forbidden` or `Failed` with what
    /// the kernel refused or failed with.
    pub(crate) async fn start(
        &self,
        personality: &str,
        origin: ThreadOrigin,
        brief: String,
        turn: Option<TurnId>,
    ) -> SubAgentResult<SubAgent> {
        let unknown = || SubAgentError::UnknownPersonality(personality.to_string());
        let personality = Name::new(personality).map_err(|_| unknown())?;
        let starting = Starting {
            giver: self.clone(),
            personality,
            origin,
            brief,
            turn,
            thread: ThreadId::new(),
        };
        self.session.procedures().run(starting).await
    }

    /// The sub-agent of the giver's that `text` names in the giver's channel - its thread, or its
    /// name as someone names a participant in a command (`named`: name or handle, with or without
    /// its `@`) -: the recipient of the delegation of the thread that owns it, whose giver the
    /// giver is. One whose thread is closed, or whose delegation another gave, is none.
    ///
    /// # Errors
    /// `NoSubAgent` if `text` names none of the giver's; `Forbidden` or `Failed` if the channel
    /// cannot be reached.
    pub(crate) async fn named(&self, text: &str) -> SubAgentResult<SubAgent> {
        let channel = self.running().await?;
        let participants = channel.participants();
        let threads = match text.parse::<ThreadId>() {
            Ok(thread) => vec![thread],
            Err(_) => {
                let mut owning = Vec::new();
                for listed in named(participants.clone(), text, |p| &p.name) {
                    owning.extend(channel.owning_thread(listed.id).await);
                }
                owning
            }
        };
        for thread in threads {
            let Some(delegation) = channel.delegation(thread).await else { continue };
            let Some(agent) = delegation.recipient.as_agent_id() else { continue };
            if delegation.giver != self.context().caller_id {
                continue;
            }
            let listed = participants.iter().find(|p| p.id == delegation.recipient);
            if let Some(listed) = listed {
                return Ok(SubAgent { thread, agent, name: listed.name.clone() });
            }
        }
        Err(SubAgentError::NoSubAgent(text.to_string()))
    }

    /// Gives `sub_agent` `brief` to read, given by `turn` - the giver's, where a model gives it -
    /// at `from`, the message carrying its call in the thread it is given from, and asks it to
    /// respond, once it answered what it was given before. One whose delegation was let go (issue
    /// 598) - its giver left it without a word in the turn that read its answer - is none; one
    /// asked from another thread than it was started in (issue 690), or one `turn` gave a brief
    /// already (issue 616), the channel refuses.
    ///
    /// # Errors
    /// `NoSubAgent` for one let go; `NotWhereStarted`; `BriefedInTurn`; `Forbidden` or `Failed`
    /// as for `start`.
    pub(crate) async fn ask(
        &self,
        sub_agent: &SubAgent,
        brief: String,
        from: ThreadOrigin,
        turn: Option<TurnId>,
    ) -> SubAgentResult<()> {
        let channel = self.running().await?;
        let SubAgent { thread, agent, name } = sub_agent;
        let recipient = ActorId::Agent(*agent);
        let asking = channel.delegate(self.context(), *thread, recipient, brief, from, turn).await;
        asking.map_err(|error| match error.downcast_ref::<ChannelError>() {
            Some(ChannelError::DelegationLetGo { .. }) => {
                SubAgentError::NoSubAgent(name.to_string())
            }
            Some(ChannelError::NotWhereOpened { .. }) => {
                SubAgentError::NotWhereStarted(name.clone())
            }
            Some(ChannelError::BriefedInTurn { .. }) => SubAgentError::BriefedInTurn(name.clone()),
            _ => told(error),
        })
    }

    /// Ends `sub_agent`, from the thread `from`: let go from its channel and its session, its
    /// thread closed, the agent deleted - never purged: what it did is kept. Closing its thread,
    /// with the agent it owns (`session::procedure::thread::Close`), is one procedure as `start`,
    /// so that no sub-agent is left half ended; one closed meanwhile by another end is none. Ended
    /// from where it was started alone (`require_ended_from`).
    ///
    /// # Errors
    /// `NoSubAgent` for one closed meanwhile; `NotWhereStarted`; `Forbidden` or `Failed` as for
    /// `start`.
    pub(crate) async fn end(&self, sub_agent: &SubAgent, from: ThreadId) -> SubAgentResult<()> {
        let channel = self.running().await?;
        let SubAgent { thread, agent, name } = sub_agent;
        require_ended_from(&channel, sub_agent, from)?;
        let context = self.context();
        let closing = thread::Close::new(context, self.session.id(), self.channel, *thread);
        let closed = self.session.procedures().run(closing).await.map_err(|e| told(e.untyped()))?;
        if !closed {
            return Err(SubAgentError::NoSubAgent(name.to_string()));
        }
        info!("Sub-agent {} of thread {} ended", agent, thread);
        Ok(())
    }

    /// The giver's running channel, reached as a frontend reaches a channel
    /// (`SessionLoop::channel_for`), which asks whether the giver may.
    async fn running(&self) -> SubAgentResult<Arc<ChannelLoop>> {
        self.session.channel_for(self.context(), self.channel).await.map_err(told)
    }

    /// The personality `personality` an agent may be made of in the giver's channel: the one whom
    /// the giver acts for finds from there, as the kernel finds one by name
    /// (`Views::personality_named`) - of an internal or an external agent (issue 591) -, whose
    /// agents are cleared no wider than the giver: limited at least as the giver's context is
    /// (`SecurityContext::covers_limit`, issue 597).
    async fn personality(&self, personality: &Name) -> SubAgentResult<PersonalityId> {
        let place = self.scope();
        let found = match self.views.personality_named(personality, &place).await {
            Ok(found) => found,
            Err(ViewError::NoPersonalityNamed(_)) => {
                return Err(SubAgentError::UnknownPersonality(personality.to_string()))
            }
            Err(error) => return Err(told(error)),
        };
        if !self.context().covers_limit(found.limiting_roles()) {
            return Err(SubAgentError::ClearedWider(personality.to_string()));
        }
        Ok(found.id)
    }

    /// The scope of the giver's channel: where a sub-agent lies, and where its personality is
    /// found from.
    fn scope(&self) -> Scope {
        Scope::ChannelScope { session_id: self.session.id(), channel_id: self.channel }
    }

    /// The names the giver's channel has had, among its participants and its former ones.
    async fn names_had(&self) -> SubAgentResult<Vec<Name>> {
        let channel = self.views.channel(self.session.id(), self.channel).await.map_err(told)?;
        let participants = channel.participants().await;
        let former = channel.former_participants().await;
        Ok(participants.iter().chain(&former).filter_map(|p| p.name().cloned()).collect())
    }

    /// An agent of the personality `personality_id`, named `personality`, made by whom the giver
    /// acts for in the channel's scope under a name the channel has never had - drawn again if
    /// another agent of that scope took it meanwhile -, and that name.
    async fn make_agent(
        &self,
        personality_id: PersonalityId,
        personality: &Name,
    ) -> SubAgentResult<(AgentId, Name)> {
        let context = self.context();
        let scope = self.scope();
        let mut had = self.names_had().await?;
        for _ in 0..NAMINGS {
            let name = names::draw(personality, |name| had.contains(name));
            let spec = AgentSpec::new(name.to_string(), scope.clone(), personality_id);
            match self.agents.create(context, spec).await {
                Ok(agent) => return Ok((agent.id, name)),
                Err(AgentError::Store(StoreError::NameTaken { .. })) => had.push(name),
                Err(error) => return Err(told(error)),
            }
        }
        Err(SubAgentError::Failed("no name for the sub-agent was free".to_string()))
    }
}

/// Requires that `sub_agent` is ended from `from`, the thread it was started in (issue 690), as the
/// opening of its thread in `channel` says: where it is asked, and what it answers is given back,
/// so that it is ended where its work is followed.
///
/// # Errors
/// `NotWhereStarted` for another `from`; `NoSubAgent` for a thread not open.
fn require_ended_from(
    channel: &ChannelLoop,
    sub_agent: &SubAgent,
    from: ThreadId,
) -> SubAgentResult<()> {
    let none = || SubAgentError::NoSubAgent(sub_agent.name.to_string());
    let opening = channel.opening_of(sub_agent.thread).ok_or_else(none)?;
    if opening.origin.thread == from {
        Ok(())
    } else {
        Err(SubAgentError::NotWhereStarted(sub_agent.name.clone()))
    }
}

/// Starting a sub-agent (issue 558) as one procedure (issue 593): an agent of `personality` made, a
/// thread opened at `origin` with it as its founder, which owns it
/// (`session::procedure::thread::open`), `brief` delegated into it - undone by its
/// compensation, the last first, if a step fails: the agent taken out of the channel and the
/// session, its thread closed, the agent deleted. Within the limits: refused before
/// anything is made if the giver is a sub-agent as deep as allowed, or as many sub-agents are open
/// in the giver's tree as allowed; and once its thread is opened, if more are open than allowed -
/// counted with its own, so that two started at once never pass the limit, at worst both refused.
/// Holds the new thread, its id chosen before, the thread it is opened at, and the giver's turn
/// that gives the brief, where a model gives it; the agent it makes nobody knows before it is made,
/// so that it holds none of it.
struct Starting {
    giver: SubAgents,
    personality: Name,
    origin: ThreadOrigin,
    brief: String,
    turn: Option<TurnId>,
    thread: ThreadId,
}

#[async_trait]
impl Procedure for Starting {
    type Plan = ();
    type Output = SubAgent;
    type Error = SubAgentError;
    type Context = Kernel;

    async fn enumerate(&self, _: &Kernel, locks: &mut Locks<'_>) -> Result<(), Conflict> {
        let (session, channel) = (self.giver.session.id(), self.giver.channel);
        locks.exclusive(Key::Thread(session, channel, self.thread))?;
        locks.shared(Key::Thread(session, channel, self.origin.thread))
    }

    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        locks: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> SubAgentResult<SubAgent> {
        let Self { giver, personality, origin, brief, turn, thread } = self;
        let channel = giver.channel;
        let channel_loop = giver.running().await?;
        let SubAgentsConfig { max_open, max_depth } = giver.limits;
        let giver_id = giver.context().caller_id;
        if channel_loop.ownership_depth(giver_id).await >= max_depth {
            return Err(SubAgentError::TooDeep(max_depth));
        }
        // Refused before anything is made where the tree is full already; counted again once the
        // thread is opened, for one started meanwhile.
        if channel_loop.owned_in_tree(giver_id).await >= max_open {
            return Err(SubAgentError::TooMany(max_open));
        }
        let personality_id = giver.personality(&personality).await?;
        let (agent, name) = giver.make_agent(personality_id, &personality).await?;
        let founder = ActorId::Agent(agent);
        {
            let giver = giver.clone();
            log.record("making a sub-agent", async move {
                giver.agents.delete(giver.context(), agent).await?;
                Ok(())
            });
        }
        let context = giver.context().clone();
        // Its founder's taking in and the opening, each taken back by `log` (`thread::open`).
        // A closed circle: nobody but the sub-agent takes part in it (issue 602); it owns the
        // sub-agent, which ends with it (issue 598).
        let spec = ThreadSpec {
            circle: Circle::Closed,
            founders: vec![founder],
            owns_founders: true,
            ..ThreadSpec::new(origin)
        };
        // It runs: an agent of it starts the sub-agent.
        let session = SessionAt::Running(Arc::clone(&giver.session));
        let opening = thread::open(log, kernel, &session, &context, locks, channel, thread, &spec);
        opening.await.map_err(told)?;
        // Recorded by the channel once `open` returns, which waits for it to draw the author in.
        if channel_loop.owned_in_tree(giver_id).await > max_open {
            return Err(SubAgentError::TooMany(max_open));
        }
        // Given where it was opened, at the message carrying the call, as every brief of it is
        // given from there (issue 690).
        let delegating = channel_loop.delegate(&context, thread, founder, brief, origin, turn);
        delegating.await.map_err(told)?;
        info!("Sub-agent {} started in thread {} by {}", agent, thread, context.caller_id);
        Ok(SubAgent { thread, agent, name })
    }
}

/// What the executor fails with instead of carrying a procedure of the sub-agents out, as a
/// sub-agents' error, as the kernel tells it (`told`).
impl From<ProcedureError> for SubAgentError {
    fn from(error: ProcedureError) -> Self {
        told(SessionError::from(error))
    }
}

/// What the kernel refused the giver or failed with, `error`, as a sub-agents' error: a refusal of
/// the access policy as `Forbidden`, saying what was refused and not by which rule (`Refused`);
/// anything else as `Failed`, as users are told it (`user_message`), its whole chain logged.
fn told(error: impl Into<Error>) -> SubAgentError {
    let error = error.into();
    if let Some(refused) = refusal(&error) {
        info!("Sub-agents were refused: {}", refused);
        return SubAgentError::Forbidden(refused.to_string());
    }
    warn!("Sub-agents failed: {:#}", error);
    let told = user_message(&error);
    SubAgentError::Failed(told.unwrap_or_else(|| "it failed; the log tells why".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::security::Refused;
    use caelumora_domain::session::SessionId;

    /// Issue 558: what the access policy refused comes back as a refusal, saying what was refused
    /// and not by which rule; anything else as a failure, as users are told it.
    #[test]
    fn a_refusal_is_told_from_a_failure() {
        let refused = Refused { subject: "agent", action: "CreateAgent".to_string() };
        let told_refused = told(AgentError::Store(StoreError::PermissionDenied(refused)));
        assert!(
            matches!(
                &told_refused,
                SubAgentError::Forbidden(text) if text == "CreateAgent is not permitted"
            ),
            "{told_refused}"
        );
        let broken = told(AgentError::Store(StoreError::Backend("the disk is full".to_string())));
        assert!(matches!(broken, SubAgentError::Failed(_)), "{broken}");
    }

    /// A fault of the executor is told the model as a failure the log explains, not in the
    /// executor's words; that another process runs the session is told as the kernel tells it.
    #[test]
    fn a_fault_of_the_executor_is_told_as_a_failure_the_log_explains() {
        let fault = SubAgentError::from(ProcedureError::Ended);
        assert!(
            matches!(&fault, SubAgentError::Failed(text) if text == "it failed; the log tells why"),
            "{fault}"
        );
        let id = SessionId::new();
        let elsewhere = SubAgentError::from(ProcedureError::RunsElsewhere(id));
        let told = SessionError::RunsElsewhere(id).to_string();
        assert!(matches!(&elsewhere, SubAgentError::Failed(text) if *text == told), "{elsewhere}");
    }
}
