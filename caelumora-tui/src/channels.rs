//! The channels of a session the terminal follows for the user, and the one they talk in (issue
//! 561).

use crate::activity::Activity;
use crate::followed::Followed;
use crate::printed::Printed;
use crate::typeable::Typeable;
use caelumora_domain::actor::ActorId;
use caelumora_domain::approval::Approval;
use caelumora_domain::channel::{Channel, ChannelId, JOINED};
use caelumora_domain::event::{EntityChange, GlobalEvent};
use caelumora_domain::inquiry::{Asked, InquiryId};
use caelumora_domain::operation::ParameterKind;
use caelumora_domain::question::Questions;
use caelumora_domain::session::SessionId;
use caelumora_kernel::actor::user::Lagged;
use caelumora_kernel::actor::Shown;
use caelumora_kernel::event::{EventBus, EventSubscription, SubscriptionTopic};
use caelumora_kernel::session::SessionLoop;
use caelumora_kernel::view::{AgentView, Views};
use futures::future::select_all;
use std::future;
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;
use tracing::warn;

/// The channels of a session the terminal follows for the user - every one they take part in,
/// those they join meanwhile too - and the one they talk in: of the others, it tells what concerns
/// the user (`Followed::concerns_user`).
pub(crate) struct Channels {
    /// The session, where the channels the user joins meanwhile are found.
    session: Arc<SessionLoop>,
    /// The views as the user reads them, through which a channel is followed.
    views: Views,
    /// The event bus, by which the channels the user joins meanwhile are learnt of - also of
    /// another session followed (`of_session`).
    bus: Arc<EventBus>,
    /// What the event bus tells of the session in the user's name: where they joined a channel,
    /// or one was restored.
    session_events: EventSubscription,
    /// The channels followed, in the order of the session, those joined meanwhile after them.
    followed: Vec<Followed>,
    /// The channel talked in; `None` once it ended, until the user switches to another.
    talked_in: Option<ChannelId>,
}

/// What happens next in the channels followed, or to them.
#[expect(
    clippy::large_enum_variant,
    reason = "a value returned once and taken in at once, nearly always what a channel showed, as \
              `Shown` is"
)]
pub(crate) enum Happened {
    /// What the channel showed.
    Shown(ChannelId, Result<Shown, Lagged>),
    /// The channels the user takes part in may have changed: the event bus told that they joined
    /// one, or that one was restored, or lost what it would have told. That they left one, the
    /// channel shows as the end of their actor's run.
    TakingPart,
}

impl Channels {
    /// Follows every channel of `session` the user of `views` takes part in, and talks in the first
    /// of them; learns of those they join later from `bus`. `None` if they take part in none.
    pub(crate) async fn new(
        session: Arc<SessionLoop>,
        views: Views,
        bus: Arc<EventBus>,
    ) -> Option<Self> {
        // Subscribed first, so that no join is lost between the channels read and the
        // subscription.
        let topics = vec![SubscriptionTopic::Session(session.id())];
        let session_events = bus.subscribe(views.context().clone(), topics);
        let followed = Vec::new();
        let mut channels = Self { session, views, bus, session_events, followed, talked_in: None };
        channels.follow_the_others().await;
        channels.talked_in = Some(channels.followed.first()?.channel_id());
        Some(channels)
    }

    /// The channels of `session` the same user takes part in, followed as these are (`new`);
    /// `None` if they take part in none.
    pub(crate) async fn of_session(&self, session: Arc<SessionLoop>) -> Option<Channels> {
        Channels::new(session, self.views.clone(), Arc::clone(&self.bus)).await
    }

    /// The session whose channels are followed.
    /// Adds to `typeable` what the user can type of the session and the channel talked in (issue
    /// 579): the channels of the session and its agents, as they read them (`SessionView`), the
    /// channels followed, which they take part in, and what may be typed in the channel talked in
    /// (`Followed::add_typeable`). What cannot be read
    /// adds nothing.
    pub(crate) async fn add_typeable(&self, typeable: &mut Typeable) {
        if let Ok(session) = self.views.session(self.session.id()).await {
            let channels = session.channels().await;
            typeable
                .add_named(ParameterKind::Channel, channels.iter().map(|c| c.name().to_string()));
            let agents = session.agents().await.unwrap_or_default();
            let handles = agents.iter().filter_map(AgentView::handle).map(|h| format!("@{h}"));
            typeable.add_named(ParameterKind::SessionAgent, handles);
        }
        let joined = self.followed.iter().map(|followed| followed.name().to_string());
        typeable.add_named(ParameterKind::JoinedChannel, joined);
        if let Some(talked_in) = self.talked_in() {
            talked_in.add_typeable(typeable).await;
        }
    }

    pub(crate) fn session_id(&self) -> SessionId {
        self.session.id()
    }

    /// The channel talked in; `None` once it ended, until the user switches to another.
    pub(crate) fn talked_in(&self) -> Option<&Followed> {
        self.followed(self.talked_in?)
    }

    /// What goes on in the session followed (issues 572, 615): its name; the answers under way in
    /// the thread followed of the channel talked in, in the order they began; every channel
    /// followed, in their order, as a place (`Followed::place`); and the line and the threads open
    /// of the channel talked in (`Followed::thread_places`).
    pub(crate) fn activity(&self) -> Activity {
        let mut activity =
            Activity { session: self.session.name().to_string(), ..Activity::default() };
        for followed in &self.followed {
            let talked_in = self.talked_in == Some(followed.channel_id());
            if talked_in {
                activity.here = followed.under_way_here().cloned().collect();
                activity.threads = followed.thread_places();
            }
            activity.channels.push(followed.place(talked_in));
        }
        activity
    }

    /// The channel talked in, to change; `None` once it ended.
    pub(crate) fn talked_in_mut(&mut self) -> Option<&mut Followed> {
        self.followed_mut(self.talked_in?)
    }

    /// The channel `channel_id`, if it is followed.
    pub(crate) fn followed(&self, channel_id: ChannelId) -> Option<&Followed> {
        self.followed.iter().find(|followed| followed.channel_id() == channel_id)
    }

    /// The channel `channel_id`, to change, if it is followed.
    fn followed_mut(&mut self, channel_id: ChannelId) -> Option<&mut Followed> {
        self.followed.iter_mut().find(|followed| followed.channel_id() == channel_id)
    }

    /// The channel in which approval `id` is pending.
    pub(crate) fn awaiting(&self, id: InquiryId) -> Option<&Followed> {
        self.followed.iter().find(|followed| followed.is_pending(id))
    }

    /// The channel in which approval `id` is pending, to change.
    pub(crate) fn awaiting_mut(&mut self, id: InquiryId) -> Option<&mut Followed> {
        self.followed.iter_mut().find(|followed| followed.is_pending(id))
    }

    /// The approvals pending in the channels followed (`Followed::pending_approvals`).
    pub(crate) fn pending_approvals(&self) -> impl Iterator<Item = &Asked<Approval>> {
        self.followed.iter().flat_map(Followed::pending_approvals)
    }

    /// The open questions put to the user in the channels followed
    /// (`Followed::questions_to_answer`), each with its channel.
    pub(crate) fn questions_to_answer(
        &self,
    ) -> impl Iterator<Item = (&Followed, Asked<Questions>)> {
        self.followed.iter().flat_map(|followed| {
            let to_answer = followed.questions_to_answer().into_iter();
            to_answer.map(move |asked| (followed, asked))
        })
    }

    /// The channel followed of the whole name `name`; else what tells that the user takes part in
    /// no channel of that name, and where they could talk - without a name, only where.
    pub(crate) fn named(&self, name: Option<&str>) -> Result<ChannelId, Vec<Printed>> {
        let Some(wanted) = name else {
            return Err(vec![self.hint()]);
        };
        match self.followed.iter().find(|followed| followed.name() == wanted) {
            Some(followed) => Ok(followed.channel_id()),
            None => {
                let unknown = Printed::Notice(format!("You take part in no channel '{wanted}'"));
                Err(vec![unknown, self.hint()])
            }
        }
    }

    /// Talks in the channel followed `channel_id` from now on, and answers what tells so - who
    /// answers there, and what waits for the user there -, or that the user no longer takes part in
    /// it, and where they could talk.
    pub(crate) async fn switch(&mut self, channel_id: ChannelId) -> Vec<Printed> {
        let Some(followed) = self.followed_mut(channel_id) else {
            let left = Printed::Notice("You no longer take part in that channel".to_string());
            return vec![left, self.hint()];
        };
        let printed = followed.talking_in().await;
        self.talked_in = Some(channel_id);
        printed
    }

    /// What the terminal opens with (issue 566): what tells of the channel talked in, as a switch
    /// to it tells them (`Followed::talking_in`), what waits for the user in the others
    /// (`Followed::waiting`), marked with their names, as following a channel anew tells it
    /// (issue 565), and, if the user takes part in others, where they could switch to.
    pub(crate) async fn opening(&mut self) -> Vec<Printed> {
        let mut printed = match self.talked_in_mut() {
            Some(followed) => followed.talking_in().await,
            None => Vec::new(),
        };
        for followed in &self.followed {
            if self.talked_in != Some(followed.channel_id()) {
                printed.extend(Printed::elsewhere(&followed.name(), followed.waiting().await));
            }
        }
        if self.followed.len() > 1 {
            printed.push(self.hint());
        }
        printed
    }

    /// What happens next in the channels followed, or to them: what one of them shows, or what
    /// the event bus tells of the user's taking part. Nothing is lost if it is dropped before it
    /// completes.
    pub(crate) async fn next(&mut self) -> Happened {
        let me = self.views.context().caller_id;
        tokio::select! {
            (channel_id, shown) = shown(&mut self.followed) => Happened::Shown(channel_id, shown),
            () = taking_part(&mut self.session_events, me) => Happened::TakingPart,
        }
    }

    /// Takes in what `happened`, and answers what the terminal prints of it: of what a channel
    /// showed (`take_in_shown`), or of following anew where the channels the user takes part in
    /// may have changed (`follow_anew`).
    pub(crate) async fn take_in(&mut self, happened: Happened) -> Vec<Printed> {
        match happened {
            Happened::Shown(channel_id, shown) => self.take_in_shown(channel_id, shown).await,
            Happened::TakingPart => self.follow_anew().await,
        }
    }

    /// Follows anew where the channels the user takes part in may have changed - also where the
    /// event bus lost what it would have told, as every subscriber of it makes up for what it lost
    /// (`docs/EVENTS.md`): a channel followed they no longer take part in is followed no more
    /// (`unfollow_if_ended`), and every one they take part in that is not followed yet is
    /// followed, without a switch to it (`follow_the_others`). Answers what tells so, and of a
    /// channel followed anew what waits for the user there (`Followed::waiting`, issue 565),
    /// marked with its name.
    async fn follow_anew(&mut self) -> Vec<Printed> {
        let mut printed = Vec::new();
        let followed: Vec<ChannelId> = self.followed.iter().map(Followed::channel_id).collect();
        for channel_id in followed {
            printed.extend(self.unfollow_if_ended(channel_id).await);
        }
        for followed in self.follow_the_others().await {
            let name = followed.name();
            printed.push(Printed::Notice(format!(
                "You take part in channel {name} now: type '/switch {name}' to talk there"
            )));
            printed.extend(Printed::elsewhere(&name, followed.waiting().await));
        }
        printed
    }

    /// Follows every channel of the session the user takes part in that is not followed yet, and
    /// answers those it followed.
    async fn follow_the_others(&mut self) -> &[Followed] {
        let before = self.followed.len();
        for channel in self.session.channels() {
            if self.followed(channel.id()).is_none() {
                let followed = Followed::new(channel, self.views.clone()).await;
                self.followed.extend(followed);
            }
        }
        &self.followed[before..]
    }

    /// Takes in what the channel `channel_id` showed (`Followed::take_in`), and answers what the
    /// terminal prints of it: all of the channel talked in; of another, what concerns the
    /// user (`Followed::concerns_user`), marked with the channel's name. Where the watch lagged or
    /// a run of the user's actor began, what waits for them is read anew (`Followed::catch_up`),
    /// and told where it was not known; where a run began or ended, whether they still take part
    /// (`unfollow_if_ended`).
    async fn take_in_shown(
        &mut self,
        channel_id: ChannelId,
        shown: Result<Shown, Lagged>,
    ) -> Vec<Printed> {
        let talked_in = self.talked_in == Some(channel_id);
        let Some(followed) = self.followed_mut(channel_id) else {
            return Vec::new();
        };
        let name = followed.name();
        let told = |printed: Vec<Printed>| match talked_in {
            true => printed,
            false => Printed::elsewhere(&name, printed),
        };
        match shown {
            Ok(Shown::Envelope(envelope)) => {
                let is_told = talked_in || followed.concerns_user(&envelope);
                let printed = followed.take_in(&envelope).await;
                if is_told {
                    told(printed)
                } else {
                    Vec::new()
                }
            }
            // What it showed between two runs never reached the user's actor; asked first
            // whether they still take part, as the channel stream of the REST server does.
            Ok(Shown::Started) => {
                let ended = self.unfollow_if_ended(channel_id).await;
                match self.followed_mut(channel_id) {
                    Some(followed) => told(followed.catch_up().await),
                    // Followed no more: what tells so.
                    None => ended,
                }
            }
            Ok(Shown::Ended) => self.unfollow_if_ended(channel_id).await,
            Err(Lagged(lost)) => {
                let mut printed = vec![Printed::Missed { events: lost }];
                printed.extend(followed.catch_up().await);
                told(printed)
            }
        }
    }

    /// Follows the channel `channel_id` no more if the user no longer takes part in it, as the
    /// views read it now (`Followed::ended`), and answers what tells so - with where the user
    /// could talk, if it was the channel talked in -; nothing if they still take part.
    async fn unfollow_if_ended(&mut self, channel_id: ChannelId) -> Vec<Printed> {
        let Some(followed) = self.followed(channel_id) else {
            return Vec::new();
        };
        if !followed.ended().await {
            return Vec::new();
        }
        let name = followed.name();
        self.followed.retain(|followed| followed.channel_id() != channel_id);
        let mut printed = vec![Printed::Notice(format!(
            "You no longer take part in channel {name}, or it was deleted"
        ))];
        if self.talked_in == Some(channel_id) {
            self.talked_in = None;
            printed.push(self.hint());
        }
        printed
    }

    /// What tells how the user talks in a channel, and in which they could: the channels they take
    /// part in.
    pub(crate) fn hint(&self) -> Printed {
        if self.followed.is_empty() {
            return Printed::Notice(
                "You take part in no channel of this session: type '/exit' to end".to_string(),
            );
        }
        let names: Vec<String> =
            self.followed.iter().map(|followed| followed.name().to_string()).collect();
        Printed::Notice(format!("Type '/switch <channel>' to talk in one of: {}", names.join(", ")))
    }
}

/// What the tests do with the channels past their own API: take in what the bus has yet to deliver
/// of the user's taking part.
#[cfg(test)]
impl Channels {
    /// Takes in what the event bus has yet to deliver of what a test did before
    /// (`EventSubscription::settled`), so that what it does next is told by its own events alone.
    async fn settled(&mut self) {
        self.session_events.settled().await;
        let me = self.views.context().caller_id;
        while let Some(event) = self.session_events.try_recv() {
            if changes_taking_part(&event, me) {
                self.take_in(Happened::TakingPart).await;
            }
        }
    }
}

/// What one of `followed` shows next, with its channel; never if there are none. Nothing is lost
/// if it is dropped before it completes.
async fn shown(followed: &mut [Followed]) -> (ChannelId, Result<Shown, Lagged>) {
    if followed.is_empty() {
        return future::pending().await;
    }
    let next = followed.iter_mut().map(|followed| {
        let channel_id = followed.channel_id();
        Box::pin(async move { (channel_id, followed.next().await) })
    });
    select_all(next).await.0
}

/// Completes where the channels the user `me` takes part in may have changed: `session_events`
/// tells so (`changes_taking_part`), or lost what it would have told; never once the event bus is
/// gone. Nothing is lost if it is dropped before it completes.
async fn taking_part(session_events: &mut EventSubscription, me: ActorId) {
    loop {
        match session_events.receiver().recv().await {
            Ok(event) if changes_taking_part(&event, me) => return,
            Ok(_) => {}
            Err(RecvError::Lagged(lost)) => {
                warn!("The terminal lost {lost} events of its session, and follows anew the channels its user takes part in");
                return;
            }
            Err(RecvError::Closed) => future::pending().await,
        }
    }
}

/// Whether `event` may add to the channels the user `me` takes part in: they joined one, or one
/// was restored. A leave needs no event: the channel shows the end of their actor's run, where
/// following reads anew whether it lists them (`Followed::ended`).
fn changes_taking_part(event: &GlobalEvent, me: ActorId) -> bool {
    let Some((_, change)) = event.about::<Channel>() else { return false };
    change.data::<ActorId>(JOINED) == Some(me) || matches!(change, EntityChange::Restored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::{Place, PlaceId};
    use crate::followed::testing::{
        an_agent_in, answered, approval_in, approval_waiting_in, from, message,
    };
    use crate::screen::testing::lines;
    use caelumora_domain::actor::{ActorEvent, Envelope, EventContext};
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::approval::{ApprovalRuleId, ApproverId};
    use caelumora_domain::channel::{HistoryAccess, ThreadId, LEFT};
    use caelumora_domain::inquiry::testing::make_asked_questions;
    use caelumora_domain::inquiry::Inquiry;
    use caelumora_domain::message::Message;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::user::UserId;
    use caelumora_domain::work::TurnId;
    use caelumora_kernel::channel::ChannelLoop;
    use caelumora_kernel::kernel::Kernel;
    use caelumora_kernel::session::testing::{
        owned_kernel, running_session_of_a_user, spec, test_kernel,
    };
    use caelumora_kernel::view::Viewer;
    use caelumora_security::confidentiality::ConfidentialityRules;
    use caelumora_security::SecurityContext;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time;

    /// A running session's channels as its owner follows them, with the session, the owner's
    /// context and the second user of the session: its first channel, `side` of the owner and the
    /// other user, and `theirs` of the other user alone.
    async fn followed() -> (Channels, Arc<SessionLoop>, SecurityContext, ActorId) {
        let kernel = test_kernel();
        let (session_loop, owner, other) = running_session_of_a_user(&kernel).await;
        let side = spec("side", vec![owner.caller_id, other]);
        session_loop.create_channel(&owner, side).await.expect("the owner creates it");
        let theirs = SecurityContext::new(other, session_loop.id(), Default::default());
        session_loop.create_channel(&theirs, spec("theirs", vec![])).await.expect("they create it");
        let views = kernel.views(Viewer::new(owner.clone()));
        let channels =
            Channels::new(Arc::clone(&session_loop), views, Arc::clone(kernel.event_bus()))
                .await
                .expect("the owner takes part");
        (channels, session_loop, owner, other)
    }

    /// A running session's channels as its owner follows them, who takes part in its first
    /// channel alone, with the session, the owner's context and the kernel.
    async fn alone() -> (Channels, Arc<SessionLoop>, SecurityContext, Arc<Kernel>) {
        let kernel = test_kernel();
        let (session_loop, owner, _) = running_session_of_a_user(&kernel).await;
        let views = kernel.views(Viewer::new(owner.clone()));
        let channels =
            Channels::new(Arc::clone(&session_loop), views, Arc::clone(kernel.event_bus()))
                .await
                .expect("the owner takes part");
        (channels, session_loop, owner, kernel)
    }

    /// The line that tells the user of `channels` how they talk in a channel (`Channels::hint`).
    fn hint(channels: &Channels) -> String {
        lines(&[channels.hint()]).join("\n")
    }

    /// What switching to the channel named `name` tells, as `/channel switch` does: the channel
    /// found by its name (`Channels::named`), and switched to - without one, where to talk.
    async fn switched(channels: &mut Channels, name: Option<&str>) -> Vec<String> {
        match channels.named(name) {
            Ok(channel_id) => lines(&channels.switch(channel_id).await),
            Err(printed) => lines(&printed),
        }
    }

    fn named(session_loop: &SessionLoop, name: &str) -> Arc<ChannelLoop> {
        session_loop.channel_named(name).expect("the channel runs")
    }

    /// What `channel` shows as `sender` sends `event` in it.
    fn envelope_shown(channel: &ChannelLoop, sender: ActorId, event: ActorEvent) -> Happened {
        Happened::Shown(channel.id(), Ok(Shown::Envelope(from(channel, sender, event))))
    }

    /// Takes in what happens next, until a channel showed something: the lines printed of it.
    async fn until_shown(channels: &mut Channels) -> Vec<String> {
        loop {
            let happened = channels.next().await;
            let was_shown = matches!(happened, Happened::Shown(..));
            let printed = lines(&channels.take_in(happened).await);
            if was_shown {
                return printed;
            }
        }
    }

    /// Takes in what happens next, until the user is told they take part in channel `name` now,
    /// within five seconds: the lines that tell so.
    async fn until_told(channels: &mut Channels, name: &str) -> Vec<String> {
        let told =
            format!("You take part in channel {name} now: type '/switch {name}' to talk there");
        let taken_in = async {
            loop {
                let happened = channels.next().await;
                let printed = lines(&channels.take_in(happened).await);
                if printed.contains(&told) {
                    return printed;
                }
            }
        };
        time::timeout(Duration::from_secs(5), taken_in).await.expect("told in time")
    }

    #[tokio::test]
    async fn every_channel_taken_part_in_is_followed_and_the_first_talked_in() {
        let (channels, session_loop, _, _) = followed().await;
        let first = session_loop.channels().into_iter().next().expect("the first channel");
        assert_eq!(channels.talked_in().map(|f| f.channel_id()), Some(first.id()));
        assert!(channels.followed(named(&session_loop, "side").id()).is_some());
        assert!(channels.followed(named(&session_loop, "theirs").id()).is_none(), "not theirs");
    }

    /// What a channel other than the first shows comes from the watches of all of them.
    #[tokio::test]
    async fn what_any_channel_followed_shows_comes_next() {
        let (mut channels, session_loop, _, other) = followed().await;
        let side = named(&session_loop, "side");
        let ActorId::User(user) = other else { unreachable!("a user") };
        let theirs = side.user_actor(user).expect("they take part");
        theirs.send_message(None, Some("hello".to_string()), None, Vec::new()).await.expect("said");
        let said = async {
            loop {
                if let Happened::Shown(channel_id, Ok(Shown::Envelope(envelope))) =
                    channels.next().await
                {
                    if let ActorEvent::CompleteMessageGenerated(message) = envelope.event {
                        return (channel_id, message.content);
                    }
                }
            }
        };
        let (channel_id, content) =
            time::timeout(Duration::from_secs(5), said).await.expect("shown in time");
        assert_eq!((channel_id, content.as_deref()), (side.id(), Some("hello")));
    }

    /// Of a channel not talked in, only what concerns the user is told, marked with its name;
    /// switched to, it shows again what still waits.
    #[tokio::test]
    async fn of_another_channel_only_what_concerns_the_user_is_told() {
        let (mut channels, session_loop, owner, other) = followed().await;
        let me = owner.caller_id;
        let side = named(&session_loop, "side");
        let agent_id = AgentId::new();
        let agent = ActorId::Agent(agent_id);

        let said = |text| ActorEvent::CompleteMessageGenerated(message(other, text));
        assert!(
            lines(&channels.take_in(envelope_shown(&side, other, said("hello"))).await).is_empty()
        );
        let mentioning = Message { addressees: vec![me], ..message(other, "@owner look") };
        let event = ActorEvent::CompleteMessageGenerated(mentioning);
        assert_eq!(
            lines(&channels.take_in(envelope_shown(&side, other, event)).await),
            ["In side: other: @owner look"]
        );
        let theirs = ActorEvent::InquiryPut {
            inquiry: Inquiry::Questions(make_asked_questions(
                side.session_id(),
                side.id(),
                agent_id,
                other,
            )),
            to: None,
        };
        assert!(lines(&channels.take_in(envelope_shown(&side, agent, theirs)).await).is_empty());
        let approval = approval_in(&side, agent_id);
        let id = approval.id;
        let event = ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval), to: None };
        let told = lines(&channels.take_in(envelope_shown(&side, agent, event)).await);
        assert_eq!(told.first(), Some(&format!("In side: Approval requested, id {}:", id.0)));

        let first = channels.talked_in().expect("talked in").channel_id();
        let main = session_loop.channel(first).expect("the first channel");
        let event = ActorEvent::CompleteMessageGenerated(message(other, "hello"));
        assert_eq!(
            lines(&channels.take_in(envelope_shown(&main, other, event)).await),
            ["other: hello"]
        );

        let switched = switched(&mut channels, Some("side")).await;
        assert_eq!(switched.first().map(String::as_str), Some("Talking in side now"));
        let approval_line = format!("Approval requested, id {}:", id.0);
        assert!(switched.contains(&approval_line), "what waits there: {switched:?}");
        assert_eq!(channels.talked_in().map(|f| f.channel_id()), Some(side.id()));
    }

    /// Issues 572, 615: what goes on is the session's name; the answers under way in the thread
    /// followed of the channel talked in; and every channel followed, marked where an agent is at
    /// work - in any of its threads - or something waits for the user, but the channel talked in,
    /// whose threads are marked instead, and which asks what waits itself.
    #[tokio::test]
    async fn what_goes_on_is_told_of_the_thread_followed_and_marked_of_the_other_places() {
        let (mut channels, session_loop, _, _) = followed().await;
        let first = channels.talked_in().expect("talked in").channel_id();
        let main = session_loop.channel(first).expect("the first channel");
        let side = named(&session_loop, "side");
        let place = |channel: &ChannelLoop, current, at_work, waits| Place {
            id: PlaceId::Channel(channel.id()),
            name: channel.name().to_string(),
            current,
            at_work,
            waits,
        };
        let line = || Place {
            id: PlaceId::Thread(ThreadId::line(main.id())),
            name: "line".to_string(),
            current: true,
            at_work: false,
            waits: false,
        };
        let activity = channels.activity();
        assert_eq!(activity.session, session_loop.name().to_string());
        assert!(activity.here.is_empty(), "nothing at work");
        assert_eq!(
            activity.channels,
            [place(&main, true, false, false), place(&side, false, false, false)]
        );
        assert_eq!(activity.threads, [line()], "the line of the channel talked in");

        let helper = ActorId::Agent(AgentId::new());
        let coder_id = AgentId::new();
        let coder = ActorId::Agent(coder_id);
        channels.take_in(started(&main, helper, ThreadId::line(main.id()))).await;
        channels.take_in(started(&side, coder, ThreadId::new())).await;
        for channel in [&side, &main] {
            let put = ActorEvent::InquiryPut {
                inquiry: Inquiry::Approval(approval_in(channel, coder_id)),
                to: None,
            };
            channels.take_in(envelope_shown(channel, coder, put)).await;
        }

        let activity = channels.activity();
        let here: Vec<_> = activity.here.iter().map(|answer| answer.agent).collect();
        assert_eq!(here, [helper]);
        assert_eq!(
            activity.channels,
            [place(&main, true, false, false), place(&side, false, true, true)],
            "where the user is, nothing marked; elsewhere, at work in another thread too"
        );
        assert_eq!(activity.threads, [line()], "the status line tells the line's answer");
    }

    /// What `channel` shows as `agent` begins to answer in `thread_id`.
    fn started(channel: &ChannelLoop, agent: ActorId, thread_id: ThreadId) -> Happened {
        let envelope = from(channel, agent, ActorEvent::ResponseStarted { turn_id: TurnId::new() });
        let envelope =
            Envelope { context: EventContext { thread_id, ..envelope.context }, ..envelope };
        Happened::Shown(channel.id(), Ok(Shown::Envelope(envelope)))
    }

    /// Issue 615: the threads open in a channel followed are kept as one opens, is delegated into -
    /// with the sub-agent it was delegated to - and closes.
    #[tokio::test]
    async fn the_threads_open_are_kept_with_whom_they_were_delegated_to() {
        use caelumora_domain::agent::testing::make_personality;
        use caelumora_domain::channel::Circle;
        use caelumora_kernel::channel::testing::given_from;
        use caelumora_kernel::channel::ThreadSpec;
        use caelumora_store::testing::stored_agent;
        let (mut channels, session_loop, owner, kernel) = alone().await;
        let channel_id = channels.talked_in().expect("talked in").channel_id();
        let channel = session_loop.channel(channel_id).expect("its first channel");
        // Not in the session yet: a closed thread takes in those it is founded with alone, and one
        // that owns them is closed with them.
        let stores = kernel.entity_stores();
        let personality = make_personality("helper");
        let agent = stored_agent(stores, "helper", personality, owner.caller_id).await.id;
        let agent = ActorId::Agent(agent);
        let ActorId::User(user) = owner.caller_id else { unreachable!("a user") };
        let line = ThreadId::line(channel_id);
        let origin = channel.at_the_line(user).await;
        let spec = ThreadSpec {
            circle: Circle::Closed,
            founders: vec![agent],
            owns_founders: true,
            ..ThreadSpec::new(origin)
        };
        let thread = channel.open_thread_by_procedure(&owner, spec).await.expect("opened");
        until_threads(&mut channels, &[(thread, "Thread")]).await;
        // In the footer as a thread, until it is delegated.
        let places = |channels: &Channels| -> Vec<(String, bool, bool)> {
            let threads = channels.activity().threads;
            threads.into_iter().map(|t| (t.name, t.current, t.at_work)).collect()
        };
        let place = |name: &str, current, at_work| (name.to_string(), current, at_work);
        assert_eq!(places(&channels), [place("line", true, false), place("thread", false, false)]);

        channel
            .delegate(
                &owner,
                thread,
                agent,
                "find it".to_string(),
                given_from(ThreadId::line(channel.id())),
                None,
            )
            .await
            .expect("delegated");
        until_threads(&mut channels, &[(thread, "Thread of helper")]).await;
        // Then by the agent it was delegated to, marked while one is at work there.
        channels.take_in(started(&channel, agent, thread)).await;
        assert_eq!(places(&channels), [place("line", true, false), place("helper", false, true)]);
        // Following it, it is where the user is, and the line is marked where one is at work.
        let followed = channels.talked_in_mut().expect("talked in");
        followed.follow(thread).await;
        channels.take_in(started(&channel, agent, line)).await;
        assert_eq!(places(&channels), [place("line", false, true), place("helper", true, false)]);

        assert!(channel.close_thread_by_procedure(&owner, thread).await.expect("closed"));
        until_threads(&mut channels, &[]).await;
    }

    /// Takes in what happens next, until the channel talked in keeps the threads `wanted` open,
    /// each with its title, within five seconds.
    async fn until_threads(channels: &mut Channels, wanted: &[(ThreadId, &str)]) {
        let kept = |channels: &Channels| -> Vec<(ThreadId, String)> {
            let threads = channels.talked_in().map(Followed::threads).unwrap_or_default();
            threads.iter().map(|thread| (thread.id, thread.title())).collect()
        };
        let wanted: Vec<(ThreadId, String)> =
            wanted.iter().map(|(id, title)| (*id, title.to_string())).collect();
        let taken_in = async {
            while kept(channels) != wanted {
                let happened = channels.next().await;
                channels.take_in(happened).await;
            }
        };
        let waited = time::timeout(Duration::from_secs(5), taken_in).await;
        assert!(waited.is_ok(), "kept {:?}, not {wanted:?}", kept(channels));
    }

    /// The end of an approval told of another channel is told as well, marked with its name:
    /// withdrawn, or answered by a rule of the user's (issue 566).
    #[tokio::test]
    async fn the_end_of_an_approval_in_another_channel_is_told() {
        let (mut channels, session_loop, owner, _) = followed().await;
        let me = owner.caller_id;
        let side = named(&session_loop, "side");
        let agent_id = AgentId::new();
        let agent = ActorId::Agent(agent_id);
        let approval = approval_in(&side, agent_id);
        let id = approval.id;
        channels
            .take_in(envelope_shown(
                &side,
                agent,
                ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval), to: None },
            ))
            .await;
        let approver = ActorId::Approver(ApproverId::new());
        let withdrawn =
            || envelope_shown(&side, approver, ActorEvent::InquiryClosed { id, shown_to: None });
        assert_eq!(
            lines(&channels.take_in(withdrawn()).await),
            [format!("In side: Approval {} withdrawn: the turn ended", id.0)]
        );
        assert!(lines(&channels.take_in(withdrawn()).await).is_empty(), "told once");

        let approval = approval_in(&side, agent_id);
        let id = approval.id;
        channels
            .take_in(envelope_shown(
                &side,
                agent,
                ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval), to: None },
            ))
            .await;
        let by_rule = answered(me, id, Some(ApprovalRuleId::new()));
        assert_eq!(
            lines(&channels.take_in(envelope_shown(&side, me, by_rule)).await),
            [format!("In side: Approval {} answered by your rule", id.0)]
        );
        assert!(channels.awaiting(id).is_none(), "no longer pending");
    }

    /// At its start the terminal tells the channel it talks in, as a switch to it does, and where
    /// the user could switch to - only if they take part in another (issue 566).
    #[tokio::test]
    async fn the_opening_tells_the_channel_talked_in_and_the_others() {
        let (mut channels, _, _, _) = followed().await;
        let name = channels.talked_in().expect("talked in").name().to_string();
        let opening = lines(&channels.opening().await);
        let talking_in = switched(&mut channels, Some(&name)).await;
        assert_eq!(opening[..opening.len() - 1], talking_in[..], "as a switch to it tells");
        assert_eq!(opening.last(), Some(&hint(&channels)), "{opening:?}");
        assert!(hint(&channels).contains("side"), "the other channel");

        let (mut alone, _, _, _) = alone().await;
        let name = alone.talked_in().expect("talked in").name().to_string();
        let opening = lines(&alone.opening().await);
        assert_eq!(opening, switched(&mut alone, Some(&name)).await, "no other channel");
        assert_eq!(opening.first(), Some(&format!("Talking in {name} now")));
    }

    /// What waits for the user in a channel other than the one talked in is told at the start,
    /// marked with its name, before where they could switch to (issue 565).
    #[tokio::test]
    async fn the_opening_tells_what_waits_in_the_others() {
        let kernel = test_kernel();
        let (session_loop, owner, _) = running_session_of_a_user(&kernel).await;
        let side = spec("side", vec![owner.caller_id]);
        let side = session_loop.create_channel(&owner, side).await.expect("the owner creates it");
        let agent_id = an_agent_in(&kernel, &session_loop, &owner, side.id()).await;
        let id = approval_waiting_in(&kernel, &side, agent_id).await;
        let views = kernel.views(Viewer::new(owner));
        let mut channels =
            Channels::new(Arc::clone(&session_loop), views, Arc::clone(kernel.event_bus()))
                .await
                .expect("the owner takes part");
        assert_ne!(channels.talked_in().map(Followed::channel_id), Some(side.id()), "another");

        let opening = lines(&channels.opening().await);
        let approval_line = format!("In side: Approval requested, id {}:", id.0);
        assert!(opening.contains(&approval_line), "{opening:?}");
        assert_eq!(opening.last(), Some(&hint(&channels)), "{opening:?}");
    }

    /// Where the watch of another channel lagged, or a run of the user's actor there began, what
    /// waits for them is read anew and told where it was not known, marked with its name; one that
    /// ended meanwhile is no longer pending (issue 565). Where a run began of a user who no longer
    /// takes part, only that is told.
    #[tokio::test]
    async fn what_was_missed_in_another_channel_is_caught_up() {
        let kernel = test_kernel();
        let (session_loop, owner, _) = running_session_of_a_user(&kernel).await;
        let side = spec("side", vec![owner.caller_id]);
        let side = session_loop.create_channel(&owner, side).await.expect("the owner creates it");
        let agent_id = an_agent_in(&kernel, &session_loop, &owner, side.id()).await;
        let views = kernel.views(Viewer::new(owner.clone()));
        let mut channels =
            Channels::new(Arc::clone(&session_loop), views, Arc::clone(kernel.event_bus()))
                .await
                .expect("the owner takes part");
        let requested = |id: InquiryId| format!("In side: Approval requested, id {}:", id.0);

        let first = approval_waiting_in(&kernel, &side, agent_id).await;
        let lost = lines(&channels.take_in(Happened::Shown(side.id(), Err(Lagged(3)))).await);
        assert_eq!(
            lost.first().map(String::as_str),
            Some("In side: 3 events of this channel missed.")
        );
        assert!(lost.contains(&requested(first)), "{lost:?}");
        let started = Happened::Shown(side.id(), Ok(Shown::Started));
        assert!(lines(&channels.take_in(started).await).is_empty(), "known already");

        let second = approval_waiting_in(&kernel, &side, agent_id).await;
        let started = Happened::Shown(side.id(), Ok(Shown::Started));
        let told = lines(&channels.take_in(started).await);
        assert!(told.contains(&requested(second)) && !told.contains(&requested(first)), "{told:?}");
        assert!(channels.awaiting(first).is_none(), "ended meanwhile");
        assert_eq!(channels.awaiting(second).map(Followed::channel_id), Some(side.id()));

        approval_waiting_in(&kernel, &side, agent_id).await;
        assert!(session_loop.delete_channel(&owner, side.id()).await.unwrap());
        let started = Happened::Shown(side.id(), Ok(Shown::Started));
        assert_eq!(
            lines(&channels.take_in(started).await),
            ["You no longer take part in channel side, or it was deleted"]
        );
    }

    #[tokio::test]
    async fn only_a_channel_taken_part_in_is_switched_to() {
        let (mut channels, _, _, _) = followed().await;
        let talked_in = channels.talked_in().map(|f| f.channel_id());
        let refused = switched(&mut channels, Some("theirs")).await;
        assert_eq!(
            refused.first().map(String::as_str),
            Some("You take part in no channel 'theirs'")
        );
        assert!(refused.last().is_some_and(|hint| hint.contains("side")), "{refused:?}");
        assert_eq!(channels.talked_in().map(|f| f.channel_id()), talked_in, "unchanged");
        assert_eq!(
            switched(&mut channels, None).await,
            [hint(&channels)],
            "where the user could talk"
        );
        let left = lines(&channels.switch(ChannelId::new()).await);
        assert_eq!(left, ["You no longer take part in that channel".to_string(), hint(&channels)]);
        assert_eq!(channels.talked_in().map(|f| f.channel_id()), talked_in, "unchanged");
    }

    /// An approval and questions are found in whichever channel they wait.
    #[tokio::test]
    async fn approvals_and_questions_are_found_in_whichever_channel() {
        let (mut channels, session_loop, owner, _) = followed().await;
        let side = named(&session_loop, "side");
        let agent_id = AgentId::new();
        let agent = ActorId::Agent(agent_id);
        let approval = approval_in(&side, agent_id);
        let id = approval.id;
        channels
            .take_in(envelope_shown(
                &side,
                agent,
                ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval), to: None },
            ))
            .await;
        let questions =
            make_asked_questions(side.session_id(), side.id(), agent_id, owner.caller_id);
        let question_id = questions.id;
        let put = ActorEvent::InquiryPut { inquiry: Inquiry::Questions(questions), to: None };
        let asked = from(&side, agent, put);
        let actor = channels.followed(side.id()).and_then(Followed::actor).expect("it runs");
        // As the channel routes it: the user's actor keeps it as open, and shows it.
        actor.take_in_as_routed(asked).await;
        until_shown(&mut channels).await;

        assert_eq!(channels.awaiting(id).map(|f| f.channel_id()), Some(side.id()));
        let pending: Vec<_> = channels.pending_approvals().map(|approval| approval.id).collect();
        assert_eq!(pending, [id]);
        let to_answer: Vec<_> =
            channels.questions_to_answer().map(|(f, asked)| (f.channel_id(), asked.id)).collect();
        assert_eq!(to_answer, [(side.id(), question_id)], "in another channel");
    }

    /// A channel the user no longer takes part in is followed no more, and told so; if it was the
    /// one talked in, the user is told where they could talk.
    #[tokio::test]
    async fn a_channel_that_ends_is_followed_no_more() {
        let (mut channels, session_loop, owner, _) = followed().await;
        let side = named(&session_loop, "side");
        assert!(
            lines(&channels.take_in(Happened::Shown(side.id(), Ok(Shown::Ended))).await).is_empty(),
            "still taking part"
        );
        assert!(session_loop.delete_channel(&owner, side.id()).await.unwrap());
        assert_eq!(
            lines(&channels.take_in(Happened::Shown(side.id(), Ok(Shown::Ended))).await),
            ["You no longer take part in channel side, or it was deleted"]
        );
        assert!(channels.followed(side.id()).is_none());

        let first = channels.talked_in().expect("talked in").channel_id();
        assert!(session_loop.delete_channel(&owner, first).await.unwrap());
        let told = lines(&channels.take_in(Happened::Shown(first, Ok(Shown::Ended))).await);
        assert_eq!(told.len(), 2, "{told:?}");
        assert!(channels.talked_in().is_none(), "talking in none");
        assert_eq!(told.last(), Some(&hint(&channels)));
    }

    /// A channel another adds the user to meanwhile is followed, and told how to talk there,
    /// without a switch to it: the user learns of it from the event bus, in their own name, under
    /// the ownership policy.
    #[tokio::test]
    async fn a_channel_the_user_is_added_to_meanwhile_is_followed() {
        let kernel = owned_kernel(ConfidentialityRules::default());
        let (session_loop, owner, other) = running_session_of_a_user(&kernel).await;
        let side = spec("side", vec![owner.caller_id, other]);
        session_loop.create_channel(&owner, side).await.expect("the owner creates it");
        let late = spec("late", vec![owner.caller_id]);
        let late = session_loop.create_channel(&owner, late).await.expect("the owner creates it");
        let theirs = SecurityContext::new(other, session_loop.id(), Default::default());
        let views = kernel.views(Viewer::new(theirs));
        let mut channels =
            Channels::new(Arc::clone(&session_loop), views, Arc::clone(kernel.event_bus()))
                .await
                .expect("they take part");
        assert!(channels.followed(late.id()).is_none(), "not theirs yet");
        channels.settled().await;
        assert!(channels.followed(late.id()).is_none(), "still not theirs");

        let into = Some((late.id(), HistoryAccess::All));
        session_loop.add_participant(&owner, other, into).await.expect("the owner adds them");
        let talked_in = channels.talked_in().map(|f| f.channel_id());
        until_told(&mut channels, "late").await;
        assert!(channels.followed(late.id()).is_some());
        assert_eq!(channels.talked_in().map(|f| f.channel_id()), talked_in, "no switch");
    }

    /// What waits for the user in a channel they join meanwhile is told with the join, marked with
    /// the channel's name, and found where it waits (issue 565).
    #[tokio::test]
    async fn what_waits_in_a_channel_joined_meanwhile_is_told() {
        let kernel = test_kernel();
        let (session_loop, owner, other) = running_session_of_a_user(&kernel).await;
        let late = spec("late", vec![owner.caller_id]);
        let late = session_loop.create_channel(&owner, late).await.expect("the owner creates it");
        let agent_id = an_agent_in(&kernel, &session_loop, &owner, late.id()).await;
        let id = approval_waiting_in(&kernel, &late, agent_id).await;
        let theirs = SecurityContext::new(other, session_loop.id(), Default::default());
        let views = kernel.views(Viewer::new(theirs));
        let mut channels =
            Channels::new(Arc::clone(&session_loop), views, Arc::clone(kernel.event_bus()))
                .await
                .expect("they take part");
        channels.settled().await;
        assert!(channels.awaiting(id).is_none(), "not followed yet");

        let into = Some((late.id(), HistoryAccess::All));
        session_loop.add_participant(&owner, other, into).await.expect("the owner adds them");
        let told = until_told(&mut channels, "late").await;
        let approval_line = format!("In late: Approval requested, id {}:", id.0);
        assert!(told.contains(&approval_line), "{told:?}");
        assert_eq!(channels.awaiting(id).map(Followed::channel_id), Some(late.id()));
    }

    /// What may add to the channels the user takes part in: their own join and a channel
    /// restored; not another's join, nor a leave, which the end of a run shows.
    #[test]
    fn the_users_own_joins_and_restored_channels_count() {
        let (me, another) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let at = (SessionId::new(), ChannelId::new());
        let event = |name, who: ActorId| GlobalEvent::custom::<Channel>(&at, name, &who);
        assert!(changes_taking_part(&event(JOINED, me), me));
        assert!(changes_taking_part(&GlobalEvent::restored::<Channel>(&at), me));
        assert!(!changes_taking_part(&event(JOINED, another), me), "another's join");
        assert!(!changes_taking_part(&event(LEFT, me), me), "their own leave");
    }

    /// A channel restored that the user takes part in is followed again, as one joined: the user
    /// learns of it from the event bus.
    #[tokio::test]
    async fn a_channel_restored_is_followed_again() {
        let (mut channels, session_loop, owner, _) = followed().await;
        let side = named(&session_loop, "side");
        assert!(session_loop.delete_channel(&owner, side.id()).await.unwrap());
        channels.take_in(Happened::Shown(side.id(), Ok(Shown::Ended))).await;
        assert!(channels.followed(side.id()).is_none(), "followed no more");
        channels.settled().await;

        session_loop.restore_channel(&owner, side.id()).await.expect("the owner restores it");
        until_told(&mut channels, "side").await;
        assert!(channels.followed(side.id()).is_some());
    }

    /// Following anew drops a channel the user no longer takes part in.
    #[tokio::test]
    async fn following_anew_drops_a_channel_the_user_left() {
        let (mut channels, session_loop, owner, _) = followed().await;
        let side = named(&session_loop, "side");
        assert!(
            lines(&channels.take_in(Happened::TakingPart).await).is_empty(),
            "still taking part"
        );
        side.remove_participant(&owner, owner.caller_id).await.expect("they may be removed");
        assert_eq!(
            lines(&channels.take_in(Happened::TakingPart).await),
            ["You no longer take part in channel side, or it was deleted"]
        );
        assert!(channels.followed(side.id()).is_none());
    }

    /// A loss on the event bus is made up for by following anew: a channel made with the user in
    /// it while the bus lost the announcement is followed all the same.
    #[tokio::test]
    async fn a_loss_on_the_bus_follows_anew() {
        let (mut channels, session_loop, owner, kernel) = alone().await;
        channels.settled().await;

        let late = spec("late", vec![owner.caller_id]);
        let late = session_loop.create_channel(&owner, late).await.expect("the owner creates it");
        let main = (session_loop.id(), channels.talked_in().expect("one talked in").channel_id());
        let busy = GlobalEvent::custom::<Channel>(&main, LEFT, &ActorId::Agent(AgentId::new()));
        kernel.event_bus().publish_past_capacity(&busy);
        kernel.event_bus().subscribe_all().settled().await;
        assert!(channels.followed(late.id()).is_none(), "not followed yet");

        until_told(&mut channels, "late").await;
        assert!(channels.followed(late.id()).is_some());
    }

    /// Following anew follows every channel the user takes part in that is not followed yet, and
    /// none twice.
    #[tokio::test]
    async fn following_anew_follows_only_what_is_not_followed() {
        let (mut channels, session_loop, owner, _) = followed().await;
        assert!(
            lines(&channels.take_in(Happened::TakingPart).await).is_empty(),
            "every one followed"
        );
        let late = spec("late", vec![owner.caller_id]);
        let late = session_loop.create_channel(&owner, late).await.expect("the owner creates it");
        assert_eq!(
            lines(&channels.take_in(Happened::TakingPart).await).len(),
            1,
            "the one not followed"
        );
        assert!(channels.followed(late.id()).is_some());
    }
}
