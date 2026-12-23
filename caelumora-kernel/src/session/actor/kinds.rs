//! The kinds of agent a program runs (`AgentKinds`), and what builds an agent's actor and its
//! components by them (`AgentBuilder`). For each kind of personality, the kinds say how the actor
//! of an agent of that kind is built, and with which facets and defaults its components are built.
//! They are built after the pattern of `ComponentRegistry` and `Backends`: empty to begin with,
//! filled by the libraries, each kind's own (`InternalAgentLibrary`, `ExternalAgentLibrary`), as
//! the kernel is built, and read alone afterwards. The `AgentBuilder` builds by them as the
//! `ComponentBuilder` builds by its registry: made as the kernel is built, once its
//! `ComponentBuilder` and services exist, it holds what building takes. The channel builds an
//! agent's actor through it and knows no actor of an agent by name; the users' and the approvers'
//! actors are the kernel's own.

use crate::component::{BuildContext, ComponentBuilder};
use crate::kernel::{AgentRuntime, ParticipantRuntime};
use crate::registration::{Origin, Registrations};
use crate::session::channel::ChannelError;
use anyhow::Result;
use caelumora_agents::{AgentController, LivePersonality};
use caelumora_api::actor::{Actor, AgentFactory, Threads};
use caelumora_api::component::{ComponentContainer, ComponentResult, Services};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::PersonalityKind;
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::operation::told_apart;
use caelumora_domain::type_map::TypeKey;
use std::fmt;
use std::sync::Arc;
use tracing::warn;

/// A registered kind of agent.
struct Registration {
    facets: &'static [TypeKey],
    defaults: ComponentConfig,
    threads: Threads,
    factory: AgentFactory,
}

impl Registration {
    /// The components of `config` built as an agent of this kind asks for them, by `builder` in
    /// `context`.
    async fn build_components(
        &self,
        config: &ComponentConfig,
        builder: &ComponentBuilder,
        context: &BuildContext,
    ) -> ComponentResult<ComponentContainer> {
        builder.build_with_defaults(config, &self.defaults, self.facets, context).await
    }
}

/// The kinds of agent a program runs, by the kind of their personality: what
/// the `KernelBuilder` is given them by, and what the `AgentBuilder` builds an
/// agent's actor by.
pub struct AgentKinds {
    kinds: Registrations<PersonalityKind, Registration>,
}

/// None registered.
impl Default for AgentKinds {
    fn default() -> Self {
        Self { kinds: Registrations::new(|kind| format!("The kind of agent {kind:?}")) }
    }
}

impl fmt::Debug for AgentKinds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kinds: Vec<_> = self.kinds.iter().map(|(kind, _, _)| kind).collect();
        f.debug_struct("AgentKinds").field("kinds", &kinds).finish()
    }
}

impl AgentKinds {
    /// Registers the agents of personalities of `kind`, as `origin`'s: their actor is built by
    /// `factory` from the agent's runtime and its components, which are asked for `facets`, built
    /// on `defaults` after the configuration's for the singles none of them provides, and they take
    /// part in as many threads as `threads` says.
    ///
    /// # Errors
    /// `RegisteredTwice` if `kind` is registered already: the first registration is kept (issue
    /// 521).
    pub(crate) fn register(
        &mut self,
        kind: PersonalityKind,
        facets: &'static [TypeKey],
        defaults: ComponentConfig,
        threads: Threads,
        factory: AgentFactory,
        origin: Origin,
    ) -> Result<(), RegisteredTwice> {
        let registration = Registration { facets, defaults, threads, factory };
        self.kinds.insert(kind, registration, origin)
    }

    /// In how many threads of a channel an agent of `kind` takes part; `None` for a kind the
    /// program runs no agent of.
    pub fn threads(&self, kind: PersonalityKind) -> Option<Threads> {
        self.kinds.get(&kind).map(|registration| registration.threads)
    }

    /// The facets the components of an agent of `kind` are asked for;
    /// `None` for a kind the program runs no agent of.
    pub fn facets(&self, kind: PersonalityKind) -> Option<&'static [TypeKey]> {
        self.kinds.get(&kind).map(|registration| registration.facets)
    }
}

/// What builds the actor of an agent, and the components it is given, as its kind was registered
/// (`AgentKinds`): made as the kernel is built, with what building takes.
pub struct AgentBuilder {
    kinds: Arc<AgentKinds>,
    components: Arc<ComponentBuilder>,
    services: Services,
}

impl fmt::Debug for AgentBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentBuilder").field("kinds", &self.kinds).finish()
    }
}

impl AgentBuilder {
    /// The builder of the agents of `kinds`, building their components by `components`, with
    /// `services`.
    pub fn new(
        kinds: Arc<AgentKinds>,
        components: Arc<ComponentBuilder>,
        services: Services,
    ) -> Self {
        Self { kinds, components, services }
    }

    /// The kinds of agent it builds the actors of.
    pub fn kinds(&self) -> &Arc<AgentKinds> {
        &self.kinds
    }

    /// The components of `config` built as an agent of `kind` asks for them: those that provide
    /// the facets of its kind, on the defaults of its kind after the configuration's, in
    /// `context`; `None` for a kind the program runs no agent of.
    pub async fn build_components(
        &self,
        kind: PersonalityKind,
        config: &ComponentConfig,
        context: &BuildContext,
    ) -> Option<ComponentResult<ComponentContainer>> {
        let registration = self.kinds.kinds.get(&kind)?;
        Some(registration.build_components(config, &self.components, context).await)
    }

    /// The actor of the agent `agent` holds, built by the kind of the personality `personality`
    /// holds, running with `runtime` in its channel. Its factory is given its `AgentRuntime` and
    /// the personality's components, built in the agent's name for the kind's facets, on its
    /// defaults.
    ///
    /// # Errors
    /// `ChannelError::UnknownAgentKind` for a kind the program runs no agent
    /// of; an error if its components cannot be built or the agent's state cannot be loaded;
    /// whatever building the actor reports.
    /// A command of it that a line could not tell from one of the session refuses nothing: the
    /// session's hides it, and the channel does not offer it (`ChannelLoop::commands_held`) -
    /// warned of here, once for the actor (`told_apart`).
    pub async fn build(
        &self,
        agent: Arc<AgentController>,
        personality: Arc<LivePersonality>,
        runtime: ParticipantRuntime,
    ) -> Result<Box<dyn Actor>> {
        // One snapshot for both: the components are built for the kind that builds the actor.
        let personality_now = personality.load();
        let Some(registration) = self.kinds.kinds.get(&personality_now.kind) else {
            return Err(ChannelError::UnknownAgentKind {
                participant: ActorId::Agent(agent.id()),
                channel: runtime.channel_controller().id(),
            }
            .into());
        };
        let session = runtime.command_executor().commands().descriptions();
        let context = BuildContext::acting_as(runtime.acting().clone(), self.services.clone());
        let components = registration
            .build_components(&personality_now.components, &self.components, &context)
            .await?;
        let agent_runtime = AgentRuntime::new(runtime, agent, personality);
        let actor = (registration.factory)(Arc::new(agent_runtime), components).await?;
        for left_out in told_apart(&session, actor.commands(), |c| c).left_out {
            warn!(
                "Command /{} of agent '{}' ({}) cannot be told apart from command /{} of the \
                 session, which hides it: it is not offered in the channel",
                left_out.name,
                actor.name(),
                actor.id(),
                left_out.hidden_by,
            );
        }
        Ok(actor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::ChannelRuntime;
    use crate::session::command::help::{HelpCommand, HELP_COMMAND_NAME};
    use crate::session::command::{ChannelCommand, CommandExecutor, CommandProvider};
    use crate::session::moderator::round_robin_policy::ROUND_ROBIN_POLICY_KIND;
    use crate::session::moderator::ResponderPolicy;
    use crate::session::testing::test_kernel;
    use anyhow::anyhow;
    use async_trait::async_trait;
    use caelumora_api::actor::agent_factory;
    use caelumora_api::component::ComponentImpl;
    use caelumora_api::transport::{EventReceiver, EventSender};
    use caelumora_domain::actor::Envelope;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::{Agent, Personality};
    use caelumora_domain::channel::testing::bare_channel;
    use caelumora_domain::component::testing::make_components;
    use caelumora_domain::operation::OperationDescription;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::{Name, ScopedName};
    use caelumora_domain::value::operation_name::OperationName;
    use caelumora_security::AccessPolicy;
    use std::sync::Weak;

    /// The names of `facets`, to compare them by.
    fn names(facets: Option<&[TypeKey]>) -> Option<Vec<String>> {
        facets.map(|facets| facets.iter().map(TypeKey::name).collect())
    }

    /// Builds the actor of an agent of `personality` with `kinds`, in a
    /// channel of no running session, whose session has no commands.
    async fn built(kinds: &Arc<AgentKinds>, personality: Personality) -> Result<Box<dyn Actor>> {
        built_with(kinds, personality, CommandExecutor::empty).await
    }

    /// As `built`, the session's commands those `commands` makes of the access policy.
    async fn built_with(
        kinds: &Arc<AgentKinds>,
        personality: Personality,
        commands: impl FnOnce(Arc<dyn AccessPolicy>) -> CommandExecutor,
    ) -> Result<Box<dyn Actor>> {
        let kernel = test_kernel();
        let agent = Agent::new(
            ScopedName::new("agent", Scope::GlobalScope).unwrap(),
            personality.id,
            ActorId::User(UserId::new()),
        );
        let session = bare_session(SessionId::new());
        let channel = bare_channel(session.id);
        let channel = ChannelRuntime::new(
            Arc::clone(&kernel),
            Arc::new(commands(Arc::clone(kernel.access_policy()))),
            kernel.session_manager().session_controller(session).await,
            kernel.session_manager().channel_controller(channel).await,
            Weak::new(),
        );
        let participant = channel.new_participant_runtime(ActorId::Agent(agent.id));
        let agent = AgentController::permitting(agent, None, kernel.entity_stores());
        let agent = Arc::new(agent);
        let components = Arc::clone(kernel.component_builder());
        let builder = AgentBuilder::new(Arc::clone(kinds), components, kernel.services().clone());
        builder.build(agent, Arc::new(LivePersonality::new(personality)), participant).await
    }

    /// An actor that carries out `/help` itself.
    #[derive(Debug)]
    struct Helping(ActorId);

    #[async_trait]
    impl Actor for Helping {
        fn id(&self) -> ActorId {
            self.0
        }

        fn name(&self) -> Name {
            Name::new("helping").unwrap()
        }

        fn event_filter(&self) -> fn(&Envelope) -> bool {
            |_| true
        }

        async fn run(&self, _: Box<dyn EventReceiver>, _: Box<dyn EventSender>) -> Result<()> {
            Ok(())
        }

        fn commands(&self) -> Vec<OperationDescription> {
            vec![OperationDescription::new(OperationName::fixed(HELP_COMMAND_NAME))]
        }

        fn stop(&self) {}

        fn end(&self) {}
    }

    /// An agent of a kind the program runs none of cannot take part: its
    /// actor is refused, saying why (issue 370).
    #[tokio::test]
    async fn an_agent_of_a_kind_nobody_registered_is_refused() {
        let error = built(
            &Arc::new(AgentKinds::default()),
            Personality { kind: PersonalityKind::External, ..make_personality("plain") },
        )
        .await
        .expect_err("no kind registered");
        assert!(
            matches!(
                error.downcast_ref::<ChannelError>(),
                Some(ChannelError::UnknownAgentKind { .. })
            ),
            "{error:#}"
        );
    }

    /// The actor of an agent is built by its personality's kind, as it was registered, and its
    /// components on the kind's defaults; a kind registered again is refused, and the first
    /// registration kept.
    #[tokio::test]
    async fn an_agent_is_built_by_the_kind_of_its_personality() {
        let mut kinds = AgentKinds::default();
        assert!(kinds.facets(PersonalityKind::Internal).is_none(), "none unless registered");
        let failing =
            |why: &'static str| agent_factory(move |_, _| async move { Err(anyhow!(why)) });
        let agents = Origin::Library("agents");
        // A default of a single the kernel knows, which the external kind asks for: its factory is
        // handed the components built on it.
        let defaults = make_components(&[("policy", ROUND_ROBIN_POLICY_KIND)]);
        const ASKED: &[TypeKey] = &[TypeKey::of::<dyn ResponderPolicy>()];
        let telling = agent_factory(|_, components| async move {
            let policy = components.one::<dyn ResponderPolicy>().await?;
            Err(anyhow!("built as external, on {}", policy.id))
        });
        kinds
            .register(
                PersonalityKind::Internal,
                &[],
                ComponentConfig::default(),
                Threads::Several,
                failing("built as internal"),
                agents,
            )
            .unwrap();
        kinds
            .register(PersonalityKind::External, ASKED, defaults, Threads::Several, telling, agents)
            .unwrap();
        let again = failing("built as registered again");
        let refused = kinds
            .register(
                PersonalityKind::External,
                &[],
                ComponentConfig::default(),
                Threads::Several,
                again,
                Origin::Library("again"),
            )
            .expect_err("registered already");
        assert_eq!(
            refused.to_string(),
            "The kind of agent External is registered by the library agents and again by the \
             library again",
            "{refused:#}"
        );
        let kinds = Arc::new(kinds);

        let error = built(
            &kinds,
            Personality { kind: PersonalityKind::External, ..make_personality("plain") },
        )
        .await
        .expect_err("the stand-in builds nothing");
        assert_eq!(error.to_string(), "built as external, on policy", "the first kept");
        let error = built(&kinds, make_personality("plain"))
            .await
            .expect_err("the stand-in builds nothing");
        assert_eq!(error.to_string(), "built as internal", "by its own kind");
        assert_eq!(names(kinds.facets(PersonalityKind::External)), Some(vec![ASKED[0].name()]));
    }

    /// Issues 37, 645: an agent's command of the name of a command of its session is hidden by it -
    /// its actor is built all the same, whatever its kind: the channel does not offer that command
    /// (`ChannelLoop::commands_held`), as its operations a person may invoke are many, and some are
    /// named by a remote side.
    #[tokio::test]
    async fn an_agent_whose_command_a_command_of_the_session_hides_is_built() {
        let mut kinds = AgentKinds::default();
        let helping = agent_factory(|runtime, _| async move {
            Ok(Box::new(Helping(runtime.actor_id())) as Box<dyn Actor>)
        });
        kinds
            .register(
                PersonalityKind::Internal,
                &[],
                Default::default(),
                Threads::Several,
                helping,
                Origin::Test,
            )
            .unwrap();
        let help = |policy| {
            let help = ComponentImpl {
                id: "help".to_string(),
                fail_policy: Default::default(),
                facet: Arc::new(vec![Arc::new(HelpCommand::new()) as Arc<dyn ChannelCommand>])
                    as Arc<dyn CommandProvider>,
            };
            CommandExecutor::new(policy, vec![help]).unwrap()
        };
        let kinds = Arc::new(kinds);

        built_with(&kinds, make_personality("plain"), help).await.expect("hidden, not refused");
        built(&kinds, make_personality("plain")).await.expect("no session command hides it");
    }
}
