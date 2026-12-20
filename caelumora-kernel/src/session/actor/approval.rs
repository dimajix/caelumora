//! `ApproverActor`: the actor that decides the approvals the agents of its channel ask for, by the
//! answers of those taking part who may approve (issues 14, 81).

use crate::kernel::ParticipantRuntime;
use crate::session::channel::ChannelController;
use anyhow::Result;
use async_trait::async_trait;
use caelumora_api::actor::{Actor, Answering};
use caelumora_api::transport::{is_closed, EventReceiver, EventSender};
use caelumora_domain::actor::{ActorEvent, ActorId, Envelope, Rejection};
use caelumora_domain::agent::AgentId;
use caelumora_domain::approval::{
    Approval, ApprovalDecision, ApprovalStatus, ApprovalStrategy, ApprovalVerdict, Approver,
};
use caelumora_domain::channel::Participant;
use caelumora_domain::inquiry::{Answer, Asked, Inquiry, InquiryId};
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::value::name::Name;
use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;
use std::future;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::time;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

/// An approval waiting for its decision, kept under the id the agent gave
/// it: the same id from the agent's ask through the users' answers to
/// the decision (issue 81). Users' answers reach only the approver - the
/// moderator routes them so - which is what keeps them from deciding for
/// themselves, not a second id.
#[derive(Debug)]
struct PendingApproval {
    /// The approval as the agent put it.
    asked: Asked<Approval>,
    strategy: ApprovalStrategy,
    /// Each user's answer - whether they approved -, with their part in it as their actor said
    /// it (issue 419).
    responses: HashMap<ActorId, (bool, ApprovalDecision)>,
    timeout: DateTime<Utc>,
    /// The context of the agent's inquiry, continued in the approver's name, in which everything
    /// about it is said (`ApproverActor::answering`).
    answering: Answering,
}

impl PendingApproval {
    /// The decision its strategy reaches from the answers of `approvers` -
    /// those who may approve -, with whose answers made it (issue 419):
    /// every counted answer that agrees with it, in the order they were
    /// given. `None` while it waits for more answers.
    fn decision(&self, approvers: &[ActorId]) -> Option<(ApprovalStatus, Vec<ApprovalDecision>)> {
        let answers: HashMap<ActorId, bool> =
            self.responses.iter().map(|(by, (approved, _))| (*by, *approved)).collect();
        let status = self.strategy.decide(approvers, &answers)?;
        let agrees = |approved: bool| match status {
            ApprovalStatus::Approved => approved,
            ApprovalStatus::Denied => !approved,
            ApprovalStatus::Timeout | ApprovalStatus::Unapprovable => false,
        };
        let mut decided_by: Vec<ApprovalDecision> = self
            .responses
            .iter()
            .filter(|(by, (approved, _))| approvers.contains(by) && agrees(*approved))
            .map(|(_, (_, decision))| decision.clone())
            .collect();
        decided_by.sort_by_key(|decision| decision.at);
        Some((status, decided_by))
    }
}

#[derive(Debug)]
pub struct ApproverActor {
    id: ActorId,
    approver: Approver,
    participant_runtime: ParticipantRuntime,
    channel: Arc<ChannelController>,
    pending: Mutex<HashMap<InquiryId, PendingApproval>>,
    /// Cancelled by `stop`: the channel is deleted, and the run ends.
    ended: CancellationToken,
}

impl ApproverActor {
    /// The actor of `approver` in the channel of `participant_runtime`.
    pub fn new(approver: Approver, participant_runtime: ParticipantRuntime) -> Self {
        Self {
            id: ActorId::Approver(approver.id),
            approver,
            channel: Arc::clone(participant_runtime.channel_controller()),
            participant_runtime,
            pending: Mutex::new(HashMap::new()),
            ended: CancellationToken::new(),
        }
    }

    /// The context it answers `request` in (`Answering::to`), an agent's inquiry or a user's
    /// answer: in its own name, about the call of whoever asked (issue 255); the channel admits
    /// what it sends answered for by the owner of its channel as it is then (issue 516). What it
    /// sends passes `Answering::send` unchanged: an approval carries no message, and the approvers
    /// see the arguments of the call they decide.
    fn answering(&self, request: &Envelope) -> Answering {
        Answering::to(request, self.id, self.name())
    }

    /// The attributes of `agent`, as stored (`agent_attributes`). `None` if
    /// they cannot be read.
    async fn attributes_of(&self, agent: AgentId) -> Option<SecurityAttributes> {
        match self.participant_runtime.agent_attributes(agent).await {
            Ok(attributes) => Some(attributes),
            Err(e) => {
                warn!("ApproverActor cannot read agent {}: {}", agent, e);
                None
            }
        }
    }

    /// The users taking part who may approve the calls of `agent` (`ChannelLoop::may_approve`,
    /// issue 14), each asked as the channel admits what they send, not as their actors hold it
    /// (issue 567). Nobody while the channel does not run or the agent cannot be read.
    async fn approvers_of(&self, agent: AgentId) -> Vec<ActorId> {
        let (Some(running), Some(attributes)) =
            (self.participant_runtime.channel_loop(), self.attributes_of(agent).await)
        else {
            return Vec::new();
        };
        let channel = self.channel.load();
        let mut approvers = Vec::new();
        for participant in &channel.participants {
            let Participant::User(user) = participant else { continue };
            // Asked by the approver on its own, on the system's word.
            if running.may_approve(*user, &attributes, ActorId::System).await {
                approvers.push(ActorId::User(*user));
            }
        }
        approvers
    }

    /// Follows `participant` joining the channel (issues 46, 603), as the channel tells it
    /// (`ParticipantJoined::into_channel`), its document changed before: who may approve changed,
    /// which may decide a pending approval, and a user who joined is asked what still waits
    /// (`ask_newcomer`).
    async fn participant_joined(
        &self,
        participant: ActorId,
        output: &dyn EventSender,
    ) -> Result<()> {
        self.recheck_all_pending(output).await?;
        match participant {
            ActorId::User(_) => self.ask_newcomer(participant, output).await,
            _ => Ok(()),
        }
    }

    /// Follows `participant` leaving the channel (issues 46, 603), as the channel tells it
    /// (`ParticipantLeft::out_of_channel`), its document changed before: an agent takes its
    /// pending approvals with it - they are answered as unapprovable, so that nobody keeps waiting
    /// for them -, and who may approve changed, which may decide one still pending.
    async fn participant_left(&self, participant: ActorId, output: &dyn EventSender) -> Result<()> {
        if let ActorId::Agent(agent) = participant {
            self.discard_pending_of(agent, output).await?;
        }
        self.recheck_all_pending(output).await
    }

    /// Asks `user`, who joined the channel (`ParticipantJoined::into_channel`), every approval it
    /// holds that they have not answered (issue 603), of them alone (`InquiryPut::to`) and in the
    /// context of its inquiry. The channel records their join before their actor runs, and
    /// what is asked here enters after it, so that it reaches them; one who answered, left and
    /// came back is not asked again, as their answer still counts.
    async fn ask_newcomer(&self, user: ActorId, output: &dyn EventSender) -> Result<()> {
        let pending = self.pending.lock().await;
        for approval in pending.values().filter(|approval| !approval.responses.contains_key(&user))
        {
            let inquiry = Inquiry::Approval(approval.asked.clone());
            approval
                .answering
                .send(ActorEvent::InquiryPut { inquiry, to: Some(user) }, output)
                .await?;
        }
        Ok(())
    }

    /// Answers the pending approvals of `agent` as unapprovable and forgets them.
    async fn discard_pending_of(&self, agent: AgentId, output: &dyn EventSender) -> Result<()> {
        let mut pending = self.pending.lock().await;
        let ids: Vec<InquiryId> =
            pending.iter().filter(|(_, p)| p.asked.agent_id == agent).map(|(id, _)| *id).collect();
        for id in ids {
            if let Some(p) = pending.remove(&id) {
                self.send_decision(p, ApprovalStatus::Unapprovable, Vec::new(), output).await?;
            }
        }
        Ok(())
    }

    async fn handle_envelope(&self, env: Envelope, output: &dyn EventSender) -> Result<()> {
        match &env.event {
            ActorEvent::InquiryPut { inquiry: Inquiry::Approval(asked), .. } => {
                self.handle_put(asked.clone(), &env, output).await
            }
            ActorEvent::InquiryAnswered { answer: Answer::Approval { .. }, .. } => {
                self.handle_answer(&env, output).await
            }
            ActorEvent::InquiryWithdrawn { id } => {
                self.handle_withdrawal(env.context.sender_id, *id, output).await
            }
            ActorEvent::ParticipantJoined { participant, into_channel: true, .. } => {
                self.participant_joined(*participant, output).await
            }
            ActorEvent::ParticipantLeft { participant, out_of_channel: true, .. } => {
                self.participant_left(*participant, output).await
            }
            _ => Ok(()),
        }
    }

    /// Takes the approval `envelope` puts up and asks the users. An inquiry it already holds - put
    /// again by an agent that resumed its turn (issue 172) - is only put again: the answers given
    /// so far and the timeout stay. One its strategy decides already - unapprovable, nobody taking
    /// part may approve it (issue 14) - is decided at once, not put to anyone.
    async fn handle_put(
        &self,
        asked: Asked<Approval>,
        envelope: &Envelope,
        output: &dyn EventSender,
    ) -> Result<()> {
        let (id, agent_id) = (asked.id, asked.agent_id);
        let mut pending = self.pending.lock().await;
        let approval = pending.entry(id).or_insert_with(|| PendingApproval {
            asked,
            strategy: self.approver.strategy,
            responses: HashMap::new(),
            timeout: Utc::now() + Duration::minutes(10), // Default timeout 10 mins
            answering: self.answering(envelope),
        });
        // Decided already by who may approve now: unapprovable where nobody may (issue 14).
        if let Some((status, decided_by)) = approval.decision(&self.approvers_of(agent_id).await) {
            info!(
                "ApproverActor: approval {} of agent {} in channel {} decided as it is put: {:?}",
                id,
                agent_id,
                self.channel.id(),
                status
            );
            if let Some(p) = pending.remove(&id) {
                self.send_decision(p, status, decided_by, output).await?;
            }
            return Ok(());
        }
        let inquiry = Inquiry::Approval(approval.asked.clone());
        drop(pending);
        self.answering(envelope).send(ActorEvent::InquiryPut { inquiry, to: None }, output).await
    }

    /// Counts `answer`, a user's to the approval it names, with their part in it (issue 419): the
    /// approval it holds tells which agent asked (issue 567), and whether the user may approve its
    /// calls it enforces (`ApproveAgent`, issue 312), asked in the context the channel admits
    /// them in. An answer it does not count - to an approval it does not hold, decided or never
    /// asked, of an agent it cannot read, or of someone who may not approve - it refuses, and tells
    /// them (`EventRefused`).
    async fn handle_answer(&self, answer: &Envelope, output: &dyn EventSender) -> Result<()> {
        let ActorEvent::InquiryAnswered {
            id, answer: Answer::Approval { approved, decision }, ..
        } = &answer.event
        else {
            return Ok(());
        };
        let user = answer.context.sender_id;
        let mut pending = self.pending.lock().await;
        let Some(p) = pending.get_mut(id) else {
            return self.refuse(answer, Rejection::Invalid, output).await;
        };
        // Its agent's attributes, as stored; the user asked as the channel admits them in.
        let Some(attributes) = self.attributes_of(p.asked.agent_id).await else {
            return self.refuse(answer, Rejection::Invalid, output).await;
        };
        let Some(running) = self.participant_runtime.channel_loop() else { return Ok(()) };
        // Only a person approves: an answer of anyone else - which the door admits from no one but
        // a user anyway - is refused, a guard behind the door's rule.
        let ActorId::User(person) = user else {
            return self.refuse(answer, Rejection::Forbidden, output).await;
        };
        let forbidden = |_| Rejection::Forbidden;
        if let Err(reason) = running.require_approver(person, &attributes, forbidden).await {
            return self.refuse(answer, reason, output).await;
        }
        p.responses.insert(user, (*approved, decision.clone()));

        let approvers = self.approvers_of(p.asked.agent_id).await;
        if let Some((status, decided_by)) = p.decision(&approvers) {
            if let Some(p) = pending.remove(id) {
                self.send_decision(p, status, decided_by, output).await?;
            }
        }
        Ok(())
    }

    /// Tells the sender of `answer` that it does not count, for `reason` (`EventRefused`, issue
    /// 567): to them alone, in its own name.
    async fn refuse(
        &self,
        answer: &Envelope,
        reason: Rejection,
        output: &dyn EventSender,
    ) -> Result<()> {
        self.answering(answer).send(answer.refusal(reason), output).await
    }

    /// Forgets the approval `id` that `sender` withdrew (issue 148) - only the agent that asked
    /// may - and closes it for the users, so that nobody is asked any longer. Nothing is decided:
    /// the agent no longer waits.
    async fn handle_withdrawal(
        &self,
        sender: ActorId,
        id: InquiryId,
        output: &dyn EventSender,
    ) -> Result<()> {
        let mut pending = self.pending.lock().await;
        let Some(p) = pending.get(&id) else { return Ok(()) };
        if sender != ActorId::Agent(p.asked.agent_id) {
            warn!(
                "ApproverActor: {} tried to withdraw the approval {} of agent {}",
                sender, id, p.asked.agent_id
            );
            return Ok(());
        }
        let Some(p) = pending.remove(&id) else { return Ok(()) };
        p.answering.send(ActorEvent::InquiryClosed { id, shown_to: None }, output).await
    }

    async fn recheck_all_pending(&self, output: &dyn EventSender) -> Result<()> {
        let mut pending = self.pending.lock().await;
        let mut to_remove = Vec::new();

        for (id, p) in pending.iter() {
            let approvers = self.approvers_of(p.asked.agent_id).await;
            if let Some(decision) = p.decision(&approvers) {
                to_remove.push((*id, decision));
            }
        }

        for (id, (status, decided_by)) in to_remove {
            if let Some(p) = pending.remove(&id) {
                self.send_decision(p, status, decided_by, output).await?;
            }
        }

        Ok(())
    }

    /// Tells the agent and the users the decision `status` on `p`, with
    /// `decided_by`, whose answers made it (issue 419).
    async fn send_decision(
        &self,
        p: PendingApproval,
        status: ApprovalStatus,
        decided_by: Vec<ApprovalDecision>,
        output: &dyn EventSender,
    ) -> Result<()> {
        let verdict = ApprovalVerdict {
            decisions: decided_by,
            ..ApprovalVerdict::new(p.asked.id, p.asked.agent_id)
        };
        p.answering.send(ActorEvent::InquiryDecided { verdict, status }, output).await
    }

    async fn handle_timeouts(&self, output: &dyn EventSender) -> Result<()> {
        let now = Utc::now();
        let timed_out: Vec<PendingApproval> = {
            let mut pending = self.pending.lock().await;
            let ids: Vec<InquiryId> =
                pending.iter().filter(|(_, p)| p.timeout <= now).map(|(id, _)| *id).collect();
            ids.iter().filter_map(|id| pending.remove(id)).collect()
        };
        for p in timed_out {
            self.send_decision(p, ApprovalStatus::Timeout, Vec::new(), output).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl Actor for ApproverActor {
    fn id(&self) -> ActorId {
        self.id
    }

    fn name(&self) -> Name {
        ActorId::approver_name()
    }

    fn event_filter(&self) -> fn(&Envelope) -> bool {
        |event| {
            matches!(
                event.event,
                ActorEvent::InquiryAnswered { .. }
                    | ActorEvent::InquiryPut { .. }
                    | ActorEvent::InquiryWithdrawn { .. }
                    | ActorEvent::ParticipantJoined { .. }
                    | ActorEvent::ParticipantLeft { .. }
            )
        }
    }

    async fn run(&self, mut rx: Box<dyn EventReceiver>, tx: Box<dyn EventSender>) -> Result<()> {
        info!("ApproverActor {:?} started", self.id);

        loop {
            let next_timeout = {
                let pending = self.pending.lock().await;
                pending.values().map(|p| p.timeout).min()
            };

            let timeout_fut = async {
                if let Some(t) = next_timeout {
                    // A timeout already past does not convert: nothing to wait for.
                    if let Ok(wait) = (t - Utc::now()).to_std() {
                        time::sleep(wait).await;
                    }
                } else {
                    future::pending::<()>().await;
                }
            };

            tokio::select! {
                _ = self.ended.cancelled() => break,
                maybe_env = rx.recv() => {
                    match maybe_env {
                        Some(env) => {
                            if let Err(e) = self.handle_envelope(env, &*tx).await {
                                // Its channel is gone: nothing left to decide for (issue 79).
                                if is_closed(&e) {
                                    info!("ApproverActor {:?} ends: its channel is gone", self.id);
                                    break;
                                }
                                warn!("ApproverActor error handling envelope: {:?}", e);
                            }
                        }
                        None => break,
                    }
                }
                _ = timeout_fut => {
                    if let Err(e) = self.handle_timeouts(&*tx).await {
                        if is_closed(&e) {
                            info!("ApproverActor {:?} ends: its channel is gone", self.id);
                            break;
                        }
                        warn!("ApproverActor error handling timeouts: {:?}", e);
                    }
                }
            }
        }
        info!("ApproverActor {:?} finished", self.id);
        Ok(())
    }

    /// Ends the run: its channel stops (issue 377). What is pending is
    /// left undecided; the agents that wait for it ask again as their
    /// channel runs again.
    fn stop(&self) {
        self.ended.cancel();
    }

    /// Ends the run: the channel is deleted - an approver never leaves one
    /// otherwise. What is pending is left undecided; nobody is left to ask.
    fn end(&self) {
        self.ended.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::ChannelRuntime;
    use crate::session::channel::ChannelLoop;
    use crate::session::transport::{InMemoryEventReceiver, InMemoryEventSender};
    use crate::testing::TestKernel;
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::Agent;
    use caelumora_domain::channel::testing::make_channel;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::channel::{Channel, InternalActor};
    use caelumora_domain::inquiry::testing::make_asked_approval;
    use caelumora_domain::inquiry::Asked;
    use caelumora_domain::security::{Grant, Subject};
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::ToolCall;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::{User, UserId};
    use caelumora_domain::value::name::ScopedName;
    use caelumora_security::SecurityContext;
    use caelumora_security::{OwnershipPolicy, Policies};
    use caelumora_store::testing::record_users;
    use caelumora_store::{EntityStores, Persistence};
    use serde_json::json;
    use std::any::Any;
    use std::time::Duration;
    use tokio::sync::mpsc;

    /// The approver of a channel of users, under the ownership policy, run
    /// on its own: the channel is built, so that its users have their
    /// actors, but not run. The agent whose calls are approved is stored,
    /// not taking part - the approver only reads its attributes.
    struct Approving {
        channel: Arc<ChannelLoop>,
        approver: Arc<ApproverActor>,
        agent: AgentId,
        users: Vec<UserId>,
        input: mpsc::Sender<Envelope>,
        output: mpsc::Receiver<Envelope>,
    }

    /// `Approving` with `strategy`, `users` users - the first owning the
    /// channel - and an agent of `agent`, given the users.
    async fn approving(
        strategy: ApprovalStrategy,
        users: usize,
        agent: impl FnOnce(&[UserId]) -> SecurityAttributes,
    ) -> Approving {
        let store = Persistence::in_memory();
        let stores = EntityStores::open(&store, &Policies::permitting_all()).unwrap();
        let system = SecurityContext::system();
        let users: Vec<User> = (0..users).map(|n| make_user(&format!("user{n}"))).collect();
        let participants = record_users(&stores, &users.iter().collect::<Vec<_>>()).await;
        let ids: Vec<UserId> = users.iter().map(|user| user.id).collect();
        let mut personality = make_personality("plain");
        stores.personalities.create(&system, &mut personality).await.unwrap();
        let attributes = agent(&ids);
        let mut stored = Agent::new(
            ScopedName::new("helper", Default::default()).unwrap(),
            personality.id,
            attributes.owner_id,
        );
        stored.security_attributes = attributes;
        stores.agents.create(&system, &mut stored).await.unwrap();

        let kernel = TestKernel {
            store: store.clone(),
            access_policy: Arc::new(OwnershipPolicy::new()),
            ..Default::default()
        }
        .build();
        let approver = Approver::new(strategy);
        let mut channel = Channel {
            participants,
            internal_actors: vec![InternalActor::Approver(approver.clone())],
            security_attributes: SecurityAttributes::owned_by(ActorId::User(ids[0])),
            ..make_channel(SessionId::new(), "test")
        };
        kernel.entity_stores().channels.create(&system, &mut channel).await.unwrap();
        let session_id = channel.session_id;
        let channel = ChannelLoop::new(ChannelRuntime::outside_a_session(
            Arc::clone(&kernel),
            bare_session(session_id),
            channel,
        ))
        .await
        .unwrap();
        let actor: Arc<dyn Any + Send + Sync> =
            channel.actor(ActorId::Approver(approver.id)).unwrap();
        let approver = Arc::downcast::<ApproverActor>(actor).unwrap();

        let (input, rx) = mpsc::channel(100);
        let (tx, output) = mpsc::channel(100);
        let running = Arc::clone(&approver);
        tokio::spawn(async move {
            running
                .run(
                    Box::new(InMemoryEventReceiver::new(rx)),
                    Box::new(InMemoryEventSender::new(tx)),
                )
                .await
                .unwrap();
        });
        Approving { channel, approver, agent: stored.id, users: ids, input, output }
    }

    impl Approving {
        fn asked(&self) -> Asked<Approval> {
            let (session, channel) = (self.channel.session_id(), self.channel.id());
            Asked {
                tool_call: ToolCall { arguments: json!({}), ..make_tool_call("test_tool") },
                ..make_asked_approval(session, channel, self.agent)
            }
        }

        /// `event` from `actor`, in its own context, as its actor sends it.
        fn from(&self, actor: ActorId, event: ActorEvent) -> Envelope {
            let (session, channel) = (self.channel.session_id(), self.channel.id());
            Envelope::new(EventContext::new(session, channel, actor, actor.to_string()), event)
        }

        /// The agent asks for `asked`, and it is put to the users.
        async fn ask(&mut self, asked: &Asked<Approval>) {
            self.input
                .send(self.from(
                    ActorId::Agent(self.agent),
                    ActorEvent::InquiryPut { inquiry: Inquiry::Approval(asked.clone()), to: None },
                ))
                .await
                .unwrap();
            let put = self.next().await;
            assert!(
                matches!(
                    put.event,
                    ActorEvent::InquiryPut { ref inquiry, .. } if inquiry.id() == asked.id
                ),
                "put to the users: {:?}",
                put.event
            );
            assert_eq!(
                (put.context.sender_id, put.context.initiator_id),
                (self.approver.id(), ActorId::Agent(self.agent)),
                "in its own name, for the agent that asked"
            );
        }

        /// The `n`th user answers `asked`, saying it is theirs (issue 419).
        async fn answer(&self, n: usize, asked: &Asked<Approval>, approved: bool) {
            let user = ActorId::User(self.users[n]);
            let part = ApprovalDecision {
                by: user,
                name: format!("user {n}"),
                by_rule: None,
                at: Utc::now(),
            };
            let event = ActorEvent::InquiryAnswered {
                id: asked.id,
                answer: Answer::Approval { approved, decision: part },
            };
            self.input.send(self.from(user, event)).await.unwrap();
        }

        /// That the approver holds `asked` no longer, as it shows it: an answer to it is
        /// refused (issue 567).
        async fn holds_no_longer(&mut self, asked: &Asked<Approval>) {
            self.answer(0, asked, true).await;
            let refused = self.next().await;
            assert!(
                matches!(
                    refused.event,
                    ActorEvent::EventRefused { reason: Rejection::Invalid, .. }
                ),
                "an answer to it is refused, as not held: {:?}",
                refused.event
            );
        }

        /// The channel tells the approver that `participant` left - the channel itself if
        /// `out_of_channel`, else a thread of it (issue 603).
        async fn left(&self, participant: ActorId, out_of_channel: bool) {
            let left = ActorEvent::ParticipantLeft {
                participant,
                name: participant.to_string(),
                until: Default::default(),
                out_of_channel,
            };
            self.input.send(self.from(ActorId::System, left)).await.unwrap();
        }

        async fn next(&mut self) -> Envelope {
            time::timeout(Duration::from_secs(2), self.output.recv())
                .await
                .expect("sent in time")
                .expect("still running")
        }

        async fn nothing(&mut self) {
            assert!(
                time::timeout(Duration::from_millis(100), self.output.recv()).await.is_err(),
                "nothing is decided"
            );
        }
    }

    /// Whose answers made the decision `decided` tells (issue 419).
    fn decided_by(decided: &Envelope) -> Vec<ActorId> {
        match &decided.event {
            ActorEvent::InquiryDecided { verdict: r, .. } => {
                r.decisions.iter().map(|decision| decision.by).collect()
            }
            other => panic!("no decision: {other:?}"),
        }
    }

    /// The agent's attributes: owned by the first user, read by the others.
    fn shared(users: &[UserId]) -> SecurityAttributes {
        users[1..].iter().fold(SecurityAttributes::owned_by(ActorId::User(users[0])), |a, u| {
            a.granting(Subject::Actor(ActorId::User(*u)), Grant::Read)
        })
    }

    #[tokio::test]
    async fn one_approval_of_who_may_decides_any() {
        let mut approving = approving(ApprovalStrategy::Any, 1, shared).await;
        let asked = approving.asked();
        approving.ask(&asked).await;
        approving.answer(0, &asked, true).await;
        let decided = approving.next().await;
        assert!(
            matches!(
                decided.event,
                ActorEvent::InquiryDecided { verdict: ref r, status: ApprovalStatus::Approved }
                    if r.id == asked.id && r.agent_id == approving.agent
            ),
            "one id from the agent's ask to the decision: {:?}",
            decided.event
        );
        assert_eq!(
            decided_by(&decided),
            [ActorId::User(approving.users[0])],
            "naming who approved (issue 419)"
        );

        // An approval withdrawn (issue 148) - only by the agent that asked - is forgotten, and
        // closed for the users.
        let withdrawn = approving.asked();
        approving.ask(&withdrawn).await;
        let user = ActorId::User(approving.users[0]);
        approving
            .input
            .send(approving.from(user, ActorEvent::InquiryWithdrawn { id: withdrawn.id }))
            .await
            .unwrap();
        approving
            .input
            .send(approving.from(
                ActorId::Agent(approving.agent),
                ActorEvent::InquiryWithdrawn { id: withdrawn.id },
            ))
            .await
            .unwrap();
        let told = approving.next().await;
        assert!(
            matches!(
                told.event,
                ActorEvent::InquiryClosed { id, shown_to: None } if id == withdrawn.id
            ),
            "not the user's withdrawal: {:?}",
            told.event
        );
        approving.holds_no_longer(&withdrawn).await;
        approving.nothing().await;
    }

    /// Issue 602: an approval is put to the users in the thread it was asked in, and decided there.
    #[tokio::test]
    async fn an_approval_is_answered_in_the_thread_it_was_asked_in() {
        let mut approving = approving(ApprovalStrategy::Any, 1, shared).await;
        let asked = approving.asked();
        let thread = ThreadId::new();
        let mut agents = approving.from(
            ActorId::Agent(approving.agent),
            ActorEvent::InquiryPut { inquiry: Inquiry::Approval(asked.clone()), to: None },
        );
        agents.context.thread_id = thread;
        approving.input.send(agents).await.unwrap();
        let put = approving.next().await;
        assert_eq!(put.context.thread_id, thread, "put to the users where it was asked");

        approving.answer(0, &asked, true).await;
        let decided = approving.next().await;
        assert_eq!(decided.context.thread_id, thread, "decided there");
    }

    /// An answer to an approval the approver does not hold - never asked, or over - is refused,
    /// and its sender told (issue 567): the approver holds what an answer can be to.
    #[tokio::test]
    async fn an_answer_to_an_approval_not_held_is_refused() {
        let mut approving = approving(ApprovalStrategy::Any, 1, |users| {
            SecurityAttributes::owned_by(ActorId::User(users[0]))
        })
        .await;
        let unasked = approving.asked();
        approving.answer(0, &unasked, true).await;
        let refused = approving.next().await;
        assert!(
            matches!(
                refused.event,
                ActorEvent::EventRefused { to, reason: Rejection::Invalid, .. }
                    if to == ActorId::User(approving.users[0])
            ),
            "{:?}",
            refused.event
        );
    }

    /// Only a person approves (issue 645): an answer of an agent - which the channel's door admits
    /// from no one but a user anyway - is refused, behind that rule.
    #[tokio::test]
    async fn an_answer_of_no_person_is_refused() {
        let mut approving = approving(ApprovalStrategy::Any, 1, |users| {
            SecurityAttributes::owned_by(ActorId::User(users[0]))
        })
        .await;
        let asked = approving.asked();
        approving.ask(&asked).await;
        let agent = ActorId::Agent(approving.agent);
        let decision = ApprovalDecision {
            by: agent,
            name: "agent".to_string(),
            by_rule: None,
            at: Utc::now(),
        };
        let event = ActorEvent::InquiryAnswered {
            id: asked.id,
            answer: Answer::Approval { approved: true, decision },
        };
        approving.input.send(approving.from(agent, event)).await.unwrap();
        let refused = approving.next().await;
        assert!(
            matches!(
                refused.event,
                ActorEvent::EventRefused { to, reason: Rejection::Forbidden, .. } if to == agent
            ),
            "{:?}",
            refused.event
        );
    }

    #[tokio::test]
    async fn the_answer_of_who_may_not_approve_is_left_out_and_not_waited_for() {
        // Two users, only the first - the agent's owner - may approve.
        let mut approving = approving(ApprovalStrategy::All, 2, |users| {
            SecurityAttributes::owned_by(ActorId::User(users[0]))
        })
        .await;
        let asked = approving.asked();
        approving.ask(&asked).await;

        approving.answer(1, &asked, false).await;
        let refused = approving.next().await;
        assert!(
            matches!(
                refused.event,
                ActorEvent::EventRefused { to, reason: Rejection::Forbidden, ref refused, .. }
                    if to == ActorId::User(approving.users[1]) && refused == "InquiryAnswered"
            ),
            "refused, and they are told (issue 567): {:?}",
            refused.event
        );
        approving.nothing().await;
        approving.answer(0, &asked, true).await;
        let decided = approving.next().await;
        assert!(
            matches!(
                decided.event,
                ActorEvent::InquiryDecided { status: ApprovalStatus::Approved, .. }
            ),
            "all who may approve did: {:?}",
            decided.event
        );
        assert_eq!(
            decided_by(&decided),
            [ActorId::User(approving.users[0])],
            "naming who approved, not who may not and denied"
        );
    }

    #[tokio::test]
    async fn an_approval_nobody_here_may_approve_is_unapprovable_at_once() {
        // The agent belongs to someone not taking part.
        let mut approving = approving(ApprovalStrategy::All, 1, |_| {
            SecurityAttributes::owned_by(ActorId::User(UserId::new()))
        })
        .await;
        let asked = approving.asked();
        approving
            .input
            .send(approving.from(
                ActorId::Agent(approving.agent),
                ActorEvent::InquiryPut { inquiry: Inquiry::Approval(asked.clone()), to: None },
            ))
            .await
            .unwrap();
        let decided = approving.next().await;
        assert!(
            matches!(
                decided.event,
                ActorEvent::InquiryDecided {
                    verdict: ref r,
                    status: ApprovalStatus::Unapprovable
                } if r.id == asked.id
            ),
            "unapprovable, not put to anyone: {:?}",
            decided.event
        );
        assert!(decided_by(&decided).is_empty(), "by nobody's answer");
        approving.holds_no_longer(&asked).await;
    }

    /// A person's denial names them; once nobody who may approve is left, the approval is
    /// unapprovable, named by nobody - the agent tells its model so (`Unrun::Unapprovable`).
    #[tokio::test]
    async fn a_denial_names_who_denied_and_nobody_left_to_approve_makes_it_unapprovable() {
        let mut approving = approving(ApprovalStrategy::All, 1, shared).await;
        let asked = approving.asked();
        approving.ask(&asked).await;
        approving.answer(0, &asked, false).await;
        let decided = approving.next().await;
        assert!(
            matches!(
                decided.event,
                ActorEvent::InquiryDecided { status: ApprovalStatus::Denied, .. }
            ),
            "{:?}",
            decided.event
        );
        assert_eq!(decided_by(&decided), [ActorId::User(approving.users[0])], "who denied");

        let asked = approving.asked();
        approving.ask(&asked).await;
        let leaving = ActorId::User(approving.users[0]);
        approving.channel.remove_participant(&SecurityContext::system(), leaving).await.unwrap();
        approving.left(leaving, true).await;
        let decided = approving.next().await;
        assert!(
            matches!(
                decided.event,
                ActorEvent::InquiryDecided {
                    verdict: ref r,
                    status: ApprovalStatus::Unapprovable
                } if r.id == asked.id
            ),
            "nobody left who may approve: {:?}",
            decided.event
        );
        assert!(decided_by(&decided).is_empty(), "by nobody's answer");
    }

    #[tokio::test]
    async fn an_approval_asked_again_keeps_the_answers_given_so_far() {
        // Both have to approve.
        let mut approving = approving(ApprovalStrategy::All, 2, shared).await;
        let asked = approving.asked();
        approving.ask(&asked).await;
        approving.answer(0, &asked, true).await;

        // The agent resumed its turn and asks again (issue 172): the users
        // are asked again, the first answer stays.
        approving.ask(&asked).await;
        approving.answer(1, &asked, true).await;
        let decided = approving.next().await;
        assert!(
            matches!(
                decided.event,
                ActorEvent::InquiryDecided { verdict: ref r, status: ApprovalStatus::Approved }
                    if r.id == asked.id
            ),
            "both approved: {:?}",
            decided.event
        );
    }

    #[tokio::test]
    async fn a_user_who_leaves_is_no_longer_waited_for() {
        let mut approving = approving(ApprovalStrategy::All, 2, shared).await;
        let asked = approving.asked();
        approving.ask(&asked).await;
        approving.answer(0, &asked, true).await;
        approving.nothing().await;

        let leaving = ActorId::User(approving.users[1]);
        approving.channel.remove_participant(&SecurityContext::system(), leaving).await.unwrap();
        approving.left(leaving, true).await;
        let decided = approving.next().await;
        assert!(
            matches!(
                decided.event,
                ActorEvent::InquiryDecided { verdict: ref r, status: ApprovalStatus::Approved }
                    if r.id == asked.id
            ),
            "all who are left approved: {:?}",
            decided.event
        );
    }

    /// Issues 46, 603: an agent that leaves the channel takes its pending approvals with it, as
    /// the channel tells - not one let go from a thread alone.
    #[tokio::test]
    async fn an_agent_that_leaves_takes_its_pending_approvals_with_it() {
        let mut approving = approving(ApprovalStrategy::All, 1, shared).await;
        let asked = approving.asked();
        approving.ask(&asked).await;
        let agent = ActorId::Agent(approving.agent);
        approving.left(agent, false).await;
        approving.nothing().await;

        // The agent leaves before anyone decided: nobody keeps waiting, the approval is
        // unapprovable.
        approving.left(agent, true).await;
        let decided = approving.next().await;
        assert!(
            matches!(
                decided.event,
                ActorEvent::InquiryDecided {
                    verdict: ref r,
                    status: ApprovalStatus::Unapprovable
                } if r.id == asked.id
            ),
            "unapprovable: {:?}",
            decided.event
        );
        approving.holds_no_longer(&asked).await;
    }

    /// Issue 603: a user who joins the channel is asked every approval still pending, they alone,
    /// where it was asked - not an agent that joins, nor a user drawn into a thread, nor one who
    /// answered it, left and came back.
    #[tokio::test]
    async fn a_user_who_joins_is_asked_what_is_pending() {
        let mut approving = approving(ApprovalStrategy::All, 2, shared).await;
        let asked = approving.asked();
        approving.ask(&asked).await;
        let joined = |participant: ActorId, into_channel| ActorEvent::ParticipantJoined {
            participant,
            name: "newcomer".to_string(),
            into_channel,
        };
        let newcomer = ActorId::User(UserId::new());
        let answered = ActorId::User(approving.users[1]);
        approving.answer(1, &asked, true).await;
        for not_asked in [
            joined(ActorId::Agent(AgentId::new()), true),
            joined(newcomer, false),
            joined(answered, true),
        ] {
            approving.input.send(approving.from(ActorId::System, not_asked)).await.unwrap();
        }
        approving.nothing().await;

        approving
            .input
            .send(approving.from(ActorId::System, joined(newcomer, true)))
            .await
            .unwrap();
        let put = approving.next().await;
        assert!(
            matches!(
                put.event,
                ActorEvent::InquiryPut { ref inquiry, to: Some(to) }
                    if inquiry.id() == asked.id && to == newcomer
            ),
            "asked of them alone: {:?}",
            put.event
        );
        assert_eq!(put.context.sender_id, approving.approver.id(), "in its own name");
        assert_eq!(put.context.thread_id, ThreadId::line(approving.channel.id()), "where asked");
        approving.nothing().await;
    }
}
