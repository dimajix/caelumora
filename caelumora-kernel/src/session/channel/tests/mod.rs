//! The tests of `ChannelLoop` itself, and the fixtures of every test of a running channel.

mod commands;
mod threads;

pub(super) use crate::session::channel::testing::*;

use super::*;
use crate::component::ComponentRegistry;
use crate::kernel::ChannelRuntime;
use crate::session::moderator::{Moderator, Routing};
use crate::testing::{Script, ScriptedAgent, ScriptedAgents, StandIn, TestKernel};
use caelumora_api::actor::Actor;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::actor::{
    ActorEvent, ActorId, ActorState, Envelope, EventContext, RequestReason,
};
use caelumora_domain::agent::testing::make_personality;
use caelumora_domain::agent::AgentId;
use caelumora_domain::channel::testing::founded;
use caelumora_domain::channel::testing::make_channel;
use caelumora_domain::channel::{
    moderation_components, Brief, BriefStage, Channel, Delegation, GivenBack, Outcome, Participant,
    ThreadOrigin, Word,
};
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::history::Audience;
use caelumora_domain::message::testing::make_message;
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::session::testing::bare_session;
use caelumora_domain::session::SessionId;
use caelumora_domain::user::testing::make_user;
use caelumora_domain::user::User;
use caelumora_domain::user::UserId;
use caelumora_security::{AccessPolicy, ActionType, AllowAllPolicy, Policies, SecurityContext};
use caelumora_store::testing::record_users;
use caelumora_store::EntityStores;
use caelumora_store::Persistence;
use std::any::Any;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Weak};

/// A channel of `users`, who are recorded in the store its actors are
/// read from.
pub(super) async fn channel_with(
    users: &[&User],
    access_policy: Arc<dyn AccessPolicy>,
) -> Arc<ChannelLoop> {
    let store = Persistence::in_memory();
    let participants =
        record_users(&EntityStores::open(&store, &Policies::permitting_all()).unwrap(), users)
            .await;
    channel_of(store, participants, access_policy).await
}

/// A channel of `participants`, whose actors are read from `store`.
pub(super) async fn channel_of(
    store: Persistence,
    participants: Vec<Participant>,
    access_policy: Arc<dyn AccessPolicy>,
) -> Arc<ChannelLoop> {
    channel_built(
        store,
        participants,
        access_policy,
        |_| Ok(()),
        moderation_components(None, Some("broadcast_policy")),
    )
    .await
}

/// A channel of `participants` with `components`, of the kinds `register` adds besides the
/// built-in ones.
async fn channel_built(
    store: Persistence,
    participants: Vec<Participant>,
    access_policy: Arc<dyn AccessPolicy>,
    register: impl FnOnce(&mut ComponentRegistry) -> Result<(), RegisteredTwice> + Send + 'static,
    components: ComponentConfig,
) -> Arc<ChannelLoop> {
    let kernel =
        TestKernel { store, access_policy, components: Box::new(register), ..Default::default() }
            .build();
    let channel = Channel { components, participants, ..make_channel(SessionId::new(), "main") };
    let executor = builtin_commands(&kernel);
    // Its participants' joins recorded, as if they had founded it (issue 420).
    kernel.state_store().put(channel.id, &mut founded(&channel)).await.unwrap();
    let session =
        kernel.session_manager().session_controller(bare_session(channel.session_id)).await;
    let channel = kernel.session_manager().channel_controller(channel).await;
    build_channel(ChannelRuntime::new(kernel, Arc::new(executor), session, channel, Weak::new()))
        .await
        .unwrap()
}

#[tokio::test]
async fn a_participant_that_no_longer_exists_is_left_out() {
    let mut alice = make_user("alice");
    let store = Persistence::in_memory();
    EntityStores::open(&store, &Policies::permitting_all())
        .unwrap()
        .users
        .create(&SecurityContext::system(), &mut alice)
        .await
        .unwrap();
    let (gone_user, gone_agent) = (UserId::new(), AgentId::new());

    let channel = channel_of(
        store,
        vec![
            Participant::User(alice.id),
            Participant::User(gone_user),
            Participant::Agent(gone_agent),
        ],
        Arc::new(AllowAllPolicy::new()),
    )
    .await;

    assert!(channel.user_actor(alice.id).is_some(), "the others take part");
    assert!(channel.actor(ActorId::User(gone_user)).is_none(), "a deleted user has no actor");
    assert!(channel.actor(ActorId::Agent(gone_agent)).is_none(), "nor has a deleted agent");
}

#[tokio::test]
async fn every_user_has_their_own_actor_and_a_stranger_has_none() {
    let alice = make_user("alice");
    let bob = make_user("bob");
    let channel = channel_with(&[&alice, &bob], Arc::new(AllowAllPolicy::new())).await;

    for participant in [&alice, &bob] {
        let actor = channel.user_actor(participant.id).expect("a participant has an actor");
        assert_eq!(actor.id(), ActorId::User(participant.id));
        assert_eq!(
            actor.name(),
            participant.username.as_str(),
            "the actor writes in this user's name"
        );
    }
    assert!(
        channel.user_actor(UserId::new()).is_none(),
        "someone who is not a participant has no actor"
    );
}

/// Answers every event with the same decision: tell those it asks what was said, and ask each to
/// respond, for its reason.
#[derive(Debug)]
pub(super) struct AskBack(pub(super) BTreeMap<ActorId, RequestReason>);

impl AskBack {
    /// Asks `asked` alone, as mentioned.
    pub fn mentioned(asked: ActorId) -> Self {
        Self(BTreeMap::from([(asked, RequestReason::Mentioned)]))
    }
}

#[async_trait::async_trait]
impl Moderator for AskBack {
    async fn route(&self, admitted: &Admitted) -> Routing {
        let event = admitted.envelope();
        Routing {
            audience: Audience::Only(self.0.keys().copied().collect()),
            ask: self.0.clone(),
            agent_hops: event.context.agent_hops,
            ..Routing::default()
        }
    }
    fn add_actor(&self, _: Arc<dyn Actor>) {}
    fn remove_actor(&self, _: ActorId) {}
}

/// A channel of `users` whose moderator is `moderator`: a component of a
/// kind of its own (issue 174).
pub(super) async fn channel_moderated_by(
    users: &[&User],
    moderator: Arc<dyn Moderator>,
) -> Arc<ChannelLoop> {
    use caelumora_api::component::{ComponentFacets, ComponentKind};
    let store = Persistence::in_memory();
    let participants =
        record_users(&EntityStores::open(&store, &Policies::permitting_all()).unwrap(), users)
            .await;
    let register = move |registry: &mut ComponentRegistry| -> Result<(), RegisteredTwice> {
        registry.register(
            ComponentKind::new("test_moderator").provides::<dyn Moderator>(),
            move |_, _| {
                let mut facets = ComponentFacets::empty();
                facets.insert::<dyn Moderator>(Arc::clone(&moderator));
                Ok(facets)
            },
        )?;
        Ok(())
    };
    let components = moderation_components(Some("test_moderator"), None);
    channel_built(store, participants, Arc::new(AllowAllPolicy::new()), register, components).await
}

/// The threads an actor taken in by hand (`ChannelLoop::adopt`) takes part in: `thread` alone.
pub(super) fn in_thread_alone(thread: ThreadId) -> Arc<ArcSwap<BTreeSet<ThreadId>>> {
    Arc::new(ArcSwap::from_pointee(BTreeSet::from([thread])))
}

/// A thread of `channel` at a message of its line that is not in its history, opened on behalf of
/// `context`: one nobody is drawn into as it is opened.
pub(super) async fn aside(channel: &Arc<ChannelLoop>, context: &SecurityContext) -> ThreadId {
    let origin = ThreadOrigin { thread: ThreadId::line(channel.id()), message: MessageId::new() };
    channel.open_thread_by_procedure(context, ThreadSpec::new(origin)).await.expect("opened")
}

/// An agent asleep (`StandIn`), that tells whether it was woken or
/// cancelled.
pub(super) fn sleeper() -> Arc<StandIn> {
    sleeper_named("sleeper")
}

fn sleeper_named(name: &str) -> Arc<StandIn> {
    Arc::new(StandIn::sleeping(ActorId::Agent(AgentId::new()), name))
}

/// A channel of alice's with the sleeping agents `names`, as approvers -
/// who they are does not matter to finding them.
pub(super) async fn channel_with_sleepers(
    names: &[&str],
) -> (Arc<ChannelLoop>, UserId, Vec<Arc<StandIn>>) {
    channel_with_sleepers_under(names, Arc::new(AllowAllPolicy::new())).await
}

/// As `channel_with_sleepers`, decided by `access_policy`.
pub(super) async fn channel_with_sleepers_under(
    names: &[&str],
    access_policy: Arc<dyn AccessPolicy>,
) -> (Arc<ChannelLoop>, UserId, Vec<Arc<StandIn>>) {
    let alice = make_user("alice");
    let channel = channel_with(&[&alice], access_policy).await;
    let sleepers: Vec<_> = names.iter().map(|name| sleeper_named(name)).collect();
    for sleeper in &sleepers {
        channel
            .adopt(
                Arc::<StandIn>::clone(sleeper),
                ResolvedParticipant::approver(channel.session_id, channel.id),
                in_thread_alone(ThreadId::line(channel.id)),
                None,
                None,
            )
            .await;
    }
    (channel, alice.id, sleepers)
}

/// A running channel with alice and a scripted agent in a turn that does
/// not end by itself (`Script::Hangs`): what the channel does to an agent
/// it cancels, asks again or removes, whatever the agent does in its turns.
pub(super) async fn stuck_in_a_turn() -> Stuck {
    let stuck = start(scripted_channel(Script::Hangs).await).await;
    settled(&stuck.helper, ActorState::Planning).await;
    stuck
}

/// A channel of alice and an agent whose answers follow `script`
/// (`ScriptedAgents`, issue 370), built but not running: for what the
/// channel does with an agent among its participants, whatever the agent
/// does in its turns.
pub(super) async fn scripted_channel(
    script: Script,
) -> (Arc<ChannelLoop>, SecurityContext, AgentId, UserId) {
    let store = Persistence::in_memory();
    let (context, agent, alice) =
        alice_and_an_agent(&store, "helper", make_personality("plain")).await;
    let kernel = TestKernel {
        store,
        libraries: vec![Arc::new(ScriptedAgents(script))],
        ..Default::default()
    }
    .build();
    (channel_of_alice_and(kernel, alice, &[agent]).await, context, agent, alice)
}

/// The scripted agent `actor` is (`ScriptedAgents`, issue 370).
pub(super) fn scripted(actor: &Arc<dyn Actor>) -> &ScriptedAgent {
    let any: &dyn Any = actor.as_ref();
    any.downcast_ref::<ScriptedAgent>().expect("a scripted agent")
}

/// A channel of alice and bob with a thread at its line delegated into by bob, to alice, in
/// her chain, its brief at `stage`, whose delegate is forged (`ChannelLoop::forge_delegate`): what
/// the delegate gives is admitted as the delegation says (issue 557).
pub(super) async fn with_a_delegate(
    alice: &User,
    bob: &User,
    stage: BriefStage,
) -> (Arc<ChannelLoop>, ThreadId) {
    let channel = channel_with(&[alice, bob], Arc::new(AllowAllPolicy::new())).await;
    let (hers, his) = (ActorId::User(alice.id), ActorId::User(bob.id));
    let message = Message {
        sender_id: his,
        content: Some("look this up".to_string()),
        ..make_message(MessageId::new())
    };
    let brief = Brief { message, calling_message: MessageId::new(), stage };
    let briefs = VecDeque::from([brief]);
    let delegation = Delegation {
        giver: his,
        recipient: hers,
        initiator: hers,
        briefs,
        word: Word::NotDue,
        briefed_in: None,
    };
    let thread = channel.forge_delegate(delegation, |_| Vec::new()).await;
    (channel, thread)
}

/// What is given back of the open brief of `thread`'s delegation in `channel`, telling `outcome`
/// (issue 690): naming the message carrying the call that gave it.
pub(super) async fn told_of_open(
    channel: &ChannelLoop,
    thread: ThreadId,
    outcome: Outcome,
) -> GivenBack {
    let delegation = channel.delegation(thread).await.expect("delegated");
    let open = delegation.briefs.front().expect("a brief open");
    GivenBack { calling_message: open.calling_message, outcome }
}

/// `sender` gives `recipient` in `thread_id` a message of `giver`, classified
/// `classification`, to read, in the chain of `giver` (issue 557), telling of a brief as `back`
/// says (issue 690).
pub(super) fn given(
    channel: &ChannelLoop,
    sender: ActorId,
    thread_id: ThreadId,
    recipient: ActorId,
    giver: ActorId,
    classification: Classification,
    back: Option<GivenBack>,
) -> Envelope {
    let context = EventContext {
        sender_id: sender,
        initiator_id: giver,
        thread_id,
        ..channel.event_context()
    };
    let message = Message {
        sender_id: giver,
        content: Some("found it".to_string()),
        classification,
        ..make_message(MessageId::new())
    };
    Envelope::new(context, ActorEvent::GivenToRead { recipient, message, back })
}
