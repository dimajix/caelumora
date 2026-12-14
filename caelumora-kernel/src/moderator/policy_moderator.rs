//! The `policy_moderator` component: the moderator every channel has unless it is configured with
//! another (issue 174). It lets every event go where every channel delivers it (issue 418), asks
//! every agent and every user a message `@`-mentions to respond (issue 649), and asks the
//! `ResponderPolicy` of its channel, its slot, whom to ask when nobody was mentioned (issue 44).
//! Whose mention replaces the policy is `mentions_replace_policy` (parameter, default `anyone`;
//! issue 437): a mention of any participant, so that a message to a person asks no agent the
//! policy would choose, or of an agent alone. Whom it asks when the policy could not choose is
//! `on_undecided` (parameter, default `none`; issue 441): no agent, and those that take in the
//! whole channel - its users - are told so, or every agent the policy could have chosen.
//!
//! A message that makes others respond, of one that has turns of its own (`Actor::turns`) - an
//! agent's -, is a hop of a chain between agents, whether they were mentioned or chosen by the
//! policy. The moderator counts the hops since the last message of one without turns - a user's -
//! (`EventContext::agent_hops`) and asks no agent once they would exceed `max_agent_hops`
//! (parameter, default `DEFAULT_MAX_AGENT_HOPS`; issue 45). Beneath that, it asks no agent to
//! respond to an event as deep in its span as `max_span_depth` (parameter, default
//! `DEFAULT_MAX_SPAN_DEPTH`; issue 422): the net against routing that goes on without end, as only
//! an ask makes an agent respond. Past either bound, what was said is delivered as ever, and a
//! user it mentions is still asked: a user's answer goes on no chain.
//!
//! It keeps the last `context_messages` messages heard (parameter, default
//! `DEFAULT_CONTEXT_MESSAGES`; issue 414) as they stand after every change,
//! and tells its policy the conversation: what was said before what it is
//! to choose for, and that.

use crate::channel::Admitted;
use crate::component::ComponentRegistry;
use crate::moderator::{Moderator, Notice, ResponderPolicy, Routing, Undecided};
use async_trait::async_trait;
use caelumora_api::actor::Actor;
use caelumora_api::component::{ComponentError, ComponentImpl, ComponentResult, Params};
use caelumora_api::component::{ComponentFacets, ComponentKind};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::actor::{
    ActorDescription, ActorEvent, ActorId, ActorState, Envelope, RequestReason,
};
use caelumora_domain::history::Takes;
use caelumora_domain::message::Message;
use caelumora_security::SecurityContext;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::slice;
use std::sync::{Arc, Mutex, MutexGuard};
use tracing::{debug, warn};

pub const POLICY_MODERATOR_KIND: &str = "policy_moderator";

/// How many hops a chain between agents may have since the last user's
/// message, unless the moderator is configured otherwise.
pub const DEFAULT_MAX_AGENT_HOPS: u32 = 3;

/// How deep in its span (`EventContext::span_depth`) an event may be for the
/// moderator to ask an agent to respond to it, unless it is configured
/// otherwise; a user it mentions is asked at any depth (issue 649).
pub const DEFAULT_MAX_SPAN_DEPTH: i32 = 100;

/// How many messages heard the moderator keeps to tell its policy, unless
/// it is configured otherwise.
pub const DEFAULT_CONTEXT_MESSAGES: usize = 10;

/// Whose `@`-mention replaces the moderator's policy (issue 437): a message that mentions them is
/// addressed to them, and of those the agents and the users are asked to respond (issue 649). A
/// mention of a sender of the message never counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MentionsReplacePolicy {
    /// Any participant: a message to a person asks them, and no agent.
    #[default]
    Anyone,
    /// An agent alone: a message that mentions only people asks them, and beside them whom the
    /// policy chooses.
    Agents,
}

/// Whom the moderator asks when its policy could not choose (issue 441).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum OnUndecided {
    /// No agent, and the watchers are told so: a policy that is slow or failing leaves the agents
    /// quiet rather than makes every one of them answer (issue 437).
    #[default]
    None,
    /// Every agent the policy could have chosen, so that nothing said is left unanswered.
    All,
}

/// What the component is configured with.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyModeratorParams {
    #[serde(default = "default_max_agent_hops")]
    max_agent_hops: u32,
    #[serde(default = "default_max_span_depth")]
    max_span_depth: i32,
    #[serde(default)]
    mentions_replace_policy: MentionsReplacePolicy,
    #[serde(default)]
    on_undecided: OnUndecided,
    #[serde(default = "default_context_messages")]
    context_messages: usize,
}

fn default_max_agent_hops() -> u32 {
    DEFAULT_MAX_AGENT_HOPS
}

fn default_max_span_depth() -> i32 {
    DEFAULT_MAX_SPAN_DEPTH
}

fn default_context_messages() -> usize {
    DEFAULT_CONTEXT_MESSAGES
}

impl Params for PolicyModeratorParams {
    /// # Errors
    /// `InvalidConfig` if `max_span_depth` is negative.
    fn check(&self) -> ComponentResult<()> {
        if self.max_span_depth < 0 {
            return Err(ComponentError::InvalidConfig(
                "parameter 'max_span_depth' must be a number of at least 0".to_string(),
            ));
        }
        Ok(())
    }
}

/// A moderator that delivers like every other and asks whom `policy` chooses to respond when a
/// message mentions nobody whose mention replaces it (`mentions_replace_policy`), or whom
/// `on_undecided` says if the policy could not choose - in a chain between agents only up to
/// `max_agent_hops` hops, and for no event `max_span_depth` deep -, told the last
/// `context_messages` messages heard before the message.
#[derive(Debug)]
pub struct PolicyModerator {
    actors: Mutex<ModeratorActors>,
    policy: ComponentImpl<dyn ResponderPolicy>,
    mentions_replace_policy: MentionsReplacePolicy,
    on_undecided: OnUndecided,
    max_agent_hops: u32,
    max_span_depth: i32,
    /// The messages heard, the oldest first, at most `context_messages`.
    heard: Mutex<VecDeque<Message>>,
    context_messages: usize,
}

impl PolicyModerator {
    pub fn new(
        policy: ComponentImpl<dyn ResponderPolicy>,
        max_agent_hops: u32,
        context_messages: usize,
    ) -> Self {
        Self {
            actors: Mutex::new(ModeratorActors::new()),
            policy,
            mentions_replace_policy: MentionsReplacePolicy::default(),
            on_undecided: OnUndecided::default(),
            max_agent_hops,
            max_span_depth: DEFAULT_MAX_SPAN_DEPTH,
            heard: Mutex::default(),
            context_messages,
        }
    }

    /// This moderator, its policy replaced by the mentions of those
    /// `mentions_replace_policy` says.
    pub fn with_mentions_replace_policy(
        self,
        mentions_replace_policy: MentionsReplacePolicy,
    ) -> Self {
        Self { mentions_replace_policy, ..self }
    }

    /// This moderator, asking whom `on_undecided` says when its policy could not choose.
    fn with_on_undecided(self, on_undecided: OnUndecided) -> Self {
        Self { on_undecided, ..self }
    }

    /// This moderator, asking no agent to respond to an event `max_span_depth`
    /// deep in its span.
    pub fn with_max_span_depth(self, max_span_depth: i32) -> Self {
        Self { max_span_depth, ..self }
    }

    /// The actors, locked only while they are read or changed, never while
    /// the policy is asked.
    fn actors(&self) -> MutexGuard<'_, ModeratorActors> {
        self.actors.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The messages heard, locked only while they are read or changed,
    /// never while the policy is asked.
    fn heard(&self) -> MutexGuard<'_, VecDeque<Message>> {
        self.heard.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Keeps those of `messages` there is something to hear of
    /// (`Message::is_heard`), dropping the oldest beyond `context_messages`.
    /// A message is kept once its answer is complete, after whom to ask was
    /// decided: a message of a turn at the turn's end, so that a long turn
    /// does not push out what was said before it. What a turn given up said
    /// is not kept.
    fn hear(&self, messages: &[Message]) {
        let mut heard = self.heard();
        heard.extend(messages.iter().filter(|message| message.is_heard()).cloned());
        let excess = heard.len().saturating_sub(self.context_messages);
        heard.drain(..excess);
    }

    /// Asks `participant` alone to respond to `event`, for `reason`, if it takes part - a nudge
    /// (issue 278), something given to read (issue 557): no policy is consulted, and the chain
    /// between agents is counted as for a message (`agent_hops`), its sender having turns of its
    /// own if `sender_has_turns`, so that agents nudging each other end at its limit (issue 649).
    /// Beyond the limit no agent is asked, and of a nudge nobody is told: there is no message to
    /// tell of; a user is asked still, by a request that counts no hop, as a user mentioned is.
    /// What a delegate gives is never cut off, since a delegate has no turns of its own.
    fn asking(
        &self,
        participant: ActorId,
        reason: RequestReason,
        event: &Envelope,
        sender_has_turns: bool,
    ) -> Routing {
        let agent_hops = match self.agent_hops(event, sender_has_turns) {
            Some(agent_hops) => agent_hops,
            // A user's answer starts a chain anew: the limit holds for agents alone.
            None if matches!(participant, ActorId::User(_)) => 0,
            None => {
                debug!(
                    max_agent_hops = self.max_agent_hops,
                    "Asking no agent to respond: the chain between agents has reached its limit"
                );
                return Routing::default();
            }
        };
        let taking_part = self.actors().takes_part(participant);
        let ask = taking_part.then_some((participant, reason)).into_iter().collect();
        Routing { ask, agent_hops, ..Routing::default() }
    }

    /// Applies the change of a message `event` tells, if it is one, to the
    /// message kept, by the rules the message keeps (issue 234). A change of
    /// the channel's classification is no event and does not reach the
    /// moderator; it only lowers a message's, so the messages kept are at
    /// worst classified higher than they are.
    fn apply_change(&self, event: &ActorEvent) {
        let mut heard = self.heard();
        let mut kept = heard.iter_mut();
        match event {
            ActorEvent::MessageModified(modified) => {
                if let Some(message) = kept.find(|message| message.id == modified.id) {
                    message.modify(modified);
                }
            }
            ActorEvent::MessageRevoked { message: id, at } => {
                if let Some(message) = kept.find(|message| message.id == *id) {
                    message.revoke(*at);
                }
            }
            ActorEvent::MessageReclassified { message: id, classification } => {
                if let Some(message) = kept.find(|message| message.id == *id) {
                    message.reclassify(classification);
                }
            }
            _ => {}
        }
    }

    /// Whom to ask to respond to the answer `messages` of `event` - a turn that finished, or a
    /// message said outside of any turn (issue 258) -, its sender having turns of its own if
    /// `sender_has_turns`, naming the last heard of them: the agents `ask_agents` decides on, and
    /// every user taking part they mention, whatever else is decided (issue 649) - beyond the
    /// bounds of a chain or a span too, where their requests count no hops, since a user's answer
    /// starts a chain anew.
    async fn ask(
        &self,
        event: &Envelope,
        context: &SecurityContext,
        messages: &[Message],
        sender_has_turns: bool,
    ) -> Routing {
        // What there is to answer of it: what is heard, by the rule every agent hears by (issue
        // 224), and says something - nothing, e.g. of a response of tool calls only, of a turn
        // cancelled before it said anything, or of a person's call alone (issue 587). Nobody is
        // asked to answer nothing.
        let answerable = |message: &&Message| message.is_heard() && message.says_something();
        let Some(last) = messages.iter().rev().find(answerable) else {
            return Routing::default();
        };
        let users = self.actors().mentioned_users(messages);
        let mut routing = self.ask_agents(event, context, messages, last, sender_has_turns).await;
        routing.ask.extend(users.into_iter().map(|user| (user, RequestReason::Mentioned)));
        routing.message = Some(last.id);
        routing
    }

    /// Which agents to ask to respond to the answer `messages` of `event`, whose last heard is
    /// `last`, its sender having turns of its own if `sender_has_turns`: those mentioned, if their
    /// mention replaces the policy, else whom the policy chooses - and, at the limit of a chain or
    /// when no agent is asked since the policy could not choose, the notice that none is, naming
    /// `last`.
    async fn ask_agents(
        &self,
        event: &Envelope,
        context: &SecurityContext,
        messages: &[Message],
        last: &Message,
        sender_has_turns: bool,
    ) -> Routing {
        let (mentioned, candidates, watchers) = {
            let actors = self.actors();
            (
                actors.mentioned_responders(messages, self.mentions_replace_policy),
                actors.actor_candidates(messages),
                actors.watcher_ids(),
            )
        };
        let conversation: Vec<Message> = self.heard().iter().chain(messages).cloned().collect();
        // Routed that deep, something goes on without end: no agent is asked,
        // whatever the chain between agents.
        if event.context.span_depth >= self.max_span_depth {
            warn!(span_depth = event.context.span_depth, "Asking no agent to respond: the event is as deep in its span as the moderator allows");
            return Routing::default();
        }

        // Beyond the limit of the chain no agent is asked, and the policy is not consulted either,
        // so a rotation is left as it is.
        let Some(agent_hops) = self.agent_hops(event, sender_has_turns) else {
            debug!(
                max_agent_hops = self.max_agent_hops,
                "Asking no agent to respond: the chain between agents has reached its limit"
            );
            return self.cut_off(event, last, mentioned.unwrap_or_default(), watchers);
        };

        // Mentioned agents respond instead of those the policy would choose -
        // none, if the message is addressed to people alone; the policy is
        // not consulted, so a rotation is left as it is.
        let (ask, reason) = match mentioned {
            Some(mentioned) => (mentioned, RequestReason::Mentioned),
            None => {
                let candidate_ids = candidates.iter().map(|candidate| candidate.id).collect();
                match self.policy.choose(event, context, &conversation, candidates).await {
                    Ok(chosen) => (chosen, RequestReason::Chosen),
                    Err(undecided) => {
                        return self.undecided(
                            &undecided,
                            last,
                            candidate_ids,
                            watchers,
                            agent_hops,
                        )
                    }
                }
            }
        };
        let ask = ask.into_iter().map(|id| (id, reason)).collect();
        Routing { ask, agent_hops, ..Routing::default() }
    }

    /// How many hops between those with turns whoever is asked to respond to `event` is from the
    /// start of its chain (`EventContext::agent_hops`, issue 45), its sender having turns of its
    /// own if `sender_has_turns`; `None` beyond `max_agent_hops`, where no agent is to be asked.
    /// What one without turns of its own - a user - sends starts a chain; whoever responds to one
    /// with turns is one hop further from it.
    fn agent_hops(&self, event: &Envelope, sender_has_turns: bool) -> Option<u32> {
        let agent_hops = if sender_has_turns { event.context.agent_hops + 1 } else { 0 };
        (agent_hops <= self.max_agent_hops).then_some(agent_hops)
    }

    /// Whom to ask to respond to a response, of which `last` is the last message heard, when the
    /// policy could not choose among `candidates` (issue 441): whom `on_undecided` says - if
    /// nobody, the `watchers` - those that take in the whole channel - are told so by a
    /// `ResponderUndecided`.
    fn undecided(
        &self,
        undecided: &Undecided,
        last: &Message,
        candidates: Vec<ActorId>,
        watchers: Vec<ActorId>,
        agent_hops: u32,
    ) -> Routing {
        warn!(candidates = candidates.len(), on_undecided = ?self.on_undecided, "The responder policy could not choose who responds: {undecided}");
        let ask: BTreeMap<_, _> = match self.on_undecided {
            OnUndecided::All => {
                candidates.into_iter().map(|id| (id, RequestReason::Undecided)).collect()
            }
            OnUndecided::None => BTreeMap::new(),
        };
        let notices = if ask.is_empty() {
            vec![(watchers, Notice::ResponderUndecided { message: last.id })]
        } else {
            Vec::new()
        };
        Routing { ask, agent_hops, notices, ..Routing::default() }
    }

    /// What tells whoever said `messages` - the answer of a turn, or a message of no turn - of
    /// whom a message heard of them mentions by name but who take no part in the thread (issue
    /// 602): the channel draws them in before it routes, so those it did not draw in
    /// (`ChannelLoop::draw_in`). One notice per message, to its sender alone.
    fn not_drawn_in(&self, event: &Envelope, messages: &[Message]) -> Vec<(Vec<ActorId>, Notice)> {
        let speaker = event.context.sender_id;
        let actors = self.actors();
        messages
            .iter()
            .filter(|message| message.is_heard())
            .filter_map(|message| {
                let outside = |id: &ActorId| *id != speaker && !actors.takes_part(*id);
                let mentioned: Vec<ActorId> =
                    message.mentions.iter().copied().filter(outside).collect();
                if mentioned.is_empty() {
                    return None;
                }
                Some((vec![speaker], Notice::NotDrawnIn { message: message.id, mentioned }))
            })
            .collect()
    }

    /// Tells that the response of `event`, of which `last` is the last message heard, made no agent
    /// respond, since its chain reached the limit (issue 200): a `ChainCutOff` to the `watchers` -
    /// those that take in the whole channel - and to the agents involved - its sender and the
    /// agents it mentioned, `not_asked`.
    fn cut_off(
        &self,
        event: &Envelope,
        last: &Message,
        not_asked: Vec<ActorId>,
        watchers: Vec<ActorId>,
    ) -> Routing {
        let notice = Notice::ChainCutOff {
            message: last.id,
            max_agent_hops: self.max_agent_hops,
            not_asked: not_asked.clone(),
        };
        let mut recipients = watchers;
        recipients.push(event.context.sender_id);
        recipients.extend(not_asked);
        Routing { notices: vec![(recipients, notice)], ..Routing::default() }
    }
}

#[async_trait]
impl Moderator for PolicyModerator {
    /// Every event goes where every channel delivers it; what is decided here is whom to ask to
    /// respond, and what to tell when a chain ends, nobody could be chosen, or someone mentioned
    /// was not drawn into the thread.
    async fn route(&self, admitted: &Admitted) -> Routing {
        let event = admitted.envelope();
        let context = admitted.context();
        let sender_has_turns = admitted.has_turns();
        match &event.event {
            // The end of a turn: whoever is to respond is asked (issue 258).
            ActorEvent::TurnFinished { messages, .. } => {
                let mut routing = self.ask(event, context, messages, sender_has_turns).await;
                routing.notices.extend(self.not_drawn_in(event, messages));
                self.hear(messages);
                routing
            }
            // A message said: one of no turn - a user's - is answered by
            // itself; one of a turn with the turn's end. The kind of its
            // sender does not matter.
            ActorEvent::CompleteMessageGenerated(message) if message.turn_id.is_none() => {
                let messages = slice::from_ref(message);
                let mut routing = self.ask(event, context, messages, sender_has_turns).await;
                routing.notices.extend(self.not_drawn_in(event, messages));
                self.hear(messages);
                routing
            }
            // A user or an agent nudges someone (issues 278, 649): they alone are asked to
            // respond, as if a message of the one nudging had mentioned them.
            ActorEvent::NudgeRequested { participant } => {
                self.asking(*participant, RequestReason::Nudged, event, sender_has_turns)
            }
            // Given something to read by a delegate (issue 557): the recipient alone is asked, as
            // for a nudge.
            ActorEvent::GivenToRead { recipient, message } => Routing {
                message: Some(message.id),
                ..self.asking(*recipient, RequestReason::Given, event, sender_has_turns)
            },
            // A change to what was said, in what the moderator keeps of
            // what was heard (issue 234).
            ActorEvent::MessageModified(_)
            | ActorEvent::MessageRevoked { .. }
            | ActorEvent::MessageReclassified { .. } => {
                self.apply_change(&event.event);
                Routing::default()
            }
            _ => Routing::default(),
        }
    }

    fn add_actor(&self, actor: Arc<dyn Actor>) {
        self.actors().add_actor(actor);
    }

    fn remove_actor(&self, actor: ActorId) {
        self.actors().remove_actor(actor);
    }
}

/// The actors of a channel, each asked what it is: whom a policy chooses from - those with turns
/// of their own -, who is mentioned and who is told a chain ended - those that take in the whole
/// channel. A plain map behind the moderator's one lock (issue 114).
#[derive(Debug, Default)]
struct ModeratorActors(HashMap<ActorId, Arc<dyn Actor>>);

impl ModeratorActors {
    fn new() -> Self {
        Self::default()
    }

    fn add_actor(&mut self, actor: Arc<dyn Actor>) {
        self.0.insert(actor.id(), actor);
    }

    fn remove_actor(&mut self, id: ActorId) {
        self.0.remove(&id);
    }

    /// Whether `participant`, of whatever kind, is in the channel.
    fn takes_part(&self, participant: ActorId) -> bool {
        self.0.contains_key(&participant)
    }

    /// Whether the actor of `id` has turns of its own (`Actor::turns`).
    fn has_turns(&self, id: ActorId) -> bool {
        self.0.get(&id).is_some_and(|actor| actor.turns().is_some())
    }

    /// Those a policy may choose from - with turns of their own -, as they are described to
    /// everyone in the channel (issue 403): awake, and not among the senders. Leaving the
    /// sleeping out matters beyond the policy: the channel wakes whomever the moderator asks to
    /// respond, so one asleep chosen here would be woken without being addressed (issue 45).
    fn actor_candidates(&self, messages: &[Message]) -> Vec<ActorDescription> {
        let sender_ids: HashSet<ActorId> = messages.iter().map(|m| m.sender_id).collect();
        let asleep = |actor: &Arc<dyn Actor>| {
            actor.turns().is_some_and(|turns| turns.state() == ActorState::Sleeping)
        };
        self.0
            .iter()
            .filter(|(_, actor)| actor.turns().is_some())
            .filter(|(id, actor)| !asleep(actor) && !sender_ids.contains(id))
            .map(|(_, actor)| actor.describe())
            .collect()
    }

    /// Whom `@`-mentions in those of `messages` that are heard (`Message::is_heard`) address
    /// (`Message::addressees`), but their senders: a mention nobody hears asks nobody, and one of
    /// a sender of the messages counts for nothing.
    fn addressed_by<'a>(messages: &'a [Message]) -> impl Iterator<Item = ActorId> + 'a {
        let sender_ids: HashSet<ActorId> = messages.iter().map(|m| m.sender_id).collect();
        messages
            .iter()
            .filter(|m| m.is_heard())
            .flat_map(|m| m.addressees.iter().copied())
            .filter(move |id| !sender_ids.contains(id))
    }

    /// Those with turns of their own addressed by `@`-mentions in those of `messages` that are
    /// heard (issue 29), if the messages are addressed by a mention that `replacing` says replaces
    /// the moderator's policy - of one with turns, or of any participant (issue 437) -, else
    /// `None`, in which case the moderator applies its policy. A mention overrides that policy:
    /// every one mentioned with turns is asked to respond, and no other agent - none at all for a
    /// message to people alone, whoever wrote it; the limit on hops between those with turns bounds
    /// the chain (issue 45). A mention of a sender of the messages counts for nothing. Those asleep
    /// are not filtered out here - the channel wakes whom the moderator asks to respond before it
    /// delivers anything of the decision.
    fn mentioned_responders(
        &self,
        messages: &[Message],
        replacing: MentionsReplacePolicy,
    ) -> Option<Vec<ActorId>> {
        let mut addressed = false;
        let mut responders: Vec<ActorId> = Vec::new();
        for id in Self::addressed_by(messages) {
            let has_turns = self.has_turns(id);
            addressed |=
                has_turns || (replacing == MentionsReplacePolicy::Anyone && self.takes_part(id));
            if has_turns && !responders.contains(&id) {
                responders.push(id);
            }
        }

        addressed.then_some(responders)
    }

    /// The users taking part whom `@`-mentions in those of `messages` that are heard address
    /// (issue 649), but their senders: asked to respond whatever the moderator's policy does. An
    /// approver, without turns and no user, is never asked.
    fn mentioned_users(&self, messages: &[Message]) -> Vec<ActorId> {
        let mut users: Vec<ActorId> = Vec::new();
        for id in Self::addressed_by(messages) {
            if matches!(id, ActorId::User(_)) && self.takes_part(id) && !users.contains(&id) {
                users.push(id);
            }
        }
        users
    }

    /// Those in the channel that take in the whole channel (`Actor::takes`): who follows it all
    /// and is told what the moderator could not decide.
    fn watcher_ids(&self) -> Vec<ActorId> {
        let watches = |actor: &Arc<dyn Actor>| actor.takes() == Takes::Channel;
        self.0.iter().filter(|(_, actor)| watches(actor)).map(|(id, _)| *id).collect()
    }
}

pub fn register(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register_async(
        ComponentKind::new(POLICY_MODERATOR_KIND)
            .params::<PolicyModeratorParams>()
            .provides::<dyn Moderator>()
            .needs::<dyn ResponderPolicy>(),
        |descriptor, context| async move {
            let PolicyModeratorParams {
                max_agent_hops,
                max_span_depth,
                mentions_replace_policy,
                on_undecided,
                context_messages,
            } = PolicyModeratorParams::read(&descriptor.params)?;
            // The channel's policy, or the default one.
            let policy = context.one::<dyn ResponderPolicy>().await?;
            let mut facets = ComponentFacets::empty();
            let moderator = PolicyModerator::new(policy, max_agent_hops, context_messages)
                .with_max_span_depth(max_span_depth)
                .with_mentions_replace_policy(mentions_replace_policy)
                .with_on_undecided(on_undecided);
            facets.insert::<dyn Moderator>(Arc::new(moderator));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::ChannelLoop;
    use crate::component::testing::builder_of;
    use crate::component::BuildContext;
    use crate::moderator::Moderator;
    use crate::moderator::{
        broadcast_policy, mentions_only_policy, random_policy, round_robin_policy,
        user_driven_policy,
    };
    use crate::testing::test_registry;
    use crate::testing::StandIn;
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::approval::ApproverId;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::history::Audience;
    use caelumora_domain::inquiry::testing::make_asked_approval;
    use caelumora_domain::inquiry::{Asked, Inquiry};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{MessageId, MessageRole};
    use caelumora_domain::session::SessionId;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::ToolCall;
    use caelumora_domain::turn::GivenUpReason;
    use caelumora_domain::user::UserId;
    use caelumora_domain::work::TurnId;
    use caelumora_security::SecurityContext;
    use chrono::Utc;
    use serde_json::Value;

    fn envelope(sender_id: ActorId, event: ActorEvent) -> Envelope {
        let context = EventContext::new(
            Default::default(),
            Default::default(),
            sender_id,
            "test".to_string(),
        );
        Envelope::new(context, event)
    }

    /// `event`, admitted in `context`, its sender having turns of its own if `has_turns`, as the
    /// channel hands it to its moderator.
    fn admitted(event: &Envelope, context: &SecurityContext, has_turns: bool) -> Admitted {
        Admitted::new(event.clone(), context.clone(), has_turns)
    }

    /// That the sender of what a test routes has turns of its own, as its actor tells the channel:
    /// the agents of these tests (`add_agents`).
    const HAS_TURNS: bool = true;
    /// That it has none: the users of these tests (`StandIn::watching`).
    const NO_TURNS: bool = false;

    /// Three agents, the middle one asleep, registered with `moderator`.
    fn add_agents(moderator: &dyn Moderator) -> Vec<ActorId> {
        let states = [ActorState::Idle, ActorState::Sleeping, ActorState::Idle];
        states
            .iter()
            .map(|state| {
                let id = ActorId::Agent(AgentId::new());
                moderator.add_actor(Arc::new(StandIn::new(id, "test", *state)));
                id
            })
            .collect()
    }

    /// Mentioning `mentions` by name.
    fn text_from(sender_id: ActorId, content: &str, mentions: Vec<ActorId>) -> Message {
        Message {
            sender_id,
            content: Some(content.to_string()),
            addressees: mentions.clone(),
            mentions,
            ..make_message(MessageId::new())
        }
    }

    /// The end of the answer `content` of `sender_id`, whom the moderator
    /// decides from whom to ask.
    fn message_from(sender_id: ActorId, content: &str, mentions: Vec<ActorId>) -> Envelope {
        envelope(
            sender_id,
            ActorEvent::TurnFinished {
                turn_id: TurnId::new(),
                messages: vec![text_from(sender_id, content, mentions)],
                deferred: false,
            },
        )
    }

    /// The message `content` of `sender_id` as it is said (issue 258).
    fn said_from(sender_id: ActorId, content: &str, mentions: Vec<ActorId>) -> Envelope {
        envelope(
            sender_id,
            ActorEvent::CompleteMessageGenerated(text_from(sender_id, content, mentions)),
        )
    }

    /// Whom a routing asks: each of `ids`, for `reason`.
    fn asked_for(
        reason: RequestReason,
        ids: impl IntoIterator<Item = ActorId>,
    ) -> BTreeMap<ActorId, RequestReason> {
        ids.into_iter().map(|id| (id, reason)).collect()
    }

    /// Whether `routing` delivers its event as every channel does, asks
    /// nobody and tells nothing of its own.
    fn as_every_channel(routing: &Routing) -> bool {
        routing.audience == Audience::Everybody
            && routing.ask.is_empty()
            && routing.notices.is_empty()
    }

    /// `policy` as a component.
    fn policy(policy: impl ResponderPolicy + 'static) -> ComponentImpl<dyn ResponderPolicy> {
        ComponentImpl {
            id: "responders".to_string(),
            fail_policy: Default::default(),
            facet: Arc::new(policy),
        }
    }

    /// What a policy was told once: the contents of the conversation and
    /// the candidates.
    type Told = (Vec<String>, Vec<ActorDescription>);

    /// A policy that asks nobody and records what it was told.
    #[derive(Debug, Clone, Default)]
    struct Recording(Arc<Mutex<Vec<Told>>>);

    #[async_trait]
    impl ResponderPolicy for Recording {
        async fn choose(
            &self,
            _event: &Envelope,
            _context: &SecurityContext,
            messages: &[Message],
            candidates: Vec<ActorDescription>,
        ) -> Result<Vec<ActorId>, Undecided> {
            let said = messages.iter().filter_map(|message| message.content.clone()).collect();
            self.0.lock().unwrap().push((said, candidates));
            Ok(Vec::new())
        }
    }

    impl Recording {
        /// What it was told last.
        fn last_told(&self) -> Told {
            self.0.lock().unwrap().last().cloned().expect("told something")
        }
    }

    /// Issue 403: a policy is told what was said, and the candidates as
    /// they are described to everyone in the channel - the agents awake
    /// that did not say it.
    #[tokio::test]
    async fn a_policy_is_told_what_was_said_and_who_the_candidates_are() {
        let recording = Recording::default();
        let moderator = PolicyModerator::new(
            policy(recording.clone()),
            DEFAULT_MAX_AGENT_HOPS,
            DEFAULT_CONTEXT_MESSAGES,
        );
        let agents = add_agents(&moderator);

        moderator
            .route(&admitted(
                &message_from(agents[0], "who knows?", vec![]),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await;

        let told = recording.0.lock().unwrap().clone();
        let [(said, candidates)] = told.as_slice() else { panic!("asked once: {told:?}") };
        assert_eq!(said, &["who knows?"], "nothing was said before");
        assert_eq!(
            candidates.iter().map(|candidate| candidate.id).collect::<Vec<_>>(),
            [agents[2]],
            "awake, and not who said it"
        );
        assert_eq!(candidates[0].name.as_str(), "test", "as it is described");
    }

    /// Issue 414: a policy is told the conversation - the last messages
    /// heard before, as they stand, and what it is to choose for: a message
    /// of a turn once the turn ended, nothing there is nothing to hear of,
    /// at most as many before as the moderator keeps.
    #[tokio::test]
    async fn a_policy_is_told_the_last_messages_heard_before_as_they_stand() {
        let recording = Recording::default();
        let moderator = PolicyModerator::new(policy(recording.clone()), DEFAULT_MAX_AGENT_HOPS, 3);
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());
        let said = |content: &str| {
            envelope(user, ActorEvent::CompleteMessageGenerated(text_from(user, content, vec![])))
        };

        moderator.route(&admitted(&said("one"), &SecurityContext::default(), NO_TURNS)).await;
        let in_turn =
            Message { turn_id: Some(TurnId::new()), ..text_from(agents[0], "two", vec![]) };
        moderator
            .route(&admitted(
                &envelope(agents[0], ActorEvent::CompleteMessageGenerated(in_turn.clone())),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await;
        moderator.route(&admitted(&said("three"), &SecurityContext::default(), NO_TURNS)).await;
        assert_eq!(recording.last_told().0, ["one", "three"], "the turn has not ended yet");

        let tool_calls_only = Message { content: None, ..text_from(agents[0], "", vec![]) };
        moderator
            .route(&admitted(
                &envelope(
                    agents[0],
                    ActorEvent::TurnFinished {
                        turn_id: TurnId::new(),
                        messages: vec![in_turn.clone(), tool_calls_only],
                        deferred: false,
                    },
                ),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await;
        assert_eq!(recording.last_told().0, ["one", "three", "two"], "what the turn said, last");

        moderator.route(&admitted(&said("four"), &SecurityContext::default(), NO_TURNS)).await;
        assert_eq!(
            recording.last_told().0,
            ["one", "three", "two", "four"],
            "the turn's once it ended"
        );

        let five = said("five");
        moderator.route(&admitted(&five, &SecurityContext::default(), NO_TURNS)).await;
        assert_eq!(
            recording.last_told().0,
            ["three", "two", "four", "five"],
            "at most three before, the oldest dropped"
        );

        let ActorEvent::CompleteMessageGenerated(five) = five.event else { unreachable!() };
        moderator
            .route(&admitted(
                &envelope(
                    user,
                    ActorEvent::MessageModified(Message {
                        content: Some("FIVE".to_string()),
                        ..five
                    }),
                ),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await;
        moderator
            .route(&admitted(
                &envelope(
                    agents[0],
                    ActorEvent::MessageRevoked { message: in_turn.id, at: Utc::now() },
                ),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await;
        moderator.route(&admitted(&said("six"), &SecurityContext::default(), NO_TURNS)).await;
        assert_eq!(
            recording.last_told().0,
            ["four", "FIVE", "six"],
            "modified, and the revoked one says nothing"
        );
    }

    /// The moderators that ask someone to respond to a user when nobody is
    /// mentioned.
    fn answering_moderators() -> Vec<PolicyModerator> {
        vec![
            PolicyModerator::new(
                policy(broadcast_policy::BroadcastPolicy),
                DEFAULT_MAX_AGENT_HOPS,
                DEFAULT_CONTEXT_MESSAGES,
            ),
            PolicyModerator::new(
                policy(random_policy::RandomPolicy::new()),
                DEFAULT_MAX_AGENT_HOPS,
                DEFAULT_CONTEXT_MESSAGES,
            ),
            PolicyModerator::new(
                policy(round_robin_policy::RoundRobinPolicy::default()),
                DEFAULT_MAX_AGENT_HOPS,
                DEFAULT_CONTEXT_MESSAGES,
            ),
            PolicyModerator::new(
                policy(user_driven_policy::UserDrivenPolicy),
                DEFAULT_MAX_AGENT_HOPS,
                DEFAULT_CONTEXT_MESSAGES,
            ),
        ]
    }

    fn moderators() -> Vec<PolicyModerator> {
        let mut all = answering_moderators();
        all.push(PolicyModerator::new(
            policy(mentions_only_policy::MentionsOnlyPolicy),
            DEFAULT_MAX_AGENT_HOPS,
            DEFAULT_CONTEXT_MESSAGES,
        ));
        all
    }

    /// The moderator built from the channel components `config`, as a
    /// channel builds it (issue 174).
    async fn built(config: &[(&str, &str)]) -> Arc<dyn Moderator> {
        use caelumora_api::component::Services;
        use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
        let builder = builder_of(test_registry());
        let context = BuildContext::new(SecurityContext::default(), Services::empty());
        let config = ComponentConfig {
            component_nodes: config
                .iter()
                .map(|(id, kind)| ComponentDescriptor::new(id, kind))
                .collect(),
        };
        let container =
            builder.build(&config, ChannelLoop::COMPONENT_FACETS, &context).await.unwrap();
        container.one::<dyn Moderator>().await.unwrap().facet
    }

    #[tokio::test]
    async fn the_policy_moderator_asks_the_policy_of_its_channel_or_the_default() {
        let user = ActorId::User(UserId::new());

        let broadcast = built(&[("responders", broadcast_policy::BROADCAST_POLICY_KIND)]).await;
        let agents = add_agents(broadcast.as_ref());
        let asked = broadcast
            .route(&admitted(
                &message_from(user, "hello", Vec::new()),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await
            .ask;
        assert_eq!(
            asked,
            asked_for(RequestReason::Chosen, [agents[0], agents[2]]),
            "every awake agent"
        );

        let default = built(&[]).await;
        let agents = add_agents(default.as_ref());
        let first = default
            .route(&admitted(
                &message_from(user, "one", Vec::new()),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await
            .ask;
        let second = default
            .route(&admitted(
                &message_from(user, "two", Vec::new()),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await
            .ask;
        assert_eq!(first.len(), 1, "one agent at a time");
        assert_ne!(first, second, "round robin by default");
        assert!(
            !first.contains_key(&agents[1]) && !second.contains_key(&agents[1]),
            "not the sleeping one"
        );
    }

    #[tokio::test]
    async fn every_moderator_asks_exactly_the_mentioned_agents_to_respond() {
        for moderator in moderators() {
            let agents = add_agents(&moderator);
            let user = ActorId::User(UserId::new());
            let event = message_from(user, "@b and @c, please", vec![agents[1], agents[2]]);

            let routing =
                moderator.route(&admitted(&event, &SecurityContext::default(), NO_TURNS)).await;

            assert_eq!(
                routing.ask,
                asked_for(RequestReason::Mentioned, [agents[1], agents[2]]),
                "{:?} must ask the mentioned agents, the sleeping one included, as mentioned",
                moderator
            );
            assert!(
                routing.audience == Audience::Everybody,
                "{:?} must deliver the end of the turn as every channel does",
                moderator
            );
            let said = moderator
                .route(&admitted(
                    &said_from(user, "@b and @c, please", vec![agents[1], agents[2]]),
                    &SecurityContext::default(),
                    NO_TURNS,
                ))
                .await;
            assert!(
                said.audience == Audience::Everybody,
                "{:?} must deliver the message as every channel does",
                moderator
            );
        }
    }

    #[tokio::test]
    async fn mentions_of_non_agents_fall_back_to_the_moderator_policy() {
        for moderator in answering_moderators() {
            let agents = add_agents(&moderator);
            let user = ActorId::User(UserId::new());
            let other_user = ActorId::User(UserId::new());
            let event = message_from(user, "@other", vec![other_user]);

            let routing =
                moderator.route(&admitted(&event, &SecurityContext::default(), NO_TURNS)).await;

            assert!(!routing.ask.is_empty(), "{:?} must apply its own policy", moderator);
            assert!(
                !routing.ask.contains_key(&agents[1]),
                "{:?} must not ask the sleeping agent without a mention",
                moderator
            );
            assert!(
                routing.ask.values().all(|reason| *reason == RequestReason::Chosen),
                "{:?} must say its policy chose them",
                moderator
            );
        }
    }

    /// Issues 437, 649: a message to a person is addressed to them - it asks them, and no agent
    /// the policy would choose -, unless only a mention of an agent replaces the policy, where it
    /// asks them beside whom the policy chooses; mentioned beside them, an agent is asked too. A
    /// mention of the message's own sender counts for nothing, and one of an approver, without
    /// turns and no user, asks nobody.
    #[tokio::test]
    async fn a_message_to_a_person_asks_them_and_no_agent_unless_only_agents_replace_the_policy() {
        for moderator in answering_moderators() {
            let agents = add_agents(&moderator);
            let (user, other) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
            let approver = ActorId::Approver(ApproverId::new());
            for id in [user, other, approver] {
                moderator.add_actor(Arc::new(StandIn::watching(id, "test")));
            }

            let to_her = moderator
                .route(&admitted(
                    &message_from(user, "@other, look", vec![other]),
                    &SecurityContext::default(),
                    NO_TURNS,
                ))
                .await;
            assert_eq!(
                to_her.ask,
                asked_for(RequestReason::Mentioned, [other]),
                "{:?} must ask the person, and no agent, for a message to her",
                moderator
            );
            let to_both = moderator
                .route(&admitted(
                    &message_from(user, "@other and @c, look", vec![other, agents[2]]),
                    &SecurityContext::default(),
                    NO_TURNS,
                ))
                .await;
            assert_eq!(
                to_both.ask,
                asked_for(RequestReason::Mentioned, [other, agents[2]]),
                "{:?} must ask her and the agent mentioned beside her",
                moderator
            );
            let to_himself = moderator
                .route(&admitted(
                    &message_from(user, "@user, note to self", vec![user]),
                    &SecurityContext::default(),
                    NO_TURNS,
                ))
                .await;
            assert!(
                !to_himself.ask.is_empty() && !to_himself.ask.contains_key(&user),
                "{:?} must apply its policy to a mention of the sender alone, and not ask him",
                moderator
            );
            let to_approver = moderator
                .route(&admitted(
                    &message_from(user, "@approver, look", vec![approver]),
                    &SecurityContext::default(),
                    NO_TURNS,
                ))
                .await;
            assert!(to_approver.ask.is_empty(), "{:?} must ask no approver", moderator);
        }
        for moderator in answering_moderators() {
            let moderator = moderator.with_mentions_replace_policy(MentionsReplacePolicy::Agents);
            let agents = add_agents(&moderator);
            let (user, other) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
            moderator.add_actor(Arc::new(StandIn::watching(other, "test")));

            let to_her = moderator
                .route(&admitted(
                    &message_from(user, "@other, look", vec![other]),
                    &SecurityContext::default(),
                    NO_TURNS,
                ))
                .await;
            let (mentioned, chosen): (BTreeMap<_, _>, BTreeMap<_, _>) =
                to_her.ask.into_iter().partition(|(id, _)| *id == other);
            assert_eq!(
                mentioned,
                asked_for(RequestReason::Mentioned, [other]),
                "{:?} must ask her as mentioned",
                moderator
            );
            assert!(
                !chosen.is_empty()
                    && !chosen.contains_key(&agents[1])
                    && chosen.values().all(|reason| *reason == RequestReason::Chosen),
                "{:?} must apply its policy beside, with only agents replacing it",
                moderator
            );
        }
    }

    /// Issue 587: a person's call alone - a command they ran - says nothing to anyone, and asks
    /// nobody, though it is delivered as every message is; what they say asks as before.
    #[tokio::test]
    async fn a_person_s_call_alone_asks_nobody() {
        for moderator in answering_moderators() {
            add_agents(&moderator);
            let user = ActorId::User(UserId::new());
            let call = ToolCall { id: Some("c1".to_string()), ..make_tool_call("run_command") };
            let made = Message {
                content: None,
                tool_calls: vec![call],
                ..text_from(user, "", Vec::new())
            };
            let routing = moderator
                .route(&admitted(
                    &envelope(user, ActorEvent::CompleteMessageGenerated(made)),
                    &SecurityContext::default(),
                    NO_TURNS,
                ))
                .await;
            assert!(as_every_channel(&routing), "{moderator:?} must ask nobody for a call alone");
            let said = moderator
                .route(&admitted(
                    &said_from(user, "and now?", Vec::new()),
                    &SecurityContext::default(),
                    NO_TURNS,
                ))
                .await;
            assert!(!said.ask.is_empty(), "{moderator:?} must answer what is said");
        }
    }

    #[test]
    fn whose_mentions_replace_the_policy_is_configured() {
        let of = |params| PolicyModeratorParams::read(&params).map(|c| c.mentions_replace_policy);
        assert_eq!(
            of(serde_json::json!({})).unwrap(),
            MentionsReplacePolicy::Anyone,
            "anyone's by default"
        );
        assert_eq!(
            of(serde_json::json!({ "mentions_replace_policy": "agents" })).unwrap(),
            MentionsReplacePolicy::Agents
        );
        assert!(of(serde_json::json!({ "mentions_replace_policy": "people" })).is_err());
    }

    #[tokio::test]
    async fn every_moderator_asks_the_agents_an_agent_mentions_one_hop_further() {
        for moderator in moderators() {
            let agents = add_agents(&moderator);
            let event = message_from(agents[0], "@b, your turn", vec![agents[1]]);

            let routing =
                moderator.route(&admitted(&event, &SecurityContext::default(), HAS_TURNS)).await;

            assert_eq!(
                routing.ask,
                asked_for(RequestReason::Mentioned, [agents[1]]),
                "{:?} must ask the agent an agent mentioned",
                moderator
            );
            assert_eq!(routing.agent_hops, 1, "{:?} must count the hop", moderator);
        }
    }

    /// Issues 401, 649: `@all` asks everyone taking part but the sender, the users as the agents.
    #[tokio::test]
    async fn every_moderator_asks_everyone_but_the_sender_when_everyone_is_mentioned() {
        for moderator in moderators() {
            let agents = add_agents(&moderator);
            let user = ActorId::User(UserId::new());
            moderator.add_actor(Arc::new(StandIn::watching(user, "test")));
            // `@all`, as the channel resolves it (issues 401, 594): every participant taking part
            // in the thread but the sender.
            let event = message_from(
                agents[0],
                "@all, what do you think?",
                vec![user, agents[1], agents[2]],
            );

            let routing =
                moderator.route(&admitted(&event, &SecurityContext::default(), HAS_TURNS)).await;

            assert_eq!(
                routing.ask,
                asked_for(RequestReason::Mentioned, [user, agents[1], agents[2]]),
                "{:?} must ask the user and every other agent, the sleeping one included, as \
                 mentioned",
                moderator
            );
        }
    }

    /// A message of `sender` in a chain `agent_hops` hops from the last
    /// user's message.
    fn hops_from(sender_id: ActorId, agent_hops: u32, mentions: Vec<ActorId>) -> Envelope {
        let mut event = message_from(sender_id, "and you?", mentions);
        event.context.agent_hops = agent_hops;
        event
    }

    #[tokio::test]
    async fn a_chain_between_agents_ends_at_the_limit_and_a_user_starts_a_new_one() {
        let moderator = PolicyModerator::new(
            policy(broadcast_policy::BroadcastPolicy),
            2,
            DEFAULT_CONTEXT_MESSAGES,
        );
        let agents = add_agents(&moderator);
        let asked = |routing: &Routing| (routing.ask.len(), routing.agent_hops);

        let routing = moderator
            .route(&admitted(
                &hops_from(agents[0], 1, Vec::new()),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await;
        assert_eq!(asked(&routing), (1, 2), "the policy's choice is a hop, too");

        let routing = moderator
            .route(&admitted(
                &hops_from(agents[0], 2, vec![agents[2]]),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await;
        assert!(routing.ask.is_empty(), "beyond the limit no agent is asked, mentioned or not");
        assert!(
            routing.audience == Audience::Everybody,
            "but the end of the turn is delivered as ever"
        );
        let said = moderator
            .route(&admitted(
                &said_from(agents[0], "and you?", vec![agents[2]]),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await;
        assert!(said.audience == Audience::Everybody, "and so is the message");

        let user = ActorId::User(UserId::new());
        let routing = moderator
            .route(&admitted(
                &hops_from(user, 2, Vec::new()),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await;
        assert_eq!(asked(&routing), (2, 0), "a user's message starts a new chain");
    }

    /// Issue 649: an agent nudges as a user does, and its nudge is a hop of its chain - agents
    /// nudging each other end at the limit, where no agent is asked and nobody told, since there is
    /// no message to tell of, while a user nudged is asked still, counting no hop, as a user
    /// mentioned is; a user's nudge starts a new chain, as their message does.
    #[tokio::test]
    async fn an_agents_nudge_is_a_hop_and_ends_at_the_limit_unannounced() {
        let moderator = PolicyModerator::new(
            policy(broadcast_policy::BroadcastPolicy),
            2,
            DEFAULT_CONTEXT_MESSAGES,
        );
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());
        moderator.add_actor(Arc::new(StandIn::watching(user, "test")));
        let nudging = |sender: ActorId, participant: ActorId, agent_hops: u32| {
            let mut event = envelope(sender, ActorEvent::NudgeRequested { participant });
            event.context.agent_hops = agent_hops;
            event
        };
        let nudge = |sender: ActorId, agent_hops: u32| nudging(sender, agents[1], agent_hops);

        let routing = moderator
            .route(&admitted(&nudge(agents[0], 1), &SecurityContext::default(), HAS_TURNS))
            .await;
        assert_eq!(
            routing.ask,
            asked_for(RequestReason::Nudged, [agents[1]]),
            "an agent's nudge asks whom it names"
        );
        assert_eq!(routing.agent_hops, 2, "one hop further");

        let routing = moderator
            .route(&admitted(&nudge(agents[0], 2), &SecurityContext::default(), HAS_TURNS))
            .await;
        assert!(routing.ask.is_empty(), "beyond the limit no agent is asked");
        assert!(routing.notices.is_empty(), "and nobody told");
        assert!(routing.audience == Audience::Everybody, "delivered as every channel does");
        let routing = moderator
            .route(&admitted(&nudging(agents[0], user, 2), &SecurityContext::default(), HAS_TURNS))
            .await;
        assert_eq!(
            (routing.ask, routing.agent_hops, routing.notices.is_empty()),
            (asked_for(RequestReason::Nudged, [user]), 0, true),
            "but a user is, counting no hop, and nobody told"
        );

        let routing = moderator
            .route(&admitted(&nudge(user, 2), &SecurityContext::default(), NO_TURNS))
            .await;
        assert_eq!(
            (routing.ask, routing.agent_hops),
            (asked_for(RequestReason::Nudged, [agents[1]]), 0),
            "a user's nudge starts a new chain"
        );
    }

    /// Issue 602: whom a message heard mentions by name but who takes no part in the thread - the
    /// channel could not draw them in - is told to whoever said it alone: after a user's message,
    /// and after the turn of an agent; not whoever said it, nor who takes part, nor of a message
    /// not heard.
    #[tokio::test]
    async fn whom_a_thread_did_not_draw_in_is_told_to_whoever_mentioned_them() {
        let moderator = PolicyModerator::new(
            policy(broadcast_policy::BroadcastPolicy),
            5,
            DEFAULT_CONTEXT_MESSAGES,
        );
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());
        moderator.add_actor(Arc::new(StandIn::watching(user, "test")));
        let outside = ActorId::Agent(AgentId::new());
        let not_drawn_in = |routing: &Routing| -> Vec<(Vec<ActorId>, Notice)> {
            let notices = routing.notices.iter().cloned();
            notices.filter(|(_, notice)| matches!(notice, Notice::NotDrawnIn { .. })).collect()
        };
        let context = SecurityContext::default();

        let event = said_from(user, "look", vec![outside, user, agents[0]]);
        let ActorEvent::CompleteMessageGenerated(message) = &event.event else { unreachable!() };
        let told = Notice::NotDrawnIn { message: message.id, mentioned: vec![outside] };
        let routing = moderator.route(&admitted(&event, &context, NO_TURNS)).await;
        assert_eq!(not_drawn_in(&routing), [(vec![user], told)], "of whom alone, to her alone");

        let event = message_from(agents[0], "look", vec![outside]);
        let ActorEvent::TurnFinished { messages, .. } = &event.event else { unreachable!() };
        let told = Notice::NotDrawnIn { message: messages[0].id, mentioned: vec![outside] };
        let routing = moderator.route(&admitted(&event, &context, HAS_TURNS)).await;
        assert_eq!(not_drawn_in(&routing), [(vec![agents[0]], told)], "an agent's turn alike");

        let unheard = Message { internal: true, ..text_from(user, "step", vec![outside]) };
        let event = envelope(user, ActorEvent::CompleteMessageGenerated(unheard));
        let routing = moderator.route(&admitted(&event, &context, NO_TURNS)).await;
        assert!(not_drawn_in(&routing).is_empty(), "nothing of a message not heard");
    }

    #[tokio::test]
    async fn a_chain_cut_off_is_told_to_the_users_and_the_agents_involved() {
        let moderator = PolicyModerator::new(
            policy(broadcast_policy::BroadcastPolicy),
            2,
            DEFAULT_CONTEXT_MESSAGES,
        );
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());
        moderator.add_actor(Arc::new(StandIn::watching(user, "test")));
        let told = |routing: &Routing| {
            routing
                .notices
                .iter()
                .map(|(recipients, notice)| {
                    (recipients.iter().copied().collect::<HashSet<_>>(), notice.clone())
                })
                .collect::<Vec<_>>()
        };

        let routing = moderator
            .route(&admitted(
                &hops_from(agents[0], 1, vec![agents[2]]),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await;
        assert!(routing.notices.is_empty(), "below the limit, nothing is cut off");

        let event = hops_from(agents[0], 2, vec![agents[2]]);
        let ActorEvent::TurnFinished { messages, .. } = &event.event else { unreachable!() };
        let cut_off = Notice::ChainCutOff {
            message: messages[0].id,
            max_agent_hops: 2,
            not_asked: vec![agents[2]],
        };
        assert_eq!(
            told(&moderator.route(&admitted(&event, &SecurityContext::default(), HAS_TURNS)).await),
            [(HashSet::from([user, agents[0], agents[2]]), cut_off)],
            "the users, the sender and whom it mentioned - not agents[1] -, naming the message cut off"
        );

        let event = hops_from(agents[0], 2, Vec::new());
        let ActorEvent::TurnFinished { messages, .. } = &event.event else { unreachable!() };
        let cut_off = Notice::ChainCutOff {
            message: messages[0].id,
            max_agent_hops: 2,
            not_asked: Vec::new(),
        };
        assert_eq!(
            told(&moderator.route(&admitted(&event, &SecurityContext::default(), HAS_TURNS)).await),
            [(HashSet::from([user, agents[0]]), cut_off)],
            "told even when nobody was mentioned"
        );
    }

    /// Whether a message is a hop of a chain is whether its sender has turns of its own, as the
    /// channel tells, not as its id says.
    #[tokio::test]
    async fn a_hop_is_counted_by_whether_the_sender_has_turns_not_by_its_id() {
        let moderator = PolicyModerator::new(
            policy(broadcast_policy::BroadcastPolicy),
            2,
            DEFAULT_CONTEXT_MESSAGES,
        );
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());
        let context = SecurityContext::default();

        let of_no_turns = hops_from(agents[0], 2, vec![agents[2]]);
        let routing = moderator.route(&admitted(&of_no_turns, &context, NO_TURNS)).await;
        assert!(routing.notices.is_empty(), "an agent's id without turns starts a chain anew");
        assert_eq!(
            routing.ask,
            asked_for(RequestReason::Mentioned, [agents[2]]),
            "and whom it mentions is asked"
        );

        let of_turns = hops_from(user, 2, vec![agents[2]]);
        let routing = moderator.route(&admitted(&of_turns, &context, HAS_TURNS)).await;
        assert!(routing.ask.is_empty(), "one hop further, past the limit: no agent is asked");
        assert!(
            matches!(&routing.notices[..], [(_, Notice::ChainCutOff { .. })]),
            "a user's id with turns counts a hop, and the chain is cut off: {:?}",
            routing.notices
        );
    }

    /// A policy that cannot choose.
    #[derive(Debug)]
    struct Failing;

    #[async_trait]
    impl ResponderPolicy for Failing {
        async fn choose(
            &self,
            _event: &Envelope,
            _context: &SecurityContext,
            _messages: &[Message],
            _candidates: Vec<ActorDescription>,
        ) -> Result<Vec<ActorId>, Undecided> {
            Err(Undecided("no answer".to_string()))
        }
    }

    /// Issue 643: whom the moderator tells that its policy could not choose is who takes in the
    /// whole channel, as its actor tells, not who has a user's id: an agent's id that watches is
    /// told, a user's that takes in its threads is not.
    #[tokio::test]
    async fn the_undecided_is_told_to_who_takes_in_the_whole_channel_not_by_kind() {
        let moderator =
            PolicyModerator::new(policy(Failing), DEFAULT_MAX_AGENT_HOPS, DEFAULT_CONTEXT_MESSAGES);
        add_agents(&moderator);
        let watching = ActorId::Agent(AgentId::new());
        moderator.add_actor(Arc::new(StandIn::watching(watching, "test")));
        let hearing = ActorId::User(UserId::new());
        moderator.add_actor(Arc::new(StandIn::without_turns(hearing, "test")));

        let event = message_from(hearing, "who knows?", Vec::new());
        let ActorEvent::TurnFinished { messages, .. } = &event.event else { unreachable!() };
        let routing =
            moderator.route(&admitted(&event, &SecurityContext::default(), NO_TURNS)).await;
        assert_eq!(
            routing.notices,
            [(vec![watching], Notice::ResponderUndecided { message: messages[0].id })],
            "the one watching, not the one hearing its threads"
        );
    }

    /// Issue 441: when its policy could not choose, the moderator asks nobody and tells the users
    /// so - after a user's message and after an agent's alike -, or asks every candidate, for being
    /// undecided, and tells nothing.
    #[tokio::test]
    async fn a_policy_that_could_not_choose_asks_nobody_and_the_users_are_told() {
        let moderator =
            PolicyModerator::new(policy(Failing), DEFAULT_MAX_AGENT_HOPS, DEFAULT_CONTEXT_MESSAGES);
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());
        moderator.add_actor(Arc::new(StandIn::watching(user, "test")));

        for sender in [user, agents[0]] {
            let event = message_from(sender, "who knows?", Vec::new());
            let ActorEvent::TurnFinished { messages, .. } = &event.event else { unreachable!() };
            let routing = moderator
                .route(&admitted(&event, &SecurityContext::default(), sender == agents[0]))
                .await;
            assert!(routing.ask.is_empty(), "nobody by default");
            assert_eq!(
                routing.notices,
                [(vec![user], Notice::ResponderUndecided { message: messages[0].id })],
                "the users, naming the message"
            );
        }

        let moderator =
            PolicyModerator::new(policy(Failing), DEFAULT_MAX_AGENT_HOPS, DEFAULT_CONTEXT_MESSAGES)
                .with_on_undecided(OnUndecided::All);
        let agents = add_agents(&moderator);
        moderator.add_actor(Arc::new(StandIn::watching(user, "test")));
        let routing = moderator
            .route(&admitted(
                &message_from(user, "who knows?", Vec::new()),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await;
        assert_eq!(
            routing.ask,
            asked_for(RequestReason::Undecided, [agents[0], agents[2]]),
            "every candidate, as configured, not chosen: none of them may stay silent"
        );
        assert!(routing.notices.is_empty(), "somebody is asked: nothing to tell");
    }

    #[test]
    fn whom_to_ask_when_the_policy_could_not_choose_is_configured() {
        let of = |params| PolicyModeratorParams::read(&params).map(|c| c.on_undecided);
        assert_eq!(of(serde_json::json!({})).unwrap(), OnUndecided::None, "nobody by default");
        assert_eq!(of(serde_json::json!({ "on_undecided": "all" })).unwrap(), OnUndecided::All);
        assert!(of(serde_json::json!({ "on_undecided": "some" })).is_err());
    }

    #[tokio::test]
    async fn the_limit_of_hops_is_a_parameter_of_the_moderator() {
        use caelumora_api::component::Services;
        use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
        let builder = builder_of(test_registry());
        let context = BuildContext::new(SecurityContext::default(), Services::empty());
        let configured = |max_agent_hops: Value| ComponentConfig {
            component_nodes: vec![ComponentDescriptor {
                params: serde_json::json!({ "max_agent_hops": max_agent_hops }),
                ..ComponentDescriptor::new("moderator", POLICY_MODERATOR_KIND)
            }],
        };

        let container = builder
            .build(&configured(serde_json::json!(0)), ChannelLoop::COMPONENT_FACETS, &context)
            .await
            .unwrap();
        let moderator = container.one::<dyn Moderator>().await.unwrap().facet;
        let agents = add_agents(moderator.as_ref());
        let asked = moderator
            .route(&admitted(
                &message_from(agents[0], "@c", vec![agents[2]]),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await
            .ask;
        assert!(asked.is_empty(), "with no hops allowed, agents answer only users");

        let invalid = builder
            .build(&configured(serde_json::json!(-1)), ChannelLoop::COMPONENT_FACETS, &context)
            .await;
        assert!(invalid.is_err(), "a negative limit is refused");

        let misspelt = builder
            .build(
                &ComponentConfig {
                    component_nodes: vec![ComponentDescriptor {
                        params: serde_json::json!({ "max_agent_hop": 0 }),
                        ..ComponentDescriptor::new("moderator", POLICY_MODERATOR_KIND)
                    }],
                },
                ChannelLoop::COMPONENT_FACETS,
                &context,
            )
            .await
            .expect_err("not ignored (issue 515)");
        assert!(misspelt.to_string().contains("invalid parameter 'max_agent_hop'"), "{misspelt}");
    }

    /// Issue 649: a user a message mentions is asked whatever else the moderator decides - beyond
    /// the limit of a chain, where the chain's cut-off names the agents alone as not asked, and
    /// beyond the bound of a span, their requests counting no hops; beside the candidates of an
    /// undecided policy, and where nobody else is asked, whom the users are told of.
    #[tokio::test]
    async fn a_mentioned_user_is_asked_whatever_else_the_moderator_decides() {
        let moderator = PolicyModerator::new(
            policy(broadcast_policy::BroadcastPolicy),
            2,
            DEFAULT_CONTEXT_MESSAGES,
        )
        .with_max_span_depth(5);
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());
        moderator.add_actor(Arc::new(StandIn::watching(user, "test")));

        let event = hops_from(agents[0], 2, vec![agents[2], user]);
        let ActorEvent::TurnFinished { messages, .. } = &event.event else { unreachable!() };
        let routing =
            moderator.route(&admitted(&event, &SecurityContext::default(), HAS_TURNS)).await;
        assert_eq!(
            (routing.ask, routing.agent_hops),
            (asked_for(RequestReason::Mentioned, [user]), 0),
            "beyond the limit of the chain, the user alone, counting no hop"
        );
        let not_asked = routing.notices.iter().find_map(|(_, notice)| match notice {
            Notice::ChainCutOff { not_asked, .. } => Some(not_asked.clone()),
            _ => None,
        });
        assert_eq!(not_asked, Some(vec![agents[2]]), "the cut-off names the agent alone");
        assert_eq!(routing.message, Some(messages[0].id), "naming the message");

        let mut deep = message_from(agents[0], "@b and @user", vec![agents[1], user]);
        deep.context.span_depth = 5;
        let routing =
            moderator.route(&admitted(&deep, &SecurityContext::default(), HAS_TURNS)).await;
        assert_eq!(
            (routing.ask, routing.agent_hops),
            (asked_for(RequestReason::Mentioned, [user]), 0),
            "beyond the bound of the span, the user alone, counting no hop"
        );

        for on_undecided in [OnUndecided::None, OnUndecided::All] {
            let moderator = PolicyModerator::new(
                policy(Failing),
                DEFAULT_MAX_AGENT_HOPS,
                DEFAULT_CONTEXT_MESSAGES,
            )
            .with_mentions_replace_policy(MentionsReplacePolicy::Agents)
            .with_on_undecided(on_undecided);
            let agents = add_agents(&moderator);
            let other = ActorId::User(UserId::new());
            moderator.add_actor(Arc::new(StandIn::watching(other, "test")));
            let event = message_from(user, "@other?", vec![other]);
            let ActorEvent::TurnFinished { messages, .. } = &event.event else { unreachable!() };
            let routing =
                moderator.route(&admitted(&event, &SecurityContext::default(), NO_TURNS)).await;
            let mut asked = asked_for(RequestReason::Mentioned, [other]);
            let told = match on_undecided {
                OnUndecided::None => {
                    vec![(vec![other], Notice::ResponderUndecided { message: messages[0].id })]
                }
                OnUndecided::All => {
                    asked.extend(asked_for(RequestReason::Undecided, [agents[0], agents[2]]));
                    Vec::new()
                }
            };
            assert_eq!(
                (routing.ask, routing.notices),
                (asked, told),
                "{on_undecided:?}: she is asked beside whom it says, the users told of no agent"
            );
        }
    }

    /// Issue 649: what a request asks a response to is the last message heard of a turn -
    /// whichever of them mentioned whom it asks -, and what was given to read.
    #[tokio::test]
    async fn the_request_names_the_last_message_heard_and_what_was_given_to_read() {
        let moderator = PolicyModerator::new(
            policy(broadcast_policy::BroadcastPolicy),
            DEFAULT_MAX_AGENT_HOPS,
            DEFAULT_CONTEXT_MESSAGES,
        );
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());
        moderator.add_actor(Arc::new(StandIn::watching(user, "test")));
        let first = text_from(agents[0], "@user, look", vec![user]);
        let last = text_from(agents[0], "here", vec![]);
        let unheard = Message { internal: true, ..text_from(agents[0], "noted", vec![]) };
        let turn = envelope(
            agents[0],
            ActorEvent::TurnFinished {
                turn_id: TurnId::new(),
                messages: vec![first, last.clone(), unheard],
                deferred: false,
            },
        );
        let routing =
            moderator.route(&admitted(&turn, &SecurityContext::default(), HAS_TURNS)).await;
        assert_eq!(routing.ask.get(&user), Some(&RequestReason::Mentioned), "asked, as mentioned");
        assert_eq!(routing.message, Some(last.id), "about the last message heard of the turn");

        let given = text_from(agents[0], "the brief", vec![]);
        let giving = envelope(
            ActorId::System,
            ActorEvent::GivenToRead { recipient: agents[2], message: given.clone() },
        );
        let routing =
            moderator.route(&admitted(&giving, &SecurityContext::default(), NO_TURNS)).await;
        assert_eq!(
            (routing.ask, routing.message),
            (asked_for(RequestReason::Given, [agents[2]]), Some(given.id)),
            "whom it is given, about what"
        );
    }

    /// Issue 649: a mention in a message nobody hears asks nobody, an agent or a user, by the rule
    /// every agent hears by. No sender built in ends a turn with such a mention - a turn's end
    /// carries no internal message, and what it carries unheard says nothing -, so this holds the
    /// moderator to the rule against one that breaks that contract.
    #[tokio::test]
    async fn a_mention_nobody_hears_asks_nobody() {
        let moderator = PolicyModerator::new(
            policy(broadcast_policy::BroadcastPolicy),
            DEFAULT_MAX_AGENT_HOPS,
            DEFAULT_CONTEXT_MESSAGES,
        );
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());
        moderator.add_actor(Arc::new(StandIn::watching(user, "test")));
        let heard = text_from(agents[0], "here", vec![]);
        let mentioning = text_from(agents[0], "@all, noted", vec![agents[2], user]);
        let unheard = Message { internal: true, ..mentioning };
        let messages = vec![heard, unheard];
        let finished =
            ActorEvent::TurnFinished { turn_id: TurnId::new(), messages, deferred: false };
        let routing = moderator
            .route(&admitted(
                &envelope(agents[0], finished),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await;
        assert_eq!(
            routing.ask,
            asked_for(RequestReason::Chosen, [agents[2]]),
            "the policy's choice, as if nobody was mentioned"
        );
    }

    /// Issue 649: what the moderator tells of a turn - its chain cut off, its policy undecided -
    /// names the last message heard of it, as its request does, also of a turn that ends in what
    /// nobody hears: the results of its tools.
    #[tokio::test]
    async fn what_is_told_of_a_turn_names_its_last_message_heard() {
        let ending_in_a_tool = |sender: ActorId| {
            let heard = text_from(sender, "here", vec![]);
            let tool =
                Message { role: MessageRole::Tool, content: None, ..text_from(sender, "", vec![]) };
            let messages = vec![heard.clone(), tool];
            let finished =
                ActorEvent::TurnFinished { turn_id: TurnId::new(), messages, deferred: false };
            (envelope(sender, finished), heard.id)
        };

        let moderator = PolicyModerator::new(
            policy(broadcast_policy::BroadcastPolicy),
            0,
            DEFAULT_CONTEXT_MESSAGES,
        );
        let agents = add_agents(&moderator);
        let (event, heard) = ending_in_a_tool(agents[0]);
        let routing =
            moderator.route(&admitted(&event, &SecurityContext::default(), HAS_TURNS)).await;
        let cut_off = routing.notices.iter().find_map(|(_, notice)| match notice {
            Notice::ChainCutOff { message, .. } => Some(*message),
            _ => None,
        });
        assert_eq!(cut_off, Some(heard), "a chain cut off");

        let moderator =
            PolicyModerator::new(policy(Failing), DEFAULT_MAX_AGENT_HOPS, DEFAULT_CONTEXT_MESSAGES);
        let agents = add_agents(&moderator);
        let (event, heard) = ending_in_a_tool(agents[0]);
        let routing =
            moderator.route(&admitted(&event, &SecurityContext::default(), HAS_TURNS)).await;
        let undecided = routing.notices.iter().find_map(|(_, notice)| match notice {
            Notice::ResponderUndecided { message } => Some(*message),
            _ => None,
        });
        assert_eq!(undecided, Some(heard), "a policy undecided");
    }

    /// Issue 422: routing goes on without end only by asks, so the net
    /// against it is the moderator's - past it no agent is asked, mentioned
    /// or chosen, and what was said is delivered as ever.
    #[tokio::test]
    async fn an_event_as_deep_as_the_moderator_allows_is_delivered_and_no_agent_asked() {
        let moderator = PolicyModerator::new(
            policy(broadcast_policy::BroadcastPolicy),
            DEFAULT_MAX_AGENT_HOPS,
            DEFAULT_CONTEXT_MESSAGES,
        )
        .with_max_span_depth(5);
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());
        let at_depth = |depth: i32, mentions: Vec<ActorId>| {
            let mut event = message_from(user, "@b, please", mentions);
            event.context.span_depth = depth;
            event
        };

        assert_eq!(
            moderator
                .route(&admitted(
                    &at_depth(4, vec![agents[1]]),
                    &SecurityContext::default(),
                    HAS_TURNS
                ))
                .await
                .ask,
            asked_for(RequestReason::Mentioned, [agents[1]]),
            "beneath the bound, as ever"
        );
        let deep = moderator
            .route(&admitted(&at_depth(5, vec![agents[1]]), &SecurityContext::default(), HAS_TURNS))
            .await;
        assert!(deep.ask.is_empty(), "at the bound no agent is asked, mentioned or not");
        assert!(deep.audience == Audience::Everybody, "but what was said is delivered");
        assert!(
            moderator
                .route(&admitted(&at_depth(5, Vec::new()), &SecurityContext::default(), NO_TURNS))
                .await
                .ask
                .is_empty(),
            "nor whom the policy would choose"
        );
    }

    #[tokio::test]
    async fn the_bound_on_span_depth_is_a_parameter_of_the_moderator() {
        use caelumora_api::component::Services;
        use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
        let builder = builder_of(test_registry());
        let context = BuildContext::new(SecurityContext::default(), Services::empty());
        let configured = |max_span_depth: Value| ComponentConfig {
            component_nodes: vec![ComponentDescriptor {
                params: serde_json::json!({ "max_span_depth": max_span_depth }),
                ..ComponentDescriptor::new("moderator", POLICY_MODERATOR_KIND)
            }],
        };

        let container = builder
            .build(&configured(serde_json::json!(0)), ChannelLoop::COMPONENT_FACETS, &context)
            .await
            .unwrap();
        let moderator = container.one::<dyn Moderator>().await.unwrap().facet;
        let agents = add_agents(moderator.as_ref());
        let asked = moderator
            .route(&admitted(
                &message_from(ActorId::User(UserId::new()), "@b", vec![agents[1]]),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await
            .ask;
        assert!(asked.is_empty(), "with no depth allowed, no agent is asked");

        let invalid = builder
            .build(&configured(serde_json::json!(-1)), ChannelLoop::COMPONENT_FACETS, &context)
            .await;
        assert!(invalid.is_err(), "a negative bound is refused");
    }

    #[tokio::test]
    async fn mentions_only_asks_nobody_without_a_mention() {
        let moderator = PolicyModerator::new(
            policy(mentions_only_policy::MentionsOnlyPolicy),
            DEFAULT_MAX_AGENT_HOPS,
            DEFAULT_CONTEXT_MESSAGES,
        );
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());

        let asked = moderator
            .route(&admitted(
                &message_from(user, "hello, everyone", Vec::new()),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await
            .ask;
        assert!(asked.is_empty(), "nobody was mentioned, so nobody answers");
        let said = moderator
            .route(&admitted(
                &said_from(user, "hello, everyone", Vec::new()),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await;
        assert!(
            said.audience == Audience::Everybody,
            "the message is still delivered as every channel does"
        );

        let asked = moderator
            .route(&admitted(
                &message_from(agents[0], "my answer", Vec::new()),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await
            .ask;
        assert!(asked.is_empty(), "nor does anybody answer an agent without a mention");
    }

    #[tokio::test]
    async fn user_driven_asks_every_agent_for_a_user_and_nobody_for_an_agent() {
        let moderator = PolicyModerator::new(
            policy(user_driven_policy::UserDrivenPolicy),
            DEFAULT_MAX_AGENT_HOPS,
            DEFAULT_CONTEXT_MESSAGES,
        );
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());

        let asked = moderator
            .route(&admitted(
                &message_from(user, "hello, everyone", Vec::new()),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await
            .ask;
        assert_eq!(
            asked,
            asked_for(RequestReason::Chosen, [agents[0], agents[2]]),
            "every awake agent answers a user"
        );

        let asked = moderator
            .route(&admitted(
                &message_from(user, "@b", vec![agents[1]]),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await
            .ask;
        assert_eq!(
            asked,
            asked_for(RequestReason::Mentioned, [agents[1]]),
            "a user's mention asks only the mentioned agent"
        );

        let asked = moderator
            .route(&admitted(
                &message_from(agents[0], "my answer", Vec::new()),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await
            .ask;
        assert!(asked.is_empty(), "an agent's message asks nobody");
        let said = moderator
            .route(&admitted(
                &said_from(agents[0], "my answer", Vec::new()),
                &SecurityContext::default(),
                HAS_TURNS,
            ))
            .await;
        assert!(said.audience == Audience::Everybody, "but is delivered as every channel does");
    }

    #[tokio::test]
    async fn round_robin_takes_turns_and_a_mention_does_not_advance_it() {
        let moderator = PolicyModerator::new(
            policy(round_robin_policy::RoundRobinPolicy::default()),
            DEFAULT_MAX_AGENT_HOPS,
            DEFAULT_CONTEXT_MESSAGES,
        );
        let agents = add_agents(&moderator);
        let user = ActorId::User(UserId::new());
        let mut awake = [agents[0], agents[2]];
        awake.sort_unstable_by_key(|id| id.id());

        let first = moderator
            .route(&admitted(
                &message_from(user, "one", Vec::new()),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await
            .ask;
        let mentioned = moderator
            .route(&admitted(
                &message_from(user, "@b", vec![agents[1]]),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await
            .ask;
        let second = moderator
            .route(&admitted(
                &message_from(user, "two", Vec::new()),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await
            .ask;
        let third = moderator
            .route(&admitted(
                &message_from(user, "three", Vec::new()),
                &SecurityContext::default(),
                NO_TURNS,
            ))
            .await
            .ask;

        assert_eq!(first, asked_for(RequestReason::Chosen, [awake[0]]));
        assert_eq!(mentioned, asked_for(RequestReason::Mentioned, [agents[1]]));
        assert_eq!(
            second,
            asked_for(RequestReason::Chosen, [awake[1]]),
            "the mention must not have taken a turn"
        );
        assert_eq!(third, asked_for(RequestReason::Chosen, [awake[0]]));
    }

    /// What does not ask anyone to respond is delivered as every channel
    /// delivers it (issue 418): the moderator decides nothing of it.
    #[tokio::test]
    async fn every_moderator_lets_what_asks_nobody_go_where_every_channel_delivers_it() {
        let call =
            ToolCall { id: None, arguments: serde_json::json!({}), ..make_tool_call("noop") };
        for moderator in moderators() {
            let agents = add_agents(&moderator);
            let user = ActorId::User(UserId::new());
            moderator.add_actor(Arc::new(StandIn::watching(user, "test")));
            let turn_id = TurnId::new();
            let in_turn =
                Message { turn_id: Some(turn_id), ..text_from(agents[0], "@c?", vec![agents[2]]) };
            let events = [
                (agents[0], ActorEvent::CompleteMessageGenerated(in_turn)),
                (
                    agents[0],
                    ActorEvent::TurnGivenUp {
                        turn_id,
                        reason: GivenUpReason::Failed { message: "boom".to_string() },
                    },
                ),
                (
                    agents[0],
                    ActorEvent::ActivityStarted { turn_id, activity: "compacting".to_string() },
                ),
                (
                    agents[0],
                    ActorEvent::PlanStepStarted {
                        turn_id,
                        step_index: 0,
                        total_steps: 2,
                        description: "first".to_string(),
                    },
                ),
                (
                    user,
                    ActorEvent::CommandExecuted {
                        command: "agent wakeup".to_string(),
                        args: String::new(),
                        output: "Woke b.".to_string(),
                        to: None,
                        turn_id: None,
                    },
                ),
                (
                    user,
                    ActorEvent::ParticipantJoined {
                        participant: user,
                        name: "user".to_string(),
                        into_channel: false,
                    },
                ),
                (
                    agents[0],
                    ActorEvent::InquiryPut {
                        inquiry: Inquiry::Approval(Asked {
                            tool_call: call.clone(),
                            ..make_asked_approval(
                                SessionId::default(),
                                ChannelId::default(),
                                AgentId::new(),
                            )
                        }),
                        to: None,
                    },
                ),
                (user, ActorEvent::MessageRevoked { message: MessageId::new(), at: Utc::now() }),
            ];
            for (sender, event) in events {
                let kind = event.kind();
                assert!(
                    as_every_channel(
                        &moderator
                            .route(&admitted(
                                &envelope(sender, event),
                                &SecurityContext::default(),
                                sender != user
                            ))
                            .await
                    ),
                    "{:?}: {kind}",
                    moderator
                );
            }
        }
    }

    #[tokio::test]
    async fn every_moderator_asks_whom_a_nudge_names_alone() {
        for moderator in moderators() {
            let agents = add_agents(&moderator);
            let (user, other) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
            moderator.add_actor(Arc::new(StandIn::watching(user, "test")));
            moderator.add_actor(Arc::new(StandIn::watching(other, "test")));

            // The sleeping one, too: the channel wakes whom a decision asks;
            // and a user as well as an agent.
            for nudged in [agents[1], other] {
                let routing = moderator
                    .route(&admitted(
                        &envelope(user, ActorEvent::NudgeRequested { participant: nudged }),
                        &SecurityContext::default(),
                        NO_TURNS,
                    ))
                    .await;
                assert_eq!(
                    (routing.ask, routing.message),
                    (asked_for(RequestReason::Nudged, [nudged]), None),
                    "{:?} must ask whom the nudge names, and no policy, as nudged, about no message",
                    moderator
                );
                assert!(
                    routing.audience == Audience::Everybody && routing.notices.is_empty(),
                    "{:?} must tell nobody else",
                    moderator
                );
            }
            let stranger = ActorId::Agent(AgentId::new());
            let routing = moderator
                .route(&admitted(
                    &envelope(user, ActorEvent::NudgeRequested { participant: stranger }),
                    &SecurityContext::default(),
                    NO_TURNS,
                ))
                .await;
            assert!(routing.ask.is_empty(), "{:?} must ask nobody it does not know", moderator);
        }
    }

    #[tokio::test]
    async fn a_message_of_no_turn_is_answered_by_itself_and_one_of_a_turn_with_the_turn_s_end() {
        for moderator in moderators() {
            let agents = add_agents(&moderator);
            let user = ActorId::User(UserId::new());
            let mention = || vec![agents[2]];

            // Whoever said it - a user, or an agent speaking unasked - a
            // message of no turn asks whom it mentions (issue 258).
            for sender in [user, agents[0]] {
                let asked = moderator
                    .route(&admitted(
                        &said_from(sender, "@c?", mention()),
                        &SecurityContext::default(),
                        sender == agents[0],
                    ))
                    .await
                    .ask;
                assert_eq!(
                    asked,
                    asked_for(RequestReason::Mentioned, [agents[2]]),
                    "{:?}: {sender:?} said it outside of a turn",
                    moderator
                );
            }

            // Within a turn it asks nobody yet: the turn's end does.
            let turn = TurnId::new();
            let in_turn = Message { turn_id: Some(turn), ..text_from(agents[0], "@c?", mention()) };
            let asked = moderator
                .route(&admitted(
                    &envelope(agents[0], ActorEvent::CompleteMessageGenerated(in_turn.clone())),
                    &SecurityContext::default(),
                    HAS_TURNS,
                ))
                .await
                .ask;
            assert!(asked.is_empty(), "{:?}: not before the turn ended", moderator);
            let asked = moderator
                .route(&admitted(
                    &envelope(
                        agents[0],
                        ActorEvent::TurnFinished {
                            turn_id: turn,
                            messages: vec![in_turn],
                            deferred: false,
                        },
                    ),
                    &SecurityContext::default(),
                    HAS_TURNS,
                ))
                .await
                .ask;
            assert_eq!(
                asked,
                asked_for(RequestReason::Mentioned, [agents[2]]),
                "{:?}: at its end",
                moderator
            );
        }
    }

    #[tokio::test]
    async fn an_answer_of_nothing_to_hear_asks_nobody() {
        use caelumora_domain::tool::ToolCallResult;
        let classified = Classification::CHANNEL_DEFAULT;
        let call = ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({}),
            ..make_tool_call("noop")
        };
        let result =
            ToolCallResult::of(&call, Default::default(), "done".to_string(), classified.clone());
        for moderator in moderators() {
            let agents = add_agents(&moderator);
            let sender = agents[0];
            let ended = |messages: Vec<Message>| {
                envelope(
                    sender,
                    ActorEvent::TurnFinished { turn_id: TurnId::new(), messages, deferred: false },
                )
            };
            let calling = Message {
                sender_id: sender,
                role: MessageRole::Assistant,
                content: None,
                tool_calls: vec![call.clone()],
                addressees: vec![agents[2]],
                classification: classified.clone(),
                ..make_message(MessageId::new())
            };
            let tool = Message {
                sender_id: sender,
                role: MessageRole::Tool,
                content: Some("done".to_string()),
                tool_results: vec![result.clone()],
                classification: classified.clone(),
                ..make_message(MessageId::new())
            };

            // A response of tool calls only, or a turn cancelled before it
            // said anything: nobody is asked.
            for nothing in [vec![calling.clone(), tool.clone()], Vec::new()] {
                assert!(
                    as_every_channel(
                        &moderator
                            .route(&admitted(
                                &ended(nothing),
                                &SecurityContext::default(),
                                HAS_TURNS
                            ))
                            .await
                    ),
                    "{:?}: nobody is asked",
                    moderator
                );
            }
        }
    }
}
