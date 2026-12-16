//! The rule of reaching (issues 133, 164, 264, 304): how a viewer reads a channel
//! (`channel_reading`, by a `ReadingBasis`), what may be copied into an agent's place, and what an
//! edge leads to wherever it points - there, gone, or never there (`Reached`); and, no edge, the
//! privacy a session has now, by which an agent's memory of another session is recalled.

use super::{ChannelView, SessionView, Views};
use caelumora_api::reader::{ViewError, ViewResult};
use caelumora_domain::channel::{Channel, ChannelId};
use caelumora_domain::confidentiality::{Place, Reading};
use caelumora_domain::privacy::SessionPrivacy;
use caelumora_domain::removal::Removal;
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::StoreResultExt;
use caelumora_security::confidentiality::ConfidentialityQuestions;
use caelumora_security::{AccessQuestions, Policies, SecurityContext, Verb};
use caelumora_store::Deleted;
use std::fmt::Debug;
use std::sync::Arc;

impl Views {
    /// The channel `channel` of session `session`, wherever it is - what a
    /// `KnowledgeRef` points to (issue 164), or where an artifact's version
    /// was published:
    /// there, if the viewer may read it (as `channel` reaches it); gone, if
    /// it or its session was deleted
    /// and the viewer could read it were it there (`GetSession` on its
    /// stored attributes; a channel reached as a live one is, issue 304),
    /// with who deleted it and when; never there otherwise - so nothing can
    /// be probed.
    ///
    /// # Errors
    /// `Failed` if reaching it failed.
    pub async fn channel_of(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> ViewResult<Reached<ChannelView>> {
        let session_view = match self.session(session).await {
            Ok(session_view) => session_view,
            Err(ViewError::NotFound { .. }) => return self.gone_session(session).await,
            Err(e) => return Err(e),
        };
        match session_view.channel(channel).await {
            Ok(channel) => Ok(Reached::There(channel)),
            Err(ViewError::ChannelNotFound { .. }) => {
                self.gone_channel(&session_view, channel).await
            }
            Err(e) => Err(e),
        }
    }

    /// Whether session `id` was deleted and the viewer could read it were
    /// it there.
    async fn gone_session<T>(&self, id: SessionId) -> ViewResult<Reached<T>> {
        let deleted = self
            .stores
            .sessions
            .get_deleted(&SecurityContext::system(), id)
            .await
            .optional()
            .map_err(|e| ViewError::failed(e, format!("looking up session {id}")))?;
        Ok(match deleted {
            Some(Deleted { entity: session, removal })
                if self
                    .policies
                    .access_policy()
                    .may::<Session>(self.viewer.context(), Verb::Get, &session.security_attributes)
                    .await =>
            {
                Reached::Gone(removal)
            }
            _ => Reached::Never,
        })
    }

    /// Whether channel `id` of `session` was deleted and the viewer could read it were it there:
    /// reached as a live channel is (`SessionView::reached`, issues 304, 655) - one of which
    /// nothing was released to a viewer not cleared for it is never there, as a live one would be
    /// not found.
    async fn gone_channel<T>(
        &self,
        session: &SessionView,
        id: ChannelId,
    ) -> ViewResult<Reached<T>> {
        let deleted = self
            .stores
            .channels
            .get_deleted(&SecurityContext::system(), id)
            .await
            .optional()
            .map_err(|e| ViewError::failed(e, format!("looking up channel {id}")))?;
        Ok(match deleted {
            Some(Deleted { entity: channel, removal }) if channel.session_id == session.id() => {
                match session.reached(Arc::new(channel), None).await? {
                    Some(_) => Reached::Gone(removal),
                    None => Reached::Never,
                }
            }
            _ => Reached::Never,
        })
    }

    /// Whether what `from` holds may be copied into the viewer's place
    /// (`ConfidentialityQuestions::may_copy_information`, issues 133, 264, 304): an agent reading
    /// entry by entry. A viewer without a place - a user - copies nothing anywhere, however far
    /// they read by their clearance (issue 655), so nothing may be copied for them so.
    pub fn may_copy_from(&self, from: &Place) -> bool {
        let Some(into) = &self.viewer.from else { return false };
        self.policies.confidentiality().may_copy_information(self.viewer.context(), from, into)
    }

    /// The session `id` as privacy sees it now, or `None` if there is no such session any more
    /// (issue 134). Not an edge: looked up in the kernel's name, for what an agent may recall of
    /// its memory from another session - the kernel is asked to enforce what that session's people
    /// agreed to, and nothing else of it reaches the viewer. Changes to a session are stored before
    /// they take effect, so the stored one is the current one, running or not.
    ///
    /// # Errors
    /// `Failed` if it cannot be looked up.
    pub async fn privacy_of(&self, id: SessionId) -> ViewResult<Option<SessionPrivacy>> {
        let session = self
            .stores
            .sessions
            .get(&SecurityContext::system(), id)
            .await
            .optional()
            .map_err(|e| ViewError::failed(e, format!("looking up session {id}")))?;
        Ok(session.as_ref().map(SessionPrivacy::of))
    }
}

/// How someone reads a channel (issue 133): an agent from its own place -
/// its channel, the classification it reads at, its session's privacy -,
/// a user by what the roles of their context clear them for.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ReadingBasis<'a> {
    From(&'a Place),
    Cleared,
}

impl<'a> ReadingBasis<'a> {
    /// Reading from `from`, for whoever reads from a place as an agent does, and by clearance
    /// otherwise: the one rule by which the basis of a reading is chosen.
    pub(crate) fn of(from: Option<&'a Place>) -> Self {
        from.map_or(Self::Cleared, Self::From)
    }
}

/// How `context` may read the channel with `channel` attributes, which lies `at` its place (issues
/// 133, 264, 296, 304, 655): not at all if it may not read it (`GetChannel`, the `AccessPolicy`'s).
/// Beyond that, as the `ConfidentialityPolicy` decides, by one rule for every reader: whoever reads
/// within a bound that admits the channel's classification reads it as a whole, and otherwise what
/// of it the bound admits (`Reading`, issue 421), entry by entry - a release holds for every
/// reader. The basis chooses the bound: an agent reading from its place reads what may be copied
/// into that place, a user what they are cleared for. What the views reach a channel by, and -
/// read as a whole - what an operation in a channel asks before it acts there (`reaches`).
pub(crate) async fn channel_reading(
    policies: &Policies,
    context: &SecurityContext,
    channel: &SecurityAttributes,
    at: &Place,
    basis: ReadingBasis<'_>,
) -> Option<Reading> {
    if !policies.access_policy().may::<Channel>(context, Verb::Get, channel).await {
        return None;
    }
    let confidentiality = policies.confidentiality();
    let bound = match basis {
        ReadingBasis::From(from) => {
            confidentiality.copyable_information(context, at.channel, &at.session, from)
        }
        ReadingBasis::Cleared => confidentiality.cleared_reading(context),
    };
    Some(match bound.admits(&at.classification, confidentiality.compartments()) {
        true => Reading::Whole,
        false => bound,
    })
}

/// Where an edge leads (issue 164): to what is there, to what was there and
/// was deleted - by whom and when - or, as far as the viewer may know, to
/// nothing that ever was.
#[derive(Debug)]
pub enum Reached<T> {
    There(T),
    Gone(Removal),
    Never,
}

impl<T> Reached<T> {
    /// What is there, if it is.
    pub fn there(self) -> Option<T> {
        match self {
            Reached::There(value) => Some(value),
            Reached::Gone(_) | Reached::Never => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::ChannelLoop;
    use crate::session::testing::*;
    use crate::session::{ChannelSpec, SessionError};
    use crate::view::testing::*;
    use crate::view::Viewer;
    use caelumora_api::error::AttachmentError;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::actor::{EventContext, Rejection};
    use caelumora_domain::channel::testing::main_channel;
    use caelumora_domain::channel::{Channel, ChannelState, Participant};
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::history::{Audience, HistoryPage, Recorded};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageRole;
    use caelumora_domain::security::{Grant, SecurityAttributes, Subject};
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::turn::GivenUpReason;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::Name;
    use caelumora_domain::work::TurnId;
    use caelumora_security::confidentiality::ConfidentialityRules;
    use caelumora_store::testing::record_users;
    use std::sync::Arc;

    /// An agent reads another channel of its session only where its owner
    /// may read it or it takes part in it itself (issue 264): bob's agent,
    /// which left alice's channel "hers", does not reach it from "team" -
    /// though what it holds is classified as "team" is - but still knows
    /// that it took part there, through itself (`channels_taken_part_in`).
    #[tokio::test]
    async fn an_agent_does_not_reach_a_channel_its_owner_may_not_read_but_knows_what_it_wrote_there(
    ) {
        use caelumora_domain::channel::FormerParticipant;
        use caelumora_domain::message::{Message, MessageId};
        use caelumora_domain::privacy::SessionPrivacy;
        use caelumora_domain::removal::Removal;

        let kernel = owned_kernel(Default::default());

        let stores = kernel.entity_stores();
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let helper = an_agent_of(stores, ActorId::User(bob.id)).await;
        let mut session = make_session("shared", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice, &bob]).await;
        session.participants.push(Participant::Agent(helper.id));
        let template = main_channel(&session);
        let team = like(&template, "team");
        let hers = Channel {
            id: ChannelId::new(),
            name: Name::new("hers").unwrap(),
            participants: vec![Participant::User(alice.id)],
            security_attributes: SecurityAttributes::owned_by(ActorId::User(alice.id)),
            former: vec![FormerParticipant {
                participant: Participant::Agent(helper.id),
                left: Removal::now(ActorId::User(alice.id)),
            }],
            ..template.clone()
        };
        session.channels = vec![team.id, hers.id];
        let session = stored(&kernel, session, &mut [team.clone(), hers.clone()]).await;
        // Classified as team is: the flow rule alone would let team read it all.
        let mut state = kernel.state_store().get::<ChannelState>(hers.id).await.unwrap().unwrap();
        state.extend(
            &EventContext::new(hers.session_id, hers.id, ActorId::None, String::new()),
            vec![Message {
                content: Some("hers alone".to_string()),
                classification: hers.classification.clone(),
                ..make_message(MessageId::new())
            }],
        );
        kernel.state_store().put(hers.id, &mut state).await.unwrap();

        let context = SecurityContext::new(ActorId::User(bob.id), session.id, team.id).next(
            ActorId::Agent(helper.id),
            ActorId::User(bob.id),
            ActorId::User(bob.id),
        );
        let from = Place {
            channel: team.id,
            classification: team.classification.clone(),
            session: SessionPrivacy::of(&session),
        };
        let from_team =
            kernel.views(Viewer::from_place(context, from)).session(session.id).await.unwrap();
        let names: Vec<String> =
            from_team.channels().await.iter().map(|c| c.name().to_string()).collect();
        assert_eq!(names, ["team"], "not hers, as a whole nor entry by entry");
        assert!(
            matches!(from_team.channel_named("hers").await, Err(ViewError::NoChannelNamed(_))),
            "not reached at all: it answers as absent"
        );
        assert!(
            matches!(from_team.channel(hers.id).await, Err(ViewError::ChannelNotFound { .. })),
            "also by its id"
        );
        let known: Vec<String> = from_team
            .channels_taken_part_in(ActorId::Agent(helper.id))
            .await
            .iter()
            .map(|channel| channel.name.to_string())
            .collect();
        assert_eq!(known, ["team", "hers"], "but knows where it took part, through itself");
    }

    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    async fn an_agent_reads_another_channel_as_a_whole_by_their_classifications_or_what_was_released_to_it(
    ) {
        use caelumora_domain::actor::{ActorEvent, Envelope, EventContext};
        use caelumora_domain::confidentiality::{Compartment, Compartments, Confidentiality};
        use caelumora_domain::content::testing::make_content_ref;
        use caelumora_domain::content::ContentRef;
        use caelumora_domain::message::{Message, MessageId};
        use caelumora_domain::privacy::SessionPrivacy;

        let compartments = Compartments::new([(Compartment::new("hr"), vec![])]).unwrap();
        let kernel = owned_kernel(ConfidentialityRules::new(compartments));
        let stores = kernel.entity_stores();
        let alice = make_user("alice");
        let helper = an_agent_of(stores, ActorId::User(alice.id)).await;
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        session.participants.push(Participant::Agent(helper.id));
        let template = main_channel(&session);
        session.channels.clear();
        let classified = |level, compartments: &[&str]| {
            Classification::new(level, compartments.iter().map(|c| Compartment::new(*c))).unwrap()
        };
        let mut channel_of = |name: &str, classification: Classification| {
            let channel = Channel { classification, ..like(&template, name) };
            session.channels.push(channel.id);
            channel
        };
        let public = channel_of("public", classified(Confidentiality::Public, &[]));
        let team = channel_of("team", classified(Confidentiality::Internal, &[]));
        let secret = channel_of("secret", classified(Confidentiality::Confidential, &[]));
        let hr = channel_of("hr", classified(Confidentiality::Internal, &["hr"]));
        let session = stored(
            &kernel,
            session,
            &mut [public.clone(), team.clone(), secret.clone(), hr.clone()],
        )
        .await;

        // What is said and done in a channel, recorded in its line (issue 557), as the channel
        // records it.
        let in_line = |channel: &Channel, sender: ActorId, event: ActorEvent| {
            let context = EventContext::new(channel.session_id, channel.id, sender, String::new());
            Recorded::of(&Envelope::new(context, event), sender, Audience::Everybody)
                .expect("it is recorded")
        };
        let hers = ActorId::User(alice.id);
        // Said in secret: one released to everyone.
        let said = |t: &str, classification: &Classification| Message {
            content: Some(t.to_string()),
            classification: classification.clone(),
            ..make_message(MessageId::new())
        };
        let mut state = kernel.state_store().get::<ChannelState>(secret.id).await.unwrap().unwrap();
        let plan = said("the plan", &secret.classification);
        // Attached to what was released, each with its own label (issue 282) - kept nowhere.
        let attached = |name: &str, classification: &Classification| ContentRef {
            classification: classification.clone(),
            storage: "nowhere".to_string(),
            ..make_content_ref(name, b"")
        };
        let agenda = attached("agenda.txt", &public.classification);
        let minutes = attached("minutes.txt", &secret.classification);
        let date = Message {
            attachments: vec![agenda.clone(), minutes.clone()],
            ..said("the date", &public.classification)
        };
        for message in [plan.clone(), date.clone()] {
            let message = Message { sender_id: hers, ..message };
            let said = ActorEvent::CompleteMessageGenerated(message);
            state.enter(in_line(&secret, hers, said));
        }
        let ended = ActorEvent::TurnGivenUp { turn_id: TurnId::new(), reason: GivenUpReason::Left };
        state.enter(in_line(&secret, ActorId::Agent(helper.id), ended));
        kernel.state_store().put(secret.id, &mut state).await.unwrap();
        let mut state = kernel.state_store().get::<ChannelState>(team.id).await.unwrap().unwrap();
        let message = Message { sender_id: hers, ..said("internal", &team.classification) };
        state.enter(in_line(&team, hers, ActorEvent::CompleteMessageGenerated(message)));
        kernel.state_store().put(team.id, &mut state).await.unwrap();

        // The agent, reading from one of its channels, as its components do.
        let reading_from = |channel: &Channel| {
            let context = SecurityContext::new(ActorId::User(alice.id), session.id, channel.id)
                .next(ActorId::Agent(helper.id), ActorId::User(alice.id), ActorId::User(alice.id));
            let from = Place {
                channel: channel.id,
                classification: channel.classification.clone(),
                session: SessionPrivacy::of(&session),
            };
            Viewer::from_place(context, from)
        };
        let names = |channels: Vec<ChannelView>| {
            channels.iter().map(|c| c.name().to_string()).collect::<Vec<_>>()
        };
        let texts = |page: HistoryPage| {
            messages(&page).iter().filter_map(|m| m.content.clone()).collect::<Vec<_>>()
        };

        let from_team = kernel.views(reading_from(&team)).session(session.id).await.unwrap();
        let listed = from_team.channels().await;
        let whole_ones: Vec<ChannelView> =
            listed.iter().filter(|c| *c.reading() == Reading::Whole).cloned().collect();
        assert_eq!(names(whole_ones), ["public", "team"], "as a whole: what is public, and itself");
        assert_eq!(
            names(listed),
            ["public", "team", "secret"],
            "the rest entry by entry - but HR's, of which nothing was released (issue 655)"
        );
        let secret_from_team =
            from_team.channel_named("secret").await.expect("reachable for what was released");
        let released = whole(&secret_from_team).await.unwrap();
        assert_eq!(released.items.len(), 1, "nothing of how turns ended: it would tell of work whose messages are not released (issue 258)");
        assert_eq!(texts(released), ["the date"]);
        let page = secret_from_team.history_page(None, 10).await.unwrap();
        assert_eq!(
            page.events()
                .filter_map(ActorEvent::said)
                .filter_map(|m| m.content.as_deref())
                .collect::<Vec<_>>(),
            ["the date"],
            "a page of what was released (issue 218)"
        );
        assert!(
            matches!(
                secret_from_team.message(plan.id).await,
                Err(ViewError::MessageNotFound { .. })
            ),
            "what was not released is not found"
        );
        assert!(
            matches!(
                secret_from_team.attachment(date.id, minutes.id).await,
                Err(ViewError::Attachment(AttachmentError::NotFound(_)))
            ),
            "not released by its own label, though its message is"
        );
        assert_eq!(
            secret_from_team.attachment(date.id, agenda.id).await.unwrap(),
            agenda,
            "released"
        );
        assert!(
            matches!(
                secret_from_team.attachment_content(date.id, agenda.id).await,
                Err(ViewError::Attachment(AttachmentError::StorageGone(_)))
            ),
            "and read from its storage"
        );
        let whole_secret = kernel
            .views(Viewer::new(SecurityContext::new(
                ActorId::User(alice.id),
                session.id,
                secret.id,
            )))
            .channel(session.id, secret.id)
            .await
            .unwrap();
        assert_eq!(
            whole_secret.attachment(date.id, minutes.id).await.unwrap(),
            minutes,
            "read as a whole: every one"
        );
        assert!(
            matches!(
                secret_from_team.participant(ActorId::Agent(helper.id)).await,
                Err(ViewError::ParticipantNotFound { .. })
            ),
            "no participant shown, read entry by entry (issue 655)"
        );
        assert!(
            secret_from_team.participants().await.is_empty()
                && secret_from_team.summary().is_none(),
            "nor anything else it holds"
        );
        assert!(
            matches!(
                from_team.channel_named("hr").await,
                Err(ViewError::NoChannelNamed(name)) if name == "hr"
            ),
            "nothing released: as if it did not exist"
        );
        assert!(
            matches!(from_team.channel(hr.id).await, Err(ViewError::ChannelNotFound { .. })),
            "also by its id"
        );
        assert!(matches!(from_team.channel_named("nope").await, Err(ViewError::NoChannelNamed(_))));

        let from_secret = kernel.views(reading_from(&secret)).session(session.id).await.unwrap();
        assert_eq!(
            names(from_secret.channels().await),
            ["public", "team", "secret"],
            "confidential reads internal; HR's never a general channel"
        );
        assert_eq!(
            texts(whole(&from_secret.channel_named("team").await.unwrap()).await.unwrap()),
            ["internal"]
        );
        let itself = from_secret.channel(secret.id).await.unwrap();
        let history = whole(&itself).await.unwrap();
        assert_eq!(
            history.items.len(),
            4,
            "its participant's join, its messages, and how its turns ended (issue 258)"
        );
        assert_eq!(texts(history), ["the plan", "the date"], "a channel reads itself as a whole");
        assert!(itself
            .participant(ActorId::Agent(helper.id))
            .await
            .unwrap()
            .context()
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn a_participant_that_left_is_still_reached_by_what_it_said_and_a_gone_channel_is_told_from_one_never_there(
    ) {
        use caelumora_domain::message::{Message, MessageId};

        let kernel = owned_kernel(Default::default());

        let stores = kernel.entity_stores();
        let alice = make_user("alice");
        let helper = an_agent_of(stores, ActorId::User(alice.id)).await;
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        // The agent took part, said something, and was removed. Beside it, a
        // channel deleted later.
        let channel = main_channel(&session);
        let deleted = Channel {
            id: ChannelId::new(),
            name: Name::new("deleted").unwrap(),
            ..channel.clone()
        };
        let session = stored(&kernel, session, &mut [channel.clone(), deleted.clone()]).await;
        let mut state =
            kernel.state_store().get::<ChannelState>(channel.id).await.unwrap().unwrap();
        state.extend(
            &EventContext::new(channel.session_id, channel.id, ActorId::None, String::new()),
            vec![Message {
                sender_id: ActorId::Agent(helper.id),
                content: Some("I was here".to_string()),
                role: MessageRole::Assistant,
                ..make_message(MessageId::new())
            }],
        );
        kernel.state_store().put(channel.id, &mut state).await.unwrap();

        let views = kernel.views(as_user(alice.id));
        let reached =
            views.channel_of(session.id, channel.id).await.unwrap().there().expect("there");
        let former =
            reached.participant(ActorId::Agent(helper.id)).await.expect("known by what it said");
        assert!(former.former() && former.name().map(Name::as_str) == Some("Helper"));
        assert!(former.context().await.is_ok(), "what it saw is still the owner's to read");
        assert!(
            reached.participants().await.iter().all(|m| m.id() != ActorId::Agent(helper.id)),
            "not listed among the participants"
        );
        assert!(
            matches!(
                reached.participant(ActorId::User(UserId::new())).await,
                Err(ViewError::ParticipantNotFound { .. })
            ),
            "a user who never took part"
        );

        // Never there: another channel, another session - nor for a stranger.
        assert!(matches!(
            views.channel_of(session.id, ChannelId::new()).await.unwrap(),
            Reached::Never
        ));
        assert!(matches!(
            views.channel_of(SessionId::new(), channel.id).await.unwrap(),
            Reached::Never
        ));
        let stranger = kernel.views(as_user(UserId::new()));
        assert!(
            matches!(stranger.channel_of(session.id, reached.id()).await.unwrap(), Reached::Never),
            "nor is it there for a stranger"
        );

        // Gone (issue 164): the channel deleted, then the session - with who
        // deleted it, to whoever could read it, and never there for others.
        let alice_ctx = as_user(alice.id).context().clone();
        stores
            .channels
            .delete(&alice_ctx, deleted.id, &Removal::now(alice_ctx.caller_id))
            .await
            .unwrap();
        match views.channel_of(session.id, deleted.id).await.unwrap() {
            Reached::Gone(removal) => assert_eq!(removal.by, ActorId::User(alice.id)),
            other => panic!("gone, not {other:?}"),
        }
        assert!(
            matches!(stranger.channel_of(session.id, deleted.id).await.unwrap(), Reached::Never),
            "not to a stranger"
        );
        stores
            .sessions
            .delete(&alice_ctx, session.id, &Removal::now(alice_ctx.caller_id))
            .await
            .unwrap();
        assert!(
            matches!(views.channel_of(session.id, channel.id).await.unwrap(), Reached::Gone(_)),
            "gone with its session"
        );
        assert!(matches!(
            stranger.channel_of(session.id, channel.id).await.unwrap(),
            Reached::Never
        ));
    }

    #[tokio::test]
    async fn a_gone_channel_is_reached_as_a_live_one_by_the_clearance_too() {
        use caelumora_domain::confidentiality::{Clearance, Confidentiality};
        use caelumora_domain::role::{RoleId, Roles};
        let staff = RoleId::new();
        let roles = Roles::new([(
            staff,
            "staff".to_string(),
            vec![Clearance { level: Confidentiality::Internal, compartment: None }],
        )])
        .unwrap();
        let kernel = owned_kernel(ConfidentialityRules::default().with_roles(roles));
        let stores = kernel.entity_stores();
        let alice = make_user("alice");
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        let main = Channel {
            classification: Classification::general(Confidentiality::Internal),
            ..main_channel(&session)
        };
        let internal =
            Channel { id: ChannelId::new(), name: Name::new("side").unwrap(), ..main.clone() };
        let secret = Channel {
            id: ChannelId::new(),
            name: Name::new("secret").unwrap(),
            classification: Classification::general(Confidentiality::Confidential),
            ..main.clone()
        };
        let session =
            stored(&kernel, session, &mut [main.clone(), internal.clone(), secret.clone()]).await;
        stores
            .channels
            .delete(&SecurityContext::system(), internal.id, &Removal::now(ActorId::System))
            .await
            .unwrap();
        stores
            .channels
            .delete(&SecurityContext::system(), secret.id, &Removal::now(ActorId::System))
            .await
            .unwrap();

        // Alice owns both, and is cleared for internal alone (issue 304).
        let hers = kernel.views(Viewer::new(
            SecurityContext::new(ActorId::User(alice.id), Default::default(), Default::default())
                .with_roles(vec![staff], None),
        ));
        assert!(
            matches!(hers.channel_of(session.id, internal.id).await.unwrap(), Reached::Gone(_)),
            "gone, where she could read it"
        );
        assert!(
            matches!(hers.channel_of(session.id, secret.id).await.unwrap(), Reached::Never),
            "never there, as a live one above her clearance is not found"
        );
    }

    #[tokio::test]
    async fn a_channel_reads_another_by_their_classification_not_by_who_takes_part() {
        use caelumora_domain::actor::ActorId;
        use caelumora_domain::confidentiality::{Compartment, Compartments, Confidentiality};

        let compartments = Compartments::new([(Compartment::new("hr"), vec![])]).unwrap();
        let kernel = owned_kernel(ConfidentialityRules::new(compartments));

        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let alice_id = ActorId::User(alice.id);
        let bob_id = ActorId::User(bob.id);
        // Her context carries her roles, as her controller gives it (issue 304).
        let alice_ctx = SecurityContext::new(alice_id, Default::default(), Default::default())
            .with_roles(alice.roles.clone(), None);
        let mut session = make_session("hers", alice.id);
        session.security_attributes =
            session.security_attributes.clone().granting(Subject::Actor(bob_id), Grant::Read);
        session.participants = record_users(kernel.entity_stores(), &[&alice, &bob]).await;
        let session = create(&kernel, &alice_ctx, session).await.unwrap();

        let classified = |level, compartments: &[&str]| {
            Classification::new(level, compartments.iter().map(|c| Compartment::new(*c))).unwrap()
        };
        let with = |name: &str, classification, participants| ChannelSpec {
            classification,
            ..spec(name, participants)
        };
        let public = session
            .create_channel(
                &alice_ctx,
                with("public", classified(Confidentiality::Public, &[]), vec![bob_id]),
            )
            .await
            .unwrap();
        let team = session
            .create_channel(
                &alice_ctx,
                with("team", classified(Confidentiality::Internal, &[]), vec![bob_id]),
            )
            .await
            .unwrap();
        let secret = session
            .create_channel(
                &alice_ctx,
                with("secret", classified(Confidentiality::Confidential, &[]), vec![]),
            )
            .await
            .unwrap();
        let hr = session
            .create_channel(
                &alice_ctx,
                with("hr", classified(Confidentiality::Internal, &["hr"]), vec![]),
            )
            .await
            .unwrap();

        let confidentiality = kernel.confidentiality();
        let may_read = |reader: &Arc<ChannelLoop>, source: &Arc<ChannelLoop>| {
            let reader = Arc::clone(reader);
            let source = Arc::clone(source);
            let confidentiality = Arc::clone(confidentiality);
            let context = alice_ctx.clone();
            async move {
                use caelumora_domain::confidentiality::Place;
                use caelumora_security::confidentiality::ConfidentialityQuestions;
                let place = |channel: &ChannelLoop| Place {
                    channel: channel.id(),
                    classification: channel.classification(),
                    session: channel.session_loop().map(|s| s.privacy()).unwrap_or_default(),
                };
                confidentiality.may_copy_information(&context, &place(&source), &place(&reader))
            }
        };
        assert!(may_read(&secret, &secret).await, "a channel reads itself");
        assert!(may_read(&team, &public).await);
        assert!(!may_read(&public, &team).await, "a public channel reads only what is public");
        assert!(!may_read(&team, &secret).await, "confidential is not read from internal");
        assert!(may_read(&secret, &team).await, "although bob, who is in team, is not in secret");
        assert!(may_read(&hr, &team).await, "what is general flows into HR");
        assert!(!may_read(&secret, &hr).await, "what is HR's never into a general channel");

        let refused = session
            .create_channel(
                &alice_ctx,
                with("typo", classified(Confidentiality::Internal, &["hrr"]), vec![]),
            )
            .await
            .expect_err("not configured");
        assert!(
            matches!(
                refused.downcast_ref::<SessionError>(),
                Some(SessionError::ClassificationRefused(_))
            ),
            "{refused}"
        );
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_released_message_is_read_where_its_channel_is_not() {
        use caelumora_api::reader::ViewError;
        use caelumora_domain::actor::ActorId;
        use caelumora_domain::confidentiality::{Compartment, Compartments, Confidentiality};

        let compartments = Compartments::new([
            (Compartment::new("hr"), vec![]),
            (Compartment::new("finance"), vec![]),
        ])
        .unwrap();
        let kernel = owned_kernel(ConfidentialityRules::new(compartments));
        let alice = make_user("alice");
        let alice_id = ActorId::User(alice.id);
        let alice_ctx = SecurityContext::new(alice_id, Default::default(), Default::default());
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        let session = create(&kernel, &alice_ctx, session).await.unwrap();

        let classified = |level, compartments: &[&str]| {
            Classification::new(level, compartments.iter().map(|c| Compartment::new(*c))).unwrap()
        };
        let with =
            |name: &str, classification| ChannelSpec { classification, ..spec(name, vec![]) };
        let hr = session
            .create_channel(&alice_ctx, with("hr", classified(Confidentiality::Internal, &["hr"])))
            .await
            .unwrap();
        let finance = session
            .create_channel(
                &alice_ctx,
                with("finance", classified(Confidentiality::Internal, &["finance"])),
            )
            .await
            .unwrap();
        let team = session
            .create_channel(&alice_ctx, with("team", classified(Confidentiality::Internal, &[])))
            .await
            .unwrap();

        let writer = hr.user_actor(alice.id).expect("the creator takes part");
        let mut events = writer.watch();
        writer.send_message(None, Some("for HR".to_string()), None, Vec::new()).await.unwrap();
        writer
            .send_message(
                None,
                Some("for finance too".to_string()),
                Some(classified(Confidentiality::Internal, &["hr", "finance"])),
                Vec::new(),
            )
            .await
            .unwrap();
        writer
            .send_message(
                None,
                Some("too secret".to_string()),
                Some(classified(Confidentiality::Confidential, &["hr"])),
                Vec::new(),
            )
            .await
            .expect("sent: the channel decides");
        assert_eq!(
            rejection(&mut events).await.1,
            Rejection::ClassificationRefused,
            "above the channel, and its writer is told (issue 304)"
        );
        let history = history_of(&hr, 2).await;
        assert_eq!(
            history[0].classification,
            classified(Confidentiality::Internal, &["hr"]),
            "the channel's, unless classified otherwise"
        );

        // Read as an agent's work in another channel reads.
        let reading_from = |channel: &Arc<ChannelLoop>| {
            let channel = Arc::clone(channel);
            async move { read_from(&channel, alice_id).await.expect("hers to read") }
        };
        let read = whole(
            &reading_from(&finance)
                .await
                .channel_named("hr")
                .await
                .expect("reachable for what was released"),
        )
        .await
        .expect("what was released to finance");
        let texts: Vec<_> =
            messages(&read).iter().map(|m| m.content.clone().unwrap_or_default()).collect();
        assert_eq!(texts, ["for finance too"], "only what was released");
        assert!(
            matches!(
                reading_from(&team).await.channel_named("hr").await,
                Err(ViewError::NoChannelNamed(_))
            ),
            "nothing was released to a general channel: not reached at all (issue 655)"
        );
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }
}
