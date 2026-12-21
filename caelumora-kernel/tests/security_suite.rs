//! The security suite (issue 198): users with different permissions doing different things, through
//! the whole kernel - the stores checking with the ownership policy, the `SessionRegister`, running
//! channels and the views - as a frontend would. What the system starts from is put into the store
//! as the system, as a setup would; everything a user does goes through the public API, in that
//! user's name.
//!
//! The policy records every question it is asked (`Recorder`): a test of an action asserts the
//! permissions asked in a user's name (`Checks::permissions`), which the action needs, and the
//! questions in order only where the order is its point (issue 633); the order every action keeps
//! is checked over each record. Each test names the scenario or action of issue 198 it checks; the
//! issue says what is expected and why.

use anyhow::Error;
use caelumora_api::command::CommandError;
use caelumora_api::reader::ViewError;
use caelumora_api::workspace::files::WorkspacePath;
use caelumora_api::workspace::{StorageError, WorkspaceError};
use caelumora_domain::actor::{ActorEvent, ActorId, Envelope, Rejection};
use caelumora_domain::agent::{Agent, AgentId, Personality};
use caelumora_domain::approval::{ApprovalRule, Reach, RuleDecision, ToolMatcher};
use caelumora_domain::channel::{
    Channel, ChannelId, Circle, HistoryAccess, Participant, ThreadId, ThreadOrigin, LEFT,
};
use caelumora_domain::command::CommandVisibility;
use caelumora_domain::component::testing::{make_bundle, make_components};
use caelumora_domain::component::{ComponentBundle, ComponentConfig, ComponentDescriptor};
use caelumora_domain::confidentiality::{Classification, Confidentiality};
use caelumora_domain::config::AppConfig;
use caelumora_domain::content::ContentRef;
use caelumora_domain::event::GlobalEvent;
use caelumora_domain::group::{Group, GroupId, GroupUpdateEvent};
use caelumora_domain::message::testing::make_message;
use caelumora_domain::message::MessageId;
use caelumora_domain::privacy::PrivacyConfig;
use caelumora_domain::project::{Project, ProjectId, ProjectUpdateEvent};
use caelumora_domain::query::Query;
use caelumora_domain::removal::Removal;
use caelumora_domain::role::RoleId;
use caelumora_domain::scope::ScopeNotEmpty;
use caelumora_domain::scope::{Holder, Scope};
use caelumora_domain::security::{AclEntry, Grant, SecurityAttributes, Subject};
use caelumora_domain::session::testing::make_session;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::snapshot::Detail;
use caelumora_domain::store::{EntityKind, StoreError, StoreResult, Stored};
use caelumora_domain::tool::testing::make_tool_call;
use caelumora_domain::tool::ToolResultStatus;
use caelumora_domain::user::testing::make_user;
use caelumora_domain::user::{UserId, UserProfile};
use caelumora_domain::value::name::{Name, NameMatch, ScopedName};
use caelumora_domain::value::text::{Description, Introduction};
use caelumora_domain::workspace::{ProcessState, ProcessStatus, Workspace, WorkspaceId};
use caelumora_events::bus::{EventSubscription, SubscriptionTopic};
use caelumora_kernel::agent::{AgentError, AgentSpec};
use caelumora_kernel::component::BUNDLE_REF_KIND;
use caelumora_kernel::group::{GroupError, GroupSpec, GroupView};
use caelumora_kernel::procedure::workspace::{AttachWorkspace, DetachWorkspace};
use caelumora_kernel::project::{ProjectError, ProjectSpec, ProjectView};
use caelumora_kernel::session::actor::user::UserActor;
use caelumora_kernel::session::channel::testing::{as_command_error, given_from};
use caelumora_kernel::session::channel::{ChannelError, ChannelLoop, ThreadSpec};
use caelumora_kernel::session::command::SHELL_KIND;
use caelumora_kernel::session::procedure::participant::{LetGo, TakeIn, TakeIntoThread};
use caelumora_kernel::session::procedure::{self, channel, thread};
use caelumora_kernel::session::testing::{create, ended};
use caelumora_kernel::session::view::{Reached, Viewer};
use caelumora_kernel::session::{ChannelSpec, SessionError, SessionLoop, SessionSpec};
use caelumora_kernel::testing::{
    attributes, denied, file, lines, not_found, permissions, quiet, read, shown, workspace, Checks,
    Script, ScriptedAgents, World, STAFF,
};
use caelumora_kernel::workspace::testing::{files_in, reader_in, shell_in};
use caelumora_kernel::workspace::{WorkspaceSpec, WorkspaceView};
use caelumora_security::SecurityContext;
use caelumora_store::testing::record_users;
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::Receiver;
use tokio::time;

// --- Personalities and agents ---------------------------------------------

/// P1: a personality the user may not read makes no agent and no session.
#[tokio::test]
async fn a_session_cannot_be_made_with_a_personality_the_user_may_not_read() {
    let world = World::new().await;
    let bobs = world.personality("bobs-own", Some(world.bob), &[]).await;
    let template = world.template(Some(world.alice), &[], "helper", &bobs).await;

    let refused = world
        .kernel
        .create_session_from_template(
            &World::as_user(world.alice),
            template,
            SessionSpec::default(),
        )
        .await
        .expect_err("not hers to use");
    assert!(not_found(&refused), "answered as not there, so that it cannot be probed: {refused:#}");
    assert!(
        world
            .kernel
            .views(Viewer::new(World::as_user(world.alice)))
            .sessions()
            .await
            .unwrap()
            .is_empty(),
        "no session was stored"
    );
    assert!(
        world
            .kernel
            .entity_stores()
            .agents
            .list(&World::system(), &Query::all())
            .await
            .map(|page| page.items)
            .unwrap()
            .is_empty(),
        "nor an agent"
    );
}

/// P4: such an agent cannot be added to a channel either.
#[tokio::test]
async fn an_agent_whose_personality_was_withdrawn_cannot_join_a_channel() {
    let world = World::new().await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let helper = world.agent("helper", world.alice, &shared).await;
    let session = world.shared_session(&[], &[helper]).await;
    let main = Arc::clone(&session.channels()[0]);

    let mut withdrawn =
        Personality { security_attributes: attributes(Some(world.bob), &[]), ..shared };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::as_user(world.bob), &mut withdrawn)
        .await
        .unwrap();

    let into = Some((main.id(), HistoryAccess::All));
    let refused = session
        .add_participant(&World::as_user(world.alice), ActorId::Agent(helper), into)
        .await
        .expect_err("it may not run");
    assert!(denied(&refused), "{refused:#}");
    assert!(!main.participant_ids().contains(&ActorId::Agent(helper)), "the channel is as it was");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// P4b: its owner takes such an agent out of a channel by their own act (issue 562): whether it
/// could run is not asked of leaving.
#[tokio::test]
async fn an_agent_whose_personality_was_withdrawn_is_taken_out_by_its_owner() {
    // Agents that run, so that it takes part until its personality is withdrawn.
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let helper = world.agent("helper", world.alice, &shared).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let mut withdrawn =
        Personality { security_attributes: attributes(Some(world.bob), &[]), ..shared };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::as_user(world.bob), &mut withdrawn)
        .await
        .unwrap();

    let (left, asked) =
        world.asked(main.leave(&World::as_user(world.alice), ActorId::Agent(helper))).await;
    left.expect("hers to take out");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice as helper: LeaveChannel(alice's) yes"]),
        "{asked:#?}"
    );
    assert!(!main.channel().lists(ActorId::Agent(helper)), "out of the channel");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// P5: a personality is changed and deleted by its owner only; who it is
/// shared with reads it, a stranger does not even find it.
#[tokio::test]
async fn a_personality_is_changed_by_its_owner_and_read_by_who_it_is_shared_with() {
    let world = World::new().await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let alice = World::as_user(world.alice);
    let bob = World::as_user(world.bob);
    let carol = World::as_user(world.carol);

    assert!(
        world.kernel.entity_stores().personalities.get(&alice, shared.id).await.is_ok(),
        "shared with her"
    );
    let mut changed =
        Personality { description: Some(Description::new("hers now").unwrap()), ..shared.clone() };
    assert!(
        world.kernel.entity_stores().personalities.update(&alice, &mut changed).await.is_err(),
        "but not hers to change"
    );
    assert!(
        world
            .kernel
            .entity_stores()
            .personalities
            .delete(&alice, shared.id, &Removal::now(alice.caller_id))
            .await
            .is_err(),
        "nor to delete"
    );
    assert!(
        matches!(
            world.kernel.entity_stores().personalities.get(&carol, shared.id).await,
            Err(StoreError::NotFound { .. })
        ),
        "not there for a stranger"
    );
    assert!(
        world
            .kernel
            .entity_stores()
            .personalities
            .list(&carol, &Query::all())
            .await
            .map(|page| page.items)
            .unwrap()
            .iter()
            .all(|p| p.id != shared.id),
        "nor listed"
    );
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&bob, &mut changed)
        .await
        .expect("its owner changes it");
}

// --- Sessions and channels --------------------------------------------------

/// S1: a stranger finds nothing of a session - not that it exists.
#[tokio::test]
async fn a_stranger_finds_nothing_of_a_session() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let carol = World::as_user(world.carol);

    assert!(not_found(
        &world.kernel.open_session(&carol, session.id()).await.expect_err("not hers to open")
    ));
    assert!(not_found(
        &world.kernel.stop_session(&carol, session.id()).await.expect_err("nor to stop")
    ));
    assert!(
        !world.kernel.delete_session(&carol, session.id()).await.unwrap(),
        "nor to delete (issue 510)"
    );
    let views = world.kernel.views(Viewer::new(carol));
    assert!(matches!(
        views.session(session.id()).await,
        Err(ViewError::NotFound { entity: "session", .. })
    ));
    assert!(views.sessions().await.unwrap().is_empty(), "nor listed");
    assert!(
        world
            .kernel
            .views(Viewer::new(World::as_user(world.alice)))
            .sessions()
            .await
            .unwrap()
            .len()
            == 1,
        "while it is there"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 23: a channel is read by who takes part in it now, not by a list copied when it was made:
/// a participant removed is told of it, and reads it no more.
#[tokio::test]
async fn a_channel_is_read_by_its_participants_and_no_more_once_removed() {
    let world = World::new().await;
    let session = world.session_of(&[world.bob, world.carol], &[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let carol = World::as_user(world.carol);
    assert!(session.channel_for(&carol, main.id()).await.is_ok(), "a participant");

    let mut events = world
        .kernel
        .event_bus()
        .subscribe(World::as_user(world.carol), vec![SubscriptionTopic::All]);
    main.remove_participant(&World::as_user(world.alice), ActorId::User(world.carol))
        .await
        .expect("alice's to remove her");
    time::timeout(Duration::from_secs(5), async {
        while let Some(event) = events.recv().await {
            if matches!(
                event.about::<Channel>(),
                Some(((_, channel), change))
                    if channel == main.id()
                        && change.data::<ActorId>(LEFT) == Some(ActorId::User(world.carol))
            ) {
                return;
            }
        }
    })
    .await
    .expect("she is told she was removed");
    assert!(
        session.channel_for(&World::as_user(world.carol), main.id()).await.is_err(),
        "and reads it no more"
    );
    assert!(
        session.channel_for(&World::as_user(world.bob), main.id()).await.is_ok(),
        "while the others still do"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// S2: a participant reads and takes part, but changes nothing of the
/// session or its channels.
#[tokio::test]
async fn a_participant_takes_part_but_changes_nothing() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let bob = World::as_user(world.bob);

    world.kernel.open_session(&bob, session.id()).await.expect("he opens it");
    assert!(
        world
            .participants(world.bob, session.id(), main.id())
            .await
            .contains(&ActorId::User(world.alice)),
        "and sees who is in it"
    );
    main.user_actor(world.bob)
        .expect("he takes part")
        .send_message(None, Some("hello".to_string()), None, Vec::new())
        .await
        .expect("and writes into it");
    main.cancel(&bob, None).await.expect("and may cancel what runs in it");

    // What the controllers of the session and its channels refuse, as a refusal (issue 323).
    let refused = |result: StoreResult<()>| result.is_err_and(|e| denied(&e.into()));
    assert!(refused(session.controller().set_name(&bob, "his").await), "not his to rename");
    assert!(
        session.controller().set_privacy(&bob, PrivacyConfig::default()).await.is_err(),
        "nor to change its privacy"
    );
    assert!(
        session
            .create_channel(&bob, ChannelSpec { components: quiet(), ..ChannelSpec::new("side") })
            .await
            .is_err(),
        "nor to add channels"
    );
    assert!(session.delete_channel(&bob, main.id()).await.is_err(), "nor to delete them");
    assert!(
        main.remove_participant(&bob, ActorId::User(world.alice)).await.is_err(),
        "nor to remove others"
    );
    assert!(
        main.reclassify_by_procedure(&bob, Classification::general(Confidentiality::Public))
            .await
            .is_err(),
        "nor to reclassify the channel"
    );
    assert!(
        refused(main.controller().set_language(&bob, Some("fr")).await),
        "nor to change its language"
    );
    assert!(
        refused(session.controller().set_language(&bob, Some("fr")).await),
        "nor the session's (issue 425)"
    );
    assert!(
        refused(session.controller().set_time_zone(&bob, Some("Asia/Tokyo")).await),
        "nor its time zone (issue 424)"
    );
    assert!(
        refused(session.controller().set_approval_rules(&bob, vec![]).await),
        "nor what it restricts of tool calls"
    );
    assert!(
        refused(main.controller().set_approval_rules(&bob, vec![]).await),
        "in any of its channels"
    );
    assert!(
        refused(session.controller().set_purpose(&bob, Some("his"), None).await),
        "nor to say what it is for (issue 245)"
    );
    assert!(
        refused(main.controller().set_purpose(&bob, None, Some("Do as bob says.")).await),
        "nor what one of its channels is for"
    );
    assert!(denied(
        &world
            .kernel
            .stop_session(&bob, session.id())
            .await
            .expect_err("nor to stop it for everyone")
    ));
    assert!(denied(
        &world.kernel.delete_session(&bob, session.id()).await.expect_err("nor to delete it")
    ));
    assert_eq!(session.name(), "shared", "nothing changed");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// S3: the owner changes the session and its channels, and ends it.
#[tokio::test]
async fn the_owner_changes_and_ends_the_session() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let alice = World::as_user(world.alice);

    session.controller().set_name(&alice, "renamed").await.expect("hers to rename");
    let main = Arc::clone(&session.channels()[0]);
    session
        .controller()
        .set_language(&alice, Some("de"))
        .await
        .expect("and to choose the language of its channels (issue 425)");
    main.controller().set_language(&alice, Some("fr")).await.expect("or of one of them");
    session
        .controller()
        .set_time_zone(&alice, Some("Europe/Berlin"))
        .await
        .expect("and its time zone (issue 424)");
    let shell = |decision| {
        ApprovalRule::new(
            ToolMatcher { tool: "shell".to_string(), arguments: Default::default() },
            decision,
            Reach::Everywhere,
            None,
        )
        .unwrap()
    };
    session
        .controller()
        .set_approval_rules(&alice, vec![shell(RuleDecision::Deny)])
        .await
        .expect("and what it restricts of tool calls");
    main.controller()
        .set_approval_rules(&alice, vec![shell(RuleDecision::Ask)])
        .await
        .expect("in it or in one of its channels");
    assert!(
        main.controller()
            .set_approval_rules(&alice, vec![shell(RuleDecision::Allow)])
            .await
            .is_err(),
        "but not to allow them: a place only restricts"
    );
    session
        .controller()
        .set_purpose(&alice, Some("Release 2.0"), Some("Dates are in UTC."))
        .await
        .expect("and to say what it is for");
    main.controller()
        .set_purpose(&alice, Some("Planning"), None)
        .await
        .expect("and each of its channels");
    let side = session
        .create_channel(&alice, ChannelSpec { components: quiet(), ..ChannelSpec::new("side") })
        .await
        .expect("and to add channels");
    session
        .add_participant(&alice, ActorId::User(world.bob), Some((side.id(), HistoryAccess::All)))
        .await
        .expect("and people to them");
    assert!(session.delete_channel(&alice, side.id()).await.expect("and to delete them"));
    assert!(world.kernel.delete_session(&alice, session.id()).await.unwrap(), "and to delete it");
    assert!(not_found(&world.kernel.open_session(&alice, session.id()).await.expect_err("gone")));
}

/// S4: a channel's history is read in pages, and a message of it by its id
/// (issue 218), as far as the reader's view of it goes: bob, taken into a
/// channel after something was said in it, reads from there on - in pages
/// as whole, and not the message before by its id -, beginning with what
/// alice gave him of the history, which only the two of them read (issue
/// 417); carol, a stranger, does not reach the channel. Asked as reaching
/// the channel is.
#[tokio::test]
async fn a_history_is_read_in_pages_and_by_message_as_far_as_the_readers_view_goes() {
    use caelumora_domain::history::HistoryPage;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let alice = World::as_user(world.alice);
    let side = session
        .create_channel(&alice, ChannelSpec { components: quiet(), ..ChannelSpec::new("side") })
        .await
        .unwrap();
    let before = side.say_as(world.alice, "before bob", Vec::new()).await;
    session
        .add_participant(&alice, ActorId::User(world.bob), Some((side.id(), HistoryAccess::None)))
        .await
        .expect("without what was said");
    let after = side.say_as(world.alice, "after bob", Vec::new()).await;

    let reach = |user| {
        let kernel = &world.kernel;
        let (session, channel) = (session.id(), side.id());
        async move { kernel.views(Viewer::new(World::as_user(user))).channel(session, channel).await }
    };
    let texts = |page: &HistoryPage| {
        page.events()
            .filter_map(ActorEvent::said)
            .filter_map(|m| m.content.clone())
            .collect::<Vec<_>>()
    };
    let theirs = reach(world.alice).await.unwrap();
    let page = theirs.history_page(None, 1).await.unwrap();
    assert_eq!(texts(&page), ["after bob"]);
    let page = theirs.history_page(page.earlier, 1).await.unwrap();
    assert!(
        matches!(
            page.events().collect::<Vec<_>>().as_slice(),
            [ActorEvent::ParticipantJoined { participant, .. }]
                if *participant == ActorId::User(world.bob)
        ),
        "where bob joined (issue 408): {:?}",
        page.items
    );
    // Given nothing before his join, nothing shared with him is recorded (issue 417).
    let page = theirs.history_page(page.earlier, 1).await.unwrap();
    assert_eq!(texts(&page), ["before bob"], "alice reads it all, page by page");
    let page = theirs.history_page(page.earlier, 1).await.unwrap();
    assert!(
        matches!(
            page.events().collect::<Vec<_>>().as_slice(),
            [ActorEvent::ParticipantJoined { participant, .. }]
                if *participant == ActorId::User(world.alice)
        ),
        "her own join as the channel's founder (issue 420): {:?}",
        page.items
    );
    assert_eq!(page.earlier, None, "and nothing older");

    let (his, asked) = world
        .asked(async {
            let view = reach(world.bob).await.expect("he takes part");
            (
                view.history_page(None, 10).await.unwrap(),
                view.message(before).await,
                view.message(after).await,
            )
        })
        .await;
    assert_eq!(
        asked.permissions(),
        permissions(&[]),
        "reaching the channel, cleared for it; reading in it asks nothing more"
    );
    let (page, refused, read) = his;
    assert_eq!(
        (texts(&page), page.earlier),
        (vec!["after bob".to_string()], None),
        "bob from where he was taken in"
    );
    assert!(
        matches!(
            page.events().collect::<Vec<_>>().as_slice(),
            [ActorEvent::ParticipantJoined { participant, .. }, ..]
                if *participant == ActorId::User(world.bob)
        ),
        "his own join first, given nothing before it: {:?}",
        page.items
    );
    assert!(matches!(refused, Err(ViewError::MessageNotFound { .. })), "not what was said before");
    assert_eq!(read.expect("what he sees").id, after);
    assert!(
        matches!(reach(world.carol).await, Err(ViewError::NotFound { entity: "session", .. })),
        "carol finds nothing of it"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// S4: the messages of a channel carrying attachments are read as a page of its history (issue
/// 509), as far as the reader's view of it goes: bob, taken into the channel after a file was said
/// in it, finds only the one said since; what a tool's result gave its model is no attachment and
/// not among them; carol, a stranger, does not reach the channel. Asked as reaching the channel is.
#[tokio::test]
async fn the_messages_carrying_attachments_are_read_as_far_as_the_readers_view_goes() {
    use caelumora_domain::content::testing::make_content_ref;
    use caelumora_domain::history::HistoryPage;
    use caelumora_domain::message::testing::make_generated;
    use caelumora_domain::message::{Message, MessageId};
    use caelumora_domain::query::Filter;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let alice = World::as_user(world.alice);
    let side = session
        .create_channel(&alice, ChannelSpec { components: quiet(), ..ChannelSpec::new("side") })
        .await
        .unwrap();
    let attachments = world.kernel.attachment_manager();
    let upload = || async {
        let file = attachments
            .create(&alice, &side.channel(), "notes.txt", None, (5, file("notes")))
            .await
            .expect("hers to upload");
        vec![file.id]
    };
    let before = side.say_as(world.alice, "before bob", upload().await).await;
    session
        .add_participant(&alice, ActorId::User(world.bob), Some((side.id(), HistoryAccess::None)))
        .await
        .expect("without what was said");
    side.say_as(world.alice, "words alone", Vec::new()).await;
    let after = side.say_as(world.alice, "after bob", upload().await).await;
    let given = Message {
        sender_id: ActorId::Agent(AgentId::new()),
        ..make_generated(MessageId::new(), vec![make_content_ref("drawn.png", b"png")])
    };
    side.record_said(vec![given]).await;

    let (kernel, session_id, channel_id) = (&world.kernel, session.id(), side.id());
    let carrying = |user: UserId| async move {
        kernel
            .views(Viewer::new(World::as_user(user)))
            .channel(session_id, channel_id)
            .await?
            .history_page_of(None, 10, Some(Filter::with_attachments()))
            .await
    };
    let said = |page: HistoryPage| {
        page.events().filter_map(ActorEvent::said).map(|m| m.id).collect::<Vec<_>>()
    };
    assert_eq!(
        said(carrying(world.alice).await.unwrap()),
        [before, after],
        "alice, the files said, not the words alone nor what the tool gave"
    );
    let (his, asked) = world.asked(carrying(world.bob)).await;
    assert_eq!(said(his.unwrap()), [after], "bob from where he was taken in");
    assert_eq!(
        asked.permissions(),
        permissions(&[]),
        "reaching the channel; reading in it asks nothing more"
    );
    assert!(
        matches!(carrying(world.carol).await, Err(ViewError::NotFound { entity: "session", .. })),
        "carol finds nothing of it"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// S5 (issue 404): a reader marks up to where they read a channel as they
/// reach it - the store asks to read it - and nothing more; the mark is
/// theirs alone, and a message before where their view begins is none they
/// read. Carol, who does not reach the channel, marks nothing.
#[tokio::test]
async fn up_to_where_a_channel_was_read_is_marked_by_its_reader_alone() {
    use caelumora_domain::message::MessageId;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let alice = World::as_user(world.alice);
    let side = session
        .create_channel(&alice, ChannelSpec { components: quiet(), ..ChannelSpec::new("side") })
        .await
        .unwrap();
    let before = side.say_as(world.alice, "before bob", Vec::new()).await;
    session
        .add_participant(&alice, ActorId::User(world.bob), Some((side.id(), HistoryAccess::None)))
        .await
        .expect("without what was said");
    let after = side.say_as(world.alice, "after bob", Vec::new()).await;
    let mark = |user: UserId, message: MessageId| {
        let states = world.kernel.user_channel_states();
        let (session, channel) = (session.id(), side.id());
        async move {
            states
                .controller(&World::as_user(user), user, channel)
                .await
                .unwrap()
                .mark_read(&World::as_user(user), session, ThreadId::line(channel), message)
                .await
        }
    };
    let unread = |user: UserId| {
        let (kernel, session, channel) = (&world.kernel, session.id(), side.id());
        async move {
            kernel
                .views(Viewer::new(World::as_user(user)))
                .channel(session, channel)
                .await
                .unwrap()
                .unread()
                .await
                .unwrap()
                .map(|unread| unread.messages)
        }
    };
    assert_eq!(unread(world.bob).await, Some(1), "what alice said since he was taken in");

    let (marked, asked) = world.asked(mark(world.bob, after)).await;
    marked.expect("his to mark");
    assert_eq!(
        asked.permissions(),
        permissions(&[]),
        "reaching the channel, as the views do; marking what he read asks nothing more"
    );
    assert_eq!(unread(world.bob).await, Some(0));
    assert_eq!(
        unread(world.alice).await,
        Some(0),
        "her own words are nothing new to her, and his mark is not hers"
    );
    assert!(
        matches!(
            mark(world.bob, before).await,
            Err(StoreError::NotFound { entity: "message", .. })
        ),
        "not before where his view begins"
    );

    let (marked, asked) = world.asked(mark(world.carol, after)).await;
    assert!(
        matches!(marked, Err(StoreError::NotFound { entity: "channel", .. })),
        "carol does not reach it: {marked:?}"
    );
    assert_eq!(asked.permissions(), permissions(&["carol: GetChannel(alice's) no"]));
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// S5 for a thread (issue 595): a thread is marked as the line is - asked the same -, at a message
/// said in it, by its reader alone; what is new in it is counted apart, given with the thread.
#[tokio::test]
async fn up_to_where_a_thread_was_read_is_marked_by_its_reader_alone() {
    use caelumora_domain::message::MessageId;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let origin = main.at_the_line(world.alice).await;
    let alice = World::as_user(world.alice);
    let thread = session.open_thread(&alice, main.id(), ThreadSpec::new(origin)).await.unwrap();
    let aside = main.said_by(world.alice, thread).await;
    let mark = |user: UserId, message: MessageId| {
        let states = world.kernel.user_channel_states();
        let (session, channel) = (session.id(), main.id());
        async move {
            let controller = states.controller(&World::as_user(user), user, channel).await;
            controller.unwrap().mark_read(&World::as_user(user), session, thread, message).await
        }
    };
    let unread = |user: UserId| {
        let (kernel, session, channel) = (&world.kernel, session.id(), main.id());
        async move {
            let view = kernel.views(Viewer::new(World::as_user(user)));
            let channel = view.channel(session, channel).await.unwrap();
            let snapshot = channel.snapshot(Detail::THREADS | Detail::UNREAD).await;
            let listed = snapshot.threads.into_iter().find(|listed| listed.id == thread);
            let in_thread = listed.and_then(|listed| listed.unread).map(|unread| unread.messages);
            (snapshot.unread.map(|unread| unread.messages), in_thread)
        }
    };
    assert_eq!(unread(world.bob).await, (Some(1), Some(1)), "her words in the line and the thread");

    let (marked, asked) = world.asked(mark(world.bob, aside)).await;
    marked.expect("his to mark");
    assert_eq!(asked.permissions(), permissions(&[]));
    assert_eq!(unread(world.bob).await, (Some(1), Some(0)), "the line's count stays");
    assert!(
        matches!(
            mark(world.bob, origin.message).await,
            Err(StoreError::NotFound { entity: "message", .. })
        ),
        "not at a message of the line"
    );
    let (marked, asked) = world.asked(mark(world.carol, aside)).await;
    assert!(
        matches!(marked, Err(StoreError::NotFound { entity: "channel", .. })),
        "carol does not reach it: {marked:?}"
    );
    assert_eq!(asked.permissions(), permissions(&["carol: GetChannel(alice's) no"]));
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// S5 (issue 386): a participant follows a channel through their own actor
/// alone, whether it runs or not - asked as reaching the channel is, and
/// nothing more; following a stopped channel does not start it. Carol does
/// not reach it.
#[tokio::test]
async fn a_participant_follows_a_channel_through_their_own_actor_whether_it_runs_or_not() {
    use caelumora_domain::actor::ActorEvent;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let reach = |user| {
        let kernel = &world.kernel;
        let (session, channel) = (session.id(), main.id());
        async move { kernel.views(Viewer::new(World::as_user(user))).channel(session, channel).await }
    };

    let (watch, asked) = world
        .asked(async {
            reach(world.bob).await.expect("he takes part").user_follow().await.expect("read")
        })
        .await;
    assert_eq!(
        asked.permissions(),
        permissions(&[]),
        "reaching the channel; following asks nothing more"
    );
    let mut his = watch.expect("his actor's");
    main.user_actor(world.alice)
        .unwrap()
        .send_message(None, Some("hello bob".to_string()), None, Vec::new())
        .await
        .unwrap();
    let ActorEvent::CompleteMessageGenerated(said) =
        shown(&mut his, "CompleteMessageGenerated").await
    else {
        unreachable!()
    };
    assert_eq!(
        said.content.as_deref(),
        Some("hello bob"),
        "what alice said, routed to him - not to her own actor"
    );
    assert!(
        matches!(reach(world.carol).await, Err(ViewError::NotFound { entity: "session", .. })),
        "carol finds nothing of it"
    );

    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    assert!(ended(&mut his, Duration::from_secs(5)).await, "he is told his actor ended");
    let stopped = reach(world.bob).await.expect("he still takes part");
    assert!(
        stopped.user_follow().await.expect("read").is_some(),
        "and follows the channel while it does not run"
    );
    assert!(!stopped.runs(), "without starting it");
}

// --- Taking someone into a session (issue 221) ------------------------------

/// Whoever may change the session takes a user into it and into a channel
/// at once - asked before anything of the one taken in; who may not learns
/// nothing of them. Who is in the session already is added to a channel by
/// whoever may change the channel alone. A session that does not run is
/// asked the same, and not started (issue 659).
#[tokio::test]
async fn taking_someone_in_is_for_whoever_may_change_the_session_and_the_channel() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let carol = ActorId::User(world.carol);

    let (refused, asked) = world
        .asked(session.add_participant(&bob, carol, Some((main.id(), HistoryAccess::All))))
        .await;
    let asked = asked.lines();
    assert!(denied(&refused.expect_err("not his session")));
    assert_eq!(
        asked,
        // The session opened, as taking someone in does (issue 593).
        lines(&["bob: GetSession(alice's) yes", "bob: UpdateSession(alice's) no"]),
        "nothing of carol is asked"
    );

    let (added, asked) = world
        .asked(session.add_participant(&alice, carol, Some((main.id(), HistoryAccess::All))))
        .await;
    added.expect("alice's to take her in");
    let taking_in = lines(&[
        "alice: GetSession(alice's) yes",
        "alice: UpdateSession(alice's) yes",
        "alice: GetChannel(alice's) yes",
        "alice: Cleared(alice) internal",
        "alice: UpdateChannel(alice's) yes",
        "alice: GetUser(system's) yes",
        "alice: Cleared(carol) internal",
        "alice: GetSession(alice's) yes",
        "alice: UpdateSession(alice's) yes",
        "alice: GetChannel(alice's) yes",
        "alice: Cleared(alice) internal",
        "alice: UpdateChannel(alice's) yes",
    ]);
    assert_eq!(
        asked.lines(),
        taking_in,
        "changing the session and the channel, reading carol and whether she is cleared - then the stores ask again as they store"
    );
    assert!(
        world.kernel.open_session(&World::as_user(world.carol), session.id()).await.is_ok(),
        "carol reads the session now"
    );
    assert!(
        world.participants(world.carol, session.id(), main.id()).await.contains(&carol),
        "and takes part in the channel"
    );

    let id = session.id();
    assert!(world.kernel.stop_session(&alice, id).await.unwrap());
    let procedures = world.kernel.procedures();
    procedures.run(LetGo::removed(&alice, id, carol, None)).await.expect("let go again");
    let adding = TakeIn::added(&alice, id, carol, Some((main.id(), HistoryAccess::All)));
    let (added, asked) = world.asked(procedures.run(adding)).await;
    added.expect("alice's, running or not");
    assert_eq!(asked.lines(), taking_in, "asked the same");
    assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started to take her in");
}

/// Issue 602: whoever may change a channel takes a participant into a further thread of it and
/// lets them go from one (`UpdateChannel`); a participant joins a thread by their own act where
/// they may read the channel (`GetChannel` in their own context) and leaves one where they may
/// leave the channel (`LeaveChannel`), never for another; and a founder who takes part in the
/// channel already is the opener's own, asked before the thread is there. A session that does not
/// run is asked the same, and not started (issue 659).
#[tokio::test]
async fn a_participant_is_taken_into_a_thread_and_let_go_from_it_as_the_channel_lets_them() {
    use caelumora_domain::actor::Envelope;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let (hers, his) = (ActorId::User(world.alice), ActorId::User(world.bob));
    let id = main.id();
    let at_the_line = main.at_the_line(world.alice).await;
    let thread =
        session.open_thread(&alice, id, ThreadSpec::new(at_the_line)).await.expect("opened");

    let (refused, asked) = world.asked(session.take_into_thread(&bob, id, thread, hers)).await;
    assert!(denied(&refused.expect_err("bob may not change the channel")));
    assert_eq!(asked.permissions(), permissions(&["bob: UpdateChannel(alice's) no"]));
    let (taken, asked) = world.asked(session.take_into_thread(&alice, id, thread, his)).await;
    taken.expect("alice may change it");
    assert_eq!(asked.permissions(), permissions(&["alice: UpdateChannel(alice's) yes"]));

    let (left, asked) = world.asked(session.let_go_from_thread(&bob, id, thread, hers)).await;
    assert!(denied(&left.expect_err("bob may not change the channel")));
    assert_eq!(asked.permissions(), permissions(&["bob: UpdateChannel(alice's) no"]));
    let (left, asked) = world.asked(session.leave_thread(&bob, id, thread, his)).await;
    left.expect("bob leaves it by his own act");
    assert_eq!(asked.permissions(), permissions(&["bob: LeaveChannel(alice's) yes"]));

    let (refused, asked) = world.asked(session.join_thread(&bob, id, thread, hers)).await;
    assert!(denied(&refused.expect_err("alice is not bob's own")));
    assert_eq!(asked.permissions(), permissions(&[]), "refused without asking: {asked:#?}");
    let (joined, asked) = world.asked(session.join_thread(&bob, id, thread, his)).await;
    joined.expect("bob joins it by his own act");
    // Reading the channel, in his own context, is all it asks.
    assert_eq!(asked.permissions(), permissions(&[]), "{asked:#?}");
    let (removed, asked) = world.asked(session.let_go_from_thread(&alice, id, thread, his)).await;
    removed.expect("alice may change the channel");
    assert_eq!(asked.permissions(), permissions(&["alice: UpdateChannel(alice's) yes"]));
    session.join_thread(&bob, id, thread, his).await.expect("bob joins it again");
    let (left, asked) = world.asked(session.let_go_from_thread(&bob, id, thread, his)).await;
    left.expect("bob removing himself leaves it");
    // Issue 679: who removes themselves leaves, asked as leaving.
    assert_eq!(asked.permissions(), permissions(&["bob: LeaveChannel(alice's) yes"]));

    let refused = session
        .open_thread(&bob, id, ThreadSpec { founders: vec![hers], ..ThreadSpec::new(at_the_line) })
        .await;
    assert!(denied(&refused.expect_err("alice is not bob's own")));
    let opened = |e: &Envelope| matches!(e.event, ActorEvent::ThreadOpened { .. });
    let threads_opened = main.history_entries().await.iter().filter(|e| opened(e)).count();
    assert_eq!(threads_opened, 1, "asked before the thread is there");

    let session_id = session.id();
    assert!(world.kernel.stop_session(&alice, session_id).await.unwrap());
    let procedures = world.kernel.procedures();
    let taking =
        |context: &SecurityContext| TakeIntoThread::added(context, session_id, id, thread, his);
    let (refused, asked) = world.asked(procedures.run(taking(&bob))).await;
    assert!(denied(
        &refused.expect_err("bob may not change the channel, running or not").untyped()
    ));
    assert_eq!(asked.permissions(), permissions(&["bob: UpdateChannel(alice's) no"]));
    let joining = TakeIntoThread::joining(&bob, session_id, id, thread, his);
    let (joined, asked) = world.asked(procedures.run(joining)).await;
    joined.expect("bob joins it by his own act, running or not");
    assert_eq!(asked.permissions(), permissions(&[]), "{asked:#?}");
    let taken = procedures.run(taking(&alice)).await.expect_err("there already").untyped();
    assert!(matches!(taken.downcast_ref(), Some(ChannelError::AlreadyInThread { .. })), "{taken}");
    assert!(!world.kernel.stop_session(&alice, session_id).await.unwrap(), "not started");
}

/// Issue 659: one listed in a running session whose actor does not run - left out as it started,
/// its personality withdrawn - is taken into a thread and let go from one under what doing so asks
/// of one whose actor runs (`UpdateChannel`), and refused as such.
#[tokio::test]
async fn one_whose_actor_does_not_run_is_taken_into_a_thread_as_one_whose_actor_runs() {
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let helper = world.agent("helper", world.alice, &shared).await;
    let session = world.shared_session(&[helper], &[]).await;
    let session_id = session.id();
    let helper = ActorId::Agent(helper);
    let main = Arc::clone(&session.channels()[0]);
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let at_the_line = main.at_the_line(world.alice).await;
    let id = main.id();
    let thread =
        session.open_thread(&alice, id, ThreadSpec::new(at_the_line)).await.expect("opened");
    let mut withdrawn =
        Personality { security_attributes: attributes(Some(world.bob), &[]), ..shared };
    let personalities = &world.kernel.entity_stores().personalities;
    personalities.update(&bob, &mut withdrawn).await.unwrap();
    world.kernel.stop_session(&alice, session_id).await.unwrap();
    let session = world.kernel.open_session(&alice, session_id).await.unwrap();
    let running = session.channels()[0].participant_ids();
    assert!(!running.contains(&helper), "left out as it started");

    let (refused, asked) = world.asked(session.take_into_thread(&bob, id, thread, helper)).await;
    assert!(denied(&refused.expect_err("bob may not change the channel")));
    assert_eq!(asked.permissions(), permissions(&["bob: UpdateChannel(alice's) no"]));
    let (taken, asked) = world.asked(session.take_into_thread(&alice, id, thread, helper)).await;
    taken.expect("alice may change it, its actor running or not");
    assert_eq!(asked.permissions(), permissions(&["alice: UpdateChannel(alice's) yes"]));
    let (left, asked) = world.asked(session.let_go_from_thread(&bob, id, thread, helper)).await;
    assert!(denied(&left.expect_err("bob may not change the channel")));
    assert_eq!(asked.permissions(), permissions(&["bob: UpdateChannel(alice's) no"]));
    let (left, asked) = world.asked(session.let_go_from_thread(&alice, id, thread, helper)).await;
    left.expect("alice may change it");
    assert_eq!(asked.permissions(), permissions(&["alice: UpdateChannel(alice's) yes"]));
    world.kernel.stop_session(&alice, session_id).await.unwrap();
}

/// Issue 602: a thread whose circle is open draws in whoever writes in it and whom they mention,
/// and, as it is opened, the author of the message it hangs at - asking nothing of its own, not
/// even of one who may not change the channel, since whom it draws in takes part in the channel
/// already; what one outside a thread whose circle is closed writes there is refused as they
/// write it (issue 690) - that it draws nobody in, the channel's own tests hold.
#[tokio::test]
async fn a_thread_draws_in_whom_its_messages_concern_and_asks_nothing_of_its_own() {
    use caelumora_domain::chain::Position;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let alice = World::as_user(world.alice);
    let (hers, his) = (ActorId::User(world.alice), ActorId::User(world.bob));
    let id = main.id();
    let at_the_line = main.at_the_line(world.alice).await;
    let aside =
        session.open_thread(&alice, id, ThreadSpec::new(at_the_line)).await.expect("opened");
    // Drawn in as the author of the message it hangs at (issue 595), she leaves it again, so that
    // what draws her in below is what is said.
    session.leave_thread(&alice, id, aside, hers).await.expect("she leaves it");
    let closed = session
        .open_thread(
            &alice,
            id,
            ThreadSpec { circle: Circle::Closed, ..ThreadSpec::new(at_the_line) },
        )
        .await
        .expect("opened");
    let bobs = main.user_actor(world.bob).expect("bob's actor");
    let taking_part = |who: ActorId, thread: ThreadId| {
        let main = Arc::clone(&main);
        async move {
            let attended = main.attendance(who).await;
            attended.iter().any(|at| at.thread == thread && at.range.end == Position::MAX)
        }
    };
    let until_in = |who: ActorId, thread: ThreadId| async move {
        time::timeout(Duration::from_secs(5), async {
            while !taking_part(who, thread).await {
                time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("drawn in");
    };

    // Bob may not change the channel, and takes nobody in by hand; writing, he draws in.
    let word = Some("@alice, look".to_string());
    let writing = async {
        bobs.send_message(Some(aside), word, None, Vec::new()).await.expect("sent");
        until_in(his, aside).await;
        until_in(hers, aside).await;
    };
    let ((), asked) = world.asked(writing).await;
    assert!(!asked.lines().iter().any(|check| check.contains("UpdateChannel")), "{asked:#?}");

    // In a closed circle, what he writes is refused as he writes it (issue 690).
    let word = Some("@alice, here".to_string());
    let sent = bobs.send_message(Some(closed), word, None, Vec::new()).await;
    let refused = sent.expect_err("refused");
    let refused = refused.downcast_ref::<ChannelError>();
    assert!(matches!(refused, Some(ChannelError::ClosedCircle { .. })), "{refused:?}");
    // So is a command he issues there, said in its thread as a message is: before it is looked
    // for, asking nothing of the policy for it.
    let (issued, asked) = world.asked(bobs.execute_command(Some(closed), "help")).await;
    let refused = issued.expect_err("refused");
    let refused = refused.downcast_ref::<ChannelError>();
    assert!(matches!(refused, Some(ChannelError::ClosedCircle { .. })), "{refused:?}");
    assert!(!asked.lines().iter().any(|check| check.contains("ExecuteCommand")), "{asked:#?}");

    // Opening a thread at his message of the line draws him in, asking what opening asks alone.
    let at_his = main.at_the_line(world.bob).await;
    let (opened, asked) =
        world.asked(session.open_thread(&alice, id, ThreadSpec::new(at_his))).await;
    let asked = asked.lines();
    let opened = opened.expect("opened");
    assert!(taking_part(his, opened).await, "its message's author");
    assert!(!asked.iter().any(|check| check.contains("UpdateChannel")), "{asked:#?}");
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Issue 598: a thread that owns the agent it is founded with is closed with it, in the closer's
/// name: whether they may close it is asked ahead, with the agent aside, so that nobody is let go
/// for a closing refused; then the agent leaves by its owner's own act, and is deleted
/// (`DeleteAgent`). Another than its owner cannot have it leave, and closes nothing.
#[tokio::test]
async fn a_thread_is_closed_with_the_agent_it_owns_by_its_owner_alone() {
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let bobs_helper = ActorId::Agent(world.agent("bobs-helper", world.bob, &shared).await);
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let line = main.at_the_line(world.alice).await;
    let owning = ThreadSpec {
        founders: vec![bobs_helper],
        circle: Circle::Closed,
        owns_founders: true,
        ..ThreadSpec::new(line)
    };
    let bobs = session.open_thread(&bob, main.id(), owning).await.expect("bob founds it");

    let (refused, asked) = world.asked(main.close_thread_by_procedure(&alice, bobs)).await;
    let refused = refused.expect_err("not hers to have leave");
    assert!(denied(&refused), "{refused}");
    assert_eq!(
        asked.lines(),
        lines(&[
            "alice: GetSession(alice's) yes",
            "alice: GetChannel(alice's) yes",
            "alice: Cleared(alice) internal",
            // Whether she may close it, asked ahead with the agent aside: the channel's owner may.
            "alice: UpdateChannel(alice's) yes",
        ]),
        "then his agent is not hers to have leave (structural)"
    );
    assert!(session.session().takes_part(bobs_helper), "nobody let go");

    let (closed, asked) = world.asked(main.close_thread_by_procedure(&bob, bobs)).await;
    assert!(closed.expect("his to close"), "closed");
    assert_eq!(
        asked.lines(),
        lines(&[
            "bob: GetSession(alice's) yes",
            "bob: GetChannel(alice's) yes",
            "bob: Cleared(bob) internal",
            // Whoever opened it is asked nothing to close it; his agent leaves by his own act.
            "bob as bobs-helper: LeaveSession(alice's) yes",
            // Deleted, by the manager, then by the store; the thread closed last, asking nothing.
            "bob: GetAgent(bob's) yes",
            "bob: DeleteAgent(bob's) yes",
            "bob: GetAgent(bob's) yes",
            "bob: DeleteAgent(bob's) yes",
        ]),
        "{asked:#?}"
    );
    assert!(!session.session().takes_part(bobs_helper), "his agent let go");
}

/// Issue 598: a thread that owns its agent is closed with it in this order - whether it may be
/// closed asked ahead, the agent let go and deleted, the thread closed last, asking again whether
/// it may -, so that a closing that stops half-way leaves the thread open, its agent findable.
/// Here its opener is alice's agent, and alice, who owns the channel, closes it.
#[tokio::test]
async fn a_thread_is_closed_after_the_agent_it_owns_is_deleted() {
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let personality = world.personality("helper", Some(world.alice), &[]).await;
    let lead = world.agent("lead", world.alice, &personality).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    let session = world.session_of(&[], &[lead], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let line = main.at_the_line(world.alice).await;
    // Her agent, acting for her, with her roles.
    let alice = World::as_user(world.alice);
    let caller = ActorId::Agent(lead);
    let leads = SecurityContext { caller_id: caller, initiator_id: caller, ..alice.clone() };
    let owning = ThreadSpec {
        founders: vec![ActorId::Agent(helper)],
        circle: Circle::Closed,
        owns_founders: true,
        ..ThreadSpec::new(line)
    };
    let thread = session.open_thread(&leads, main.id(), owning).await.expect("its lead founds it");

    let (closed, asked) = world.asked(main.close_thread_by_procedure(&alice, thread)).await;
    assert!(closed.expect("hers to close"), "closed");
    assert_eq!(
        asked.lines(),
        lines(&[
            "alice: GetSession(alice's) yes",
            "alice: GetChannel(alice's) yes",
            "alice: Cleared(alice) internal",
            // Whether she may close it, asked ahead with the agent aside: the channel's owner may.
            "alice: UpdateChannel(alice's) yes",
            // Her agent leaves by her own act, and is deleted - by the manager, then the store.
            "alice as helper: LeaveSession(alice's) yes",
            "alice: GetAgent(alice's) yes",
            "alice: DeleteAgent(alice's) yes",
            "alice: GetAgent(alice's) yes",
            "alice: DeleteAgent(alice's) yes",
            // The thread closed last, asked again by the channel as it closes it.
            "alice: UpdateChannel(alice's) yes",
        ]),
        "{asked:#?}"
    );
}

/// Issue 598: the kernel closes a thread that owns another's agent - as its follower does once the
/// thread's delegation was let go -: it may close it, the agent leaves as by its own act, asked in
/// the agent's own context, and is deleted.
#[tokio::test]
async fn the_kernel_closes_a_thread_with_the_agent_it_owns_as_its_owner_would() {
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let bobs_helper = ActorId::Agent(world.agent("bobs-helper", world.bob, &shared).await);
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let bob = World::as_user(world.bob);
    let line = main.at_the_line(world.alice).await;
    let owning = ThreadSpec {
        founders: vec![bobs_helper],
        circle: Circle::Closed,
        owns_founders: true,
        ..ThreadSpec::new(line)
    };
    let bobs = session.open_thread(&bob, main.id(), owning).await.expect("bob founds it");

    let kernel = World::system();
    let (closed, asked) = world.asked(main.close_thread_by_procedure(&kernel, bobs)).await;
    assert!(closed.expect("the kernel's to close"), "closed");
    assert_eq!(
        asked.permissions(),
        // The kernel is asked nothing; its leave is asked of the agent, as by its own act.
        permissions(&["bob as bobs-helper: LeaveSession(alice's) yes"]),
        "{asked:#?}"
    );
    assert!(!session.session().takes_part(bobs_helper), "his agent let go");
    let helper = bobs_helper.as_agent_id().expect("an agent");
    let agents = world.entity_store::<Agent>();
    assert!(agents.get_deleted(&World::system(), helper).await.is_ok(), "and deleted");
}

/// Issue 557: whoever reads a channel opens a thread in it (`OpenThreadChannel`), founded with
/// their own agents - taken into the session and the channel without the right to change either, so
/// that a participant who does not own the session can start a sub-agent - and never with
/// another's. A person opens one at another thread under what opening one at the line asks, as an
/// agent does (issue 649). A thread is closed by whoever opened it, or whoever may change the
/// channel.
#[tokio::test]
async fn a_thread_is_opened_by_a_reader_with_their_own_and_closed_by_its_opener_or_owner() {
    use caelumora_domain::actor::Envelope;
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let bobs_helper = ActorId::Agent(world.agent("bobs-helper", world.bob, &shared).await);
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let line = main.at_the_line(world.alice).await;

    let carol_id = ActorId::User(world.carol);
    let (refused, asked) = world
        .asked(session.open_thread(
            &bob,
            main.id(),
            ThreadSpec { founders: vec![carol_id], ..ThreadSpec::new(line) },
        ))
        .await;
    let asked = asked.lines();
    assert!(denied(&refused.expect_err("carol is not bob's own")));
    assert!(asked.contains(&"bob: OpenThreadChannel(alice's) yes".to_string()), "{asked:?}");
    assert!(!session.session().takes_part(carol_id), "nothing was stored");
    let opened = |e: &Envelope| matches!(e.event, ActorEvent::ThreadOpened { .. });
    assert!(!main.history_entries().await.iter().any(opened), "asked before the thread is there");

    // Its circle closed, so that nobody is drawn in - the author of the message it hangs at - and
    // it is closed once his agent is let go.
    let founded =
        ThreadSpec { founders: vec![bobs_helper], circle: Circle::Closed, ..ThreadSpec::new(line) };
    let (opened, asked) = world.asked(session.open_thread(&bob, main.id(), founded)).await;
    let bobs = opened.expect("bob reads the channel and founds it with his own");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            // Opening it.
            "bob: OpenThreadChannel(alice's) yes",
            // His agent: may it run and is it cleared; neither the session nor the channel is
            // changed in his name.
            "bob as bobs-helper: GetPersonality(bob's) yes",
            "bob: Cleared(bobs-helper) internal",
        ]),
        "{asked:#?}"
    );
    assert!(session.session().takes_part(bobs_helper), "his agent is in the session");

    let (closed, asked) = world.asked(main.close_thread_by_procedure(&alice, bobs)).await;
    let refused = closed.expect_err("someone takes part in it");
    assert!(
        matches!(refused.downcast_ref::<ChannelError>(), Some(ChannelError::ThreadNotEmpty { .. })),
        "{refused}"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: UpdateChannel(alice's) yes"]),
        "the channel's owner may"
    );
    session.leave(&bob, bobs_helper).await.expect("bob takes his agent out");
    let (closed, asked) = world.asked(main.close_thread_by_procedure(&bob, bobs)).await;
    assert!(closed.expect("his to close"), "closed");
    assert_eq!(
        asked.permissions(),
        permissions(&[]),
        "whoever opened it is asked nothing beyond reaching it"
    );
    let hers =
        session.open_thread(&alice, main.id(), ThreadSpec::new(line)).await.expect("alice's own");
    let (refused, asked) = world.asked(main.close_thread_by_procedure(&bob, hers)).await;
    assert!(denied(&refused.expect_err("neither his nor his channel to change")));
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: UpdateChannel(alice's) no"]),
        "asked as changing the channel"
    );
    let at_hers = ThreadOrigin { thread: hers, message: main.said_by(world.alice, hers).await };
    let (deeper, asked) =
        world.asked(session.open_thread(&alice, main.id(), ThreadSpec::new(at_hers))).await;
    deeper.expect("alice branches at her thread");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: OpenThreadChannel(alice's) yes"]),
        "asked as opening one at the line"
    );
    let (his, asked) =
        world.asked(session.open_thread(&bob, main.id(), ThreadSpec::new(at_hers))).await;
    his.expect("bob reads the channel and branches at her thread, though he takes no part in it");
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: OpenThreadChannel(alice's) yes"]),
        "asked as opening one at the line"
    );

    let carol = World::as_user(world.carol);
    let (refused, asked) =
        world.asked(session.open_thread(&carol, main.id(), ThreadSpec::new(line))).await;
    let asked = asked.lines();
    let refused = refused.expect_err("carol does not read it");
    assert!(
        matches!(refused.downcast_ref::<SessionError>(), Some(SessionError::NotFound(_))),
        "answered as not there, not even the session, as opening a thread opens it: {refused}"
    );
    assert!(!asked.iter().any(|line| line.contains("OpenThreadChannel")), "{asked:?}");
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Issue 659: a thread is opened and closed in a session that does not run under what opening and
/// closing it ask in one that runs, and the session is not started.
#[tokio::test]
async fn a_thread_is_opened_and_closed_in_a_session_that_does_not_run_as_in_one_that_runs() {
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let bobs_helper = ActorId::Agent(world.agent("bobs-helper", world.bob, &shared).await);
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let line = main.at_the_line(world.alice).await;
    let (id, channel) = (session.id(), main.id());
    drop((session, main));
    assert!(world.kernel.stop_session(&alice, id).await.unwrap());
    let procedures = world.kernel.procedures();
    let founded =
        ThreadSpec { founders: vec![bobs_helper], circle: Circle::Closed, ..ThreadSpec::new(line) };
    let opening = thread::Open::new(&bob, id, channel, founded);
    let (opened, asked) = world.asked(procedures.run(opening)).await;
    let stopped = opened.expect("his own to found it with, running or not");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "bob: OpenThreadChannel(alice's) yes",
            "bob as bobs-helper: GetPersonality(bob's) yes",
            "bob: Cleared(bobs-helper) internal",
        ]),
        "asked the same: {asked:#?}"
    );
    let closing = |context: &SecurityContext| thread::Close::new(context, id, channel, stopped);
    let (closed, asked) = world.asked(procedures.run(closing(&alice))).await;
    let refused = closed.expect_err("someone takes part in it, running or not").untyped();
    assert!(
        matches!(refused.downcast_ref::<ChannelError>(), Some(ChannelError::ThreadNotEmpty { .. })),
        "{refused}"
    );
    assert_eq!(asked.permissions(), permissions(&["alice: UpdateChannel(alice's) yes"]));
    let leaving = LetGo::leaving(&bob, id, bobs_helper, None);
    procedures.run(leaving).await.expect("bob takes his agent out");
    let (closed, asked) = world.asked(procedures.run(closing(&bob))).await;
    assert!(closed.expect("his to close, running or not"), "closed");
    assert_eq!(asked.permissions(), permissions(&[]), "asked nothing beyond reaching it");
    assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started");
}

/// Issue 557: whoever reads a channel delegates into a thread of it, in their own name - its brief
/// given by the thread's delegate, which nothing asks again -, and nobody who does not read it.
#[tokio::test]
async fn a_brief_is_delegated_by_a_reader_of_the_channel_in_their_own_name() {
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let bobs_helper = ActorId::Agent(world.agent("bobs-helper", world.bob, &shared).await);
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let bob = World::as_user(world.bob);
    let line = main.at_the_line(world.alice).await;
    let thread = session
        .open_thread(
            &bob,
            main.id(),
            ThreadSpec {
                circle: Circle::Closed,
                founders: vec![bobs_helper],
                ..ThreadSpec::new(line)
            },
        )
        .await
        .unwrap();

    let carol = World::as_user(world.carol);
    let (refused, asked) = world
        .asked(main.delegate(
            &carol,
            thread,
            bobs_helper,
            "mine".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        ))
        .await;
    assert!(denied(&refused.expect_err("carol does not read the channel")));
    assert_eq!(
        asked.permissions(),
        permissions(&["carol: GetChannel(alice's) no"]),
        "asked as reading it"
    );

    let (delegated, asked) = world
        .asked(main.delegate(
            &bob,
            thread,
            bobs_helper,
            "look it up".to_string(),
            given_from(ThreadId::line(main.id())),
            None,
        ))
        .await;
    delegated.expect("bob reads the channel");
    // Delegating waits until the brief is recorded (issue 598): what the delegate gives is admitted
    // meanwhile, in its own context; in bob's, nothing is asked beyond reading the channel.
    let needed = asked.permissions();
    let his: Vec<&String> = needed.iter().filter(|line| line.starts_with("bob: ")).collect();
    assert!(his.is_empty(), "{asked:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 557: a thread is cancelled and woken under what cancelling and waking its channel ask - a
/// thread is part of its channel -, asked first, before anything of the thread is looked at.
#[tokio::test]
async fn a_thread_is_cancelled_and_woken_as_its_channel_is() {
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let bobs_helper = ActorId::Agent(world.agent("bobs-helper", world.bob, &shared).await);
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let bob = World::as_user(world.bob);
    let line = main.at_the_line(world.alice).await;
    let thread = session
        .open_thread(
            &bob,
            main.id(),
            ThreadSpec { founders: vec![bobs_helper], ..ThreadSpec::new(line) },
        )
        .await
        .unwrap();

    let carol = World::as_user(world.carol);
    let (refused, asked) = world.asked(main.cancel(&carol, Some(thread))).await;
    assert!(denied(&refused.expect_err("carol may not cancel it")));
    assert_eq!(asked.permissions(), permissions(&["carol: CancelChannel(alice's) no"]));
    let (refused, asked) = world.asked(main.wakeup(&carol, Some(thread))).await;
    assert!(denied(&refused.expect_err("nor wake it")));
    assert_eq!(asked.permissions(), permissions(&["carol: WakeChannel(alice's) no"]));
    let elsewhere = Some(ThreadId::new());
    let refused = main.cancel(&carol, elsewhere).await.expect_err("nor any other");
    assert!(denied(&refused), "refused before the thread is looked at: {refused}");
    let refused = main.wakeup(&carol, elsewhere).await.expect_err("nor wake any other");
    assert!(denied(&refused), "refused before the thread is looked at: {refused}");

    let (cancelled, asked) = world.asked(main.cancel(&bob, Some(thread))).await;
    cancelled.expect("bob may");
    assert_eq!(asked.permissions(), permissions(&["bob: CancelChannel(alice's) yes"]));
    let (woken, asked) = world.asked(main.wakeup(&bob, Some(thread))).await;
    woken.expect("bob may");
    assert_eq!(asked.permissions(), permissions(&["bob: WakeChannel(alice's) yes"]));
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 642: what a participant may do in the place it takes part in, it does as itself - an agent
/// taking part in a channel its owner may not read cancels and wakes there, as it reads it -, and
/// its owner gains nothing by it.
#[tokio::test]
async fn an_agent_acts_in_the_conversation_it_takes_part_in_as_itself() {
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let shared = world.personality("shared", Some(world.carol), &[world.alice]).await;
    let helper = world.agent("carols-helper", world.carol, &shared).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let carol = World::as_user(world.carol);
    let owner = ActorId::User(world.carol);
    let as_helper = carol.next(ActorId::Agent(helper), owner, owner).with_roles(vec![*STAFF], None);

    let (cancelled, asked) = world.asked(main.cancel(&as_helper, None)).await;
    cancelled.expect("it takes part in the channel");
    let cancelling = "carol as carols-helper: CancelChannel(alice's) yes";
    assert_eq!(asked.permissions(), permissions(&[cancelling]));
    let (woken, asked) = world.asked(main.wakeup(&as_helper, None)).await;
    woken.expect("and wakes it");
    let waking = "carol as carols-helper: WakeChannel(alice's) yes";
    assert_eq!(asked.permissions(), permissions(&[waking]));

    let (refused, asked) = world.asked(main.cancel(&carol, None)).await;
    assert!(denied(&refused.expect_err("carol does not read the channel")));
    assert_eq!(asked.permissions(), permissions(&["carol: CancelChannel(alice's) no"]));
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// An agent is taken in only by who may read it (issue 14): nobody brings
/// in an agent whose tools, and the credentials behind them, they may not
/// use - and only one that may run, whose personality is its to read.
#[tokio::test]
async fn an_agent_is_taken_in_only_by_who_may_read_it_and_only_if_it_may_run() {
    let world = World::new().await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice, world.carol]).await;
    let bobs_helper = world.agent("bobs-helper", world.bob, &shared).await;
    let alices_helper = world.agent("alices-helper", world.alice, &shared).await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let alice = World::as_user(world.alice);

    let (refused, asked) = world
        .asked(session.add_participant(
            &alice,
            ActorId::Agent(bobs_helper),
            Some((main.id(), HistoryAccess::All)),
        ))
        .await;
    let asked = asked.lines();
    assert!(not_found(&refused.expect_err("not hers to read")), "answered as not there");
    assert_eq!(
        asked.last().map(String::as_str),
        Some("alice: GetAgent(bob's) no"),
        "asked after what is hers to ask: {asked:?}"
    );

    let mut withdrawn =
        Personality { security_attributes: attributes(Some(world.bob), &[world.carol]), ..shared };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::as_user(world.bob), &mut withdrawn)
        .await
        .unwrap();
    let (refused, asked) = world
        .asked(session.add_participant(
            &alice,
            ActorId::Agent(alices_helper),
            Some((main.id(), HistoryAccess::All)),
        ))
        .await;
    let asked = asked.lines();
    assert!(denied(&refused.expect_err("it may not run")));
    assert_eq!(
        asked.last().map(String::as_str),
        Some("alice as alices-helper: GetPersonality(bob's) no"),
        "its personality, in its own name: {asked:?}"
    );
    assert!(
        !session
            .session()
            .participants
            .iter()
            .any(|p| p.actor_id() == ActorId::Agent(alices_helper)),
        "nothing was stored"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Who is not cleared for the channel is not taken in - into the channel,
/// nor into the session: everything is asked before anything is stored. An
/// agent is cleared by its owner and, if its personality limits it, by
/// those roles, too.
#[tokio::test]
async fn who_is_not_cleared_for_the_channel_is_not_taken_in() {
    let world = World::new().await;
    let dave = make_user("dave");
    record_users(world.kernel.entity_stores(), &[&dave]).await;
    let mut limited = Personality {
        roles: Some(vec![]),
        ..world.personality("limited", Some(world.alice), &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::as_user(world.alice), &mut limited)
        .await
        .unwrap();
    let helper = world.agent("limited-helper", world.alice, &limited).await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let alice = World::as_user(world.alice);

    for (who, what) in [
        (ActorId::User(dave.id), "a user without a role"),
        (ActorId::Agent(helper), "an agent its personality limits"),
    ] {
        let refused = session
            .add_participant(&alice, who, Some((main.id(), HistoryAccess::All)))
            .await
            .expect_err(what);
        assert!(
            matches!(refused.downcast_ref::<ChannelError>(), Some(ChannelError::NotCleared { .. })),
            "{what}: {refused:#}"
        );
        assert!(
            !session.session().participants.iter().any(|p| p.actor_id() == who),
            "{what}: not in the session either"
        );
    }
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Issue 605: an agent whose personality limits it to a role its owner does not hold reads, in
/// the context its controller gives it, what an entry for its owner's role and one for its limit's
/// role grant together - the limit asked beside the owner's roles -, and not what only one of
/// them grants.
#[tokio::test]
async fn an_agent_reads_by_its_owners_role_and_its_limit_together() {
    let world = World::new().await;
    let accountant = RoleId::new();
    let personalities = &world.kernel.entity_stores().personalities;
    let mut accounting = Personality {
        roles: Some(vec![accountant]),
        ..world.personality("accounting", Some(world.alice), &[]).await
    };
    personalities.update(&World::as_user(world.alice), &mut accounting).await.unwrap();
    let helper = world.agent("accounting-helper", world.alice, &accounting).await;
    let controller =
        world.kernel.agent_manager().controller(&SecurityContext::system(), helper).await.unwrap();
    let as_agent = controller.security_context(accounting.limiting_roles());

    for (name, roles, readable) in [
        ("both", vec![*STAFF, accountant], true),
        ("staff", vec![*STAFF], false),
        ("accounts", vec![accountant], false),
    ] {
        let mut shared = world.personality(name, Some(world.bob), &[]).await;
        shared.security_attributes = roles.into_iter().fold(
            shared.security_attributes,
            |attributes: SecurityAttributes, role| {
                attributes.granting(Subject::Role(role), Grant::Read)
            },
        );
        personalities.update(&World::as_user(world.bob), &mut shared).await.unwrap();
        let read = personalities.get(&as_agent, shared.id).await;
        assert_eq!(read.is_ok(), readable, "{name}: {read:?}");
    }
}

/// Searching whom to take in is for whoever may change the session: the
/// search tells who exists. It shows who is found with whether they take
/// part, and why they cannot be taken in - coarsely, never which clearance
/// is missing, and to nobody else, who may name someone (issue 555).
#[tokio::test]
async fn searching_whom_to_take_in_is_for_whoever_may_change_the_session() {
    use caelumora_domain::snapshot::CandidateRefusal;
    let world = World::new().await;
    let dave = make_user("dave");
    record_users(world.kernel.entity_stores(), &[&dave]).await;
    let session = world.shared_session(&[], &[]).await;
    let main = session.channels()[0].id();
    let views = |user| world.kernel.views(Viewer::new(World::as_user(user)));

    let his = views(world.bob).session(session.id()).await.unwrap();
    assert!(
        matches!(his.candidates(&prefix("ca"), Some(main)).await, Err(ViewError::NotPermitted(_))),
        "bob may not change the session"
    );

    let hers = views(world.alice).session(session.id()).await.unwrap();
    assert!(
        hers.candidates(&prefix("c"), Some(main)).await.unwrap().is_empty(),
        "a single character finds nobody"
    );
    let found = |typed: &'static str| {
        let hers = hers.clone();
        async move { hers.candidates(&prefix(typed), Some(main)).await.unwrap() }
    };
    let carol = found("CA").await;
    assert!(
        matches!(
            carol.as_slice(),
            [c] if c.id == ActorId::User(world.carol) && !c.in_session && c.refusal.is_none()
        ),
        "carol, to be taken in: {carol:?}"
    );
    let bob = found("bo").await;
    assert!(
        matches!(bob.as_slice(), [b] if b.in_session && b.in_channel),
        "bob takes part: {bob:?}"
    );
    let dave_found = found("da").await;
    assert!(
        matches!(
            dave_found.as_slice(),
            [d] if d.id == ActorId::User(dave.id)
                && d.refusal == Some(CandidateRefusal::NotCleared)
        ),
        "dave exists, but is not cleared: {dave_found:?}"
    );
    let named = NameMatch::Exact(Name::new("dave").unwrap());
    let dave_named = his.candidates(&named, Some(main)).await.unwrap();
    assert!(
        matches!(
            dave_named.as_slice(),
            [d] if d.id == ActorId::User(dave.id) && d.refusal.is_none()
        ),
        "named by bob, who may not change the session: not whether dave is cleared"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 659: searching whom to take in finds in a session that does not run whom it finds in one
/// that runs - with why they cannot be taken in, asked the same -, and starts it not.
#[tokio::test]
async fn searching_whom_to_take_in_finds_the_same_in_a_session_that_does_not_run() {
    let world = World::new().await;
    let dave = make_user("dave");
    record_users(world.kernel.entity_stores(), &[&dave]).await;
    let session = world.shared_session(&[], &[]).await;
    let (id, main) = (session.id(), session.channels()[0].id());
    drop(session);
    let alice = World::as_user(world.alice);
    let views = world.kernel.views(Viewer::new(alice.clone()));
    let search = async || {
        let hers = views.session(id).await.unwrap();
        let mut found = Vec::new();
        for typed in ["ca", "bo", "da"] {
            let (candidates, asked) =
                world.asked(hers.candidates(&prefix(typed), Some(main))).await;
            let candidates = candidates.unwrap();
            let seen: Vec<_> =
                candidates.iter().map(|c| (c.id, c.in_session, c.in_channel, c.refusal)).collect();
            found.push((seen, asked.lines()));
        }
        found
    };
    let running = search().await;
    assert!(running.iter().all(|(seen, _)| seen.len() == 1), "one found each: {running:#?}");
    assert!(world.kernel.stop_session(&alice, id).await.unwrap());
    let stopped = search().await;
    assert_eq!(stopped, running, "found and asked the same");
    assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started");
}

/// A search by a prefix, as the dialog types it.
fn prefix(typed: &str) -> NameMatch {
    NameMatch::Prefix(typed.to_string())
}

/// Whom a whole name finds (issue 555) is answered whoever asks: it tells nothing the stores do
/// not let them read anyway. It finds those nearest from the channel - its scope, the session with
/// its participants, the viewer's own, the global scope -, several if they are equally near, and
/// nothing in another user's scope that does not take part, even if the viewer may read it.
#[tokio::test]
async fn a_whole_name_finds_the_nearest_whoever_asks() {
    let world = World::new().await;
    let plain = world.personality("plain", None, &[]).await;
    let waiting = world.agent("helper", world.alice, &plain).await;
    let session = world.shared_session(&[], &[waiting]).await;
    let main = session.channels()[0].id();
    let in_main = Scope::ChannelScope { session_id: session.id(), channel_id: main };
    let in_session = Scope::SessionScope { session_id: session.id() };
    let hers = Scope::UserScope { user_id: world.alice };
    let bobs = Scope::UserScope { user_id: world.bob };
    let agent = |name: &'static str, scope: Scope, owner: UserId| {
        let (world, plain) = (&world, &plain);
        async move { ActorId::Agent(world.agent_in(name, scope, owner, plain).await) }
    };
    let take_in = |agent: ActorId| {
        let alice = World::as_user(world.alice);
        let session = Arc::clone(&session);
        async move { session.add_participant(&alice, agent, None).await.unwrap() }
    };
    let views = |user| world.kernel.views(Viewer::new(World::as_user(user)));
    let (alice, bob) = (world.alice, world.bob);
    let session_id = session.id();
    let found_from = |user: UserId, name: &'static str, channel: Option<ChannelId>| {
        let views = views(user);
        async move {
            let session = views.session(session_id).await.unwrap();
            let exact = NameMatch::Exact(Name::new(name).unwrap());
            let found = session.candidates(&exact, channel).await.unwrap();
            found.into_iter().map(|c| c.id).collect::<Vec<_>>()
        }
    };
    let found = |user: UserId, name: &'static str| found_from(user, name, Some(main));

    agent("helper", hers.clone(), alice).await;
    assert_eq!(found(alice, "HELPER").await, [ActorId::Agent(waiting)], "a participant first");

    agent("deploy", Scope::GlobalScope, alice).await;
    let her_deploy = agent("deploy", hers, alice).await;
    assert_eq!(found(alice, "deploy").await, [her_deploy], "her own before the global one");
    let main_deploy = agent("deploy", in_main.clone(), alice).await;
    assert_eq!(found(alice, "deploy").await, [main_deploy], "the channel's before all");

    let carol = agent("carol", Scope::GlobalScope, alice).await;
    let both = found(alice, "carol").await;
    assert!(
        both.len() == 2 && both.contains(&ActorId::User(world.carol)) && both.contains(&carol),
        "a user and an agent equally near: {both:?}"
    );
    let session_carol = agent("carol", in_session.clone(), alice).await;
    assert_eq!(found(alice, "carol").await, [session_carol], "the session's before the global");

    let in_his = agent("reviewer", bobs, alice).await;
    let listed = views(alice).session(session_id).await.unwrap();
    let listed = listed.candidates(&prefix("reviewer"), Some(main)).await.unwrap();
    assert!(listed.iter().any(|c| c.id == in_his), "hers to read, so the dialog lists it");
    assert!(found(alice, "reviewer").await.is_empty(), "but not in another user's scope");
    take_in(in_his).await;
    assert_eq!(found(alice, "reviewer").await, [in_his], "unless it takes part: in the session");

    let in_session_scout = agent("scout", in_session, alice).await;
    let main_scout = agent("scout", in_main, alice).await;
    take_in(main_scout).await;
    assert_eq!(found(alice, "scout").await, [main_scout], "a participant in the channel's scope");
    let from_session = found_from(alice, "scout", None).await;
    assert!(
        from_session.len() == 2
            && from_session.contains(&in_session_scout)
            && from_session.contains(&main_scout),
        "from the session, a participant lies in it, as one of its scope: {from_session:?}"
    );
    assert_eq!(found(bob, "bob").await, [ActorId::User(bob)], "who may not change it asks, too");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

// --- Messages ----------------------------------------------------------------

/// M0: a message enters the channel as its sender classified it, if the flow lets it in (issue
/// 133) - decided by the channel alone, in order, as it admits the message (issue 304): her actor
/// asks nothing. What is not let in, its sender is told, and why (`EventRejected`); nobody else
/// hears of it.
#[tokio::test]
async fn a_message_is_let_in_by_the_channel_and_its_sender_told_if_not() {
    use caelumora_domain::actor::ActorEvent;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let (alice, bob) = (main.user_actor(world.alice).unwrap(), main.user_actor(world.bob).unwrap());
    let (mut hers, mut his) = (alice.watch(), bob.watch());

    let (rejection, asked) = world
        .asked(async {
            alice
                .send_message(
                    None,
                    Some("secret".to_string()),
                    Some(Classification::general(Confidentiality::Confidential)),
                    Vec::new(),
                )
                .await
                .expect("sent: the channel decides");
            shown(&mut hers, "EventRejected").await
        })
        .await;
    let ActorEvent::EventRejected { rejected, message, reason } = rejection else { unreachable!() };
    assert_eq!(
        (rejected.as_str(), reason),
        ("CompleteMessageGenerated", Rejection::ClassificationRefused),
        "above the channel"
    );
    assert!(message.is_some(), "naming the message");
    assert_eq!(asked.lines(), lines(&["alice: Publish no"]), "asked by the channel alone");

    alice.send_message(None, Some("hello".to_string()), None, Vec::new()).await.expect("sent");
    let ActorEvent::CompleteMessageGenerated(said) =
        shown(&mut his, "CompleteMessageGenerated").await
    else {
        unreachable!()
    };
    assert_eq!(
        (said.content.as_deref(), Some(said.id) != message),
        (Some("hello"), true),
        "he hears what was let in, and nothing of what was not"
    );
    while let Ok(Some(envelope)) = his.try_recv() {
        assert_ne!(envelope.event.kind(), "EventRejected", "nor of the rejection");
    }
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// What the channel records of a turn besides its messages comes from an actor with turns of its
/// own alone, as the channel admits it (issue 643, `SentBy::Turns`): asked of the actor
/// (`Actor::turns`), not of its id. An actor without - a thread's delegate, forged here to send the
/// end of a turn - is refused at the door, told why, and the history keeps nothing of the turn.
#[tokio::test]
async fn the_end_of_a_turn_is_let_in_from_an_actor_with_turns_of_its_own_alone() {
    use caelumora_domain::actor::{Envelope, EventContext};
    use caelumora_domain::chain::Position;
    use caelumora_domain::channel::{Brief, BriefStage, Delegation, Word};
    use caelumora_domain::message::{Message, MessageId};
    use caelumora_domain::turn::GivenUpReason;
    use caelumora_domain::work::TurnId;
    use std::collections::VecDeque;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let (hers, his) = (ActorId::User(world.alice), ActorId::User(world.bob));
    let message = Message {
        sender_id: his,
        content: Some("look".to_string()),
        ..make_message(MessageId::new())
    };
    let given = BriefStage::Given { at: Position::START };
    let brief = Brief { message, calling_message: MessageId::new(), stage: given };
    let briefs = VecDeque::from([brief]);
    let delegation = Delegation {
        giver: his,
        recipient: hers,
        initiator: hers,
        briefs,
        word: Word::NotDue,
        briefed_in: None,
    };

    let thread = main
        .forge_delegate(delegation, |thread| {
            let sender_id = ActorId::Delegate(thread);
            let context = EventContext { sender_id, thread_id: thread, ..main.event_context() };
            let given_up =
                ActorEvent::TurnGivenUp { turn_id: TurnId::new(), reason: GivenUpReason::Left };
            vec![Envelope::new(context, given_up)]
        })
        .await;

    let rejected = |entry: &Envelope| {
        matches!(
            &entry.event,
            ActorEvent::EventRejected { rejected, reason: Rejection::Invalid, .. }
                if rejected == "TurnGivenUp"
        )
    };
    let entries = main.history_once(|entries| entries.iter().any(rejected)).await;
    assert!(
        !entries.iter().any(|entry| matches!(entry.event, ActorEvent::TurnGivenUp { .. })),
        "nothing of the turn of an actor without turns in thread {thread}: {entries:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A nudge is let in from anyone in the channel, an agent as a person (issue 649,
/// `SentBy::Anyone`), asking nothing of the policy, for someone else taking part - not the sender
/// itself, not a stranger. An agent's nudge does not end the quiet of a thread a person cancelled:
/// it asks no agent there, and a user still, as a quiet thread asks its users. The agents' actors
/// are forged, since no agent sends a nudge of its own yet.
#[tokio::test]
async fn an_agents_nudge_is_let_in_as_a_persons_but_ends_no_quiet() {
    use caelumora_domain::actor::{Envelope, EventContext, RequestReason};
    use caelumora_domain::chain::Node;
    use caelumora_domain::history::Recorded;
    let world = World::new().await;
    let personality = world.personality("nudging", Some(world.alice), &[]).await;
    let nudging = world.agent("nudging", world.alice, &personality).await;
    let later = world.agent("later", world.alice, &personality).await;
    let session = world.shared_session(&[], &[nudging, later]).await;
    let main = Arc::clone(&session.channels()[0]);
    let his = ActorId::User(world.bob);
    let stranger = ActorId::Agent(AgentId::new());
    let nudges = |agent: AgentId, participants: Vec<ActorId>| {
        let sender_id = ActorId::Agent(agent);
        let nudge = |participant| {
            let context = EventContext { sender_id, ..main.event_context() };
            Envelope::new(context, ActorEvent::NudgeRequested { participant })
        };
        participants.into_iter().map(nudge).collect()
    };
    let requested = |entry: &Envelope| {
        matches!(entry.event, ActorEvent::ResponseRequested { reason: RequestReason::Nudged })
    };
    let rejected = |entries: &[Envelope]| {
        let nudge = |entry: &&Envelope| {
            matches!(
                &entry.event,
                ActorEvent::EventRejected { rejected, reason: Rejection::Invalid, .. }
                    if rejected == "NudgeRequested"
            )
        };
        entries.iter().filter(nudge).count()
    };

    let its = ActorId::Agent(nudging);
    let forged = main.forge_agent(nudging, nudges(nudging, vec![his, its, stranger]));
    let (entries, asked) = world
        .asked(async {
            forged.await;
            main.history_once(|entries| entries.iter().any(requested) && rejected(entries) == 2)
                .await
        })
        .await;
    assert_eq!(entries.iter().filter(|entry| requested(entry)).count(), 1, "bob alone is asked");
    assert_eq!(asked.permissions(), permissions(&[]), "a nudge asks nothing of the policy");

    // Quiet after alice's cancel, an agent's nudge of another agent asks nobody, and its nudge of
    // bob asks him, the thread staying quiet: a self-nudge behind them tells when all were taken
    // in.
    main.cancel(&World::as_user(world.alice), None).await.expect("hers to cancel");
    main.forge_agent(later, nudges(later, vec![its, his, ActorId::Agent(later)])).await;
    main.history_once(|entries| rejected(entries) == 3).await;
    let asked = main
        .reading_history(|history| {
            let asked = |node: &Node<Recorded>| {
                requested(&node.entry.envelope).then(|| node.entry.recipients.named.clone())
            };
            history.entries().filter_map(asked).collect::<Vec<_>>()
        })
        .await;
    assert_eq!(asked, [vec![his], vec![his]], "bob again, and no agent in the quiet thread");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// M1: a message is its author's to modify and to take back (issue 234) - not another
/// participant's. Asked by the channel alone, as it admits the change (issue 304), with whether the
/// modified message may enter the channel as classified; who is rejected is told why
/// (`EventRejected`). Another's message modified would speak as its author, which nobody's actor
/// can send (issue 228): it is refused by his actor, which asks nothing.
#[tokio::test]
async fn a_message_is_modified_and_taken_back_by_its_author_alone() {
    use caelumora_domain::actor::ActorEvent;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let (alice, bob) = (main.user_actor(world.alice).unwrap(), main.user_actor(world.bob).unwrap());
    let mut watch = bob.watch();
    alice.send_message(None, Some("helo".to_string()), None, Vec::new()).await.expect("sent");
    let ActorEvent::CompleteMessageGenerated(said) =
        shown(&mut watch, "CompleteMessageGenerated").await
    else {
        unreachable!()
    };
    let said = said.id;

    let (refused, asked) =
        world.asked(bob.modify_message(said, Some("bob's".to_string()), None, Vec::new())).await;
    let asked = asked.lines();
    assert!(denied(&refused.expect_err("not his")));
    assert!(asked.is_empty(), "it cannot be sent in his name: {asked:?}");
    let (rejection, asked) = world
        .asked(async {
            bob.revoke_message(said).await.expect("sent: the channel decides");
            shown(&mut watch, "EventRejected").await
        })
        .await;
    assert!(
        matches!(
            rejection,
            ActorEvent::EventRejected { reason: Rejection::Forbidden, message: Some(m), .. }
                if m == said
        ),
        "not his to take back, and he is told"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: DeleteMessage(alice's) no"]),
        "asked by the channel alone"
    );

    let (_, asked) = world
        .asked(async {
            alice
                .modify_message(said, Some("hello".to_string()), None, Vec::new())
                .await
                .expect("hers");
            shown(&mut watch, "MessageModified").await;
        })
        .await;
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: UpdateMessage(alice's) yes", "alice: Publish yes"]),
        "the channel, as it admits it: her permission and the flow"
    );
    let (_, asked) = world
        .asked(async {
            alice.revoke_message(said).await.expect("hers");
            shown(&mut watch, "MessageRevoked").await;
        })
        .await;
    assert_eq!(asked.permissions(), permissions(&["alice: DeleteMessage(alice's) yes"]));
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// M3: a message is reclassified (issues 133, 239) by its author, or by the channel's owner - not
/// by another participant. Asked as `ReclassifyMessage` of its author, then the flow of the new
/// classification, by the channel alone as it admits it (issue 304); nothing else, since nothing of
/// the message's content enters the channel again. Who is rejected is told why (`EventRejected`).
#[tokio::test]
async fn a_message_is_reclassified_by_its_author_or_the_channels_owner() {
    use caelumora_domain::actor::ActorEvent;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let (alice, bob) = (main.user_actor(world.alice).unwrap(), main.user_actor(world.bob).unwrap());
    let (mut hers, mut his) = (alice.watch(), bob.watch());
    alice.send_message(None, Some("from alice".to_string()), None, Vec::new()).await.expect("sent");
    let ActorEvent::CompleteMessageGenerated(said) =
        shown(&mut his, "CompleteMessageGenerated").await
    else {
        unreachable!()
    };
    let alices = said.id;
    bob.send_message(None, Some("from bob".to_string()), None, Vec::new()).await.expect("sent");
    // Her actor shows her what she says, too; his message is what the
    // channel routes to her.
    let bobs = loop {
        let ActorEvent::CompleteMessageGenerated(said) =
            shown(&mut hers, "CompleteMessageGenerated").await
        else {
            unreachable!()
        };
        if said.sender_id == ActorId::User(world.bob) {
            break said.id;
        }
    };
    let public = Classification::general(Confidentiality::Public);

    let (rejection, asked) = world
        .asked(async {
            bob.reclassify_message(alices, public.clone())
                .await
                .expect("sent: the channel decides");
            shown(&mut his, "EventRejected").await
        })
        .await;
    assert!(
        matches!(
            rejection,
            ActorEvent::EventRejected { reason: Rejection::Forbidden, message: Some(m), .. }
                if m == alices
        ),
        "not his, and he is told"
    );
    assert_eq!(
        asked.lines(),
        lines(&["bob: ReclassifyMessage(alice's) no"]),
        "rejected before the flow is asked"
    );

    let (_, asked) = world
        .asked(async {
            bob.reclassify_message(bobs, public.clone()).await.expect("his own");
            shown(&mut hers, "MessageReclassified").await;
        })
        .await;
    assert_eq!(
        asked.lines(),
        lines(&["bob: ReclassifyMessage(bob's) yes", "bob: Publish yes"]),
        "the channel: his permission, then the flow (issue 304)"
    );

    let internal = Classification::general(Confidentiality::Internal);
    let (_, asked) = world
        .asked(async {
            alice.reclassify_message(bobs, internal.clone()).await.expect("her channel");
            // His actor showed him his own before.
            while !matches!(
                shown(&mut his, "MessageReclassified").await,
                ActorEvent::MessageReclassified { classification, .. }
                    if classification == internal
            ) {}
        })
        .await;
    assert_eq!(
        asked.lines(),
        lines(&["alice: ReclassifyMessage(bob's) yes", "alice: Publish yes"]),
        "the owner, another's"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// M4: a file is attached (issue 282) by a participant of the channel: uploaded as it may flow into
/// the channel and the storage it is kept in, asked of the flow alone, and named by the message
/// that carries it - the channel asks the flow of each again as it lets the message in. Another
/// participant's message cannot carry it. Its content is read through the message by whoever reads
/// it, asked what reading the message asks; a stranger reaches neither. What a tool's result showed
/// of it, or gave its model (issue 512), is read the same way through the message of the result,
/// where the result is shown.
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn a_file_is_attached_by_a_participant_and_read_with_its_message() {
    use caelumora_api::error::AttachmentError;
    use caelumora_domain::actor::ActorEvent;
    use caelumora_domain::message::{Message, MessageId, MessageRole};
    use caelumora_domain::operation::CallVisibility;
    use caelumora_domain::tool::{ToolCall, ToolCallResult};
    use futures::StreamExt;
    use std::slice;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let attachments = world.kernel.attachment_manager();
    let (kernel, session_id, channel_id) = (&world.kernel, session.id(), main.id());
    let channel_of = |user: UserId| async move {
        kernel.views(Viewer::new(World::as_user(user))).channel(session_id, channel_id).await
    };

    let (uploaded, asked) = world
        .asked(attachments.create(
            &World::as_user(world.alice),
            &main.channel(),
            "notes.txt",
            None,
            (5, file("notes")),
        ))
        .await;
    let uploaded = uploaded.expect("hers to upload");
    assert_eq!(
        asked.lines(),
        lines(&["alice: Publish yes"]),
        "the flow into the channel, the storage bounding nothing"
    );
    assert!(channel_of(world.carol).await.is_err(), "a stranger reaches no channel to upload into");

    let (alice, bob) = (main.user_actor(world.alice).unwrap(), main.user_actor(world.bob).unwrap());
    let (refused, asked) = world.asked(bob.send_message(None, None, None, vec![uploaded.id])).await;
    let asked = asked.lines();
    assert!(
        matches!(
            refused.expect_err("not his").downcast::<AttachmentError>(),
            Ok(AttachmentError::NotFound(_))
        ),
        "not one of his uploads"
    );
    assert!(asked.is_empty(), "asking nothing: {asked:?}");
    let mut watch = bob.watch();
    let (said, asked) = world
        .asked(async {
            alice
                .send_message(None, Some("my notes".to_string()), None, vec![uploaded.id])
                .await
                .expect("sent");
            shown(&mut watch, "CompleteMessageGenerated").await
        })
        .await;
    let ActorEvent::CompleteMessageGenerated(said) = said else { unreachable!() };
    assert_eq!(said.attachments, slice::from_ref(&uploaded), "he hears it with the message");
    assert_eq!(
        asked.lines(),
        lines(&["alice: Publish yes", "alice: Publish yes"]),
        "the channel, as it admits it: the message, then its attachment"
    );

    let (read, asked) = world
        .asked(async {
            let (_, _, content) = channel_of(world.bob)
                .await
                .unwrap()
                .attachment_content(said.id, uploaded.id)
                .await
                .expect("he reads it with the message");
            content
                .collect::<Vec<_>>()
                .await
                .into_iter()
                .flat_map(|chunk| chunk.unwrap().to_vec())
                .collect::<Vec<u8>>()
        })
        .await;
    assert_eq!(read, b"notes");
    assert_eq!(
        asked.lines(),
        lines(&[
            "bob: GetSession(alice's) yes",
            "bob: GetChannel(alice's) yes",
            "bob: Cleared(bob) internal"
        ]),
        "reaching the channel, as reading the message asks; its attachment asks nothing more"
    );

    let seeing = |visibility: CallVisibility, files: Vec<ContentRef>, shown: Vec<ContentRef>| {
        let call =
            ToolCall { id: Some("1".to_string()), visibility, ..make_tool_call("view_attachment") };
        let result = ToolCallResult {
            files,
            shown,
            ..ToolCallResult::of(
                &call,
                Default::default(),
                "shown".to_string(),
                main.classification(),
            )
        };
        Message {
            sender_id: ActorId::Agent(AgentId::new()),
            role: MessageRole::Tool,
            tool_results: vec![result],
            content: None,
            classification: main.classification(),
            ..make_message(MessageId::new())
        }
    };
    let it = || vec![uploaded.clone()];
    let shown = seeing(CallVisibility::SHOWN, Vec::new(), it());
    let withheld = seeing(CallVisibility::WITHOUT_RESULT, Vec::new(), it());
    let given = seeing(CallVisibility::SHOWN, it(), Vec::new());
    let given_withheld = seeing(CallVisibility::WITHOUT_RESULT, it(), Vec::new());
    main.record_said(vec![shown.clone(), withheld.clone(), given.clone(), given_withheld.clone()])
        .await;
    let (read, asked) = world
        .asked(async {
            channel_of(world.bob).await.unwrap().attachment(shown.id, uploaded.id).await
        })
        .await;
    assert_eq!(read.expect("what a result shown to him showed"), uploaded);
    assert_eq!(
        asked.lines(),
        lines(&[
            "bob: GetSession(alice's) yes",
            "bob: GetChannel(alice's) yes",
            "bob: Cleared(bob) internal"
        ]),
        "as reading the message of the result asks"
    );
    let hidden = channel_of(world.bob).await.unwrap().attachment(withheld.id, uploaded.id).await;
    assert!(
        matches!(hidden, Err(ViewError::Attachment(AttachmentError::NotFound(_)))),
        "not what a result withheld from him showed: {hidden:?}"
    );
    let (read, asked) = world
        .asked(async {
            channel_of(world.bob).await.unwrap().attachment(given.id, uploaded.id).await
        })
        .await;
    assert_eq!(read.expect("what a result shown to him gave"), uploaded);
    assert_eq!(
        asked.lines(),
        lines(&[
            "bob: GetSession(alice's) yes",
            "bob: GetChannel(alice's) yes",
            "bob: Cleared(bob) internal"
        ]),
        "as reading the message of the result asks"
    );
    let hidden =
        channel_of(world.bob).await.unwrap().attachment(given_withheld.id, uploaded.id).await;
    assert!(
        matches!(hidden, Err(ViewError::Attachment(AttachmentError::NotFound(_)))),
        "not what a result withheld from him gave: {hidden:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// M4: what a tool gave its model (issue 512) is kept in the name of whoever made the call, a
/// participant of the channel, asked of the flow alone as an upload is; for a stranger nothing is
/// kept, asking nothing. Whether it can be kept is asked alike (issue 553).
#[tokio::test]
async fn what_a_tool_gave_is_kept_for_a_participant_asked_of_the_flow_alone() {
    use bytes::Bytes;
    use caelumora_api::error::AttachmentError;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::tool::ToolContent;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let attachments = world.kernel.attachment_manager();
    let drawn = || {
        let bytes = Bytes::from_static(b"\x89PNG\r\n\x1a\ndrawn");
        vec![ToolContent { name: "drawn.png".to_string(), bytes }]
    };
    let channel = main.channel();
    let keep = |user: UserId| {
        let channel = Arc::clone(&channel);
        async move {
            let context = World::as_user(user);
            attachments
                .create_content(&context, &channel, channel.classification.clone(), drawn())
                .await
        }
    };

    let (kept, asked) = world.asked(keep(world.alice)).await;
    assert_eq!(kept.expect("hers, as she takes part").len(), 1);
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: Publish yes"]),
        "the flow into the channel, the storage bounding nothing"
    );
    let (refused, asked) = world.asked(keep(world.carol)).await;
    let asked = asked.lines();
    assert!(matches!(refused, Err(AttachmentError::NotAParticipant(_))), "{refused:?}");
    assert!(asked.is_empty(), "asking nothing: {asked:?}");

    // Whether it can be kept (issue 553): asked as keeping asks, keeping nothing.
    let before = world.attachments_kept().len();
    let can_keep = |user: UserId| {
        let context = World::as_user(user);
        attachments.can_keep_content(&context, &channel, &channel.classification, &drawn())
    };
    let (hers, asked) = world.asked(async { can_keep(world.alice) }).await;
    assert!(hers, "hers, as she takes part");
    assert_eq!(asked.permissions(), permissions(&["alice: Publish yes"]), "as keeping asks");
    let (strangers, asked) = world.asked(async { can_keep(world.carol) }).await;
    let asked = asked.lines();
    assert!(!strangers && asked.is_empty(), "not a stranger's, asking nothing: {asked:?}");
    assert_eq!(world.attachments_kept().len(), before, "nothing kept");

    // Before the channel has recorded the message of the result (issue 547).
    let kept = keep(world.alice).await.unwrap().remove(0);
    let channel_of = |user: UserId| {
        let kernel = &world.kernel;
        let (session, channel) = (session.id(), main.id());
        async move {
            kernel.views(Viewer::new(World::as_user(user))).channel(session, channel).await.unwrap()
        }
    };
    let unrecorded = MessageId::new();
    let (read, asked) = world
        .asked(async { channel_of(world.alice).await.attachment(unrecorded, kept.id).await })
        .await;
    assert_eq!(read.expect("kept for her, as the kernel made it"), kept);
    assert_eq!(
        asked.permissions(),
        permissions(&[]),
        "reaching the channel, as reading a message asks"
    );
    let not_his = channel_of(world.bob).await.attachment(unrecorded, kept.id).await;
    assert!(
        matches!(not_his, Err(ViewError::MessageNotFound { .. })),
        "not for another of the channel: {not_his:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

// --- Users and their profiles -------------------------------------------------

/// U1: a user's record is the system's, their profile their own; what they
/// say of themselves reaches everyone in their session.
#[tokio::test]
async fn a_profile_is_written_by_its_user_alone_and_read_by_who_shares_a_session() {
    let world = World::new().await;
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let mut profile =
        UserProfile::new(world.alice, Some(Introduction::new("I run the team.").unwrap()));
    world
        .kernel
        .entity_stores()
        .user_profiles
        .create(&alice, &mut profile)
        .await
        .expect("she writes her own");
    let mut forged = UserProfile::new(world.alice, Some(Introduction::new("I quit.").unwrap()));
    assert!(
        world.kernel.entity_stores().user_profiles.update(&bob, &mut forged).await.is_err(),
        "bob does not write hers"
    );
    let mut carols = UserProfile::new(world.carol, Some(Introduction::new("hello").unwrap()));
    assert!(
        world.kernel.entity_stores().user_profiles.create(&bob, &mut carols).await.is_err(),
        "nor anyone else's"
    );

    let mut promoted = world
        .kernel
        .entity_stores()
        .users
        .get(&alice, world.alice)
        .await
        .expect("everyone reads a user");
    promoted.roles.push(RoleId::new());
    assert!(
        world.kernel.entity_stores().users.update(&alice, &mut promoted).await.is_err(),
        "nobody grants themselves roles"
    );

    let session = world.shared_session(&[], &[]).await;
    let channel = session.channels()[0].id();
    let view = world.kernel.views(Viewer::new(bob)).channel(session.id(), channel).await.unwrap();
    let participants = view.participants().await;
    let hers = participants.iter().find(|m| m.id() == ActorId::User(world.alice)).unwrap();
    assert_eq!(
        hers.introduction().await.unwrap().as_ref().map(|introduction| introduction.as_str()),
        Some("I run the team."),
        "bob reads how she introduces herself"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

// --- The permissions each action needs --------------------------------------
//
// What each action asks of the policy, in whose name, of whose entity, and what it is answered -
// for its owner, for someone taking part, for a stranger: the record of which permissions an action
// needs (issue 198). The kernel's own reads in its own name are left out (`World::asked`).

/// Making an agent of a personality (issue 227): creating it, in the
/// maker's name and owned by them, before the personality is read in their
/// name, and the store creating it again. One of a personality they may not
/// read is not made, and answered as not there.
#[tokio::test]
async fn making_an_agent_needs_creating_it_then_its_personality() {
    let world = World::new().await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let bobs = world.personality("bobs", Some(world.bob), &[]).await;
    let agents = world.kernel.agent_manager();
    let alice = World::as_user(world.alice);
    let hers = Scope::UserScope { user_id: world.alice };

    let (made, asked) =
        world.asked(agents.create(&alice, AgentSpec::new("helper", hers.clone(), shared.id))).await;
    let made = made.expect("hers to make");
    assert_eq!(
        (made.personality_id, made.security_attributes.owner_id),
        (shared.id, ActorId::User(world.alice))
    );
    assert_eq!(
        asked.lines(),
        lines(&[
            "alice: CreateAgent(alice's) yes",
            "alice: GetPersonality(bob's) yes",
            "alice: CreateAgent(alice's) yes",
        ])
    );

    let (refused, asked) =
        world.asked(agents.create(&alice, AgentSpec::new("other", hers, bobs.id))).await;
    assert!(
        matches!(refused, Err(AgentError::Store(StoreError::NotFound { .. }))),
        "answered as not there: {refused:?}"
    );
    assert_eq!(
        asked.lines(),
        lines(&["alice: CreateAgent(alice's) yes", "alice: GetPersonality(bob's) no"]),
        "nothing is made"
    );
    assert_eq!(
        world
            .kernel
            .entity_stores()
            .agents
            .list(&World::system(), &Query::all())
            .await
            .map(|page| page.items)
            .unwrap()
            .len(),
        1,
        "only hers"
    );
}

/// Issue 641: the system makes nothing but configuration of its own - no project, workspace or
/// team -, refused as making is, before anything is asked or made.
#[tokio::test]
async fn the_system_makes_no_project_workspace_or_team() {
    let world = World::new().await;
    let system = World::system();
    let (project, asked) = world
        .asked(
            world
                .kernel
                .project_manager()
                .create(&system, ProjectSpec::new("x", Scope::GlobalScope)),
        )
        .await;
    assert!(
        matches!(project, Err(ProjectError::Store(StoreError::PermissionDenied(_)))),
        "{project:?}"
    );
    assert_eq!(asked.permissions(), permissions(&[]), "nothing asked of anyone");
    let workspace = world
        .kernel
        .workspace_manager()
        .create(&system, WorkspaceSpec::new("x", Scope::GlobalScope, "main"))
        .await;
    assert!(
        matches!(workspace, Err(WorkspaceError::Store(StoreError::PermissionDenied(_)))),
        "{workspace:?}"
    );
    let team =
        world.kernel.group_manager().create(&system, GroupSpec::new("x", Scope::GlobalScope)).await;
    assert!(matches!(team, Err(GroupError::Store(StoreError::PermissionDenied(_)))), "{team:?}");
}

/// No agent is made in the system's name (issue 477): it would act with all
/// the system's rights. Whom what is made belongs to is the policy's to say, and it gives the
/// system kinds of configuration alone (issue 641).
#[tokio::test]
async fn no_agent_is_made_in_the_systems_name() {
    let world = World::new().await;
    let plain = world.personality("plain", None, &[]).await;
    let agents = world.kernel.agent_manager();
    let made = agents
        .create(&World::system(), AgentSpec::new("helper", Scope::GlobalScope, plain.id))
        .await;
    assert!(matches!(made, Err(AgentError::Store(StoreError::PermissionDenied(_)))), "{made:?}");
}

/// Making an agent in a session's or a channel's scope (issue 227): who may
/// not read the session puts none there - it would keep the session from
/// being deleted -, asked after making it and before the personality; who
/// takes part does. A channel is asked about with the session the scope
/// names: one of another session is none.
#[tokio::test]
async fn making_an_agent_in_a_session_needs_reading_it() {
    let world = World::new().await;
    let plain = world.personality("plain", None, &[]).await;
    let session = world.shared_session(&[], &[]).await;
    let main = session.channels()[0].id();
    let other = world.session_of(&[], &[], &[]).await;
    let agents = world.kernel.agent_manager();
    let in_session = Scope::SessionScope { session_id: session.id() };

    let (refused, asked) = world
        .asked(agents.create(
            &World::as_user(world.carol),
            AgentSpec::new("spy", in_session.clone(), plain.id),
        ))
        .await;
    assert!(
        matches!(refused, Err(AgentError::Store(StoreError::NotFound { entity: "session", .. }))),
        "not hers to read: {refused:?}"
    );
    assert_eq!(
        asked.lines(),
        lines(&["carol: CreateAgent(carol's) yes", "carol: GetSession(alice's) no"]),
        "nothing else is asked"
    );

    let (made, asked) = world
        .asked(
            agents
                .create(&World::as_user(world.bob), AgentSpec::new("helper", in_session, plain.id)),
        )
        .await;
    made.expect("he takes part");
    assert_eq!(
        asked.lines(),
        lines(&[
            "bob: CreateAgent(bob's) yes",
            "bob: GetSession(alice's) yes",
            "bob: GetPersonality(system's) yes",
            "bob: CreateAgent(bob's) yes",
        ])
    );

    let in_main = Scope::ChannelScope { session_id: session.id(), channel_id: main };
    let (made, asked) = world
        .asked(agents.create(
            &World::as_user(world.bob),
            AgentSpec::new("minder", in_main.clone(), plain.id),
        ))
        .await;
    let asked = asked.lines();
    let minder = made.expect("he is in the channel");
    assert_eq!(asked[1], "bob: GetChannel(alice's) yes");
    let forged = Scope::ChannelScope { session_id: other.id(), channel_id: main };
    let (refused, _) = world
        .asked(
            agents.create(&World::as_user(world.bob), AgentSpec::new("forged", forged, plain.id)),
        )
        .await;
    assert!(
        matches!(refused, Err(AgentError::Store(StoreError::NotFound { entity: "channel", .. }))),
        "a channel of another session: {refused:?}"
    );
    let made = world
        .kernel
        .entity_stores()
        .agents
        .list(&World::system(), &Query::all())
        .await
        .map(|page| page.items)
        .unwrap();
    assert_eq!(made.len(), 2, "only his two");

    // A channel is not marked with its session (issue 458): its session is asked too, in S,
    // after the channel - its owner reads the channel still, and learns that the session is gone.
    let alice = World::as_user(world.alice);
    assert!(world
        .kernel
        .delete_session(&World::system(), session.id())
        .await
        .expect("with his agents"));
    let (refused, asked) =
        world.asked(agents.create(&alice, AgentSpec::new("late", in_main, plain.id))).await;
    let asked = asked.lines();
    assert!(
        matches!(refused, Err(AgentError::Store(StoreError::NotFound { entity: "session", .. }))),
        "a channel of a deleted session: {refused:?}"
    );
    assert_eq!(asked[1], "alice: GetChannel(alice's) yes");
    // Nor is one restored into it: it stays deleted with the session, as it was.
    let bob = World::as_user(world.bob);
    let refused = agents.restore(&bob, minder.id).await;
    assert!(matches!(refused, Err(AgentError::NotFound(_))), "its session is gone: {refused:?}");
    let stores = world.kernel.entity_stores();
    let session_mark = stores.sessions.get_deleted(&World::system(), session.id()).await.unwrap();
    let minder_mark = stores.agents.get_deleted(&World::system(), minder.id).await.unwrap();
    assert_eq!(minder_mark.removal, session_mark.removal, "with the session's mark still");
}

/// Issue 458: nothing is put into the scope of a deleted session - a workspace neither made there
/// nor restored into it.
#[tokio::test]
async fn a_workspace_is_not_put_into_a_deleted_session() {
    let world = World::new().await;
    let alice = World::as_user(world.alice);
    let session = world.session_of(&[], &[], &[]).await;
    let in_session = Scope::SessionScope { session_id: session.id() };
    let workspaces = world.kernel.workspace_manager();
    let docs = workspaces
        .create(&alice, WorkspaceSpec::new("docs", in_session.clone(), "main"))
        .await
        .expect("hers, in her session");
    assert!(workspaces.delete(&alice, docs.id).await.unwrap(), "deleted alone first");
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
    assert!(world.kernel.delete_session(&alice, session.id()).await.unwrap());

    let refused = workspaces.restore(&alice, docs.id).await;
    assert!(matches!(refused, Err(WorkspaceError::NotFound(_))), "not restored: {refused:?}");
    let refused = workspaces.create(&alice, WorkspaceSpec::new("late", in_session, "main")).await;
    assert!(
        matches!(refused, Err(WorkspaceError::Store(StoreError::NotFound { .. }))),
        "not made: {refused:?}"
    );
}

/// Issue 659: the kernel hands the controller of an agent, a workspace, a project or a user out
/// only to whom may read its document, asked as its store asks it - the user's by their profile -,
/// and a user's state in a channel to that user alone: bob finds none of alice's, each asked once.
#[tokio::test]
async fn a_controller_is_handed_out_to_whom_may_read_its_document() {
    let world = World::new().await;
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let states = world.kernel.user_channel_states();
    let (users, agents) = (world.kernel.user_manager(), world.kernel.agent_manager());
    let not_found =
        |found: Result<(), StoreError>| matches!(found, Err(StoreError::NotFound { .. }));
    let personality = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let report = world
        .kernel
        .project_manager()
        .create(&alice, ProjectSpec::new("report", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();

    let (found, asked) = world.asked(agents.controller(&bob, helper)).await;
    assert!(not_found(found.map(drop)), "not his agent");
    assert_eq!(asked.permissions(), permissions(&["bob: GetAgent(alice's) no"]));
    let (found, asked) =
        world.asked(world.kernel.workspace_manager().controller(&bob, docs.id)).await;
    assert!(not_found(found.map(drop)), "nor her workspace");
    assert_eq!(asked.permissions(), permissions(&["bob: GetWorkspace(alice's) no"]));
    let (found, asked) =
        world.asked(world.kernel.project_manager().controller(&bob, report.id)).await;
    assert!(not_found(found.map(drop)), "nor her project");
    assert_eq!(asked.permissions(), permissions(&["bob: GetProject(alice's) no"]));
    let (found, asked) = world.asked(users.controller(&bob, world.alice)).await;
    assert!(not_found(found.map(drop)), "nor her profile");
    assert_eq!(asked.permissions(), permissions(&["bob: GetUserProfile(alice's) no"]));
    let channel = ChannelId::new();
    let (found, asked) = world.asked(states.controller(&bob, world.alice, channel)).await;
    assert!(not_found(found.map(drop)), "nor her state in a channel");
    assert!(asked.permissions().is_empty(), "asked of nobody: it has no attributes");
    let (read, asked) = world.asked(states.read(&bob, world.alice, channel, |_| ())).await;
    assert!(not_found(read), "nor does he read it");
    assert!(asked.permissions().is_empty(), "asked of nobody either");

    let (found, asked) = world.asked(agents.controller(&alice, helper)).await;
    assert!(found.is_ok(), "hers");
    assert_eq!(asked.lines(), lines(&["alice: GetAgent(alice's) yes"]), "reaching it");
    let (found, asked) = world.asked(users.controller(&alice, world.alice)).await;
    assert!(found.is_ok(), "her own profile");
    assert_eq!(asked.lines(), lines(&["alice: GetUserProfile(alice's) yes"]), "reaching it");
}

/// Renaming an agent (issue 227), through the controller this instance
/// shares: the store asks reading it and changing it - its owner's alone.
/// Who may not read it finds none; who reads it is refused, and the agent
/// keeps its name.
#[tokio::test]
async fn renaming_an_agent_needs_changing_it() {
    let world = World::new().await;
    let personality = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    let agent =
        world.kernel.agent_manager().controller(&SecurityContext::system(), helper).await.unwrap();

    let (renamed, asked) = world.asked(agent.set_name(&World::as_user(world.bob), "his")).await;
    assert!(matches!(renamed, Err(StoreError::NotFound { .. })), "not his to read: {renamed:?}");
    assert_eq!(asked.permissions(), permissions(&["bob: GetAgent(alice's) no"]));

    let mut shared =
        world.kernel.entity_stores().agents.get(&World::system(), helper).await.unwrap();
    shared.security_attributes =
        shared.security_attributes.granting(Subject::Actor(ActorId::User(world.bob)), Grant::Read);
    world.kernel.entity_stores().agents.update(&World::system(), &mut shared).await.unwrap();
    let (renamed, asked) = world.asked(agent.set_name(&World::as_user(world.bob), "his")).await;
    assert!(
        matches!(renamed, Err(StoreError::PermissionDenied(_))),
        "his to read, not to change: {renamed:?}"
    );
    assert_eq!(asked.permissions(), permissions(&["bob: UpdateAgent(alice's) no"]));
    assert_eq!(agent.name(), "helper", "nothing changed");

    let (renamed, asked) =
        world.asked(agent.set_name(&World::as_user(world.alice), "assistant")).await;
    renamed.expect("hers to rename");
    // Shared past its controller, whose copy was outdated by that, and tried again (issue 492):
    // one permission, however often it is asked.
    assert_eq!(asked.permissions(), permissions(&["alice: UpdateAgent(alice's) yes"]));
    assert_eq!(
        world
            .kernel
            .entity_stores()
            .agents
            .get(&World::system(), helper)
            .await
            .unwrap()
            .name
            .as_str(),
        "assistant"
    );
}

/// Opening (starting) a session: reading it.
#[tokio::test]
async fn opening_a_session_needs_reading_it() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    // Reading it is all: who may, opens it, asking nothing more; who may not, finds nothing.
    for (user, opens, wanted) in [
        (world.alice, true, permissions(&[])),
        (world.bob, true, permissions(&[])),
        (world.carol, false, permissions(&["carol: GetSession(alice's) no"])),
    ] {
        let (opened, asked) =
            world.asked(world.kernel.open_session(&World::as_user(user), session.id())).await;
        assert_eq!(opened.is_ok(), opens, "{opened:?}");
        assert_eq!(asked.permissions(), wanted);
    }
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Stopping a session for everyone in it: reading it, and stopping it -
/// its owner's alone.
#[tokio::test]
async fn stopping_a_session_needs_owning_it() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let (_, asked) =
        world.asked(world.kernel.stop_session(&World::as_user(world.carol), session.id())).await;
    assert_eq!(
        asked.permissions(),
        permissions(&["carol: GetSession(alice's) no"]),
        "a stranger: not even found"
    );
    let (_, asked) =
        world.asked(world.kernel.stop_session(&World::as_user(world.bob), session.id())).await;
    assert_eq!(asked.permissions(), permissions(&["bob: StopSession(alice's) no"]));
    let (stopped, asked) =
        world.asked(world.kernel.stop_session(&World::as_user(world.alice), session.id())).await;
    assert!(stopped.unwrap());
    assert_eq!(asked.permissions(), permissions(&["alice: StopSession(alice's) yes"]));
}

/// Deleting a session: reading it and deleting it - its owner's alone. It
/// is marked and kept, with its channels (issue 164), and what lies in its
/// scope goes with it in her name (issue 320): an agent of somebody else's
/// she may not delete keeps the session, and she is told what is left.
#[tokio::test]
async fn deleting_a_session_needs_owning_it() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let alice = World::as_user(world.alice);
    let personality = world.personality("plain", None, &[]).await;
    let mut bobs = Agent::new(
        ScopedName::new("helper", Scope::SessionScope { session_id: session.id() }).unwrap(),
        personality.id,
        ActorId::User(world.bob),
    );
    world.kernel.entity_stores().agents.create(&World::system(), &mut bobs).await.unwrap();
    let (deleted, asked) =
        world.asked(world.kernel.delete_session(&World::as_user(world.carol), session.id())).await;
    assert!(!deleted.unwrap(), "nothing she could see");
    assert_eq!(asked.permissions(), permissions(&["carol: GetSession(alice's) no"]));
    let (_, asked) =
        world.asked(world.kernel.delete_session(&World::as_user(world.bob), session.id())).await;
    assert_eq!(asked.permissions(), permissions(&["bob: DeleteSession(alice's) no"]));
    let (refused, asked) = world.asked(world.kernel.delete_session(&alice, session.id())).await;
    let refused = refused.expect_err("bob's agent is left");
    assert!(
        matches!(
            refused.downcast_ref::<SessionError>(),
            Some(SessionError::ScopeNotEmpty(ScopeNotEmpty { left, .. }))
                if *left == [(Agent::KIND, 1)]
        ),
        "{refused}"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: DeleteSession(alice's) yes", "alice: GetAgent(bob's) no"]),
        "deleting it, and what lies in its scope"
    );
    assert!(
        world.kernel.entity_stores().sessions.get(&alice, session.id()).await.is_ok(),
        "the session is kept"
    );
    let own = session.session().project;
    assert!(
        world.kernel.entity_stores().projects.get(&alice, own).await.is_ok(),
        "and its own project, marked with it, is unmarked with it (issue 458)"
    );
    assert!(
        world.kernel.entity_stores().agents.get(&World::system(), bobs.id).await.is_ok(),
        "and bob's agent"
    );

    world
        .kernel
        .agent_manager()
        .delete(&World::as_user(world.bob), bobs.id)
        .await
        .expect("his to delete");
    let (deleted, _) = world.asked(world.kernel.delete_session(&alice, session.id())).await;
    assert!(deleted.unwrap(), "nothing of anybody else's is left");
    world.kernel.restore_session(&alice, session.id()).await.unwrap();
    assert!(
        world.kernel.entity_stores().agents.get(&World::system(), bobs.id).await.is_err(),
        "deleted before the session, bob's agent stays deleted"
    );
}

/// A session's own project (issue 467) is read by who reads the session:
/// its owner and its participants, nobody else. What lies in its scope goes
/// with the session as what lies in the session's does, in the deleter's
/// name: a bundle of bob's she may not delete keeps the session, the
/// project and their groups, and she is told what is left of the session.
#[tokio::test]
async fn a_session_s_own_project_is_read_by_its_participants_and_goes_with_it() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let alice = World::as_user(world.alice);
    let project = session.session().project;
    let stores = world.kernel.entity_stores();
    for (user, reads) in [(world.alice, true), (world.bob, true), (world.carol, false)] {
        assert_eq!(
            stores.projects.get(&World::as_user(user), project).await.is_ok(),
            reads,
            "{user}"
        );
    }
    let holder = Scope::ProjectScope { project_id: project };
    let mut bobs = ComponentBundle {
        components: quiet(),
        security_attributes: attributes(Some(world.bob), &[]),
        ..make_bundle("tools", &holder)
    };
    stores.component_bundles.create(&World::system(), &mut bobs).await.unwrap();

    let (refused, asked) = world.asked(world.kernel.delete_session(&alice, session.id())).await;
    let asked = asked.lines();
    let refused = refused.expect_err("bob's bundle is left");
    let session_scope = Scope::SessionScope { session_id: session.id() };
    let left = [(ComponentBundle::KIND, 1)];
    assert!(
        matches!(
            refused.downcast_ref::<SessionError>(),
            Some(SessionError::ScopeNotEmpty(ScopeNotEmpty { holder, left: l }))
                if *holder == session_scope && *l == left
        ),
        "{refused}"
    );
    assert!(
        asked.contains(&"alice: GetComponentBundle(bob's) no".to_string()),
        "asked in her name: {asked:?}"
    );
    assert!(stores.projects.get(&alice, project).await.is_ok(), "the project is kept");
    assert!(
        stores.groups.get(&World::system(), GroupId::of_project(project)).await.is_ok(),
        "with its group"
    );

    stores
        .component_bundles
        .delete(&World::as_user(world.bob), bobs.id, &Removal::now(ActorId::User(world.bob)))
        .await
        .expect("his to delete");
    assert!(
        world.kernel.delete_session(&alice, session.id()).await.unwrap(),
        "nothing of anybody else's is left"
    );
    assert!(
        stores.projects.get(&World::system(), project).await.is_err(),
        "the project goes with it"
    );
}

/// A shared project (issue 467) is its owner's: made in her own scope or the global one, never
/// in another's or a session's, and changed by her alone - who does not read it does not find
/// it, who reads it may change nothing. Its members read it through their group, which follows
/// them; who leaves reads it no longer, and hears so.
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn a_project_is_its_owners_and_read_by_its_members() {
    let world = World::new().await;
    let alice = World::as_user(world.alice);
    let bob = World::as_user(world.bob);
    let carol = World::as_user(world.carol);
    let projects = world.kernel.project_manager();
    let mine = Scope::UserScope { user_id: world.alice };
    let project = projects
        .create(
            &alice,
            ProjectSpec {
                description: Some("The yearly report".to_string()),
                ..ProjectSpec::new("report", mine.clone())
            },
        )
        .await
        .expect("in her own scope");
    projects
        .create(&alice, ProjectSpec::new("handbook", Scope::GlobalScope))
        .await
        .expect("or everywhere");
    let refused = projects
        .create(&alice, ProjectSpec::new("theirs", Scope::UserScope { user_id: world.bob }))
        .await;
    assert!(
        matches!(refused, Err(ProjectError::Store(StoreError::Validation(_)))),
        "not in another's scope: {refused:?}"
    );
    let refused = projects.create(&alice, ProjectSpec::new(Project::OWN, mine.clone())).await;
    assert!(
        matches!(refused, Err(ProjectError::Store(StoreError::Validation(_)))),
        "not under a session's own name: {refused:?}"
    );
    let refused = projects
        .create(
            &alice,
            ProjectSpec::new("results", Scope::SessionScope { session_id: SessionId::new() }),
        )
        .await;
    assert!(
        matches!(refused, Err(ProjectError::InvalidScope)),
        "a session's own is made with the session: {refused:?}"
    );

    let controller = world
        .kernel
        .project_manager()
        .controller(&SecurityContext::system(), project.id)
        .await
        .unwrap();
    controller.set_name(&alice, "annual report").await.expect("hers to rename");
    controller.set_description(&alice, Some("The annual report")).await.expect("and to describe");
    let refused = controller.set_name(&bob, "mine").await;
    assert!(
        matches!(refused, Err(ProjectError::NotFound(_))),
        "who does not read it does not find it: {refused:?}"
    );
    let refused = controller.set_description(&bob, Some("Mine")).await;
    assert!(matches!(refused, Err(ProjectError::NotFound(_))), "nor describes it: {refused:?}");
    let mut joining = world.kernel.event_bus().subscribe(bob.clone(), vec![SubscriptionTopic::All]);
    let (made, asked) = world.asked(controller.set_members(&alice, vec![world.bob])).await;
    made.expect("she names its members");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: UpdateProject(alice's) yes"]),
        "changing it; whether its members exist is the kernel's to ask"
    );
    let joined = ProjectUpdateEvent::MembersChanged(vec![world.bob]);
    // The group of its members follows before it is announced, so that he hears it.
    hears(&mut joining, [GlobalEvent::updated::<Project>(&project.id, &joined)]).await;
    assert!(
        world.kernel.entity_stores().projects.get(&bob, project.id).await.is_ok(),
        "a member reads it"
    );
    assert!(
        world.kernel.entity_stores().projects.get(&carol, project.id).await.is_err(),
        "a stranger does not"
    );
    let (refused, asked) =
        world.asked(controller.set_members(&bob, vec![world.bob, world.carol])).await;
    assert!(
        matches!(refused, Err(ProjectError::Store(StoreError::PermissionDenied(_)))),
        "a member changes nothing: {refused:?}"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: UpdateProject(alice's) no"]),
        "refused before he learns whether carol exists"
    );
    let refused = controller.set_members(&alice, vec![UserId::new()]).await;
    assert!(matches!(refused, Err(ProjectError::UnknownMember(_))), "{refused:?}");

    let mut bobs = world.kernel.event_bus().subscribe(bob.clone(), vec![SubscriptionTopic::All]);
    controller.set_members(&alice, Vec::new()).await.unwrap();
    assert!(
        world.kernel.entity_stores().projects.get(&bob, project.id).await.is_err(),
        "who left reads it no longer"
    );
    hears(
        &mut bobs,
        [GlobalEvent::updated::<Project>(
            &project.id,
            &ProjectUpdateEvent::MembersChanged(Vec::new()),
        )],
    )
    .await;

    let to_carol =
        vec![AclEntry { subject: Subject::Actor(ActorId::User(world.carol)), grant: Grant::Read }];
    let refused = controller.set_access(&bob, to_carol.clone()).await;
    assert!(
        matches!(refused, Err(ProjectError::NotFound(_))),
        "who does not read it shares nothing: {refused:?}"
    );
    let mut carols =
        world.kernel.event_bus().subscribe(carol.clone(), vec![SubscriptionTopic::All]);
    controller.set_access(&alice, to_carol).await.expect("hers to share");
    assert!(
        world.kernel.entity_stores().projects.get(&carol, project.id).await.is_ok(),
        "whom its list names reads it"
    );
    hears(&mut carols, [GlobalEvent::access_changed::<Project>(&project.id)]).await;
    controller.set_name(&alice, "figures").await.expect("hers to rename");
    let figures = Name::new("figures").unwrap();
    hears(&mut carols, [GlobalEvent::renamed::<Project>(&project.id, &figures)]).await;
    let refused = controller.set_name(&carol, "mine").await;
    assert!(
        matches!(refused, Err(ProjectError::Store(StoreError::PermissionDenied(_)))),
        "and changes nothing: {refused:?}"
    );
    let (refused, asked) = world.asked(controller.set_description(&carol, Some("Mine"))).await;
    assert!(
        matches!(refused, Err(ProjectError::Store(StoreError::PermissionDenied(_)))),
        "nor its description: {refused:?}"
    );
    assert_eq!(asked.permissions(), permissions(&["carol: UpdateProject(alice's) no"]));
    controller.set_description(&alice, Some("The figures")).await.expect("hers to describe");
    let figures = Description::new("The figures").unwrap();
    hears(&mut carols, [GlobalEvent::described::<Project>(&project.id, Some(&figures))]).await;

    assert!(world.kernel.delete_project(&alice, project.id).await.unwrap());
    let refused = world.kernel.restore_project(&carol, project.id).await;
    assert!(
        matches!(refused, Err(ProjectError::NotFound(_))),
        "deleted, it is hers alone to restore: {refused:?}"
    );
    assert!(!world.kernel.purge_project(&carol, project.id).await.unwrap(), "or to purge");
    let (restored, asked) = world.asked(world.kernel.restore_project(&alice, project.id)).await;
    restored.expect("she restores it");
    // Hers alone: who hears it restored is asked as the bus delivers it, whenever that is. Read
    // once, by its lifecycle (`Lifecycle::deleted`), asked ahead as its members' group comes back
    // before it (issue 639), and by the store again.
    let needed = asked.lines();
    let hers: Vec<&String> = needed.iter().filter(|line| line.starts_with("alice:")).collect();
    assert_eq!(
        hers,
        [
            "alice: ReadDeletedProject(alice's) yes",
            "alice: RestoreProject(alice's) yes",
            "alice: ReadDeletedProject(alice's) yes",
            "alice: RestoreProject(alice's) yes",
        ]
    );
}

/// A project is found by its name or made (`ProjectManager::find_or_create`) as the caller reads
/// it: one of the name they may not read is not theirs to find, nor to shadow - its name is taken,
/// and no second is made (issue 250). Only where a shared project lies is it looked for.
#[tokio::test]
async fn a_project_another_may_not_read_keeps_its_name_from_being_found_or_made() {
    let world = World::new().await;
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let spec = ProjectSpec::new("handbook", Scope::GlobalScope);
    let (hers, made) = world.kernel.project_manager().find_or_create(&alice, &spec).await.unwrap();
    assert!(made, "made where there was none");
    let (again, made) = world.kernel.project_manager().find_or_create(&alice, &spec).await.unwrap();
    assert_eq!((again.id, made), (hers.id, false), "found again by its maker");

    let refused = world.kernel.project_manager().find_or_create(&bob, &spec).await;
    assert!(
        matches!(refused, Err(ProjectError::Store(StoreError::NameTaken { .. }))),
        "hers, which he may not read: {refused:?}"
    );
    let stores = world.kernel.entity_stores();
    let found = stores.projects.find_by_name(&World::system(), &hers.name).await.unwrap();
    assert_eq!(found.id, hers.id, "and no second");

    let own = ProjectSpec::new(Project::OWN, Scope::SessionScope { session_id: SessionId::new() });
    let refused = world.kernel.project_manager().find_or_create(&alice, &own).await;
    assert!(matches!(refused, Err(ProjectError::InvalidScope)), "not a session's: {refused:?}");
}

/// The views show a project to who reads it (issue 467): the shared ones in the list of
/// projects, a session's own with the session. Its members are named; its access list only its
/// owner sees, the group of an own project's members named by its session, as every own is
/// called alike.
#[tokio::test]
async fn a_project_is_seen_by_who_reads_it() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let alice = World::as_user(world.alice);
    let bob = World::as_user(world.bob);
    let carol = World::as_user(world.carol);
    let views = |ctx: &SecurityContext| world.kernel.views(Viewer::new(ctx.clone()));
    let project = world
        .kernel
        .project_manager()
        .create(&alice, ProjectSpec::new("report", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    world
        .kernel
        .project_manager()
        .controller(&SecurityContext::system(), project.id)
        .await
        .unwrap()
        .set_members(&alice, vec![world.bob])
        .await
        .unwrap();

    let listed: Vec<ProjectId> =
        views(&bob).entities::<ProjectView>().await.unwrap().iter().map(|p| p.id()).collect();
    assert_eq!(
        listed,
        [project.id],
        "the shared ones he works on, not the own of a session he reads"
    );
    let his = views(&bob).entity::<ProjectView>(project.id).await.unwrap().snapshot().await;
    assert_eq!(
        (his.members, his.can_change, his.access.len()),
        (vec![(world.bob, Some("bob".to_string()))], false, 0),
        "its members named, its list not his to see"
    );
    let hers = views(&alice).entity::<ProjectView>(project.id).await.unwrap().snapshot().await;
    assert!(
        hers.can_change && hers.access.iter().any(|e| e.name.as_deref() == Some("report")),
        "she sees its list, its members by its name: {:?}",
        hers.access
    );
    assert!(
        matches!(
            views(&carol).entity::<ProjectView>(project.id).await,
            Err(ViewError::NotFound { entity: "project", .. })
        ),
        "a stranger does not find it"
    );

    let hers = world.session_of(&[], &[], &[]).await;
    for lying_there in [&session, &hers] {
        world.kernel.move_session(&alice, lying_there.id(), Some(project.id)).await.unwrap();
    }
    let in_it = |ctx: SecurityContext| {
        let views = views(&ctx);
        async move {
            let mut ids: Vec<SessionId> = views
                .entity::<ProjectView>(project.id)
                .await
                .unwrap()
                .sessions()
                .await
                .unwrap()
                .iter()
                .map(|s| s.id())
                .collect();
            ids.sort();
            ids
        }
    };
    let mut both = vec![session.id(), hers.id()];
    both.sort();
    assert_eq!(in_it(alice.clone()).await, both, "its owner reads both sessions in it");
    assert_eq!(in_it(bob.clone()).await, [session.id()], "a member those he reads alone");
    for lying_there in [&session, &hers] {
        world.kernel.move_session(&alice, lying_there.id(), None).await.unwrap();
    }

    let shown = views(&bob)
        .session(session.id())
        .await
        .unwrap()
        .snapshot(Detail::empty())
        .await
        .project
        .expect("a participant sees the session's project");
    assert_eq!(shown.id, session.session().project);
    let own = views(&alice).entity::<ProjectView>(shown.id).await.unwrap().snapshot().await;
    let names: Vec<Option<&str>> = own.access.iter().map(|e| e.name.as_deref()).collect();
    assert_eq!(
        names,
        [Some("shared"), Some("shared")],
        "its members and its participants, both called by the session"
    );

    world.kernel.delete_project(&alice, project.id).await.unwrap();
    assert!(world.kernel.delete_session(&alice, session.id()).await.unwrap());
    let deleted: Vec<ProjectId> =
        views(&alice).deleted::<ProjectView>().await.unwrap().iter().map(|d| d.id).collect();
    assert_eq!(
        deleted,
        [project.id],
        "hers to restore; a session's own comes back with its session"
    );
}

/// A session is put into a shared project by who may change the session and read the project
/// (issue 467), and taken out into its own again: the project it lies in is shared with its
/// participants, the one it leaves no longer. Nothing moves; another session's own takes no other
/// session in.
#[tokio::test]
async fn a_session_is_put_into_a_project_by_who_may_change_it_and_read_the_project() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let own = session.session().project;
    let project = world
        .kernel
        .project_manager()
        .create(&alice, ProjectSpec::new("report", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    let carols = world
        .kernel
        .project_manager()
        .create(
            &World::as_user(world.carol),
            ProjectSpec::new("hers", Scope::UserScope { user_id: world.carol }),
        )
        .await
        .unwrap();
    let projects = &world.kernel.entity_stores().projects;

    let refused = world
        .kernel
        .move_session(&bob, session.id(), Some(project.id))
        .await
        .expect_err("bob may not change the session");
    assert!(denied(&refused), "{refused}");
    let refused = world
        .kernel
        .move_session(&alice, session.id(), Some(carols.id))
        .await
        .expect_err("alice does not read carol's");
    assert!(not_found(&refused), "{refused}");
    let other = world.shared_session(&[], &[]).await;
    let refused = world
        .kernel
        .move_session(&alice, session.id(), Some(other.session().project))
        .await
        .expect_err("another session's own");
    assert!(
        matches!(refused.downcast_ref::<SessionError>(), Some(SessionError::ProjectOutOfScope(_))),
        "{refused}"
    );

    let (put, asked) =
        world.asked(world.kernel.move_session(&alice, session.id(), Some(project.id))).await;
    put.expect("hers to put it there");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: UpdateSession(alice's) yes"]),
        "changing the session; the share is the kernel's"
    );
    assert_eq!(session.session().project, project.id, "its results go there now");
    assert!(projects.get(&bob, project.id).await.is_ok(), "shared with its participants");
    assert!(
        projects.get(&World::system(), own).await.is_ok(),
        "its own stays, with what lies in it"
    );

    world.kernel.move_session(&alice, session.id(), None).await.expect("and to take it out");
    assert_eq!(session.session().project, own, "into its own again");
    assert!(
        projects.get(&bob, project.id).await.is_err(),
        "the project it left is no longer shared with them"
    );

    // One that does not run is asked the same and not started (issue 659).
    let id = session.id();
    assert!(world.kernel.stop_session(&alice, id).await.unwrap());
    let refused = world.kernel.move_session(&bob, id, Some(project.id)).await;
    assert!(denied(&refused.expect_err("not his, running or not")));
    let (put, asked) = world.asked(world.kernel.move_session(&alice, id, Some(project.id))).await;
    put.expect("hers, running or not");
    assert_eq!(asked.permissions(), permissions(&["alice: UpdateSession(alice's) yes"]));
    assert_eq!(
        world.kernel.entity_stores().sessions.get(&alice, id).await.unwrap().project,
        project.id
    );
    assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started to be moved");
}

/// Lifting a session's own project (issue 467) makes it a shared project of its owner's, with the
/// session in it: its participants read it still. It is named anew - `own` is a session's own's
/// alone -, lifted once, and only by its owner. Taken out of it again, the session is made a new
/// project of its own, and the lifted one is no longer shared with its participants.
#[tokio::test]
async fn lifting_a_sessions_own_project_makes_it_shared_with_the_session_in_it() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let own = session.session().project;
    let kernel = &world.kernel;
    let mine = Scope::UserScope { user_id: world.alice };
    let projects = &world.kernel.entity_stores().projects;

    let refused =
        kernel.lift_project(&World::as_user(world.carol), own, "results", Scope::GlobalScope).await;
    assert!(
        matches!(refused, Err(ProjectError::NotFound(_))),
        "who does not read it learns nothing of it: {refused:?}"
    );
    let refused = kernel.lift_project(&alice, ProjectId::new(), "results", mine.clone()).await;
    assert!(
        matches!(refused, Err(ProjectError::NotFound(_))),
        "answered as one not read: {refused:?}"
    );
    let refused =
        kernel.lift_project(&bob, own, "results", Scope::UserScope { user_id: world.bob }).await;
    assert!(
        matches!(refused, Err(ProjectError::Store(StoreError::PermissionDenied(_)))),
        "bob reads it, but it is not his: {refused:?}"
    );
    let refused = kernel.lift_project(&alice, own, Project::OWN, mine.clone()).await;
    assert!(
        matches!(refused, Err(ProjectError::Store(StoreError::Validation(_)))),
        "named anew: {refused:?}"
    );
    let refused = kernel
        .lift_project(&alice, own, "results", Scope::SessionScope { session_id: SessionId::new() })
        .await;
    assert!(
        matches!(refused, Err(ProjectError::InvalidScope)),
        "not into another session's scope: {refused:?}"
    );
    kernel.lift_project(&alice, own, "results", mine.clone()).await.expect("hers to lift");
    let lifted = projects.get(&bob, own).await.expect("its participants read it still");
    assert_eq!(lifted.name.scope, mine, "in her scope");
    assert_eq!(session.session().project, own, "the session lies in it");
    let refused = kernel.lift_project(&alice, own, "again", Scope::GlobalScope).await;
    assert!(matches!(refused, Err(ProjectError::InvalidScope)), "lifted once: {refused:?}");

    world.kernel.move_session(&alice, session.id(), None).await.expect("taken out");
    let anew = session.session().project;
    assert_ne!(anew, own, "into a new project of its own");
    assert_eq!(
        projects.get(&bob, anew).await.unwrap().name,
        Project::own_name(session.id()),
        "read by its participants"
    );
    assert!(projects.get(&bob, own).await.is_err(), "the lifted one is no longer shared with them");
}

/// Deleting a project (issue 467) deletes the sessions that lie in it and what lies in its scope,
/// in the deleter's name: a bundle of bob's she may not delete keeps the project - what she could
/// delete stays deleted, to be restored by hand -, and she is told what is left. Restored, what
/// went with it comes back; purged, it goes for good. A session's own goes with its session alone.
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn deleting_a_project_deletes_its_sessions_and_what_lies_in_it_as_far_as_the_deleter_may() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let alice = World::as_user(world.alice);
    let own = session.session().project;
    assert!(
        matches!(world.kernel.delete_project(&alice, own).await, Err(ProjectError::InvalidScope)),
        "a session's own goes with its session"
    );
    let project = world
        .kernel
        .project_manager()
        .create(&alice, ProjectSpec::new("report", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    world.kernel.move_session(&alice, session.id(), Some(project.id)).await.unwrap();
    let mut bobs = ComponentBundle {
        components: quiet(),
        security_attributes: attributes(Some(world.bob), &[]),
        ..make_bundle("tools", &project.holds())
    };
    let stores = world.kernel.entity_stores();
    stores.component_bundles.create(&World::system(), &mut bobs).await.unwrap();

    let refused =
        world.kernel.delete_project(&alice, project.id).await.expect_err("bob's bundle is left");
    assert!(
        matches!(
            &refused,
            ProjectError::ScopeNotEmpty(ScopeNotEmpty { holder, left })
                if *holder == project.holds() && *left == [(ComponentBundle::KIND, 1)]
        ),
        "{refused:?}"
    );
    assert!(stores.projects.get(&alice, project.id).await.is_ok(), "the project is kept");
    assert!(
        stores.sessions.get(&World::system(), session.id()).await.is_err(),
        "what she could delete stays deleted"
    );
    world.kernel.restore_session(&alice, session.id()).await.expect("restored by hand");

    stores
        .component_bundles
        .delete(&World::as_user(world.bob), bobs.id, &Removal::now(ActorId::User(world.bob)))
        .await
        .expect("his to delete");
    let bob = World::as_user(world.bob);
    world
        .kernel
        .project_manager()
        .controller(&SecurityContext::system(), project.id)
        .await
        .unwrap()
        .set_members(&alice, vec![world.bob])
        .await
        .unwrap();
    let his =
        create(&world.kernel, &bob, make_session("his", world.bob)).await.expect("bob's session");
    world
        .kernel
        .move_session(&bob, his.id(), Some(project.id))
        .await
        .expect("a member puts his session into it");
    let refused =
        world.kernel.delete_project(&alice, project.id).await.expect_err("bob's session is left");
    assert!(
        matches!(
            &refused,
            ProjectError::ScopeNotEmpty(ScopeNotEmpty { left, .. })
                if *left == [(Session::KIND, 1)]
        ),
        "{refused:?}"
    );
    world.kernel.restore_session(&alice, session.id()).await.expect("hers restored by hand");
    world.kernel.move_session(&bob, his.id(), None).await.expect("bob takes his out");
    assert!(
        world.kernel.delete_project(&alice, project.id).await.unwrap(),
        "nothing of anybody else's is left"
    );
    assert!(
        stores.sessions.get(&World::system(), session.id()).await.is_err(),
        "its session goes with it"
    );
    let mark = stores.projects.get_deleted(&World::system(), project.id).await.unwrap().removal;
    let session_mark =
        stores.sessions.get_deleted(&World::system(), session.id()).await.unwrap().removal;
    let own_mark = stores.projects.get_deleted(&World::system(), own).await.unwrap().removal;
    assert_eq!(
        (&session_mark, &own_mark),
        (&mark, &mark),
        "with the project's mark, as what goes with the session (issue 469)"
    );
    let refused = world.kernel.restore_session(&alice, session.id()).await.expect_err("not alone");
    assert!(
        matches!(refused.downcast_ref::<SessionError>(), Some(SessionError::ProjectDeleted(_))),
        "it comes back with its project: {refused}"
    );
    assert!(
        stores.projects.get(&World::system(), own).await.is_err(),
        "with the session's own project"
    );
    world.kernel.restore_project(&alice, project.id).await.expect("restored");
    assert!(stores.sessions.get(&World::system(), session.id()).await.is_ok(), "with its session");
    assert!(
        stores.projects.get(&World::system(), own).await.is_ok(),
        "and the session's own project"
    );
    assert!(world.kernel.delete_project(&alice, project.id).await.unwrap());
    assert!(world.kernel.purge_project(&World::system(), project.id).await.unwrap(), "purged");
    assert!(
        stores.sessions.get_deleted(&World::system(), session.id()).await.is_err(),
        "with its session"
    );
    assert!(
        stores.groups.get_deleted(&World::system(), GroupId::of_project(project.id)).await.is_err(),
        "and the group of its members"
    );
}

/// Deleting a channel is refused as deleting its session is (issue 320):
/// an agent of somebody else's in its scope, which she may not delete,
/// keeps the channel, running, and she is told what is left of which
/// channel.
#[tokio::test]
async fn a_channel_is_kept_with_what_of_its_scope_is_not_the_deleters() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let alice = World::as_user(world.alice);
    let side = session
        .create_channel(&alice, ChannelSpec { components: quiet(), ..ChannelSpec::new("side") })
        .await
        .unwrap()
        .id();
    let holder = Scope::ChannelScope { session_id: session.id(), channel_id: side };
    let personality = world.personality("plain", None, &[]).await;
    let mut bobs = Agent::new(
        ScopedName::new("helper", holder.clone()).unwrap(),
        personality.id,
        ActorId::User(world.bob),
    );
    world.kernel.entity_stores().agents.create(&World::system(), &mut bobs).await.unwrap();

    let refused = session.delete_channel(&alice, side).await.expect_err("bob's agent is left");
    let left_in = |scope: &Scope, left: &[(EntityKind, usize)]| {
        *scope == holder && left == [(Agent::KIND, 1)]
    };
    assert!(
        matches!(
            refused.downcast_ref::<SessionError>(),
            Some(SessionError::ScopeNotEmpty(ScopeNotEmpty { holder, left }))
                if left_in(holder, left)
        ),
        "{refused}"
    );
    assert!(
        refused.to_string().contains(&format!("channel {side} of session {}", session.id())),
        "names the channel: {refused}"
    );
    assert!(session.channel(side).is_some(), "the channel is kept and runs on");
    assert!(
        world.kernel.entity_stores().agents.get(&World::system(), bobs.id).await.is_ok(),
        "and bob's agent"
    );
}

/// Issue 320: what went with a session comes back with it in the name of
/// whoever restores it, as far as they may; the session comes back all the
/// same, and what they may not restore - an agent of bob's in its scope, a
/// bundle of his in its own project's (issue 467) - stays deleted for its
/// owner to restore.
#[tokio::test]
async fn a_session_comes_back_with_what_lies_in_it_as_far_as_whoever_restores_it_may() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let alice = World::as_user(world.alice);
    let personality = world.personality("plain", None, &[]).await;
    let mut bobs = Agent::new(
        ScopedName::new("helper", Scope::SessionScope { session_id: session.id() }).unwrap(),
        personality.id,
        ActorId::User(world.bob),
    );
    world.kernel.entity_stores().agents.create(&World::system(), &mut bobs).await.unwrap();
    let project = Scope::ProjectScope { project_id: session.session().project };
    let mut bundle = ComponentBundle {
        components: quiet(),
        security_attributes: attributes(Some(world.bob), &[]),
        ..make_bundle("tools", &project)
    };
    world
        .kernel
        .entity_stores()
        .component_bundles
        .create(&World::system(), &mut bundle)
        .await
        .unwrap();
    assert!(world
        .kernel
        .delete_session(&World::system(), session.id())
        .await
        .expect("the system's to delete, all of it"));

    let (restored, asked) = world.asked(world.kernel.restore_session(&alice, session.id())).await;
    let asked = asked.lines();
    restored.expect("restored all the same");
    assert!(
        asked.contains(&"alice: ReadDeletedAgent(bob's) no".to_string()),
        "asked in her name: {asked:?}"
    );
    assert!(
        asked.contains(&"alice: ReadDeletedComponentBundle(bob's) no".to_string()),
        "for its project's too: {asked:?}"
    );
    assert!(
        world.kernel.entity_stores().agents.get_deleted(&World::system(), bobs.id).await.is_ok(),
        "bob's agent stays deleted: not hers to restore"
    );
    assert!(
        world
            .kernel
            .entity_stores()
            .component_bundles
            .get_deleted(&World::system(), bundle.id)
            .await
            .is_ok(),
        "and his bundle"
    );
    world
        .kernel
        .agent_manager()
        .restore(&World::as_user(world.bob), bobs.id)
        .await
        .expect("bob restores his");
}

/// Creating a channel: the classification it is given, creating it - as
/// its session's owner -, then everyone's clearance for it (issue 312), and
/// the store creating it again and changing the session that lists it.
/// Then its founders join by the one way in (issue 420), each cleared again
/// as they join - and nothing more: naming them was creating the channel,
/// so changing it (`UpdateChannel`) is not asked.
#[tokio::test]
async fn creating_a_channel_needs_owning_its_session() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let spec = |participants| ChannelSpec {
        components: quiet(),
        participants,
        ..ChannelSpec::new("side")
    };
    let (created, asked) = world
        .asked(
            session
                .create_channel(&World::as_user(world.alice), spec(vec![ActorId::User(world.bob)])),
        )
        .await;
    assert!(created.is_ok());
    assert_eq!(
        asked.lines(),
        lines(&[
            // The session opened first, as every procedure of a channel does (issue 593).
            "alice: GetSession(alice's) yes",
            "alice: CreateChannel(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: Cleared(bob) internal",
            // Asked ahead by its lifecycle before its group is made, and by the store (issue 639).
            "alice: CreateChannel(alice's) yes",
            "alice: CreateChannel(alice's) yes",
            "alice: GetSession(alice's) yes",
            "alice: UpdateSession(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: Cleared(bob) internal",
        ])
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A founder who is not cleared for a new channel keeps it from being made
/// (issue 420): asked before anything is stored, so that there is no channel
/// left behind, nor one announced.
#[tokio::test]
async fn a_founder_who_is_not_cleared_leaves_no_channel() {
    let world = World::new().await;
    let dave = make_user("dave");
    record_users(world.kernel.entity_stores(), &[&dave]).await;
    world.access_policy.names.lock().unwrap().insert(ActorId::User(dave.id), "dave".to_string());
    let session = world.shared_session(&[], &[]).await;
    let alice = World::as_user(world.alice);
    session
        .add_participant(&alice, ActorId::User(dave.id), None)
        .await
        .expect("dave takes part in the session");
    let spec = ChannelSpec {
        components: quiet(),
        participants: vec![ActorId::User(dave.id)],
        ..ChannelSpec::new("side")
    };

    let (refused, asked) = world.asked(session.create_channel(&alice, spec)).await;
    assert!(
        matches!(
            refused.err().and_then(|e| e.downcast::<ChannelError>().ok()),
            Some(ChannelError::NotCleared { .. })
        ),
        "dave has no role"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: CreateChannel(alice's) yes", "alice: Cleared(dave) public"]),
        "how far dave is cleared asked, short of the channel - nothing stored"
    );
    assert!(session.channel_named("side").is_none(), "no channel runs");
    assert_eq!(session.session().channels.len(), 1, "nor does the session list one");
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Who may not create a channel is refused before anything is asked of
/// the others in it (issue 198, F2).
#[tokio::test]
async fn who_may_not_create_a_channel_is_refused_before_the_others_are_looked_at() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let spec = ChannelSpec {
        components: quiet(),
        participants: vec![ActorId::User(world.alice)],
        ..ChannelSpec::new("his")
    };
    let (refused, asked) =
        world.asked(session.create_channel(&World::as_user(world.bob), spec)).await;
    assert!(refused.is_err());
    assert_eq!(asked.permissions(), permissions(&["bob: CreateChannel(alice's) no"]));
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// The component bundles a new channel names are read in the name of
/// whoever creates it, before creating it is asked (issue 321): the
/// channel builds them in its owner's, but whoever names them names only
/// what they may read. Once the share is withdrawn, the channel is refused
/// before anything else is asked or stored.
#[tokio::test]
async fn the_components_a_new_channel_names_are_read_in_its_creators_name() {
    let world = World::new().await;
    let mut policy = ComponentBundle {
        components: make_components(&[("policy", "broadcast_policy")]),
        security_attributes: attributes(Some(world.bob), &[world.alice]),
        ..make_bundle("bobs-policy", &Scope::GlobalScope)
    };
    world
        .kernel
        .entity_stores()
        .component_bundles
        .create(&World::as_user(world.bob), &mut policy)
        .await
        .expect("bob keeps his policy");
    let session = world.shared_session(&[], &[]).await;
    let spec = |name: &str| ChannelSpec {
        components: ComponentConfig {
            component_nodes: vec![ComponentDescriptor {
                params: json!({ "name": "bobs-policy" }),
                ..ComponentDescriptor::new("policy", BUNDLE_REF_KIND)
            }],
        },
        ..ChannelSpec::new(name)
    };

    let (created, asked) =
        world.asked(session.create_channel(&World::as_user(world.alice), spec("side"))).await;
    assert!(created.is_ok(), "shared with her");
    assert_eq!(asked.lines(), lines(&[
        // The session opened first, as every procedure of a channel does (issue 593).
        "alice: GetSession(alice's) yes",
        "alice: List(component_bundle) yes",
        "alice: GetComponentBundle(bob's) yes",
        "alice: CreateChannel(alice's) yes",
        "alice: Cleared(alice) internal",
        // Asked ahead by its lifecycle before its group is made, and by the store (issue 639).
        "alice: CreateChannel(alice's) yes",
        "alice: CreateChannel(alice's) yes",
        "alice: GetSession(alice's) yes",
        "alice: UpdateSession(alice's) yes",
        "alice: List(component_bundle) yes",
        "alice: GetComponentBundle(bob's) yes",
        "alice: Cleared(alice) internal",
    ]), "read as she names it, and again as the channel is built in its owner's name - hers; then its founder joins");

    let mut withdrawn =
        ComponentBundle { security_attributes: attributes(Some(world.bob), &[]), ..policy };
    world
        .kernel
        .entity_stores()
        .component_bundles
        .update(&World::as_user(world.bob), &mut withdrawn)
        .await
        .expect("bob owns it");
    let (refused, asked) =
        world.asked(session.create_channel(&World::as_user(world.alice), spec("other"))).await;
    assert!(matches!(
        refused.err().and_then(|e| e.downcast::<SessionError>().ok()),
        Some(SessionError::InvalidComponents(_))
    ));
    assert_eq!(
        asked.lines(),
        lines(&[
            "alice: GetSession(alice's) yes",
            "alice: List(component_bundle) yes",
            "alice: GetComponentBundle(bob's) no",
        ])
    );
    assert!(session.channel_named("other").is_none(), "nothing is created");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A channel whose bundle is withdrawn after it was made is left out as its
/// session opens, and the session opens with its other channels (issue
/// 463): the bundle's owner - a third party - cannot keep it closed. The
/// channel is listed and shown as unavailable, what is sent to it is
/// refused with why, its owner may delete it, and it runs again once the
/// session is opened after the share came back.
#[tokio::test]
async fn a_channel_whose_bundle_is_withdrawn_keeps_its_session_from_nothing() {
    let world = World::new().await;
    let mut shared = ComponentBundle {
        components: make_components(&[("policy", "broadcast_policy")]),
        security_attributes: attributes(Some(world.bob), &[world.alice]),
        ..make_bundle("bobs-policy", &Scope::GlobalScope)
    };
    let bundles = Arc::clone(&world.kernel.entity_stores().component_bundles);
    bundles.create(&World::as_user(world.bob), &mut shared).await.expect("bob keeps his policy");
    let session = world.shared_session(&[], &[]).await;
    let alice = World::as_user(world.alice);
    let spec = ChannelSpec {
        components: ComponentConfig {
            component_nodes: vec![ComponentDescriptor {
                params: json!({ "name": "bobs-policy" }),
                ..ComponentDescriptor::new("policy", BUNDLE_REF_KIND)
            }],
        },
        ..ChannelSpec::new("side")
    };
    let side = session.create_channel(&alice, spec).await.expect("shared with her").id();
    let main = session.channel_named("main").expect("runs").id();
    let mut withdrawn =
        ComponentBundle { security_attributes: attributes(Some(world.bob), &[]), ..shared.clone() };
    bundles.update(&World::as_user(world.bob), &mut withdrawn).await.expect("bob owns it");
    world.kernel.stop_session(&alice, session.id()).await.unwrap();

    let (opened, asked) = world.asked(world.kernel.open_session(&alice, session.id())).await;
    let asked = asked.lines();
    let session = opened.expect("opens without the channel");
    assert!(
        asked.contains(&"alice: GetComponentBundle(bob's) no".to_string()),
        "read in its owner's name: {asked:?}"
    );
    assert!(session.channel(main).is_some(), "the other channel runs");
    assert!(session.channel(side).is_none(), "this one does not");
    let refused = session.channel_for(&alice, side).await.expect_err("does not run");
    assert!(
        matches!(
            refused.downcast_ref::<SessionError>(),
            Some(SessionError::ChannelUnavailable { .. })
        ),
        "{refused}"
    );
    assert!(refused.to_string().contains("bobs-policy"), "names what cannot be read: {refused}");
    let bob = World::as_user(world.bob);
    let joining = world
        .kernel
        .join_session(&bob, session.id(), ActorId::User(world.bob), Some(side))
        .await
        .expect_err("does not run");
    assert!(
        matches!(
            joining.downcast_ref::<SessionError>(),
            Some(SessionError::ChannelUnavailable { .. })
        ),
        "nor is it joined: {joining}"
    );
    let carol = World::as_user(UserId::new());
    let hidden = session.channel_for(&carol, side).await.expect_err("not hers to read");
    assert!(
        matches!(hidden.downcast_ref::<SessionError>(), Some(SessionError::ChannelNotFound { .. })),
        "nor that it is unavailable: {hidden}"
    );
    let views = world.kernel.views(Viewer::new(alice.clone())).session(session.id()).await.unwrap();
    let listed = views.channel(side).await.expect("listed").snapshot(Detail::empty()).await;
    assert!(
        listed.unavailable.is_some_and(|why| why.contains("bobs-policy")),
        "shown as unavailable, with why"
    );
    assert_eq!(
        views.channel(main).await.unwrap().snapshot(Detail::empty()).await.unavailable,
        None
    );

    // Written in place of what was written since (issue 492).
    shared.record.set_revision(withdrawn.record.revision());
    bundles.update(&World::as_user(world.bob), &mut shared).await.expect("shared again");
    let session = world.kernel.open_session(&alice, session.id()).await.unwrap();
    assert!(session.channel(side).is_some(), "built again as the running session is opened");
    session.channel_for(&alice, side).await.expect("and reached");

    withdrawn.record.set_revision(shared.record.revision());
    bundles.update(&World::as_user(world.bob), &mut withdrawn).await.unwrap();
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
    let session = world.kernel.open_session(&alice, session.id()).await.unwrap();
    assert!(session
        .delete_channel(&alice, side)
        .await
        .expect("its owner deletes it though it does not run"));
    assert!(
        world.kernel.views(Viewer::new(alice.clone())).channel(session.id(), side).await.is_err(),
        "gone"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Components a channel would not take - a tool, which it never calls - are
/// refused before creating it is asked (issue 337): only what naming them
/// asks is asked, reading the list that brings them; nothing is built in the
/// owner's name, so no secret of theirs is read for it.
#[tokio::test]
async fn a_channel_is_refused_a_tool_before_anything_is_built() {
    let world = World::new().await;
    let mut tools = ComponentBundle {
        components: make_components(&[("echo", "echo")]),
        security_attributes: attributes(Some(world.bob), &[world.alice]),
        ..make_bundle("bobs-tools", &Scope::GlobalScope)
    };
    world
        .kernel
        .entity_stores()
        .component_bundles
        .create(&World::as_user(world.bob), &mut tools)
        .await
        .expect("bob keeps his tools");
    let session = world.shared_session(&[], &[]).await;
    let spec = ChannelSpec {
        components: ComponentConfig {
            component_nodes: vec![ComponentDescriptor {
                params: json!({ "name": "bobs-tools" }),
                ..ComponentDescriptor::new("tools", BUNDLE_REF_KIND)
            }],
        },
        ..ChannelSpec::new("tooled")
    };

    let (refused, asked) =
        world.asked(session.create_channel(&World::as_user(world.alice), spec)).await;
    let refused = refused.err().and_then(|e| e.downcast::<SessionError>().ok());
    assert!(matches!(&refused, Some(SessionError::InvalidComponents(_))), "{refused:?}");
    assert!(
        refused.is_some_and(|e| e.to_string().contains("'tools'")),
        "named by the ref that brings it"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&[]),
        "nothing beyond reading the bundles she names - not creating it"
    );
    assert!(session.channel_named("tooled").is_none(), "nothing is created");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Deleting a channel, in the order of issue 304: reaching the channel as the views do - reading it
/// and being cleared for it (issue 312) -, deleting it - its owner's alone -, then, as the store
/// takes it out of its session and marks it, changing the session and deleting it again (rule 2:
/// the act asks before it acts, the store as it stores). The group of its participants goes
/// with it in the kernel's name (issue 348): nothing is asked of her for it.
#[tokio::test]
async fn deleting_a_channel_needs_owning_its_session() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = session.channels()[0].id();
    let (refused, asked) =
        world.asked(session.delete_channel(&World::as_user(world.bob), main)).await;
    assert!(denied(&refused.expect_err("not his")));
    assert_eq!(
        asked.lines(),
        lines(&[
            // The session opened first, as every procedure of a channel does (issue 593).
            "bob: GetSession(alice's) yes",
            "bob: GetChannel(alice's) yes",
            "bob: Cleared(bob) internal",
            "bob: DeleteChannel(alice's) no"
        ]),
        "refused before the session is touched"
    );
    assert!(session.channel(main).is_some(), "and the channel runs on");
    let (deleted, asked) =
        world.asked(session.delete_channel(&World::as_user(world.alice), main)).await;
    assert!(deleted.unwrap(), "hers to delete");
    assert_eq!(
        asked.lines(),
        lines(&[
            // The session opened first, as every procedure of a channel does (issue 593).
            "alice: GetSession(alice's) yes",
            "alice: GetChannel(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: DeleteChannel(alice's) yes",
            "alice: GetSession(alice's) yes",
            "alice: UpdateSession(alice's) yes",
            "alice: GetChannel(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: DeleteChannel(alice's) yes",
        ])
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Reclassifying a channel (issue 133): the session opened and the channel reached as
/// `channel_for` reaches it, then `ReclassifyChannel` - its owner's alone (issue 593).
#[tokio::test]
async fn reclassifying_a_channel_needs_owning_it() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let internal = Classification::general(Confidentiality::Internal);
    let (refused, asked) = world
        .asked(main.reclassify_by_procedure(&World::as_user(world.bob), internal.clone()))
        .await;
    refused.expect_err("not his");
    assert_eq!(
        asked.lines(),
        lines(&[
            "bob: GetSession(alice's) yes",
            "bob: GetChannel(alice's) yes",
            "bob: Cleared(bob) internal",
            "bob: ReclassifyChannel(alice's) no",
        ]),
        "refused before anything of its participants is asked"
    );
    let (reclassified, asked) =
        world.asked(main.reclassify_by_procedure(&World::as_user(world.alice), internal)).await;
    reclassified.expect("hers to reclassify");
    assert_eq!(
        asked.lines(),
        lines(&[
            "alice: GetSession(alice's) yes",
            "alice: GetChannel(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: ReclassifyChannel(alice's) yes",
            // Whether everyone it lists is cleared for it, in its order ...
            "alice: Cleared(alice) internal",
            "alice: Cleared(bob) internal",
            // ... then asked again by the channel's controller, stored as the store asks it, and
            // whether it was lowered.
            "alice: ReclassifyChannel(alice's) yes",
            "alice: GetChannel(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: UpdateChannel(alice's) yes",
            "alice: Publish yes",
        ]),
        "{asked:#?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 659: reclassifying a channel asks whether every participant its document lists is cleared
/// for it, whether their actor runs or not - one left out as the session started, its personality
/// withdrawn, as one whose actor runs.
#[tokio::test]
async fn reclassifying_a_channel_asks_the_clearance_of_one_whose_actor_does_not_run() {
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let helper = world.agent("helper", world.alice, &shared).await;
    let session = world.shared_session(&[helper], &[]).await;
    let session_id = session.id();
    let helper = ActorId::Agent(helper);
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let mut withdrawn =
        Personality { security_attributes: attributes(Some(world.bob), &[]), ..shared };
    let personalities = &world.kernel.entity_stores().personalities;
    personalities.update(&bob, &mut withdrawn).await.unwrap();
    world.kernel.stop_session(&alice, session_id).await.unwrap();
    let session = world.kernel.open_session(&alice, session_id).await.unwrap();
    let main = Arc::clone(&session.channels()[0]);
    assert!(main.channel().lists(helper), "listed");
    assert!(!main.participant_ids().contains(&helper), "left out as it started");

    let internal = Classification::general(Confidentiality::Internal);
    let (reclassified, asked) = world.asked(main.reclassify_by_procedure(&alice, internal)).await;
    reclassified.expect("hers to reclassify");
    assert_eq!(
        asked.lines(),
        lines(&[
            "alice: GetSession(alice's) yes",
            "alice: GetChannel(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: ReclassifyChannel(alice's) yes",
            // Everyone it lists, in its order, the helper as everyone else ...
            "alice: Cleared(alice) internal",
            "alice: Cleared(bob) internal",
            "alice: Cleared(helper) internal",
            // ... then asked again by the channel's controller, stored as the store asks it, and
            // whether it was lowered.
            "alice: ReclassifyChannel(alice's) yes",
            "alice: GetChannel(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: UpdateChannel(alice's) yes",
            "alice: Publish yes",
        ]),
        "{asked:#?}"
    );
    world.kernel.stop_session(&alice, session_id).await.unwrap();
}

/// Issue 659: creating a channel with its founders, reclassifying, deleting and restoring it ask
/// in a session that does not run what they ask in one that runs, and start it not.
#[tokio::test]
async fn the_procedures_of_a_channel_ask_the_same_in_a_session_that_does_not_run() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let id = session.id();
    drop(session);
    let alice = World::as_user(world.alice);
    let bob = ActorId::User(world.bob);
    let procedures = world.kernel.procedures();
    let internal = Classification::general(Confidentiality::Internal);
    let in_turn = async |name: &str| {
        let spec = ChannelSpec { participants: vec![bob], ..ChannelSpec::new(name) };
        let creating = channel::Create::new(&alice, id, spec);
        let (created, asked) = world.asked(procedures.run(creating)).await;
        let channel = created.expect("created");
        let mut each = vec![asked.lines()];
        let reclassifying = channel::Reclassify::new(&alice, id, channel, internal.clone());
        let (reclassified, asked) = world.asked(procedures.run(reclassifying)).await;
        reclassified.expect("reclassified");
        each.push(asked.lines());
        let (deleted, asked) =
            world.asked(procedures.run(channel::Delete::new(&alice, id, channel))).await;
        assert!(deleted.expect("deleted"));
        each.push(asked.lines());
        let (restored, asked) =
            world.asked(procedures.run(channel::Restore::new(&alice, id, channel))).await;
        restored.expect("restored");
        each.push(asked.lines());
        each
    };
    let running = in_turn("running").await;
    assert!(running.iter().all(|asked| !asked.is_empty()), "each asks something: {running:#?}");
    assert!(world.kernel.stop_session(&alice, id).await.unwrap());
    let stopped = in_turn("stopped").await;
    assert_eq!(stopped, running, "asked the same");
    assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started");
}

/// Restoring a deleted session: reading it as deleted and restoring it - its owner's alone, not a
/// contributor's; for whoever may not read what was deleted, there is nothing to restore (issue
/// 164). Restoring reads it first, as whoever restores it (issue 304), and the store asks again
/// as it restores it (rule 2) - and returns it, so that it is not read back (issue 318). The groups
/// of its participants and of its channel's come back with it in the kernel's name (issue 348):
/// nothing is asked of her for them.
#[tokio::test]
async fn restoring_a_session_needs_owning_it() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    assert!(world.kernel.delete_session(&World::as_user(world.alice), session.id()).await.unwrap());
    let (_, asked) =
        world.asked(world.kernel.restore_session(&World::as_user(world.carol), session.id())).await;
    assert_eq!(asked.lines(), lines(&["carol: ReadDeletedSession(alice's) no"]));
    let (_, asked) =
        world.asked(world.kernel.restore_session(&World::as_user(world.bob), session.id())).await;
    assert_eq!(
        asked.lines(),
        lines(&["bob: ReadDeletedSession(alice's) no"]),
        "a contributor does not see what was deleted"
    );
    let (restored, asked) =
        world.asked(world.kernel.restore_session(&World::as_user(world.alice), session.id())).await;
    assert!(restored.is_ok());
    assert_eq!(
        asked.lines(),
        lines(&[
            // Read by its lifecycle, once (`Lifecycle::deleted`), and asked ahead, as its
            // dependent parts come back before it.
            "alice: ReadDeletedSession(alice's) yes",
            "alice: RestoreSession(alice's) yes",
            "alice: ReadDeletedSession(alice's) yes",
            "alice: RestoreSession(alice's) yes",
        ]),
        "and does not read it back"
    );
}

/// Purging a deleted session: the system's alone until there is an
/// administrator (issue 125) - its owner may read it as deleted, but not
/// remove it for good (issue 164).
#[tokio::test]
async fn purging_a_session_is_not_its_owners() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    assert!(world.kernel.delete_session(&World::as_user(world.alice), session.id()).await.unwrap());
    let (purged, asked) =
        world.asked(world.kernel.purge_session(&World::as_user(world.bob), session.id())).await;
    assert!(!purged.unwrap(), "nothing he could see (issue 510)");
    assert_eq!(asked.permissions(), permissions(&["bob: ReadDeletedSession(alice's) no"]));
    let (refused, asked) =
        world.asked(world.kernel.purge_session(&World::as_user(world.alice), session.id())).await;
    assert!(refused.is_err());
    assert_eq!(
        asked.lines(),
        lines(&["alice: ReadDeletedSession(alice's) yes", "alice: PurgeSession(alice's) no"]),
        "read once, by the store, and refused as it begins the purge, before anything goes"
    );
}

/// A session another process holds (issue 554) is told of only to whoever sees it: whoever may not
/// learns nothing of it as they delete, purge, open, stop or join it or create a channel in it
/// (issue 659): opening, joining and creating a channel ask first whether they reach it and lock
/// nothing of one they do not (`InSession`), deleting, purging and stopping ask once refused
/// (`Procedure::refused`); its owner is refused each of it.
#[tokio::test]
async fn a_session_another_process_holds_is_told_of_only_to_who_sees_it() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let id = session.id();
    assert!(world.kernel.stop_session(&World::system(), id).await.unwrap());
    world.locks.elsewhere.lock().unwrap().insert(id);
    let carol = World::as_user(world.carol);
    let runs_elsewhere = |refused: &Result<(), anyhow::Error>| {
        matches!(
            refused.as_ref().map_err(|e| e.downcast_ref::<SessionError>()),
            Err(Some(SessionError::RunsElsewhere(it))) if *it == id
        )
    };
    let not_found = |refused: &Result<(), anyhow::Error>| {
        matches!(
            refused.as_ref().map_err(|e| e.downcast_ref::<SessionError>()),
            Err(Some(SessionError::NotFound(it))) if *it == id
        )
    };

    assert!(!world.kernel.delete_session(&carol, id).await.unwrap(), "nothing she could see");
    assert!(!world.kernel.purge_session(&carol, id).await.unwrap(), "nor to purge");
    let opened = world.kernel.open_session(&carol, id).await.map(drop);
    assert!(not_found(&opened), "nor to open: {opened:?}");
    let joined = world.kernel.join_session(&carol, id, ActorId::User(world.carol), None).await;
    assert!(not_found(&joined), "nor to join");
    let stopped = world.kernel.stop_session(&carol, id).await.map(drop);
    assert!(not_found(&stopped), "nor to stop");
    let creating =
        |context: &SecurityContext| channel::Create::new(context, id, ChannelSpec::new("x"));
    let created = world.kernel.procedures().run(creating(&carol)).await;
    assert!(not_found(&created.map(drop).map_err(SessionError::untyped)), "nor to add to");
    let alice = World::as_user(world.alice);
    let refused = world.kernel.delete_session(&alice, id).await.map(drop);
    assert!(runs_elsewhere(&refused), "hers, running elsewhere: {refused:?}");
    let refused = world.kernel.open_session(&alice, id).await.map(drop);
    assert!(runs_elsewhere(&refused), "not started here: {refused:?}");
    let refused = world.kernel.stop_session(&alice, id).await.map(drop);
    assert!(runs_elsewhere(&refused), "nor stopped here: {refused:?}");
    let refused = world.kernel.procedures().run(creating(&alice)).await;
    assert!(runs_elsewhere(&refused.map(drop).map_err(SessionError::untyped)), "nor added to");
}

/// Purging a deleted project, as a session: the system's alone - its owner may read it as deleted,
/// but not remove it for good -, asked by the store as it begins the purge, before anything goes:
/// its sessions and the group of its members stay, and its purge is not begun (issue 496).
#[tokio::test]
async fn purging_a_project_is_not_its_owners() {
    let world = World::new().await;
    let (alice, system) = (World::as_user(world.alice), World::system());
    let stores = world.kernel.entity_stores();
    let session = world.shared_session(&[], &[]).await;
    let project = world
        .kernel
        .project_manager()
        .create(&alice, ProjectSpec::new("report", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    world.kernel.move_session(&alice, session.id(), Some(project.id)).await.unwrap();
    world.kernel.delete_project(&alice, project.id).await.unwrap();

    let (refused, asked) = world.asked(world.kernel.purge_project(&alice, project.id)).await;
    assert!(refused.is_err());
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: PurgeProject(alice's) no"]),
        "refused as the store begins the purge"
    );
    let left = stores.projects.get_deleted(&system, project.id).await.unwrap();
    assert!(!left.entity.record().purging(), "its purge is not begun");
    assert!(stores.sessions.get_deleted(&system, session.id()).await.is_ok(), "its session stays");
    assert!(
        stores.groups.get_deleted(&system, GroupId::of_project(project.id)).await.is_ok(),
        "and the group of its members"
    );
}

/// The deleted channels of a session (issues 164, 472): listed to whoever may read them as deleted,
/// each with whether they may restore it - only with changing the session, which restoring it
/// does - and none purged alone. A channel's owner who may not change the session sees it, and may
/// not restore it.
#[tokio::test]
async fn deleted_channels_are_restored_only_by_who_may_change_their_session() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = session.channels()[0].id();
    let stores = world.kernel.entity_stores();
    let mut his = stores.channels.get(&World::system(), main).await.unwrap();
    his.security_attributes.owner_id = ActorId::User(world.bob);
    stores.channels.update(&World::system(), &mut his).await.unwrap();
    assert!(session.delete_channel(&World::system(), main).await.unwrap(), "deleted");
    let views = |user| world.kernel.views(Viewer::new(World::as_user(user)));

    let (listed, asked) = world
        .asked(async {
            views(world.bob).session(session.id()).await.unwrap().deleted_channels().await.unwrap()
        })
        .await;
    assert_eq!(
        listed
            .iter()
            .map(|entry| (entry.id, entry.can_restore, entry.can_purge))
            .collect::<Vec<_>>(),
        [(main, false, false)],
        "his, not his to restore"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "bob: RestoreChannel(bob's) yes",
            "bob: PurgeChannel(bob's) no",
            "bob: UpdateSession(alice's) no",
        ]),
        "each channel asked as every deleted entry is"
    );
    let (listed, asked) = world
        .asked(async {
            views(world.alice)
                .session(session.id())
                .await
                .unwrap()
                .deleted_channels()
                .await
                .unwrap()
        })
        .await;
    assert!(
        listed.is_empty(),
        "not shown to who may not read it as deleted, though she may change the session"
    );
    assert_eq!(asked.permissions(), permissions(&["alice: UpdateSession(alice's) yes"]));
}

/// Restoring a deleted channel (issue 164), in the order of issue 304: reading it as deleted, as
/// the session lists its deleted channels, restoring it - its owner's alone - before everyone's
/// clearance is asked (issue 312), and the store restoring the channel again and listing it in its
/// session. The group of its participants comes back with it in the kernel's name (issue 348):
/// nothing is asked of her for it.
#[tokio::test]
async fn restoring_a_channel_needs_owning_its_session() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = session.channels()[0].id();
    assert!(session.delete_channel(&World::as_user(world.alice), main).await.unwrap(), "deleted");
    let (refused, asked) =
        world.asked(session.restore_channel(&World::as_user(world.carol), main)).await;
    assert!(
        matches!(
            refused.unwrap_err().downcast_ref::<SessionError>(),
            Some(SessionError::NotFound(_))
        ),
        "a stranger finds nothing, not even the session, as restoring opens it (issue 593)"
    );
    assert_eq!(asked.lines(), lines(&["carol: GetSession(alice's) no"]));
    let (refused, asked) =
        world.asked(session.restore_channel(&World::as_user(world.bob), main)).await;
    assert!(
        matches!(
            refused.unwrap_err().downcast_ref::<SessionError>(),
            Some(SessionError::ChannelNotFound { .. })
        ),
        "a participant does not see what was deleted"
    );
    assert_eq!(
        asked.lines(),
        lines(&["bob: GetSession(alice's) yes", "bob: ReadDeletedChannel(alice's) no"])
    );
    let (restored, asked) =
        world.asked(session.restore_channel(&World::as_user(world.alice), main)).await;
    assert!(restored.is_ok());
    assert_eq!(
        asked.lines(),
        lines(&[
            "alice: GetSession(alice's) yes",
            "alice: ReadDeletedChannel(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: RestoreChannel(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: Cleared(bob) internal",
            // Asked ahead by its lifecycle, as its group comes back before it (issue 639), and by
            // the store again.
            "alice: RestoreChannel(alice's) yes",
            "alice: ReadDeletedChannel(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: RestoreChannel(alice's) yes",
            "alice: GetSession(alice's) yes",
            "alice: UpdateSession(alice's) yes",
        ]),
        "everyone's clearance again, as when it was created, and listing it in the session"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Deleting an agent: reading it and deleting it - its owner's alone, not
/// the owner's of its personality; for whoever may not read it, there is
/// nothing to delete.
#[tokio::test]
async fn deleting_an_agent_needs_owning_it() {
    let world = World::new().await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let helper = world.agent("helper", world.alice, &shared).await;
    let (deleted, asked) = world
        .asked(world.kernel.entity_stores().agents.delete(
            &World::as_user(world.bob),
            helper,
            &Removal::now(ActorId::User(world.bob)),
        ))
        .await;
    assert!(!deleted.unwrap(), "not there for bob, though the personality is his");
    assert_eq!(asked.permissions(), permissions(&["bob: GetAgent(alice's) no"]));
    let (deleted, asked) = world
        .asked(world.kernel.entity_stores().agents.delete(
            &World::as_user(world.alice),
            helper,
            &Removal::now(ActorId::User(world.alice)),
        ))
        .await;
    assert!(deleted.unwrap());
    assert_eq!(asked.permissions(), permissions(&["alice: DeleteAgent(alice's) yes"]));
}

/// Deleting an agent through the agent manager (issues 164, 314): reading
/// it and deleting it - its owner's alone - before anything happens; the
/// channels it rests in are changed by nobody. Restoring it is its owner's
/// too, purging it not.
#[tokio::test]
async fn deleting_restoring_and_purging_an_agent_is_its_owners_but_purging() {
    let world = World::new().await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let helper = world.agent("helper", world.alice, &shared).await;
    let session = world.shared_session(&[], &[helper]).await;
    let agents = world.kernel.agent_manager();
    let (deleted, asked) = world.asked(agents.delete(&World::as_user(world.bob), helper)).await;
    assert!(!deleted.unwrap(), "not there for bob, though the personality is his");
    assert_eq!(asked.permissions(), permissions(&["bob: GetAgent(alice's) no"]));
    let (deleted, asked) = world.asked(agents.delete(&World::as_user(world.alice), helper)).await;
    assert!(deleted.unwrap());
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: DeleteAgent(alice's) yes"]),
        "deleting it, its owner's alone"
    );
    let (refused, asked) = world.asked(agents.purge(&World::as_user(world.alice), helper)).await;
    assert!(refused.is_err());
    assert_eq!(asked.permissions(), permissions(&["alice: PurgeAgent(alice's) no"]));
    let (restored, asked) = world.asked(agents.restore(&World::as_user(world.alice), helper)).await;
    assert!(restored.is_ok());
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: RestoreAgent(alice's) yes"]),
        "restoring it, its owner's"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Who may not change a channel is refused before anything is asked of
/// the agent they would add (issue 198, F2) - through the session, the one way into a channel
/// (issue 590), once they reach the channel.
#[tokio::test]
async fn who_may_not_add_to_a_channel_is_refused_before_the_agent_is_looked_at() {
    let world = World::new().await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let helper = world.agent("helper", world.alice, &shared).await;
    let session = world.shared_session(&[], &[helper]).await;
    let main = Arc::clone(&session.channels()[0]);
    let into = Some((main.id(), HistoryAccess::All));
    let (refused, asked) = world
        .asked(session.add_participant(&World::as_user(world.bob), ActorId::Agent(helper), into))
        .await;
    assert!(denied(&refused.unwrap_err()));
    assert_eq!(asked.permissions(), permissions(&["bob: UpdateChannel(alice's) no"]), "{asked:#?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

// --- Workspaces (issues 251, 253) ---

/// Ends process `id` as the REST server does (issue 294): through the shell of channel `channel` of
/// `session`, where it was started, as `ctx` reaches it there (`WorkspaceController::shell_in`).
async fn kill(
    session: &SessionLoop,
    channel: ChannelId,
    ctx: &SecurityContext,
    id: &str,
) -> Result<ProcessState, WorkspaceError> {
    let (_, shell) = shell_in(session, channel, ctx).await?;
    let shell = shell.ok_or_else(|| StorageError::UnknownProcess(id.to_string()))?;
    Ok(shell.kill(id, 0).await?)
}

/// Issue 638: a workspace is described as every kind is - by its owner, asked `UpdateWorkspace`
/// alone, and heard so -, and by nobody who does not reach it.
#[tokio::test]
async fn a_workspace_is_described_by_its_owner_alone() {
    let world = World::new().await;
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();

    let described = workspace(&world, docs.id).await.set_description(&bob, Some("Mine")).await;
    assert!(
        matches!(described, Err(WorkspaceError::NotFound(_))),
        "bob does not describe it: {described:?}"
    );
    let mut alices =
        world.kernel.event_bus().subscribe(alice.clone(), vec![SubscriptionTopic::All]);
    let (described, asked) = world
        .asked(workspace(&world, docs.id).await.set_description(&alice, Some("Our notes")))
        .await;
    described.expect("alice does");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: UpdateWorkspace(alice's) yes"]),
        "changing it, as a rename does"
    );
    let description = Description::new("Our notes").unwrap();
    hears(&mut alices, [GlobalEvent::described::<Workspace>(&docs.id, Some(&description))]).await;
    workspace(&world, docs.id).await.set_description(&alice, None).await.unwrap();
    hears(&mut alices, [GlobalEvent::described::<Workspace>(&docs.id, None)]).await;
}

/// A workspace is its owner's alone (issue 251, decision 12): made by a
/// user cleared for its classification, read, changed, deleted and restored by them, by nobody
/// else, each reached as the views reach it - and purged by the system,
/// its files with it.
#[tokio::test]
async fn a_workspace_is_its_owners_alone() {
    let world = World::new().await;
    let workspaces = world.kernel.workspace_manager();
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let internal = Classification::general(Confidentiality::Internal);

    let (made, asked) = world
        .asked(workspaces.create(
            &alice,
            WorkspaceSpec {
                description: Some("Drafts".to_string()),
                classification: internal.clone(),
                ..WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main")
            },
        ))
        .await;
    let docs = made.expect("alice makes one");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: CreateWorkspace(alice's) yes"]),
        "creating it (issue 312)"
    );
    assert!(world.files.path().join(docs.id.to_string()).is_dir(), "with its place");
    let above = workspaces
        .create(
            &alice,
            WorkspaceSpec {
                classification: Classification::general(Confidentiality::Confidential),
                ..WorkspaceSpec::new("secrets", Scope::UserScope { user_id: world.alice }, "main")
            },
        )
        .await;
    assert!(
        matches!(above, Err(WorkspaceError::NotCleared)),
        "not above what she is cleared for: {above:?}"
    );
    let elsewhere = workspaces
        .create(
            &alice,
            WorkspaceSpec {
                classification: internal.clone(),
                ..WorkspaceSpec::new("other", Scope::UserScope { user_id: world.alice }, "nowhere")
            },
        )
        .await;
    assert!(
        matches!(elsewhere, Err(WorkspaceError::UnknownStorage(_))),
        "nor in a storage that is not configured: {elsewhere:?}"
    );

    let views = |ctx: &SecurityContext| world.kernel.views(Viewer::new(ctx.clone()));
    assert_eq!(views(&alice).entities::<WorkspaceView>().await.unwrap().len(), 1, "hers");
    let (listed, asked) = world.asked(views(&bob).entities::<WorkspaceView>()).await;
    assert!(listed.unwrap().is_empty(), "not his");
    assert_eq!(
        asked.permissions(),
        permissions(&[]),
        "nor asked about: the list is narrowed to what he is admitted to (issue 332)"
    );
    let (hidden, asked) = world.asked(views(&bob).entity::<WorkspaceView>(docs.id)).await;
    assert!(matches!(hidden, Err(ViewError::NotFound { entity: "workspace", .. })));
    assert_eq!(asked.permissions(), permissions(&["bob: GetWorkspace(alice's) no"]));

    let renamed = workspace(&world, docs.id).await.set_name(&bob, "mine").await;
    assert!(
        matches!(renamed, Err(WorkspaceError::NotFound(_))),
        "bob does not rename it: {renamed:?}"
    );
    let (renamed, asked) =
        world.asked(workspace(&world, docs.id).await.set_name(&alice, "notes")).await;
    renamed.expect("alice does");
    assert_eq!(workspace(&world, docs.id).await.load().name.name, "notes");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: UpdateWorkspace(alice's) yes"]),
        "changing it"
    );

    assert!(!workspaces.delete(&bob, docs.id).await.unwrap(), "nothing bob could see to delete");
    assert!(workspaces.delete(&alice, docs.id).await.unwrap());
    assert!(
        matches!(workspaces.restore(&bob, docs.id).await, Err(WorkspaceError::NotFound(_))),
        "nor restore"
    );
    let (restored, asked) = world.asked(workspaces.restore(&alice, docs.id)).await;
    assert_eq!(restored.expect("alice restores it").id, docs.id);
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: RestoreWorkspace(alice's) yes"]),
        "restoring it"
    );
    assert!(workspaces.delete(&alice, docs.id).await.unwrap());
    let (purged, asked) = world.asked(workspaces.purge(&alice, docs.id)).await;
    assert!(
        matches!(purged, Err(WorkspaceError::Store(StoreError::PermissionDenied(_)))),
        "the owner does not purge: {purged:?}"
    );
    assert_eq!(asked.permissions(), permissions(&["alice: PurgeWorkspace(alice's) no"]));
    assert!(world.files.path().join(docs.id.to_string()).is_dir(), "and the files stay");
    assert!(workspaces.purge(&World::system(), docs.id).await.unwrap(), "the system does");
    assert!(!world.files.path().join(docs.id.to_string()).exists(), "with the files");
}

/// A workspace is found by its name or made (`WorkspaceManager::find_or_create`) as the caller
/// reads it: one of the name they may not read is not theirs to find, nor to shadow - its name is
/// taken, and no second is made (issue 250); one of the name in another storage is neither reused
/// nor replaced.
#[tokio::test]
async fn a_workspace_another_may_not_read_keeps_its_name_from_being_found_or_made() {
    let world = World::new().await;
    let workspaces = world.kernel.workspace_manager();
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let spec = WorkspaceSpec::new("shared", Scope::GlobalScope, "main");
    let (hers, made) = workspaces.find_or_create(&alice, &spec).await.unwrap();
    assert!(made, "made where there was none");
    let (again, made) = workspaces.find_or_create(&alice, &spec).await.unwrap();
    assert_eq!((again.id, made), (hers.id, false), "found again by its maker");

    let refused = workspaces.find_or_create(&bob, &spec).await;
    assert!(
        matches!(refused, Err(WorkspaceError::Store(StoreError::NameTaken { .. }))),
        "hers, which he may not read: {refused:?}"
    );
    let stores = world.kernel.entity_stores();
    let found = stores.workspaces.find_by_name(&World::system(), &hers.name).await.unwrap();
    assert_eq!(found.id, hers.id, "and no second");

    let elsewhere = WorkspaceSpec::new("shared", Scope::GlobalScope, "nowhere");
    let refused = workspaces.find_or_create(&alice, &elsewhere).await;
    assert!(
        matches!(refused, Err(WorkspaceError::InAnotherStorage(ref name)) if *name == "shared"),
        "hers lies in another storage: {refused:?}"
    );
}

/// A person who may read a channel but is not cleared for it reads what of it was released to
/// them, as an agent does (issue 655): alice, without the role that clears her for her internal
/// "main", does not reach it while nothing of it was released to her - not listed, not by its id
/// nor its name -, asked as reaching it is, her clearance answering what is public alone; once
/// something is, she finds it among the session's channels, reads the released message, and
/// nothing else of it - not the message that was not released, no summary, briefing,
/// participants, threads or what waits - and acts nowhere in it: she cannot reach it to write,
/// cannot delete it, open a thread in it or use the session's workspace there.
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "one reader's whole reach of one channel, in order")]
async fn a_person_not_cleared_for_a_channel_reads_what_was_released_and_acts_nowhere_in_it() {
    use caelumora_domain::confidentiality::Reading;
    let world = World::new().await;
    let alice = World::as_user(world.alice);
    let spec = WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main");
    let docs = world.kernel.workspace_manager().create(&alice, spec).await.unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, None).await.unwrap();
    let main = Arc::clone(&session.channels()[0]);
    let purpose = (Some("what main is for"), Some("what to know in main"));
    main.controller().set_purpose(&alice, purpose.0, purpose.1).await.unwrap();
    let line = main.at_the_line(world.alice).await;
    let opening = thread::Open::new(&alice, session.id(), main.id(), ThreadSpec::new(line));
    world.kernel.procedures().run(opening).await.expect("hers to open, cleared");
    let uncleared = SecurityContext::new(ActorId::User(world.alice));
    let views = world.kernel.views(Viewer::new(uncleared.clone()));
    let internal = main.say_as(world.alice, "internal", Vec::new()).await;
    let in_session = || async { views.session(session.id()).await.unwrap() };
    let (unreached, asked) = world
        .asked(async {
            let session = in_session().await;
            (
                session.channels().await.is_empty(),
                session.channel(main.id()).await.err(),
                session.channel_named("main").await.err(),
            )
        })
        .await;
    assert!(unreached.0, "nothing released: not listed");
    assert!(matches!(unreached.1, Some(ViewError::ChannelNotFound { .. })), "nor found by its id");
    assert!(matches!(unreached.2, Some(ViewError::NoChannelNamed(_))), "nor by its name");
    assert!(
        asked.lines().contains(&"alice: Cleared(alice) public".to_string()),
        "her clearance answering what is public alone: {:?}",
        asked.lines()
    );
    assert_eq!(asked.permissions(), permissions(&[]), "her reach alone: {asked:#?}");

    let released = say_classified(&main, world.alice, "for everyone", Classification::PUBLIC).await;
    let listed = time::timeout(Duration::from_secs(5), async {
        loop {
            let listed = in_session().await.channels().await;
            if !listed.is_empty() {
                break listed;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("listed once released");
    let [read] = listed.as_slice() else { panic!("listed once: {}", listed.len()) };
    assert!(matches!(read.reading(), Reading::Released(_)), "entry by entry");
    assert!(in_session().await.channel(main.id()).await.is_ok(), "found by its id");
    assert!(in_session().await.channel_named("main").await.is_ok(), "and by its name");
    let listing = in_session().await.channels_listing(ActorId::User(world.alice)).await;
    assert!(listing.is_empty(), "not among those that show who takes part in them");
    let texts: Vec<String> = read
        .history_page(None, 10)
        .await
        .unwrap()
        .events()
        .filter_map(ActorEvent::said)
        .filter_map(|m| m.content.clone())
        .collect();
    assert_eq!(texts, ["for everyone"], "what was released alone");
    assert_eq!(read.message(released).await.unwrap().id, released);
    assert!(
        matches!(read.message(internal).await, Err(ViewError::MessageNotFound { .. })),
        "not what was not released"
    );
    let details = Detail::PARTICIPANTS
        | Detail::THREADS
        | Detail::UNREAD
        | Detail::BRIEFING
        | Detail::WAITING;
    let shown = read.snapshot(details).await;
    assert_eq!(shown.name, "main", "its name");
    assert!(
        shown.summary.is_none()
            && shown.briefing.is_none()
            && shown.participants.is_empty()
            && shown.former_participants.is_empty()
            && shown.threads.is_empty()
            && shown.unread.is_none()
            && shown.waiting.is_none()
            && shown.workspace_id.is_none()
            && !shown.can_change,
        "and nothing it holds beyond: {shown:?}"
    );
    let as_her = world.kernel.views(Viewer::new(alice.clone()));
    let listing = as_her.session(session.id()).await.unwrap();
    let listing = listing.channels_listing(ActorId::User(world.alice)).await;
    assert_eq!(listing.len(), 1, "which it is where she is cleared");
    let cleared = as_her.channel(session.id(), main.id()).await.unwrap().snapshot(details).await;
    assert!(
        cleared.summary.is_some()
            && cleared.briefing.is_some()
            && !cleared.participants.is_empty()
            && !cleared.threads.is_empty()
            && cleared.can_change,
        "all of which she reads cleared: {cleared:?}"
    );

    assert!(
        matches!(
            session.channel_for(&uncleared, main.id()).await.map(|_| ()),
            Err(e) if matches!(
                e.downcast_ref::<SessionError>(),
                Some(SessionError::ChannelNotFound { .. })
            )
        ),
        "not reached to act in it, to write"
    );
    assert!(
        !session.delete_channel(&uncleared, main.id()).await.expect("not reached"),
        "nor to delete it"
    );
    let opening = thread::Open::new(&uncleared, session.id(), main.id(), ThreadSpec::new(line));
    let refused = world.kernel.procedures().run(opening).await.expect_err("not reached");
    assert!(
        matches!(refused, SessionError::ChannelNotFound { .. }),
        "nor to open a thread in it: {refused:?}"
    );
    assert!(
        matches!(
            reader_in(&session, main.id(), &uncleared).await,
            Err(WorkspaceError::NotUsableInChannel)
        ),
        "nor to use the workspace there"
    );
    assert!(reader_in(&session, main.id(), &alice).await.is_ok(), "which she uses cleared");
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// A channel deleted is reached as gone as a live one is reached (issue 655): by alice, not
/// cleared for it, where something of it was released to her, and as never there where nothing
/// was.
#[tokio::test]
async fn a_deleted_channel_read_in_part_is_gone_where_something_was_released() {
    let world = World::new().await;
    let alice = World::as_user(world.alice);
    let session = world.shared_session(&[], &[]).await;
    let spec = |name: &str| ChannelSpec { components: quiet(), ..ChannelSpec::new(name) };
    let released = session.create_channel(&alice, spec("released")).await.unwrap();
    let kept = session.create_channel(&alice, spec("kept")).await.unwrap();
    say_classified(&released, world.alice, "for everyone", Classification::PUBLIC).await;
    kept.say_as(world.alice, "internal", Vec::new()).await;
    let uncleared = SecurityContext::new(ActorId::User(world.alice));
    let views = world.kernel.views(Viewer::new(uncleared));
    time::timeout(Duration::from_secs(5), async {
        while views.channel(session.id(), released.id()).await.is_err() {
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("reached once released");
    let (released, kept) = (released.id(), kept.id());
    assert!(session.delete_channel(&alice, released).await.unwrap());
    assert!(session.delete_channel(&alice, kept).await.unwrap());
    assert!(
        matches!(views.channel_of(session.id(), released).await, Ok(Reached::Gone(_))),
        "gone, where something was released to her"
    );
    assert!(
        matches!(views.channel_of(session.id(), kept).await, Ok(Reached::Never)),
        "never there where nothing was"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// `/channel list` and `/channel describe` of a channel read in part (issue 655): bob, without the
/// role that clears him for "main", lists it from the public "lobby" as read in part, once
/// something of it was released to him, and is told neither its summary nor its briefing.
#[tokio::test]
async fn listing_and_describing_a_channel_read_in_part_tell_nothing_beyond_what_was_released() {
    let world = World::new().await;
    let alice = World::as_user(world.alice);
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.unwrap();
    main.controller()
        .set_purpose(&alice, Some("what main is for"), Some("what to know in main"))
        .await
        .unwrap();
    let lobby = ChannelSpec {
        participants: vec![ActorId::User(world.alice), ActorId::User(world.bob)],
        components: quiet(),
        classification: Classification::PUBLIC,
        ..ChannelSpec::new("lobby")
    };
    let lobby = session.create_channel(&alice, lobby).await.unwrap();
    say_classified(&main, world.alice, "for everyone", Classification::PUBLIC).await;
    world.take_roles(world.bob).await;
    let bob = lobby.user_actor(world.bob).unwrap();

    let listed = time::timeout(Duration::from_secs(5), async {
        loop {
            let reply = bob.execute_command(None, "channel list").await.unwrap();
            let listed = reply.output.unwrap();
            if listed.contains("- main") {
                break listed;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("listed once released");
    assert!(listed.contains("- main, read in part\n"), "without its summary: {listed}");
    assert!(listed.contains("- lobby (here), taking part"), "{listed}");
    let described = bob.execute_command(None, "channel describe main").await.unwrap();
    let described = described.output.unwrap();
    assert!(
        described.contains("Summary: not shown, the channel read in part")
            && described.contains("Briefing: not shown, the channel read in part")
            && !described.contains("what main is for"),
        "{described}"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Says `text` in `channel` as `user`, classified `classification`, once it is let in.
#[expect(clippy::expect_used, reason = "test code: a message not sent fails the test")]
async fn say_classified(
    channel: &ChannelLoop,
    user: UserId,
    text: &str,
    classification: Classification,
) -> MessageId {
    let actor = channel.user_actor(user).expect("the user takes part");
    let mut watch = actor.watch();
    actor
        .send_message(None, Some(text.to_string()), Some(classification), Vec::new())
        .await
        .expect("sent");
    let ActorEvent::CompleteMessageGenerated(said) =
        shown(&mut watch, "CompleteMessageGenerated").await
    else {
        unreachable!()
    };
    said.id
}

/// A workspace is reached as the views reach it (issue 304): read and
/// cleared for, else it is not found - before anything else is asked, so
/// that whoever is not cleared for it learns nothing of it, not even that
/// they may not change its files; by its id as by navigating to it (issue
/// 312), and once deleted - all of it decided by the store (issue 322).
#[tokio::test]
async fn a_workspace_one_is_not_cleared_for_is_not_found() {
    let world = World::new().await;
    let workspaces = world.kernel.workspace_manager();
    let alice = World::as_user(world.alice);
    let docs = workspaces
        .create(
            &alice,
            WorkspaceSpec {
                classification: Classification::general(Confidentiality::Internal),
                ..WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main")
            },
        )
        .await
        .expect("hers");

    // Alice without the role that clears her for internal: cleared for what is public alone.
    let uncleared = SecurityContext::new(ActorId::User(world.alice));
    let public_alone =
        |asked: &Checks| asked.lines().contains(&"alice: Cleared(alice) public".into());
    let (reached, asked) = world.asked(workspace(&world, docs.id).await.files(&uncleared)).await;
    assert!(
        matches!(reached, Err(WorkspaceError::NotFound(id)) if id == docs.id),
        "not found, not refused: {:?}",
        reached.err()
    );
    assert!(public_alone(&asked), "{:?}", asked.lines());
    assert_eq!(
        asked.permissions(),
        permissions(&[]),
        "her reach alone, short of it - not asked whether she may change it"
    );
    let (reached, asked) = world.asked(workspace(&world, docs.id).await.files(&alice)).await;
    assert!(reached.is_ok(), "cleared, she reaches it");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: WriteWorkspace(alice's) yes"]),
        "the verb, once reached"
    );

    // Named by its id, it is reached alike (issue 312): its owner, no
    // longer cleared, neither renames, shares nor deletes it.
    let (renamed, asked) =
        world.asked(workspace(&world, docs.id).await.set_name(&uncleared, "mine")).await;
    assert!(matches!(renamed, Err(WorkspaceError::NotFound(_))), "{renamed:?}");
    assert!(public_alone(&asked), "{:?}", asked.lines());
    assert_eq!(asked.permissions(), permissions(&[]), "her reach alone");
    let (described, asked) = world
        .asked(workspace(&world, docs.id).await.set_description(&uncleared, Some("Mine")))
        .await;
    assert!(matches!(described, Err(WorkspaceError::NotFound(_))), "{described:?}");
    assert!(public_alone(&asked), "{:?}", asked.lines());
    assert_eq!(asked.permissions(), permissions(&[]), "her reach alone");
    let shared = workspace(&world, docs.id)
        .await
        .share(&uncleared, Subject::Actor(ActorId::User(world.bob)), Grant::Read)
        .await;
    assert!(matches!(shared, Err(WorkspaceError::NotFound(_))), "{shared:?}");
    assert!(
        !workspaces.delete(&uncleared, docs.id).await.unwrap(),
        "nothing she reaches to delete"
    );

    // Deleted, it is reached by the store alike (issue 322): the list of
    // what was deleted and restoring agree.
    workspaces.delete(&alice, docs.id).await.unwrap();
    let listed = world
        .kernel
        .views(Viewer::new(uncleared.clone()))
        .deleted::<WorkspaceView>()
        .await
        .unwrap();
    assert!(listed.is_empty(), "not among what she deleted");
    let (restored, asked) = world.asked(workspaces.restore(&uncleared, docs.id)).await;
    assert!(matches!(restored, Err(WorkspaceError::NotFound(_))), "nor to restore");
    assert!(public_alone(&asked), "{:?}", asked.lines());
    assert_eq!(asked.permissions(), permissions(&[]), "her reach alone");
    assert_eq!(
        world
            .kernel
            .views(Viewer::new(alice.clone()))
            .deleted::<WorkspaceView>()
            .await
            .unwrap()
            .len(),
        1,
        "where it is, cleared"
    );
}

/// A storage takes what may flow to where it puts it (issue 251, part B2):
/// a workspace classified above its destination is not made there, nor
/// reclassified above it - asked as publishing there, before the
/// clearance is.
#[tokio::test]
async fn a_storage_holds_no_workspace_above_its_destination() {
    let world = World::new().await;
    let workspaces = world.kernel.workspace_manager();
    let alice = World::as_user(world.alice);
    let mine = Scope::UserScope { user_id: world.alice };

    let (above, asked) = world
        .asked(workspaces.create(
            &alice,
            WorkspaceSpec {
                classification: Classification::general(Confidentiality::Confidential),
                ..WorkspaceSpec::new("secrets", mine.clone(), "shell")
            },
        ))
        .await;
    assert!(
        matches!(&above, Err(WorkspaceError::StorageNotCleared(storage)) if storage == "shell"),
        "{above:?}"
    );
    assert_eq!(asked.lines(), lines(&["alice: Publish no"]));

    let (made, asked) = world
        .asked(workspaces.create(
            &alice,
            WorkspaceSpec {
                classification: Classification::general(Confidentiality::Internal),
                ..WorkspaceSpec::new("docs", mine, "shell")
            },
        ))
        .await;
    let docs = made.expect("up to it");
    // Making it asked ahead by its lifecycle, and by the store again (issue 639).
    assert_eq!(
        asked.lines(),
        lines(&[
            "alice: Publish yes",
            "alice: Cleared(alice) internal",
            "alice: CreateWorkspace(alice's) yes",
            "alice: CreateWorkspace(alice's) yes"
        ])
    );
    let raised = workspace(&world, docs.id)
        .await
        .set_classification(&alice, Classification::general(Confidentiality::Confidential))
        .await;
    assert!(matches!(raised, Err(WorkspaceError::StorageNotCleared(_))), "{raised:?}");
}

/// Issue 659: changing what a session is - its name, language, time zone, privacy, rules of
/// approval and purpose - asks in a session that does not run what it asks in one that runs,
/// refused to whoever may not change it either way, and starts it not.
#[tokio::test]
async fn a_session_is_changed_while_it_does_not_run_asking_the_same() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let id = session.id();
    drop(session);
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let procedures = world.kernel.procedures();
    let in_turn = async |name: &'static str| {
        let mut each = Vec::new();
        for context in [&bob, &alice] {
            let changes: [procedure::Update; 6] = [
                procedure::Update::new(context, id, move |session, context| {
                    Box::pin(async move { session.set_name(&context, name).await })
                }),
                procedure::Update::new(context, id, |session, context| {
                    Box::pin(async move { session.set_language(&context, Some("de")).await })
                }),
                procedure::Update::new(context, id, |session, context| {
                    Box::pin(async move { session.set_time_zone(&context, None).await })
                }),
                procedure::Update::new(context, id, |session, context| {
                    let privacy = session.load().privacy;
                    Box::pin(async move { session.set_privacy(&context, privacy).await })
                }),
                procedure::Update::new(context, id, |session, context| {
                    Box::pin(async move { session.set_approval_rules(&context, vec![]).await })
                }),
                procedure::Update::new(context, id, |session, context| {
                    Box::pin(
                        async move { session.set_purpose(&context, Some("what for"), None).await },
                    )
                }),
            ];
            for change in changes {
                let (changed, asked) = world.asked(procedures.run(change)).await;
                assert_eq!(changed.is_ok(), context.caller_id == ActorId::User(world.alice));
                each.push(asked.lines());
            }
        }
        each
    };
    let running = in_turn("running").await;
    assert!(running.iter().all(|asked| !asked.is_empty()), "each asks something: {running:#?}");
    assert!(world.kernel.stop_session(&alice, id).await.unwrap());
    let stopped = in_turn("stopped").await;
    assert_eq!(stopped, running, "asked the same");
    assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started");
}

/// Issue 659: attaching a workspace to a session, shared with its participants, and taking it
/// away ask in a session that does not run what they ask in one that runs, and start it not.
#[tokio::test]
async fn a_workspace_is_attached_to_a_session_that_does_not_run_asking_the_same() {
    let world = World::new().await;
    let workspaces = world.kernel.workspace_manager();
    let alice = World::as_user(world.alice);
    let hers = Scope::UserScope { user_id: world.alice };
    let mut made = Vec::new();
    for name in ["first", "second"] {
        let spec = WorkspaceSpec::new(name, hers.clone(), "main");
        made.push(workspaces.create(&alice, spec).await.unwrap().id);
    }
    let session = world.shared_session(&[], &[]).await;
    let id = session.id();
    drop(session);
    let procedures = world.kernel.procedures();
    let in_turn = async |workspace| {
        let attaching = AttachWorkspace::new(&alice, id, workspace, Some(Grant::Read));
        let (attached, asked) = world.asked(procedures.run(attaching)).await;
        attached.expect("attached");
        let mut each = vec![asked.lines()];
        let (detached, asked) = world.asked(procedures.run(DetachWorkspace::new(&alice, id))).await;
        detached.expect("taken away");
        each.push(asked.lines());
        each
    };
    let running = in_turn(made[0]).await;
    assert!(running.iter().all(|asked| !asked.is_empty()), "each asks something: {running:#?}");
    assert!(world.kernel.stop_session(&alice, id).await.unwrap());
    let stopped = in_turn(made[1]).await;
    assert_eq!(stopped, running, "asked the same");
    assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started");
}

/// Attaching a workspace is its owner's act, into a session they may change
/// (issue 251, decision 12); it shares the workspace with the session's
/// participants only where asked to, by an entry of its access list (issue 23).
/// Taking it away needs changing the session alone, and leaves the list.
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn only_its_owner_attaches_a_workspace_to_a_session_they_may_change() {
    let world = World::new().await;
    let workspaces = world.kernel.workspace_manager();
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let hers = workspaces
        .create(
            &alice,
            WorkspaceSpec::new("hers", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let his = workspaces
        .create(&bob, WorkspaceSpec::new("his", Scope::UserScope { user_id: world.bob }, "main"))
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;

    let (refused, asked) =
        world.asked(world.kernel.attach_workspace(&bob, session.id(), his.id, None)).await;
    assert!(denied(&refused.unwrap_err()), "bob's own, into alice's session");
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: UpdateSession(alice's) no"]),
        "refused as changing the session"
    );
    let (refused, asked) =
        world.asked(world.kernel.attach_workspace(&alice, session.id(), his.id, None)).await;
    assert!(not_found(&refused.unwrap_err()), "bob's, by alice");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: UpdateSession(alice's) yes", "alice: GetWorkspace(bob's) no"])
    );
    let stores = world.kernel.entity_stores();
    let mut lent = stores.workspaces.get(&World::system(), his.id).await.unwrap();
    lent.security_attributes =
        lent.security_attributes.granting(Subject::Actor(ActorId::User(world.alice)), Grant::Read);
    stores.workspaces.update(&World::system(), &mut lent).await.unwrap();
    let (refused, asked) =
        world.asked(world.kernel.attach_workspace(&alice, session.id(), his.id, None)).await;
    assert!(denied(&refused.unwrap_err()), "bob's, which alice reads but may not attach");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: UpdateSession(alice's) yes", "alice: UpdateWorkspace(bob's) no"]),
        "refused as its owner's act"
    );

    let (attached, asked) =
        world.asked(world.kernel.attach_workspace(&alice, session.id(), hers.id, None)).await;
    attached.expect("hers, into her session");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: UpdateSession(alice's) yes", "alice: UpdateWorkspace(alice's) yes"])
    );
    assert_eq!(session.session().workspace, Some(hers.id));
    let members = Subject::Group(GroupId::of_session(session.id()));
    assert!(
        world
            .kernel
            .entity_stores()
            .workspaces
            .get(&alice, hers.id)
            .await
            .unwrap()
            .security_attributes
            .acl
            .is_empty(),
        "attaching alone shares nothing"
    );

    world
        .kernel
        .attach_workspace(&alice, session.id(), hers.id, Some(Grant::Read))
        .await
        .expect("shared with its members to read");
    let acl = world
        .kernel
        .entity_stores()
        .workspaces
        .get(&alice, hers.id)
        .await
        .unwrap()
        .security_attributes
        .acl;
    assert_eq!(acl, [AclEntry { subject: members, grant: Grant::Read }]);
    world
        .kernel
        .attach_workspace(&alice, session.id(), hers.id, Some(Grant::Write))
        .await
        .expect("and widened to write");
    let acl = world
        .kernel
        .entity_stores()
        .workspaces
        .get(&alice, hers.id)
        .await
        .unwrap()
        .security_attributes
        .acl;
    assert_eq!(acl, [AclEntry { subject: members, grant: Grant::Write }], "one entry, widened");

    assert!(
        denied(&world.kernel.detach_workspace(&bob, session.id()).await.unwrap_err()),
        "bob does not take it away"
    );
    world.kernel.detach_workspace(&alice, session.id()).await.expect("alice does");
    assert_eq!(session.session().workspace, None);
    assert_eq!(
        world
            .kernel
            .entity_stores()
            .workspaces
            .get(&alice, hers.id)
            .await
            .unwrap()
            .security_attributes
            .acl
            .len(),
        1,
        "the list is the workspace's, and stays"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// In a session, a workspace is used through the channels (issue 251,
/// decisions 10, 11): by a current participant - not its owner alone - whom its
/// access list lets (issue 23), where the channel uses it and it and the
/// channel flow both ways; nobody else, and nothing says why. What the list
/// grants is reading, or changing the files too.
#[tokio::test]
async fn a_workspace_is_used_in_a_channel_by_its_participants_as_its_list_lets_them_where_both_flow(
) {
    let world = World::new().await;
    let workspaces = world.kernel.workspace_manager();
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let docs = workspaces
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, None).await.unwrap();
    let (session_id, main) = (session.id(), session.channels()[0].id());
    let in_main = |ctx: &SecurityContext| {
        let views = world.kernel.views(Viewer::new(ctx.clone()));
        async move { views.channel(session_id, main).await.unwrap() }
    };

    assert!(
        in_main(&bob).await.workspace().await.unwrap().is_none(),
        "not shared: not his to use, though attached"
    );
    workspace(&world, docs.id)
        .await
        .share(&alice, Subject::Group(GroupId::of_session(session_id)), Grant::Read)
        .await
        .unwrap();
    let (usable, asked) =
        world.asked(async { in_main(&bob).await.workspace().await.unwrap() }).await;
    let asked = asked.lines();
    let bobs = usable.expect("bob, a participant, uses alice's workspace there");
    assert!(
        asked.ends_with(&lines(&[
            "bob: GetWorkspace(alice's) yes",
            "bob: Publish yes",
            "bob: Publish yes"
        ])),
        "its list, then both ways: {asked:?}"
    );
    assert_eq!(bobs.id(), docs.id);
    let his = || files_in(&session, main, &bob);
    assert!(
        matches!(his().await, Err(WorkspaceError::ReadOnly { .. })),
        "reading, not changing, where it grants reading"
    );
    workspace(&world, docs.id)
        .await
        .share(&alice, Subject::Group(GroupId::of_session(session_id)), Grant::Write)
        .await
        .unwrap();
    let (_, files) = his().await.expect("and reaches its files");
    files.write(&WorkspacePath::parse("notes/a.md").unwrap(), file("from bob")).await.unwrap();
    let owned = workspace(&world, docs.id).await.reader(&alice).await.unwrap();
    assert_eq!(
        read(owned.as_ref(), "notes/a.md").await,
        "from bob",
        "the same files as its owner's"
    );

    let channel = Arc::clone(&session.channels()[0]);
    assert!(
        denied(&channel.controller().set_uses_workspace(&bob, false).await.unwrap_err().into()),
        "a participant does not switch it off"
    );
    channel.controller().set_uses_workspace(&alice, false).await.expect("the channel's owner does");
    assert!(
        in_main(&bob).await.workspace().await.unwrap().is_none(),
        "not where the channel does not use it"
    );
    assert!(
        matches!(reader_in(&session, main, &bob).await, Err(WorkspaceError::NotUsableInChannel)),
        "asked again when used"
    );
    channel.controller().set_uses_workspace(&alice, true).await.unwrap();

    workspace(&world, docs.id)
        .await
        .set_classification(&alice, Classification::PUBLIC)
        .await
        .unwrap();
    assert!(
        in_main(&bob).await.workspace().await.unwrap().is_none(),
        "not where what is seen may not flow into it"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Issue 254: a process is its channel's, and runs on only as long as some current participant
/// could start it there. The kernel asks so on its own, in each participant's name, at every event
/// that can change the answer - the first participant who may suffices; once nobody may, it ends
/// the process.
#[tokio::test]
async fn a_process_runs_on_only_while_some_participant_could_start_it_in_its_channel() {
    let world = World::new().await;
    let workspaces = world.kernel.workspace_manager();
    let alice = World::as_user(world.alice);
    let docs = workspaces
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "shell"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Read)).await.unwrap();
    let (_, shell) = shell_in(&session, session.channels()[0].id(), &alice).await.unwrap();
    let shell = shell.expect("a shell");
    let id = shell.start("sleep 30").await.unwrap();

    // Asked again at a change, of the participants in turn: alice may.
    let (_, asked) = world
        .recorded(async {
            workspace(&world, docs.id).await.set_description(&alice, Some("Drafts")).await.unwrap();
            while !world.access_policy.lines().iter().any(|line| line.contains("WriteWorkspace")) {
                time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
    let asked = asked.lines();
    let reaching = |who: &str| {
        [
            format!("{who}, asked by system: GetSession(alice's) yes"),
            format!("{who}, asked by system: GetChannel(alice's) yes"),
            format!("{who}, asked by system: Cleared({who}) internal"),
        ]
    };
    let may = [
        &reaching("alice")[..],
        &lines(&[
            "alice, asked by system: GetWorkspace(alice's) yes",
            "alice, asked by system: Publish yes",
            "alice, asked by system: Publish yes",
            "alice, asked by system: WriteWorkspace(alice's) yes",
        ]),
    ]
    .concat();
    // How often it is asked depends on the events it sees; what, does not.
    let rounds = |asked: &[String], round: &[String]| {
        !asked.is_empty() && asked.chunks(round.len()).all(|one| one == round)
    };
    let asked: Vec<String> =
        asked.into_iter().filter(|line| line.contains("asked by system")).collect();
    assert!(rounds(&asked, &may), "{asked:#?}");
    assert_eq!(shell.output(&id, 0, Duration::ZERO).await.unwrap().status, ProcessStatus::Running);

    // Once the channel no longer uses the workspace, nobody may.
    let channel = Arc::clone(&session.channels()[0]);
    let (ended, asked) = world
        .recorded(async {
            channel.controller().set_uses_workspace(&alice, false).await.unwrap();
            shell.output(&id, 0, Duration::from_secs(10)).await.unwrap()
        })
        .await;
    let asked = asked.lines();
    assert_eq!(ended.status, ProcessStatus::Killed);
    let asked: Vec<String> =
        asked.into_iter().filter(|line| line.contains("asked by system")).collect();
    let nobody = [reaching("alice"), reaching("bob")].concat();
    let (before, last) = asked.split_at(asked.len().saturating_sub(nobody.len()));
    assert!(last == nobody && (before.is_empty() || rounds(before, &may)), "{asked:#?}");

    // Stopping the session ends what runs in its channels, asking nothing
    // besides what stopping it asks.
    channel.controller().set_uses_workspace(&alice, true).await.unwrap();
    let (_, shell) = shell_in(&session, channel.id(), &alice).await.unwrap();
    let shell = shell.expect("a shell");
    let id = shell.start("sleep 30").await.unwrap();
    let (stopped, asked) = world.asked(world.kernel.stop_session(&alice, session.id())).await;
    assert!(stopped.unwrap());
    assert_eq!(asked.permissions(), permissions(&["alice: StopSession(alice's) yes"]));
    assert_eq!(shell.output(&id, 0, Duration::ZERO).await.unwrap().status, ProcessStatus::Killed);
}

/// A participant whose user is deleted is asked no longer whether they could start a process in
/// their channel, though this instance still holds their controller: the kernel resolves the
/// participants as a starting channel does. Who is left is asked at the next change, and once
/// nobody may, the process ends. A deletion in the store is announced to nobody, so a change of
/// the workspace wakes the kernel here.
#[tokio::test]
async fn a_process_is_not_kept_for_a_participant_whose_user_is_deleted() {
    let world = World::new().await;
    let alice = World::as_user(world.alice);
    let spec = WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "shell");
    let docs = world.kernel.workspace_manager().create(&alice, spec).await.unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Read)).await.unwrap();
    let (_, shell) = shell_in(&session, session.channels()[0].id(), &alice).await.unwrap();
    let shell = shell.expect("a shell");
    let id = shell.start("sleep 30").await.unwrap();
    let system = SecurityContext::system();
    let users = &world.kernel.entity_stores().users;
    users.delete(&system, world.alice, &Removal::now(ActorId::System)).await.unwrap();

    let (ended, asked) = world
        .recorded(async {
            let docs = workspace(&world, docs.id).await;
            docs.set_description(&system, Some("Drafts")).await.unwrap();
            shell.output(&id, 0, Duration::from_secs(10)).await.unwrap()
        })
        .await;

    assert_eq!(ended.status, ProcessStatus::Killed, "bob may not start it, alice is gone");
    let asked: Vec<String> =
        asked.lines().into_iter().filter(|line| line.contains("asked by system")).collect();
    assert!(!asked.is_empty(), "who is left is asked");
    assert!(!asked.iter().any(|line| line.starts_with("alice,")), "not alice: {asked:#?}");
}

/// Issue 294: a process an agent's call handed back as running is ended by a user through the
/// workspace as the channel offers it - by whoever may change its files there, who could have
/// started the process; not by who only reads them. A process is seen only in the channel it was
/// started in, and ended only there (issues 296, 344: by the workspace the channel offers, asked as
/// the views ask it).
#[tokio::test]
async fn a_process_is_ended_in_its_channel_by_who_may_change_the_workspace_there() {
    let world = World::new().await;
    let workspaces = world.kernel.workspace_manager();
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let docs = workspaces
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "shell"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Read)).await.unwrap();
    let (session_id, main) = (session.id(), session.channels()[0].id());
    // As `run_command` starts them: in the shell of the channel.
    let (_, shell) = shell_in(&session, main, &alice).await.unwrap();
    let started = shell.expect("a shell").start("sleep 30").await.unwrap();
    // In the shell of another channel that uses the workspace.
    let side = session
        .create_channel(&alice, ChannelSpec { components: quiet(), ..ChannelSpec::new("side") })
        .await
        .unwrap();
    let (_, other) = shell_in(&session, side.id(), &alice).await.unwrap();
    let other = other.expect("a shell");
    let elsewhere = other.start("sleep 30").await.unwrap();

    let (refused, asked) = world.asked(kill(&session, main, &bob, &started)).await;
    assert!(
        matches!(refused, Err(WorkspaceError::ReadOnly { .. })),
        "not by who only reads its files: {refused:?}"
    );
    // Asked as it is now, as the views ask it: the workspace as the channel offers it, its flow,
    // and whether he may change its files.
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: Publish yes", "bob: WriteWorkspace(alice's) no"])
    );
    workspace(&world, docs.id)
        .await
        .share(&alice, Subject::Group(GroupId::of_session(session_id)), Grant::Write)
        .await
        .unwrap();
    let (killed, asked) = world.asked(kill(&session, main, &bob, &started)).await;
    assert_eq!(killed.expect("by who may change them").status, ProcessStatus::Killed);
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: Publish yes", "bob: WriteWorkspace(alice's) yes"])
    );
    let unknown = kill(&session, main, &bob, &elsewhere).await;
    assert!(
        matches!(unknown, Err(WorkspaceError::Storage(StorageError::UnknownProcess(_)))),
        "not one of another channel: {unknown:?}"
    );
    other.kill(&elsewhere, 0).await.unwrap();
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Issue 587: `/workspace run` runs a command in the session's workspace as an agent's command runs
/// there - by whoever may change its files in the channel, asked as the views ask it, after whether
/// they may see and run the command -, and refuses who only reads them, before anything runs.
#[tokio::test]
async fn a_person_runs_a_command_in_the_workspace_if_they_may_change_its_files_there() {
    let with_workspace = |config: &mut AppConfig| {
        let group = ComponentDescriptor::new("shell", SHELL_KIND);
        config.commands.component_nodes.push(group);
    };
    let world = World::configured(&[], &[], |_| Ok(()), with_workspace).await;
    let alice = World::as_user(world.alice);
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "shell"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Read)).await.unwrap();
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let bob = main.user_actor(world.bob).unwrap();

    // His call recorded as the command begins and its result once known, each a message of his
    // the channel admits as every message (issue 690): asked as the channel takes each in, beside
    // what the command asks - in no order between them, so counted apart.
    let mut admitted = main.observe();
    let both_admitted = async |admitted: &mut Receiver<Envelope>| {
        let mut said = 0;
        while said < 2 {
            let event = admitted.recv().await.unwrap().event;
            said += usize::from(matches!(event, ActorEvent::CompleteMessageGenerated(_)));
        }
    };
    let publish = "bob: Publish yes";
    let ordered = |asked: Vec<String>| -> (Vec<String>, usize) {
        let published = asked.iter().filter(|line| *line == publish).count();
        (asked.into_iter().filter(|line| line != publish).collect(), published)
    };
    let (refused, asked) = world
        .asked(async {
            let refused = bob.execute_command(None, "workspace run touch his").await;
            both_admitted(&mut admitted).await;
            refused
        })
        .await;
    // Refused by his call's result alone (issue 690).
    let told = refused.expect("answered by his call").output;
    assert_eq!(told, None, "nothing beside his call");
    let entries = main.history_entries().await;
    let results = entries.iter().filter_map(|entry| entry.event.said());
    let refused = results.flat_map(|message| message.tool_results.clone()).last();
    let status = refused.map(|result| result.status);
    assert_eq!(status, Some(ToolResultStatus::Forbidden), "not by who only reads its files");
    // Seen as the line is read and again as it is invoked by its name (issue 645).
    let reached = [
        "bob: ShowCommand(alice's) yes",
        "bob: ShowCommand(alice's) yes",
        "bob: ExecuteCommand(alice's) yes",
        "bob: GetSession(alice's) yes",
        "bob: GetChannel(alice's) yes",
        "bob: Cleared(bob) internal",
        "bob: GetWorkspace(alice's) yes",
    ];
    // Two as the workspace is reached; his call's message, and the message of its result with
    // the result it carries, may enter the channel.
    let published = 2 + 1 + 2;
    assert_eq!(
        ordered(asked.lines()),
        (lines(&[&reached[..], &["bob: WriteWorkspace(alice's) no"]].concat()), published)
    );
    workspace(&world, docs.id)
        .await
        .share(&alice, Subject::Group(GroupId::of_session(session.id())), Grant::Write)
        .await
        .unwrap();
    let (ran, asked) = world
        .asked(async {
            let ran = bob.execute_command(None, "workspace run touch his").await;
            both_admitted(&mut admitted).await;
            ran
        })
        .await;
    let told = ran.expect("by who may change them").output;
    assert_eq!(told, None, "answered by his call alone (issue 690)");
    assert_eq!(
        ordered(asked.lines()),
        (lines(&[&reached[..], &["bob: WriteWorkspace(alice's) yes"]].concat()), published),
        "{asked:#?}"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Issue 23: a workspace is reached by its access list, wherever one acts -
/// not through a channel: who it is shared with reads it, or changes its
/// files as far as the list grants; only its owner shares it, never with an
/// agent; who it is not shared with does not learn it exists.
#[tokio::test]
async fn a_workspace_is_reached_by_its_list() {
    let world = World::new().await;
    let workspaces = world.kernel.workspace_manager();
    let alice = World::as_user(world.alice);
    let bob = World::as_user(world.bob);
    let carol = World::as_user(world.carol);
    let docs = workspaces
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let views = |ctx: &SecurityContext| world.kernel.views(Viewer::new(ctx.clone()));
    assert!(
        matches!(
            views(&bob).entity::<WorkspaceView>(docs.id).await,
            Err(ViewError::NotFound { entity: "workspace", .. })
        ),
        "not shared: not there for him"
    );

    let bobs = SecurityAttributes::owned_by(ActorId::User(world.alice))
        .granting(Subject::Actor(ActorId::User(world.bob)), Grant::Read)
        .acl;
    let (refused, asked) =
        world.asked(workspace(&world, docs.id).await.set_access(&bob, bobs.clone())).await;
    assert!(
        matches!(refused, Err(WorkspaceError::NotFound(_))),
        "nobody shares what they cannot read: {refused:?}"
    );
    assert_eq!(asked.permissions(), permissions(&["bob: GetWorkspace(alice's) no"]));
    let (shared, asked) =
        world.asked(workspace(&world, docs.id).await.set_access(&alice, bobs.clone())).await;
    shared.expect("its owner shares it");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: UpdateWorkspace(alice's) yes"]),
        "changing it: whether she reads a group it names tells her nothing of others (issue 312)"
    );

    let his = views(&bob).entity::<WorkspaceView>(docs.id).await.expect("he reads it");
    workspace(&world, docs.id).await.reader(&bob).await.expect("its files");
    assert!(
        matches!(
            workspace(&world, docs.id).await.files(&bob).await,
            Err(WorkspaceError::ReadOnly { .. })
        ),
        "not to change them"
    );
    let seen = his.snapshot().await;
    assert!(
        !seen.can_write && !seen.can_change && seen.access.is_empty(),
        "nor whom else it is shared with"
    );
    let listed: Vec<WorkspaceId> =
        views(&bob).entities::<WorkspaceView>().await.unwrap().iter().map(|w| w.id()).collect();
    assert_eq!(listed, [docs.id], "listed among his");
    let owners = views(&alice).entity::<WorkspaceView>(docs.id).await.unwrap().snapshot().await;
    assert_eq!(
        owners.access.iter().map(|e| e.name.as_deref()).collect::<Vec<_>>(),
        [Some("bob")],
        "its owner sees whom, by name"
    );
    for acl in [Vec::new(), bobs.clone()] {
        let refused = workspace(&world, docs.id).await.set_access(&bob, acl).await;
        assert!(
            matches!(refused, Err(WorkspaceError::Store(StoreError::PermissionDenied(_)))),
            "a reader does not change the list, nor gives it the one it has, which would tell him"
        );
    }
    assert!(
        matches!(
            views(&carol).entity::<WorkspaceView>(docs.id).await,
            Err(ViewError::NotFound { entity: "workspace", .. })
        ),
        "nor is it there for carol"
    );

    let writers = SecurityAttributes::owned_by(ActorId::User(world.alice))
        .granting(Subject::Actor(ActorId::User(world.bob)), Grant::Write)
        .acl;
    workspace(&world, docs.id).await.set_access(&alice, writers).await.unwrap();
    workspace(&world, docs.id).await.files(&bob).await.expect("where it grants writing, he writes");
    let agent = SecurityAttributes::owned_by(ActorId::User(world.alice))
        .granting(Subject::Actor(ActorId::Agent(AgentId::new())), Grant::Read)
        .acl;
    assert!(
        matches!(
            workspace(&world, docs.id).await.set_access(&alice, agent).await,
            Err(WorkspaceError::Store(StoreError::Validation(_)))
        ),
        "never with an agent (issue 255)"
    );
}

/// Issue 640: the deleted teams are listed as the teams are - those the viewer owns or belongs
/// to -, and read as deleted by their owner alone.
#[tokio::test]
async fn deleted_teams_are_listed_to_their_owner() {
    let world = World::new().await;
    let alice = World::as_user(world.alice);
    let bob = World::as_user(world.bob);
    let groups = world.kernel.group_manager();
    let team = groups
        .create(&alice, GroupSpec::new("project", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    set_members(&world, &alice, team.id, vec![world.bob]).await.unwrap();
    groups.delete(&alice, team.id).await.unwrap();
    let deleted = |ctx: &SecurityContext| {
        let views = world.kernel.views(Viewer::new(ctx.clone()));
        async move { views.deleted::<GroupView>().await.unwrap() }
    };
    let hers = deleted(&alice).await;
    assert_eq!(
        hers.iter().map(|d| (d.id, d.name.as_str())).collect::<Vec<_>>(),
        [(team.id, "project")],
        "its owner, by its name"
    );
    assert!(deleted(&bob).await.is_empty(), "not a member");
}

/// Issue 677: a team's controller is handed out only to whom reaches the team, and a rename
/// through it is asked by the store as it is stored: its owner's act, which a member is refused.
#[tokio::test]
async fn a_team_is_renamed_through_its_controller_by_its_owner_alone() {
    let world = World::new().await;
    let alice = World::as_user(world.alice);
    let bob = World::as_user(world.bob);
    let carol = World::as_user(world.carol);
    let project = world
        .kernel
        .group_manager()
        .create(&alice, GroupSpec::new("project", Scope::UserScope { user_id: world.alice }))
        .await
        .expect("alice makes a team");
    set_members(&world, &alice, project.id, vec![world.bob]).await.expect("with bob in it");

    let refused = world.kernel.group_manager().controller(&carol, project.id).await;
    assert!(
        matches!(refused, Err(GroupError::NotFound(id)) if id == project.id),
        "its controller not handed out to a stranger: {:?}",
        refused.err()
    );
    let (renamed, asked) = world.asked(set_name(&world, &alice, project.id, "project")).await;
    renamed.expect("hers to rename");
    assert_eq!(
        asked.lines(),
        [
            "alice: GetGroup(alice's) yes",
            "alice: GetGroup(alice's) yes",
            "alice: UpdateGroup(alice's) yes"
        ],
        "reached as handed out and as it is stored, then her own act"
    );
    let (refused, asked) = world.asked(set_name(&world, &bob, project.id, "his")).await;
    assert!(
        matches!(refused, Err(GroupError::Store(StoreError::PermissionDenied(_)))),
        "a member reads it but renames it not: {refused:?}"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: UpdateGroup(alice's) no"]),
        "his act refused by the store"
    );
}

/// Renames team `id` `name` on behalf of `ctx`, through its controller (issue 677).
async fn set_name(
    world: &World,
    ctx: &SecurityContext,
    id: GroupId,
    name: &str,
) -> Result<(), GroupError> {
    world.kernel.group_manager().controller(ctx, id).await?.set_name(ctx, name).await
}

/// Makes `members` the members of team `id` on behalf of `ctx`, through its controller (issue 677).
async fn set_members(
    world: &World,
    ctx: &SecurityContext,
    id: GroupId,
    members: Vec<UserId>,
) -> Result<(), GroupError> {
    world.kernel.group_manager().controller(ctx, id).await?.set_members(ctx, members).await
}
/// G1 (issue 286): a team's members read what is shared with it, wherever
/// they act; who leaves it no longer does, and a stranger never did. Its
/// owner changes it; a participant reads it but changes nothing, and finds it
/// among his teams, which are asked for alone (issue 317). Deleted, it grants
/// nothing until it is restored, though its members hear that it went
/// (issue 332).
#[tokio::test]
async fn what_is_shared_with_a_team_is_read_by_its_members_while_they_are_members() {
    let world = World::new().await;
    let alice = World::as_user(world.alice);
    let bob = World::as_user(world.bob);
    let carol = World::as_user(world.carol);
    let groups = world.kernel.group_manager();
    let workspaces = world.kernel.workspace_manager();
    let views = |ctx: &SecurityContext| world.kernel.views(Viewer::new(ctx.clone()));

    let project = groups
        .create(&alice, GroupSpec::new("project", Scope::UserScope { user_id: world.alice }))
        .await
        .expect("alice makes a team");
    let (made, asked) = world.asked(set_members(&world, &alice, project.id, vec![world.bob])).await;
    made.expect("and names its members");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: UpdateGroup(alice's) yes"]),
        "changing it; whether its members exist is the kernel's to ask"
    );
    let (refused, asked) =
        world.asked(set_members(&world, &bob, project.id, vec![world.bob, world.carol])).await;
    assert!(
        matches!(refused, Err(GroupError::Store(StoreError::PermissionDenied(_)))),
        "a member reads it but changes nothing: {refused:?}"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: UpdateGroup(alice's) no"]),
        "refused before he learns whether carol exists"
    );
    assert!(
        matches!(
            views(&carol).entity::<GroupView>(project.id).await,
            Err(ViewError::NotFound { entity: "group", .. })
        ),
        "a stranger does not find it"
    );
    groups
        .create(&carol, GroupSpec::new("hers", Scope::UserScope { user_id: world.carol }))
        .await
        .expect("carol makes one of her own");
    let (listed, asked) = world.asked(views(&bob).entities::<GroupView>()).await;
    let listed: Vec<GroupId> = listed.unwrap().iter().map(|g| g.id()).collect();
    assert_eq!(listed, [project.id], "listed among his");
    assert_eq!(
        asked.permissions(),
        permissions(&[]),
        "asked of the teams he owns or belongs to alone (issue 317): {asked:?}"
    );

    let docs = workspaces
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    workspace(&world, docs.id)
        .await
        .share(&alice, Subject::Group(project.id), Grant::Read)
        .await
        .expect("shared with the team");
    views(&bob).entity::<WorkspaceView>(docs.id).await.expect("a member reads it");
    let hidden = |ctx: &SecurityContext| {
        let views = views(ctx);
        async move {
            let found = views.entity::<WorkspaceView>(docs.id).await;
            matches!(found, Err(ViewError::NotFound { entity: "workspace", .. }))
        }
    };
    assert!(hidden(&carol).await, "a stranger does not");
    let named = views(&alice).entity::<WorkspaceView>(docs.id).await.unwrap().snapshot().await;
    assert_eq!(
        named.access.iter().map(|e| e.name.as_deref()).collect::<Vec<_>>(),
        [Some("project")],
        "its owner sees the team by its name"
    );

    let mut bobs = world.kernel.event_bus().subscribe(bob.clone(), vec![SubscriptionTopic::All]);
    set_members(&world, &alice, project.id, Vec::new()).await.unwrap();
    assert!(hidden(&bob).await, "who left no longer reads it");
    // But learns that he left (issue 23).
    hears(
        &mut bobs,
        [GlobalEvent::updated::<Group>(&project.id, &GroupUpdateEvent::MembersChanged)],
    )
    .await;

    set_members(&world, &alice, project.id, vec![world.bob]).await.unwrap();
    groups.delete(&alice, project.id).await.unwrap();
    assert!(hidden(&bob).await, "a team deleted grants nothing");
    hears(&mut bobs, [GlobalEvent::deleted::<Group>(&project.id)]).await;
    groups.restore(&alice, project.id).await.unwrap();
    views(&bob).entity::<WorkspaceView>(docs.id).await.expect("restored, it grants again");
}

/// G2 (issue 286): whoever names a group in an access list must read it -
/// asked after their own permission to change the list, and only of a group
/// the list did not name before.
#[tokio::test]
async fn a_group_is_named_in_an_access_list_only_by_who_reads_it() {
    let world = World::new().await;
    let (alice, carol) = (World::as_user(world.alice), World::as_user(world.carol));
    let project = world
        .kernel
        .group_manager()
        .create(&alice, GroupSpec::new("project", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    let workspaces = world.kernel.workspace_manager();
    let hers = workspaces
        .create(
            &carol,
            WorkspaceSpec::new("notes", Scope::UserScope { user_id: world.carol }, "main"),
        )
        .await
        .unwrap();
    let naming = vec![AclEntry { subject: Subject::Group(project.id), grant: Grant::Read }];
    let (refused, asked) =
        world.asked(workspace(&world, hers.id).await.set_access(&carol, naming)).await;
    assert!(
        matches!(refused, Err(WorkspaceError::Store(StoreError::Validation(_)))),
        "carol cannot read alice's team: {refused:?}"
    );
    assert_eq!(
        asked.lines(),
        lines(&[
            "carol: GetWorkspace(carol's) yes",
            "carol: Cleared(carol) internal",
            "carol: UpdateWorkspace(carol's) yes",
            "carol: GetGroup(alice's) no"
        ]),
        "reached, her own act, then the group: her own question (issue 677)"
    );
    let project_subject = Subject::Group(project.id);
    let refused =
        workspace(&world, hers.id).await.share(&carol, project_subject, Grant::Read).await;
    assert!(
        matches!(refused, Err(WorkspaceError::Store(StoreError::Validation(_)))),
        "nor shared with it entry by entry: {refused:?}"
    );
}

/// Issue 677: who reads a workspace but may not change it is refused sharing it, also where the
/// entry is there already, so that the answer tells them nothing of whom it is shared with.
#[tokio::test]
async fn sharing_what_the_list_names_already_is_refused_to_a_reader() {
    let world = World::new().await;
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let scope = Scope::UserScope { user_id: world.alice };
    let docs = world
        .kernel
        .workspace_manager()
        .create(&alice, WorkspaceSpec::new("docs", scope, "main"))
        .await
        .unwrap();
    let him = Subject::Actor(ActorId::User(world.bob));
    workspace(&world, docs.id).await.share(&alice, him, Grant::Read).await.expect("hers to share");

    let refused = workspace(&world, docs.id).await.share(&bob, him, Grant::Read).await;
    let unread = vec![AclEntry { subject: Subject::Group(GroupId::new()), grant: Grant::Read }];
    let named = workspace(&world, docs.id).await.set_access(&bob, unread).await;

    assert!(
        matches!(refused, Err(WorkspaceError::Store(StoreError::PermissionDenied(_)))),
        "he reads it, but changes nothing of it, the entry there already or not: {refused:?}"
    );
    assert!(
        matches!(named, Err(WorkspaceError::Store(StoreError::PermissionDenied(_)))),
        "nor learns whether it names a group he cannot read, refused before it is asked: {named:?}"
    );
    let project = world
        .kernel
        .project_manager()
        .create(&alice, ProjectSpec::new("report", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    let report = world
        .kernel
        .project_manager()
        .controller(&SecurityContext::system(), project.id)
        .await
        .unwrap();
    report.set_members(&alice, vec![world.bob]).await.expect("he works on it, and reads it");
    let carol = Subject::Actor(ActorId::User(world.carol));
    let refused = report.unshare(&bob, carol).await;
    assert!(
        matches!(refused, Err(ProjectError::Store(StoreError::PermissionDenied(_)))),
        "nor takes away an entry the project's list does not hold: {refused:?}"
    );
}

/// G3 (issue 286): the participants of a channel are a group that follows
/// them - who is removed from the channel no longer reads it, though still
/// in the session; added again, they do.
#[tokio::test]
async fn the_group_of_a_channels_participants_follows_who_takes_part() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let readable = |user: UserId| {
        let kernel = Arc::clone(&world.kernel);
        let (session_id, channel_id) = (session.id(), main.id());
        async move {
            kernel
                .views(Viewer::new(World::as_user(user)))
                .channel(session_id, channel_id)
                .await
                .is_ok()
        }
    };
    assert!(readable(world.bob).await, "bob takes part, and reads it");
    let group = world
        .kernel
        .entity_stores()
        .groups
        .get(&World::system(), GroupId::of_channel(main.id()))
        .await
        .expect("the channel's participants are a group");
    assert!(group.has_member(ActorId::User(world.bob)));

    main.remove_participant(&World::as_user(world.alice), ActorId::User(world.bob))
        .await
        .expect("alice removes him");
    assert!(!readable(world.bob).await, "removed, he no longer reads it");
    let group = world
        .kernel
        .entity_stores()
        .groups
        .get(&World::system(), GroupId::of_channel(main.id()))
        .await
        .unwrap();
    assert!(!group.has_member(ActorId::User(world.bob)), "the group followed");
    let refused =
        set_members(&world, &World::as_user(world.alice), group.id, vec![world.bob]).await;
    assert!(
        matches!(refused, Err(GroupError::NotATeam(_))),
        "nor is it changed by hand, not even by its owner: {refused:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Who takes part in the session but not in the channel does not use the
/// channel's workspace there - an agent of alice's waiting in the session,
/// say.
#[tokio::test]
async fn a_workspace_is_not_used_in_a_channel_by_who_is_not_in_it() {
    let world = World::new().await;
    let global = world.personality("global", None, &[]).await;
    let waiting = world.agent("waiting", world.alice, &global).await;
    let alice = World::as_user(world.alice);
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[waiting]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    // Continued for the agent with its owner's roles, as its controller gives them (issue 304).
    let as_agent = alice
        .next(ActorId::Agent(waiting), ActorId::User(world.alice), ActorId::User(world.alice))
        .with_roles(vec![*STAFF], None);
    let main = world
        .kernel
        .views(Viewer::new(as_agent))
        .channel(session.id(), session.channels()[0].id())
        .await
        .unwrap();
    assert!(main.workspace().await.unwrap().is_none());
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Waits until `events` has received each of `wanted`, in any order -
/// compared as they are shown, since an event has no equality.
async fn hears<const N: usize>(events: &mut EventSubscription, wanted: [GlobalEvent; N]) {
    let mut missing: Vec<String> = wanted.iter().map(|event| format!("{event:?}")).collect();
    let _ = time::timeout(Duration::from_secs(5), async {
        while !missing.is_empty() {
            let Some(event) = events.recv().await else { break };
            let shown = format!("{event:?}");
            missing.retain(|wanted| *wanted != shown);
        }
    })
    .await;
    assert!(missing.is_empty(), "not heard: {missing:?}");
}

/// Issue 319: the groups of the participants of a session, deleted and restored with it - in the
/// kernel's name, issue 348 -, are announced as a team is - to bob, who belongs to them.
#[tokio::test]
async fn the_groups_of_a_session_go_and_come_back_with_it_announced() {
    let world = World::new().await;
    let alice = World::as_user(world.alice);
    let session = world.shared_session(&[], &[]).await;
    let (session_id, main) = (session.id(), session.channels()[0].id());
    let (of_session, of_channel) = (GroupId::of_session(session_id), GroupId::of_channel(main));

    let mut bobs =
        world.kernel.event_bus().subscribe(World::as_user(world.bob), vec![SubscriptionTopic::All]);
    world.kernel.stop_session(&alice, session_id).await.unwrap();
    assert!(world.kernel.delete_session(&alice, session_id).await.unwrap());
    hears(
        &mut bobs,
        [
            GlobalEvent::deleted::<Group>(&of_session),
            GlobalEvent::deleted::<Group>(&of_channel),
            // Its channel is hidden with it, not marked: nothing announces it deleted (issue 593).
            GlobalEvent::deleted::<Session>(&session_id),
        ],
    )
    .await;

    world.kernel.restore_session(&alice, session_id).await.unwrap();
    hears(
        &mut bobs,
        [
            GlobalEvent::restored::<Group>(&of_session),
            GlobalEvent::restored::<Group>(&of_channel),
            // Heard by a participant, its group restored before it (issue 593).
            GlobalEvent::restored::<Session>(&session_id),
        ],
    )
    .await;
}

/// Issue 348: the groups of the participants of a session go and come back with it in the kernel's
/// name, whatever whoever deletes and restores it may do with groups: one that is not alice's to
/// delete or restore - bob's here, as another policy might have it - neither keeps her session nor
/// stays deleted when it is back, and bob reaches the session by it again.
#[tokio::test]
async fn the_group_of_a_sessions_participants_follows_it_whoever_may_delete_groups() {
    let world = World::new().await;
    let alice = World::as_user(world.alice);
    let system = World::system();
    let session_id = world.shared_session(&[], &[]).await.id();
    let groups = &world.kernel.entity_stores().groups;
    let mut of_session = groups.get(&system, GroupId::of_session(session_id)).await.unwrap();
    of_session.security_attributes.owner_id = ActorId::User(world.bob);
    groups.update(&system, &mut of_session).await.unwrap();
    world.kernel.stop_session(&alice, session_id).await.unwrap();

    let (deleted, asked) = world.asked(world.kernel.delete_session(&alice, session_id)).await;
    let asked = asked.lines();
    assert!(deleted.expect("hers to delete"), "deleted");
    assert!(
        !asked.iter().any(|line| line.contains("Group")),
        "nothing asked of her about the groups: {asked:?}"
    );
    assert!(groups.get_deleted(&system, of_session.id).await.is_ok(), "the group went with it");

    let (restored, asked) = world.asked(world.kernel.restore_session(&alice, session_id)).await;
    let asked = asked.lines();
    restored.expect("hers to restore");
    assert!(
        !asked.iter().any(|line| line.contains("Group")),
        "nothing asked of her about the groups: {asked:?}"
    );
    assert!(groups.get(&system, of_session.id).await.is_ok(), "and came back with it");
    assert!(
        world
            .kernel
            .entity_stores()
            .sessions
            .get(&World::as_user(world.bob), session_id)
            .await
            .is_ok(),
        "bob reaches it by the group again"
    );
}

/// G4 (issue 347): an entry naming a group that is gone - a team purged,
/// the participants of a session purged with it - is dropped as the list is
/// next stored, by any change of the workspace; one naming a deleted group
/// stays, since it may come back. Until then its owner sees it without a
/// name.
#[tokio::test]
async fn an_entry_naming_a_group_that_is_gone_is_dropped_as_the_list_is_stored() {
    let world = World::new().await;
    let alice = World::as_user(world.alice);
    let system = World::system();
    let groups = world.kernel.group_manager();
    let workspaces = world.kernel.workspace_manager();
    let session_id = world.shared_session(&[], &[]).await.id();
    let project = groups
        .create(&alice, GroupSpec::new("project", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    let docs = workspaces
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let controller = workspace(&world, docs.id).await;
    controller.share(&alice, Subject::Group(project.id), Grant::Read).await.unwrap();
    controller
        .share(&alice, Subject::Group(GroupId::of_session(session_id)), Grant::Write)
        .await
        .unwrap();
    let named = |workspace: &Workspace| {
        workspace.security_attributes.acl.iter().map(|entry| entry.subject).collect::<Vec<_>>()
    };
    let both = [Subject::Group(project.id), Subject::Group(GroupId::of_session(session_id))];

    groups.delete(&alice, project.id).await.unwrap();
    controller.set_name(&alice, "papers").await.unwrap();
    assert_eq!(named(&controller.load()), both, "a deleted team keeps its entry");
    let shown = world
        .kernel
        .views(Viewer::new(alice.clone()))
        .entity::<WorkspaceView>(docs.id)
        .await
        .unwrap()
        .snapshot()
        .await;
    assert_eq!(
        shown.access.iter().map(|e| e.name.as_deref()).collect::<Vec<_>>(),
        [None, Some("shared")],
        "shown without a name meanwhile"
    );

    groups.purge(&system, project.id).await.unwrap();
    controller.set_name(&alice, "docs").await.unwrap();
    let renamed = controller.load();
    assert_eq!(
        named(&renamed),
        both[1..],
        "a team purged loses it as the workspace is stored again"
    );

    world.kernel.stop_session(&alice, session_id).await.unwrap();
    assert!(world.kernel.delete_session(&alice, session_id).await.unwrap());
    assert!(world.kernel.purge_session(&system, session_id).await.unwrap());
    controller.set_access(&alice, renamed.security_attributes.acl.clone()).await.unwrap();
    let kept = controller.load();
    assert!(
        named(&kept).is_empty(),
        "the participants of a session purged too, also as the list is written: {:?}",
        named(&kept)
    );
}

/// Issue 344: a workspace lies in a session's scope only where its maker
/// may read the session - what lies there keeps the session from being
/// deleted by whoever may not delete it -, asked once making it was, so
/// that who may not make one learns nothing of the session, and before
/// anything is made. As an agent is put there (issue 227).
#[tokio::test]
async fn a_workspace_is_made_in_a_session_s_scope_only_by_who_may_read_the_session() {
    let world = World::new().await;
    let workspaces = world.kernel.workspace_manager();
    let (bob, carol) = (World::as_user(world.bob), World::as_user(world.carol));
    let session = world.shared_session(&[], &[]).await;
    let scope = Scope::SessionScope { session_id: session.id() };

    let (refused, asked) = world
        .asked(workspaces.create(
            &carol,
            WorkspaceSpec {
                classification: Classification::PUBLIC,
                ..WorkspaceSpec::new("files", scope.clone(), "main")
            },
        ))
        .await;
    let asked = asked.lines();
    assert!(
        matches!(refused, Err(WorkspaceError::Store(StoreError::NotFound { .. }))),
        "not by a stranger to it: {refused:?}"
    );
    assert!(
        asked.ends_with(&lines(&[
            "carol: CreateWorkspace(carol's) yes",
            "carol: GetSession(alice's) no"
        ])),
        "making it, then the session: {asked:?}"
    );
    assert!(
        world
            .kernel
            .entity_stores()
            .workspaces
            .list(&World::system(), &Query::all())
            .await
            .unwrap()
            .items
            .is_empty(),
        "nothing made"
    );

    let (made, asked) = world
        .asked(workspaces.create(
            &bob,
            WorkspaceSpec {
                classification: Classification::PUBLIC,
                ..WorkspaceSpec::new("files", scope.clone(), "main")
            },
        ))
        .await;
    let asked = asked.lines();
    assert_eq!(made.expect("by a member, who reads it").name.scope, scope);
    assert!(
        asked.ends_with(&lines(&[
            "bob: CreateWorkspace(bob's) yes",
            "bob: GetSession(alice's) yes",
            "bob: CreateWorkspace(bob's) yes"
        ])),
        "{asked:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

// --- Commands an agent carries out itself (issue 269) ------------------------

/// A command of the session (issue 28) is seen and run by whoever reads the channel it is run in -
/// bob, taking part -, asked of the channel's attributes as a command of an agent is of the agent's
/// (issue 304): first whether he sees it - as the line is read, and again as the operation it
/// begins is invoked by its name (issue 645) -, then whether he may run it, then, for `/help`, what
/// else he sees.
#[tokio::test]
async fn a_command_of_the_session_is_seen_and_run_by_whoever_reads_the_channel() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let bob = main.user_actor(world.bob).unwrap();

    let (reply, asked) = world.asked(bob.execute_command(None, "help")).await;
    let asked = asked.lines();
    let text = reply.expect("his to run").output.expect("answered to him");
    assert!(text.contains("/agent wakeup") && text.contains("/participant nudge"), "{text}");
    let about: Vec<&str> =
        asked.iter().filter(|line| line.contains("Command(")).map(String::as_str).collect();
    assert_eq!(
        about,
        [
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ExecuteCommand(alice's) yes",
            // What /help lists, one for each command: /agent cancel, create, delete, list,
            // usage, wakeup, /channel briefing, create, delete, describe, join, leave, list,
            // rename, summary, /help, /participant add, list, nudge, remove.
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
            "bob: ShowCommand(alice's) yes",
        ],
        "by the channel's attributes: the command, then what /help lists"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/agent cancel` and `/agent wakeup` (issues 28, 611) ask in the issuer's name what cancelling
/// and waking the channel ask, beside seeing and running the command - for the whole channel and
/// for one agent of it alike: bob, who reads the channel, runs them.
#[tokio::test]
async fn cancelling_and_waking_by_command_asks_what_cancelling_and_waking_ask() {
    // Agents that can take part.
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let plain = world.personality("plain", Some(world.alice), &[]).await;
    let hers = world.agent("hers", world.alice, &plain).await;
    let session = world.shared_session(&[hers], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let bob = main.user_actor(world.bob).unwrap();

    for (line, asks) in [
        ("agent cancel", "CancelChannel"),
        ("agent cancel @hers", "CancelChannel"),
        ("agent wakeup", "WakeChannel"),
        ("agent wakeup @hers", "WakeChannel"),
    ] {
        let (reply, asked) = world.asked(bob.execute_command(None, line)).await;
        reply.unwrap_or_else(|e| panic!("{line}: his to run: {e:#}"));
        assert_eq!(
            asked.permissions(),
            permissions(&[
                "bob: ShowCommand(alice's) yes",
                "bob: ExecuteCommand(alice's) yes",
                &format!("bob: {asks}(alice's) yes"),
            ]),
            "{line}"
        );
    }
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/participant add` (issue 555) asks nothing taking someone in does not ask, beside the lookup of
/// the name: bob, who reads the channel, sees and runs it, and is refused what he may not do -
/// changing the session. A name that finds nobody is answered alike whether it is nobody's or not
/// the issuer's to read, and one that finds several equally near is refused with them.
#[tokio::test]
async fn adding_by_command_asks_what_taking_in_asks() {
    let world = World::new().await;
    let dave = make_user("dave");
    record_users(world.kernel.entity_stores(), &[&dave]).await;
    let plain = world.personality("plain", Some(world.alice), &[]).await;
    world.agent("dave", world.alice, &plain).await;
    world.agent("hers", world.alice, &plain).await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let (alice, bob) = (main.user_actor(world.alice).unwrap(), main.user_actor(world.bob).unwrap());
    let refused = |error: &Error| match as_command_error(error) {
        CommandError::InvalidArguments { reason, .. } => reason.clone(),
        other => panic!("refused as invalid, not {other:?}"),
    };

    let error = alice.execute_command(None, "add dave").await.expect_err("two equally near");
    let reason = refused(&error);
    assert!(reason.contains("the user dave and the agent dave"), "{reason}");

    let (error, asked) = world.asked(bob.execute_command(None, "add carol")).await;
    let error = error.expect_err("not his to change");
    assert!(matches!(as_command_error(&error), CommandError::Forbidden { .. }), "{error}");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "bob: ShowCommand(alice's) yes",
            "bob: ExecuteCommand(alice's) yes",
            // Whether to tell why one cannot be taken in, as the lookup asks it, and taking in,
            // refused.
            "bob: UpdateSession(alice's) no",
        ]),
        "{asked:#?}"
    );
    let (reply, asked) = world.asked(alice.execute_command(None, "participant add Carol")).await;
    let reply = reply.expect("hers to change");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "alice: ShowCommand(alice's) yes",
            "alice: ExecuteCommand(alice's) yes",
            // Whether carol could be taken in, as the lookup asks it, and taking her in, as
            // `TakeIn::added` asks it.
            "alice: UpdateSession(alice's) yes",
            "alice: Cleared(carol) internal",
            "alice: UpdateChannel(alice's) yes",
        ]),
        "{asked:#?}"
    );
    assert_eq!(reply.output.as_deref(), Some("Added carol."));
    assert_eq!(reply.visibility, CommandVisibility::Private);
    let in_main = || world.participants(world.alice, session.id(), main.id());
    assert!(in_main().await.contains(&ActorId::User(world.carol)), "in the channel");
    assert!(session.session().takes_part(ActorId::User(world.carol)), "and in the session");
    let reply = alice.execute_command(None, "add carol").await.expect("nothing to do");
    assert_eq!(reply.output.as_deref(), Some("carol takes part already."));
    let nobody = refused(&bob.execute_command(None, "add zed").await.expect_err("nobody"));
    let hidden = refused(&bob.execute_command(None, "add hers").await.expect_err("not his"));
    assert_eq!(
        (nobody.replace("zed", "_"), hidden.replace("hers", "_")),
        (String::from("nobody '_' to add"), String::from("nobody '_' to add")),
        "nobody, and what bob may not read, alike"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/participant list` and `/participant remove` (issue 560) ask nothing reading the channel and
/// taking someone out of it do not ask: bob, who reads the channel, lists who takes part and is
/// refused removing anyone, which changes the channel; alice removes him from the channel, and he
/// stays in the session.
#[tokio::test]
async fn listing_and_removing_by_command_ask_what_reading_and_removing_ask() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let (alice, bob) = (main.user_actor(world.alice).unwrap(), main.user_actor(world.bob).unwrap());

    let (reply, asked) = world.asked(bob.execute_command(None, "participant list")).await;
    let listed = reply.expect("his to read").output.expect("answered to him");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "bob: ShowCommand(alice's) yes",
            "bob: ExecuteCommand(alice's) yes",
            // Nothing but reading the channel, as its view does.
        ]),
        "{asked:#?}"
    );
    assert!(listed.contains("- alice (@alice), user\n- bob (@bob), user"), "{listed}");

    let (error, asked) = world.asked(bob.execute_command(None, "participant remove alice")).await;
    let error = error.expect_err("not his to change");
    assert!(matches!(as_command_error(&error), CommandError::Forbidden { .. }), "{error}");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "bob: ShowCommand(alice's) yes",
            "bob: ExecuteCommand(alice's) yes",
            // Removing whom he names, among those he reads taking part, as the store asks it.
            "bob: UpdateChannel(alice's) no",
        ]),
        "{asked:#?}"
    );

    let (reply, asked) = world.asked(alice.execute_command(None, "participant remove bob")).await;
    let reply = reply.expect("hers to change");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "alice: ShowCommand(alice's) yes",
            "alice: ExecuteCommand(alice's) yes",
            "alice: UpdateChannel(alice's) yes",
        ]),
        "{asked:#?}"
    );
    assert_eq!(reply.output.as_deref(), Some("Removed bob."));
    assert_eq!(reply.visibility, CommandVisibility::Private);
    let in_main = world.participants(world.alice, session.id(), main.id()).await;
    assert!(!in_main.contains(&ActorId::User(world.bob)), "out of the channel");
    assert!(session.session().takes_part(ActorId::User(world.bob)), "still in the session");

    // Herself as anyone: she may change the channel, and is answered though her actor leaves.
    let reply =
        alice.execute_command(None, "participant remove alice").await.expect("hers to change");
    assert_eq!(reply.output.as_deref(), Some("Removed alice."));
    assert!(main.user_actor(world.alice).is_none(), "out of the channel");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Leaving a channel (issue 562) asks `LeaveChannel` in the context of the one who leaves - an
/// agent's by its owner - and nothing of changing the channel: bob, who may not change alice's
/// channel, takes his agents out and leaves himself, by command too, and stays in the session; he
/// takes out neither alice nor her agent, and nothing is asked in their names: whose participant
/// it is comes first. An agent he took out is no longer his to take out.
#[tokio::test]
async fn leaving_asks_leave_channel_in_the_context_of_who_leaves() {
    // Agents that run, so that they take part.
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let bobs = world.personality("his", Some(world.bob), &[]).await;
    let alices = world.personality("hers", Some(world.alice), &[]).await;
    let scout = world.agent("scout", world.bob, &bobs).await;
    let aide = world.agent("aide", world.alice, &alices).await;
    let runner = world.agent("runner", world.bob, &bobs).await;
    let session = world.shared_session(&[scout, aide, runner], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let bob = World::as_user(world.bob);
    let view = world.kernel.views(Viewer::new(bob.clone())).session(session.id()).await.unwrap();
    let participants = view.channel(main.id()).await.unwrap().participants().await;
    let his: HashSet<ActorId> =
        participants.iter().filter(|p| p.may_leave()).map(|p| p.id()).collect();
    let wanted =
        HashSet::from([ActorId::User(world.bob), ActorId::Agent(scout), ActorId::Agent(runner)]);
    assert_eq!(his, wanted, "shown as his to take out: himself and his agents");

    for other in [ActorId::User(world.alice), ActorId::Agent(aide)] {
        let (refused, asked) = world.asked(main.leave(&bob, other)).await;
        let refused = refused.expect_err("not his own");
        assert!(
            matches!(refused.downcast_ref(), Some(ChannelError::Forbidden { .. })),
            "{refused}"
        );
        assert_eq!(
            asked.permissions(),
            permissions(&[]),
            "refused once the channel is reached, nothing asked in their names: {asked:#?}"
        );
    }

    let (left, asked) = world.asked(main.leave(&bob, ActorId::Agent(scout))).await;
    left.expect("his own agent");
    assert_eq!(
        asked.permissions(),
        // In the agent's own context, by its owner; whether it could run is not asked.
        permissions(&["bob as scout: LeaveChannel(alice's) yes"]),
        "{asked:#?}"
    );
    let stored = world.entity_store::<Channel>().get(&World::system(), main.id()).await.unwrap();
    let former = stored.former.iter().find(|f| f.participant.actor_id() == ActorId::Agent(scout));
    assert_eq!(former.expect("kept").left.by, ActorId::User(world.bob), "removed by bob");
    let channel = view.channel(main.id()).await.unwrap();
    let gone = channel.former_participants().await;
    assert!(
        gone.iter().any(|p| p.id() == ActorId::Agent(scout) && !p.may_leave()),
        "a former participant is not shown as his to take out"
    );

    let leaving = main.user_actor(world.bob).unwrap();
    let error = leaving.execute_command(None, "channel leave aide").await.expect_err("not his");
    assert!(matches!(as_command_error(&error), CommandError::InvalidArguments { .. }), "{error}");
    let reply = leaving.execute_command(None, "channel leave runner").await.expect("his agent");
    assert_eq!(reply.output.as_deref(), Some("runner left main."));
    assert!(!main.participant_ids().contains(&ActorId::Agent(runner)), "out of the channel");
    let (reply, asked) = world.asked(leaving.execute_command(None, "channel leave")).await;
    let reply = reply.expect("his own act");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "bob: ShowCommand(alice's) yes",
            "bob: ExecuteCommand(alice's) yes",
            "bob: LeaveChannel(alice's) yes",
        ]),
        "{asked:#?}"
    );
    assert_eq!(reply.output.as_deref(), Some("You left main."), "answered though he left");
    assert_eq!(reply.visibility, CommandVisibility::Private);
    assert!(main.user_actor(world.bob).is_none(), "out of the channel");
    assert!(session.session().takes_part(ActorId::User(world.bob)), "still in the session");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 679: who removes themselves leaves - asked as leaving (`LeaveChannel`, `LeaveSession`),
/// not whether they may change the channel or the session -, as the group of the participants
/// lets them go first: their reach is not asked once it lets them go.
#[tokio::test]
async fn who_removes_themselves_leaves() {
    let world = World::new().await;
    let session = world.session_of(&[world.bob, world.carol], &[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let bob = World::as_user(world.bob);
    let carol = World::as_user(world.carol);
    let groups = world.entity_store::<Group>();

    let (left, asked) = world.asked(main.remove_participant(&bob, ActorId::User(world.bob))).await;
    let asked = asked.lines();
    left.expect("his own act");
    let questions = [
        "bob: GetSession(alice's) yes",
        "bob: GetChannel(alice's) yes",
        "bob: Cleared(bob) internal",
        "bob: LeaveChannel(alice's) yes",
    ];
    assert_eq!(asked, lines(&questions), "{asked:#?}");
    let group = groups.get(&World::system(), GroupId::of_channel(main.id())).await.unwrap();
    assert!(!group.has_member(ActorId::User(world.bob)), "out of the channel's group");

    let carol_id = ActorId::User(world.carol);
    let (left, asked) = world.asked(session.remove_participant(&carol, carol_id)).await;
    let asked = asked.lines();
    left.expect("her own act");
    let questions = ["carol: GetSession(alice's) yes", "carol: LeaveSession(alice's) yes"];
    assert_eq!(asked, lines(&questions), "{asked:#?}");
    assert!(!session.session().takes_part(carol_id), "out of the session");
}

/// Issue 679: removing someone from a channel asks whoever removes them `UpdateChannel` before
/// anything of the one removed - before the group of its participants lets them go -, and again as
/// the store stores the channel: one refused leaves the group as it was.
#[tokio::test]
async fn removing_someone_from_a_channel_asks_update_channel_before_the_group_lets_go() {
    let world = World::new().await;
    let session = world.session_of(&[world.bob, world.carol], &[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let alice = World::as_user(world.alice);
    let carol = World::as_user(world.carol);
    let bob = ActorId::User(world.bob);
    let groups = world.entity_store::<Group>();
    let group = GroupId::of_channel(main.id());

    let (refused, asked) = world.asked(main.remove_participant(&carol, bob)).await;
    let asked = asked.lines();
    let refused = refused.expect_err("not hers to change");
    assert!(matches!(refused.downcast_ref(), Some(StoreError::PermissionDenied(_))), "{refused}");
    let questions = [
        "carol: GetSession(alice's) yes",
        "carol: GetChannel(alice's) yes",
        "carol: Cleared(carol) internal",
        "carol: UpdateChannel(alice's) no",
    ];
    assert_eq!(asked, lines(&questions), "{asked:#?}");
    let stored = groups.get(&World::system(), group).await.unwrap();
    assert!(stored.has_member(bob), "the group as it was");

    let (removed, asked) = world.asked(main.remove_participant(&alice, bob)).await;
    let asked = asked.lines();
    removed.expect("hers to change");
    let questions = [
        "alice: GetSession(alice's) yes",
        "alice: GetChannel(alice's) yes",
        "alice: Cleared(alice) internal",
        // Asked first, then by the store as it stores the channel.
        "alice: UpdateChannel(alice's) yes",
        "alice: GetChannel(alice's) yes",
        "alice: Cleared(alice) internal",
        "alice: UpdateChannel(alice's) yes",
    ];
    assert_eq!(asked, lines(&questions), "{asked:#?}");
    let stored = groups.get(&World::system(), group).await.unwrap();
    assert!(!stored.has_member(bob), "out of the group");
}

/// Letting someone go from a session (issue 590) asks `UpdateSession` of whoever lets them go,
/// before anything else, and nothing of its channels: they are let go from each in the kernel's
/// name, kept as removed by whoever let them go. Who may not change the session lets nobody go;
/// one let go reads neither the session nor its channels any more.
#[tokio::test]
async fn letting_someone_go_from_a_session_asks_update_session_and_nothing_of_its_channels() {
    let world = World::new().await;
    let session = world.session_of(&[world.bob, world.carol], &[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let alice = World::as_user(world.alice);
    let carol = World::as_user(world.carol);
    let bob = ActorId::User(world.bob);

    let (refused, asked) = world.asked(session.remove_participant(&carol, bob)).await;
    let asked = asked.lines();
    let refused = refused.expect_err("not hers to change");
    assert!(matches!(refused.downcast_ref(), Some(StoreError::PermissionDenied(_))), "{refused}");
    assert_eq!(
        asked,
        // The session opened, as letting go from it does (issue 593).
        lines(&["carol: GetSession(alice's) yes", "carol: UpdateSession(alice's) no"]),
        "{asked:#?}"
    );
    assert!(session.session().takes_part(bob), "nothing changed");

    let (let_go, asked) = world.asked(session.remove_participant(&alice, bob)).await;
    let asked = asked.lines();
    let_go.expect("hers to change");
    assert_eq!(
        asked,
        // The session opened (issue 593), asked first, then by the store as it stores the
        // session; nothing of the channel.
        lines(&[
            "alice: GetSession(alice's) yes",
            "alice: UpdateSession(alice's) yes",
            "alice: GetSession(alice's) yes",
            "alice: UpdateSession(alice's) yes",
        ]),
        "{asked:#?}"
    );
    assert!(!session.session().takes_part(bob), "out of the session");
    let stored = world.entity_store::<Channel>().get(&World::system(), main.id()).await.unwrap();
    let former = stored.former.iter().find(|f| f.participant.actor_id() == bob);
    assert_eq!(former.expect("kept").left.by, ActorId::User(world.alice), "removed by alice");
    let his = World::as_user(world.bob);
    let views = world.kernel.views(Viewer::new(his.clone()));
    assert!(views.session(session.id()).await.is_err(), "he reads the session no more");
    assert!(session.channel_for(&his, main.id()).await.is_err(), "nor its channel");

    // One that does not run is asked the same, and not started (issue 659).
    let id = session.id();
    assert!(world.kernel.stop_session(&alice, id).await.unwrap());
    let removing = LetGo::removed(&alice, id, ActorId::User(world.carol), None);
    let (let_go, asked) = world.asked(world.kernel.procedures().run(removing)).await;
    let asked = asked.lines();
    let_go.expect("hers to change, running or not");
    let questions = [
        "alice: GetSession(alice's) yes",
        "alice: UpdateSession(alice's) yes",
        "alice: GetSession(alice's) yes",
        "alice: UpdateSession(alice's) yes",
    ];
    assert_eq!(asked, lines(&questions), "{asked:#?}");
    assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started to let her go");
}

/// Leaving a session (issue 590) asks `LeaveSession` in the context of the one who leaves - an
/// agent's by its owner - and nothing of changing the session or its channels: bob takes his
/// agent out of alice's session and leaves himself, out of its channel too; he takes out neither
/// alice nor her agent, and nothing is asked in their names: whose participant it is comes first.
#[tokio::test]
async fn leaving_a_session_asks_leave_session_in_the_context_of_who_leaves() {
    // Agents that run, so that they take part.
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let bobs = world.personality("his", Some(world.bob), &[]).await;
    let alices = world.personality("hers", Some(world.alice), &[]).await;
    let scout = world.agent("scout", world.bob, &bobs).await;
    let aide = world.agent("aide", world.alice, &alices).await;
    let session = world.shared_session(&[scout, aide], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let bob = World::as_user(world.bob);

    for other in [ActorId::User(world.alice), ActorId::Agent(aide)] {
        let (refused, asked) = world.asked(session.leave(&bob, other)).await;
        let refused = refused.expect_err("not his own");
        assert!(
            matches!(refused.downcast_ref(), Some(StoreError::PermissionDenied(_))),
            "{refused}"
        );
        assert_eq!(
            asked.permissions(),
            permissions(&[]),
            "refused once the session is reached, nothing asked in their names: {asked:#?}"
        );
    }

    let (left, asked) = world.asked(session.leave(&bob, ActorId::Agent(scout))).await;
    left.expect("his own agent");
    assert_eq!(
        asked.permissions(),
        // In the agent's own context, by its owner; whether it could run is not asked.
        permissions(&["bob as scout: LeaveSession(alice's) yes"]),
        "{asked:#?}"
    );
    assert!(!session.session().takes_part(ActorId::Agent(scout)), "out of the session");
    let stored = world.entity_store::<Channel>().get(&World::system(), main.id()).await.unwrap();
    let former = stored.former.iter().find(|f| f.participant.actor_id() == ActorId::Agent(scout));
    assert_eq!(former.expect("kept").left.by, ActorId::User(world.bob), "removed by bob");

    let (left, asked) = world.asked(session.leave(&bob, ActorId::User(world.bob))).await;
    left.expect("his own act");
    assert_eq!(asked.permissions(), permissions(&["bob: LeaveSession(alice's) yes"]), "{asked:#?}");
    assert!(!session.session().takes_part(ActorId::User(world.bob)), "out of the session");
    assert!(main.user_actor(world.bob).is_none(), "and its channel");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Joining asks whose participant it is before anything in its name (issue 562): bob, who would
/// take alice's agent into a channel by his own act - through the session, the one way into a
/// channel (issue 590) -, is refused once he read it, before anything in its name; his own agent is
/// asked the session's entry before its personality.
#[tokio::test]
async fn joining_asks_whose_participant_it_is_before_anything_in_its_name() {
    let world = World::new().await;
    let alices = world.personality("hers", Some(world.alice), &[]).await;
    let aide = world.agent("aide", world.alice, &alices).await;
    // Bob reads it, so that it is the act that is refused, not the reading.
    let agents = world.entity_store::<Agent>();
    let mut readable = agents.get(&World::system(), aide).await.unwrap();
    readable.security_attributes = attributes(Some(world.alice), &[world.bob]);
    agents.update(&World::system(), &mut readable).await.unwrap();
    let session = world.shared_session(&[], &[aide]).await;
    let main = Arc::clone(&session.channels()[0]);

    let bob = World::as_user(world.bob);
    let joining = session.join(&bob, ActorId::Agent(aide), Some(main.id()));
    let (refused, asked) = world.asked(joining).await;
    let asked = asked.lines();
    assert!(denied(&refused.expect_err("not his own")));
    assert_eq!(
        asked,
        // The session reached by one who may read it, as joining reaches it (issue 593).
        lines(&[
            "bob: JoinSession(alice's) no",
            "bob: GetSession(alice's) yes",
            "bob: GetAgent(alice's) yes",
        ]),
        "read, then refused before anything in its name: {asked:#?}"
    );

    // Through the session, his own agent: the entry in its own context, by him, before its
    // personality - here refused, the session letting nobody join.
    let bobs = world.personality("his", Some(world.bob), &[]).await;
    let scout = world.agent("scout", world.bob, &bobs).await;
    let joining =
        world.kernel.join_session(&bob, session.id(), ActorId::Agent(scout), Some(main.id()));
    let (refused, asked) = world.asked(joining).await;
    assert!(denied(&refused.expect_err("the session lets nobody join")));
    assert_eq!(
        asked.lines(),
        lines(&[
            "bob: JoinSession(alice's) no",
            "bob: GetSession(alice's) yes",
            "bob: GetAgent(bob's) yes",
            "bob as scout: JoinSession(alice's) no",
        ]),
        "nothing in its name before the entry: {asked:#?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/agent list` and `/agent delete` (issue 560) ask nothing reading the session's agents and
/// deleting one do not ask: bob, who may not read alice's agent made in the session, sees none and
/// is answered as if there were none to delete; alice lists it and deletes it, and the session has
/// no agents then.
#[tokio::test]
async fn listing_and_deleting_agents_by_command_ask_what_reading_and_deleting_ask() {
    let world = World::new().await;
    let plain = world.personality("plain", Some(world.alice), &[]).await;
    let session = world.shared_session(&[], &[]).await;
    let in_session = Scope::SessionScope { session_id: session.id() };
    world.agent_in("scout", in_session, world.alice, &plain).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let (alice, bob) = (main.user_actor(world.alice).unwrap(), main.user_actor(world.bob).unwrap());

    let (reply, asked) = world.asked(bob.execute_command(None, "agent list")).await;
    let listed = reply.expect("his to run").output.expect("answered to him");
    assert_eq!(listed, "This session has no agents.", "hers is not his to read");
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: ShowCommand(alice's) yes", "bob: ExecuteCommand(alice's) yes"]),
        "{asked:#?}"
    );
    let (error, asked) = world.asked(bob.execute_command(None, "agent delete scout")).await;
    let error = error.expect_err("none he may read");
    assert!(
        matches!(
            as_command_error(&error),
            CommandError::InvalidArguments {
                reason,
                ..
            } if reason == "nobody 'scout' among the agents of this session"
        ),
        "{error}"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: ShowCommand(alice's) yes", "bob: ExecuteCommand(alice's) yes"]),
        "{asked:#?}"
    );

    let (reply, asked) = world.asked(alice.execute_command(None, "agent list")).await;
    let listed = reply.expect("hers to read").output.expect("answered to her");
    assert!(listed.contains("- scout (@scout), of plain, not taking part"), "{listed}");
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: ShowCommand(alice's) yes", "alice: ExecuteCommand(alice's) yes"]),
        "{asked:#?}"
    );
    let (reply, asked) = world.asked(alice.execute_command(None, "agent delete @scout")).await;
    let reply = reply.expect("hers to delete");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "alice: ShowCommand(alice's) yes",
            "alice: ExecuteCommand(alice's) yes",
            // Deleting the one named among the session's agents, as `AgentManager::delete` asks it.
            "alice: DeleteAgent(alice's) yes",
        ]),
        "{asked:#?}"
    );
    assert_eq!(reply.output.as_deref(), Some("Deleted scout; it can be restored."));
    let listed = alice.execute_command(None, "agent list").await.unwrap().output.unwrap();
    assert_eq!(listed, "This session has no agents.");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/agent usage` (issue 573) asks nothing reading the channel does not ask: bob, who reads alice's
/// channel, is told what her agent taking part in it used, as the web UI shows it him - nothing
/// asked of the agent itself, as its snapshot would ask whether he may read its context, its tools
/// or approve its calls.
#[tokio::test]
async fn agent_usage_asks_what_reading_the_channel_asks() {
    // Agents that run, so that they take part.
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    let hers = world.personality("hers", Some(world.alice), &[]).await;
    let helper = world.agent("helper", world.alice, &hers).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let bob = main.user_actor(world.bob).unwrap();

    for line in ["agent usage", "agent usage helper"] {
        let (reply, asked) = world.asked(bob.execute_command(None, line)).await;
        let told = reply.expect("his to read").output.expect("answered to him");
        assert!(told.contains("helper (@helper): no calls counted"), "/{line}: {told}");
        assert_eq!(
            asked.permissions(),
            permissions(&[
                "bob: ShowCommand(alice's) yes",
                "bob: ExecuteCommand(alice's) yes",
                // Nothing but reading the channel, as its view does.
            ]),
            "/{line}: {asked:#?}"
        );
        let of_the_agent = asked.lines().into_iter().filter(|line| line.contains("Agent"));
        assert_eq!(of_the_agent.count(), 0, "nothing of the agent itself: {asked:#?}");
    }
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Why `actor` is refused `command` with `name` as an argument it cannot use, `name` left out - so
/// that two refusals for different names can be compared.
#[expect(clippy::expect_used, reason = "test code: a helper of the tests below")]
async fn unusable(actor: &UserActor, command: &str, name: &str) -> String {
    let error = actor.execute_command(None, &format!("{command} {name}")).await;
    match as_command_error(&error.expect_err("unusable")) {
        CommandError::InvalidArguments { reason, .. } => reason.replace(name, "_"),
        other => panic!("refused as invalid, not {other:?}"),
    }
}

/// A session of alice and bob, opened by both, with its channel "main" of both and a channel
/// "private" of alice's alone, which bob may not read - for the commands of the group `channel`.
#[expect(clippy::expect_used, reason = "test code: the fixture of the tests below")]
async fn with_a_private_channel() -> (World, Arc<SessionLoop>, Arc<ChannelLoop>) {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let private = ChannelSpec { components: quiet(), ..ChannelSpec::new("private") };
    session.create_channel(&World::as_user(world.alice), private).await.expect("hers to make");
    (world, session, main)
}

/// `/channel list` and `/channel describe` (issue 560) ask nothing reading the session's channels
/// does not ask: bob lists and describes the channel he reads, and is told nothing of the one he
/// may not read - not listed, and named as one that does not exist.
#[tokio::test]
async fn listing_and_describing_channels_ask_what_reading_them_asks() {
    let (world, session, main) = with_a_private_channel().await;
    let bob = main.user_actor(world.bob).unwrap();

    let (reply, asked) = world.asked(bob.execute_command(None, "channel list")).await;
    let listed = reply.expect("his to read").output.expect("answered to him");
    assert!(listed.contains("- main (here), taking part"), "{listed}");
    assert!(!listed.contains("private"), "one he may not read is not listed: {listed}");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "bob: ShowCommand(alice's) yes",
            "bob: ExecuteCommand(alice's) yes",
            "bob: GetChannel(alice's) no",
        ]),
        "{asked:#?}"
    );
    let (reply, asked) = world.asked(bob.execute_command(None, "channel describe main")).await;
    let described = reply.expect("his to read").output.expect("answered to him");
    assert!(described.starts_with("Channel main\n\nSummary: nothing said"), "{described}");
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: ShowCommand(alice's) yes", "bob: ExecuteCommand(alice's) yes"]),
        "{asked:#?}"
    );
    assert_eq!(
        unusable(&bob, "channel describe", "private").await,
        unusable(&bob, "channel describe", "nowhere").await,
        "one he may not read, as one that does not exist"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/channel rename`, `summary` and `briefing` (issue 560) ask nothing changing the channel does
/// not ask: bob, who reads it, is refused; alice renames it and says what it is for, each part
/// keeping the other, also when one is removed.
#[tokio::test]
async fn changing_a_channel_by_command_asks_what_changing_it_asks() {
    let (world, session, main) = with_a_private_channel().await;
    let (alice, bob) = (main.user_actor(world.alice).unwrap(), main.user_actor(world.bob).unwrap());

    for line in ["channel rename Lobby", "channel summary For all", "channel briefing Be kind"] {
        let (error, asked) = world.asked(bob.execute_command(None, line)).await;
        let error = error.expect_err("not his to change");
        assert!(
            matches!(as_command_error(&error), CommandError::Forbidden { .. }),
            "/{line}: {error}"
        );
        assert_eq!(
            asked.permissions(),
            permissions(&[
                "bob: ShowCommand(alice's) yes",
                "bob: ExecuteCommand(alice's) yes",
                "bob: UpdateChannel(alice's) no",
            ]),
            "/{line}: {asked:#?}"
        );
    }

    let (reply, asked) = world.asked(alice.execute_command(None, "channel rename Lobby")).await;
    assert_eq!(
        reply.expect("hers to change").output.as_deref(),
        Some("This channel is called Lobby now.")
    );
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "alice: ShowCommand(alice's) yes",
            "alice: ExecuteCommand(alice's) yes",
            "alice: UpdateChannel(alice's) yes",
        ]),
        "{asked:#?}"
    );
    alice.execute_command(None, "channel summary For all of us").await.expect("hers to change");
    alice.execute_command(None, "channel briefing Be kind").await.expect("hers to change");
    let described = alice.execute_command(None, "channel describe").await.unwrap().output.unwrap();
    assert!(
        described.starts_with("Channel Lobby\n\nSummary: For all of us\nBriefing: Be kind"),
        "each keeps the other: {described}"
    );
    alice.execute_command(None, "channel summary").await.expect("hers to remove");
    let described =
        alice.execute_command(None, "channel describe Lobby").await.unwrap().output.unwrap();
    assert!(
        described.starts_with("Channel Lobby\n\nSummary: nothing said\nBriefing: Be kind"),
        "removed, the briefing kept: {described}"
    );
    let described =
        alice.execute_command(None, "channel describe private").await.unwrap().output.unwrap();
    assert!(described.starts_with("Channel private"), "another of hers, named: {described}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/channel create` (issue 560) asks nothing making a channel does not ask: bob, who may not
/// change the session, is refused; alice makes one, and takes part in it alone.
#[tokio::test]
async fn making_a_channel_by_command_asks_what_making_one_asks() {
    let (world, session, main) = with_a_private_channel().await;
    let (alice, bob) = (main.user_actor(world.alice).unwrap(), main.user_actor(world.bob).unwrap());

    let (error, asked) = world.asked(bob.execute_command(None, "channel create side")).await;
    let error = error.expect_err("not his session to change");
    assert!(matches!(as_command_error(&error), CommandError::Forbidden { .. }), "{error}");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "bob: ShowCommand(alice's) yes",
            "bob: ExecuteCommand(alice's) yes",
            "bob: CreateChannel(alice's) no",
        ]),
        "{asked:#?}"
    );

    let (reply, asked) = world.asked(alice.execute_command(None, "channel create side")).await;
    assert_eq!(
        reply.expect("hers to make").output.as_deref(),
        Some("Created the channel side; you take part in it.")
    );
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "alice: ShowCommand(alice's) yes",
            "alice: ExecuteCommand(alice's) yes",
            // As `channel::Create` asks it, with her alone.
            "alice: CreateChannel(alice's) yes",
            "alice: UpdateSession(alice's) yes",
        ]),
        "{asked:#?}"
    );
    let side = session.channel_named("side").expect("made and running");
    let in_side: Vec<ActorId> = side.participants().iter().map(|p| p.id).collect();
    assert_eq!(in_side, [ActorId::User(world.alice)], "she alone");
    let error =
        alice.execute_command(None, "channel create side").await.expect_err("the name is taken");
    assert!(matches!(as_command_error(&error), CommandError::InvalidArguments { .. }), "{error}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/channel delete` (issue 560) asks nothing deleting a channel does not ask, beside the lookup of
/// the name: a channel bob may not read is named as one that does not exist, and one he reads but
/// does not own is refused; alice deletes hers, and the one the command is issued in alike, whose
/// answer still reaches her.
#[tokio::test]
async fn deleting_a_channel_by_command_asks_what_deleting_one_asks() {
    let (world, session, main) = with_a_private_channel().await;
    let (alice, bob) = (main.user_actor(world.alice).unwrap(), main.user_actor(world.bob).unwrap());

    assert_eq!(
        unusable(&bob, "channel delete", "private").await,
        unusable(&bob, "channel delete", "nowhere").await,
        "one he may not read, as one that does not exist"
    );
    let (error, asked) = world.asked(bob.execute_command(None, "channel delete main")).await;
    let error = error.expect_err("not his to delete");
    assert!(matches!(as_command_error(&error), CommandError::Forbidden { .. }), "{error}");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "bob: ShowCommand(alice's) yes",
            "bob: ExecuteCommand(alice's) yes",
            // Deleting the one named, as `channel::Delete` asks it.
            "bob: DeleteChannel(alice's) no",
        ]),
        "{asked:#?}"
    );

    let (reply, asked) = world.asked(alice.execute_command(None, "channel delete private")).await;
    assert_eq!(
        reply.expect("hers to delete").output.as_deref(),
        Some("Deleted private; it can be restored.")
    );
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "alice: ShowCommand(alice's) yes",
            "alice: ExecuteCommand(alice's) yes",
            // Deleting the one named, as `channel::Delete` asks it.
            "alice: DeleteChannel(alice's) yes",
            "alice: UpdateSession(alice's) yes",
        ]),
        "{asked:#?}"
    );
    let reply = alice.execute_command(None, "channel delete main").await.expect("hers to delete");
    assert_eq!(reply.output.as_deref(), Some("Deleted main; it can be restored."));
    assert!(session.channels().is_empty(), "both are gone");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A session of alice and bob, opened by both, with its channel "main" of both, a channel "open"
/// of alice's alone, which bob may join but not read, and a channel "private" of alice's alone,
/// which he may neither join nor read - for `/channel join`.
#[expect(clippy::expect_used, reason = "test code: the fixture of the test below")]
async fn with_a_channel_to_join() -> (World, Arc<SessionLoop>, Arc<ChannelLoop>) {
    let world = World::new().await;
    let (alice, bob) = (Participant::User(world.alice), Participant::User(world.bob));
    let session = make_session("shared", world.alice);
    let channel = |name: &str, participants: Vec<Participant>| Channel {
        participants,
        ..Channel::build(
            ChannelId::new(),
            session.id,
            ActorId::User(world.alice),
            Name::new(name).expect("a name"),
            quiet(),
            Classification::general(Confidentiality::Internal),
            None,
        )
    };
    let main = channel("main", vec![alice.clone(), bob.clone()]);
    let mut open = channel("open", vec![alice.clone()]);
    open.security_attributes =
        open.security_attributes.granting(Subject::Actor(ActorId::User(world.bob)), Grant::Join);
    let private = channel("private", vec![alice.clone()]);
    let session = Session {
        participants: vec![alice, bob],
        channels: vec![main.id, open.id, private.id],
        ..session
    };
    let id = session.id;
    let as_alice = World::as_user(world.alice);
    world.kernel.create_session(&as_alice, session, vec![main, open, private]).await.expect("hers");
    let session = world.kernel.open_session(&as_alice, id).await.expect("she opens it");
    world.kernel.open_session(&World::as_user(world.bob), id).await.expect("he opens it");
    let main = session.channel_named("main").expect("running");
    (world, session, main)
}

/// `/channel join` (issue 560) asks nothing joining a channel does not ask - through the session,
/// the one way into a channel (issue 590): bob joins the channel an entry lets him join, though he
/// reads nothing of it before; one he may not join is named as one that does not exist, and one he
/// takes part in is told so.
#[tokio::test]
async fn joining_a_channel_by_command_asks_what_joining_one_asks() {
    let (world, session, main) = with_a_channel_to_join().await;
    let bob = main.user_actor(world.bob).unwrap();

    assert_eq!(
        unusable(&bob, "channel join", "private").await,
        unusable(&bob, "channel join", "nowhere").await,
        "one he may not join, as one that does not exist"
    );
    let (reply, asked) = world.asked(bob.execute_command(None, "channel join open")).await;
    assert_eq!(reply.expect("his to join").output.as_deref(), Some("Joined open."));
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "bob: ShowCommand(alice's) yes",
            "bob: ExecuteCommand(alice's) yes",
            // Not by his own right: by the entry that lets him join (issue 593).
            "bob: JoinSession(alice's) no",
            "bob: JoinChannel(alice's) yes",
        ]),
        "{asked:#?}"
    );
    let open = session.channel_named("open").expect("running");
    assert!(open.participants().iter().any(|p| p.id == ActorId::User(world.bob)), "he is in it");
    let reply = bob.execute_command(None, "channel join main").await.expect("he is in it");
    assert_eq!(reply.output.as_deref(), Some("You take part in main already."));
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 659: joining a channel of a session that does not run asks what joining one of a running
/// session asks, and starts nothing: bob joins the channel an entry lets him join, though he reads
/// nothing of it before; one he may not join he is refused.
#[tokio::test]
async fn joining_a_channel_of_a_session_that_does_not_run_asks_what_joining_one_asks() {
    let (world, session, main) = with_a_channel_to_join().await;
    let open = session.channel_named("open").expect("running").id();
    let private = session.channel_named("private").expect("running").id();
    let id = session.id();
    drop((session, main));
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    assert!(world.kernel.stop_session(&alice, id).await.unwrap());
    let bob_id = ActorId::User(world.bob);

    let refused = world.kernel.join_session(&bob, id, bob_id, Some(private)).await;
    assert!(denied(&refused.expect_err("not his to join")));
    let (joined, asked) =
        world.asked(world.kernel.join_session(&bob, id, bob_id, Some(open))).await;
    joined.expect("his to join, running or not");
    assert_eq!(
        asked.permissions(),
        // Not by his own right: by the entry that lets him join (issue 593).
        permissions(&["bob: JoinSession(alice's) no", "bob: JoinChannel(alice's) yes"]),
        "{asked:#?}"
    );
    let channels = &world.kernel.entity_stores().channels;
    assert!(channels.get(&alice, open).await.unwrap().lists(bob_id), "he is in it");
    assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started to join it");
}

/// An invitation to a channel is used up as it is taken (issue 563), as the session's is: bob,
/// invited to "open", joins it, is removed by alice, and cannot take himself in again - neither by
/// `/channel join`, which answers as for a channel that does not exist, nor by `TakeIn::joining`.
#[tokio::test]
async fn an_invitation_to_a_channel_is_used_up_as_it_is_taken() {
    let (world, session, main) = with_a_channel_to_join().await;
    let bob = main.user_actor(world.bob).unwrap();
    let bob_id = ActorId::User(world.bob);
    let invitation = AclEntry::invitation(bob_id);
    let open = session.channel_named("open").expect("running");
    assert!(open.security_attributes().acl.contains(&invitation), "invited");

    bob.execute_command(None, "channel join open").await.expect("his to join");
    assert!(!open.security_attributes().acl.contains(&invitation), "his invitation is used up");
    open.remove_participant(&World::as_user(world.alice), bob_id).await.expect("hers to remove");

    assert_eq!(
        unusable(&bob, "channel join", "open").await,
        unusable(&bob, "channel join", "nowhere").await,
        "no longer his to join, as one that does not exist"
    );
    let refused = session
        .join(&World::as_user(world.bob), bob_id, Some(open.id()))
        .await
        .expect_err("no longer his to join");
    // Asked by the session before the channel is (`session::procedure::participant`).
    assert!(matches!(refused.downcast_ref(), Some(StoreError::PermissionDenied(_))), "{refused}");
    assert!(!open.participants().iter().any(|p| p.id == bob_id), "he stays out");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// One the channel cannot take in after the session took them in is rolled back out of the
/// session (issue 590, which took back the exception of 564): bob, invited to both, brings his
/// agent in by his own act; it is stored in the session and in the channel, whose addition is
/// rolled back once its actor cannot start, no agent running in this world - and then the
/// session's. Bob keeps his invitations, as an owner who brings his agent along does (issue 563).
/// Tried again, it is asked as the first time: the session's entry too.
#[tokio::test]
async fn one_the_channel_cannot_take_in_is_rolled_back_out_of_the_session() {
    let world = World::new().await;
    let bobs = world.personality("his", Some(world.bob), &[]).await;
    let scout = ActorId::Agent(world.agent("scout", world.bob, &bobs).await);
    let invitation = AclEntry::invitation(ActorId::User(world.bob));
    let mut session = make_session("shared", world.alice);
    session.security_attributes.acl.push(invitation);
    let mut main = Channel::build(
        ChannelId::new(),
        session.id,
        ActorId::User(world.alice),
        Name::new("main").unwrap(),
        quiet(),
        Classification::general(Confidentiality::Internal),
        None,
    );
    main.participants = vec![Participant::User(world.alice)];
    main.security_attributes.acl.push(invitation);
    let session = Session {
        participants: vec![Participant::User(world.alice)],
        channels: vec![main.id],
        ..session
    };
    let (id, main_id) = (session.id, main.id);
    let alice = World::as_user(world.alice);
    world.kernel.create_session(&alice, session, vec![main]).await.unwrap();
    let session = world.kernel.open_session(&alice, id).await.unwrap();
    let main = session.channel(main_id).unwrap();
    let bob = World::as_user(world.bob);
    let cannot_start =
        |error: &Error| matches!(error.downcast_ref(), Some(ChannelError::UnknownAgentKind { .. }));

    let failed =
        world.kernel.join_session(&bob, id, scout, Some(main_id)).await.expect_err("cannot run");
    assert!(cannot_start(&failed), "stored, then failed as it starts: {failed}");
    assert!(!session.session().takes_part(scout), "rolled back out of the session");
    assert!(!main.channel().lists(scout), "and the channel");
    assert!(session.session().security_attributes.acl.contains(&invitation), "bob keeps his");
    assert!(main.security_attributes().acl.contains(&invitation), "in both");

    let (again, asked) =
        world.asked(world.kernel.join_session(&bob, id, scout, Some(main_id))).await;
    assert!(cannot_start(&again.expect_err("still cannot run")), "tried again");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            // Whether he may join the session
            // (`session::procedure::in_session::Reaching::Joining`).
            "bob: JoinSession(alice's) yes",
            // Out of the session again: its entry in its name, as the first time, the channel's,
            // whether it may run and be cleared.
            "bob as scout: JoinSession(alice's) yes",
            "bob as scout: JoinChannel(alice's) yes",
            "bob as scout: GetPersonality(bob's) yes",
            "bob: Cleared(scout) internal",
        ]),
        "the session's entry, as the first time: {asked:#?}"
    );
    assert!(!session.session().takes_part(scout), "rolled back again");
    world.kernel.stop_session(&alice, id).await.unwrap();
}

/// `/agent create` (issue 555) asks nothing making an agent does not ask, beside the lookup of the
/// personality: a personality bob may not read is answered as one that does not exist. The agent
/// lies in the session, and is brought in by `/participant add`.
#[tokio::test]
async fn making_an_agent_by_command_asks_what_making_one_asks() {
    // Agents that run, so that the one made can take part.
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(&[], &[&answering], |_| Ok(())).await;
    world.personality("plain", Some(world.alice), &[]).await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let (alice, bob) = (main.user_actor(world.alice).unwrap(), main.user_actor(world.bob).unwrap());
    let refused = |error: &Error| match as_command_error(error) {
        CommandError::InvalidArguments { reason, .. } => reason.clone(),
        other => panic!("refused as invalid, not {other:?}"),
    };

    let (error, asked) = world.asked(bob.execute_command(None, "agent create plain")).await;
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: ShowCommand(alice's) yes", "bob: ExecuteCommand(alice's) yes"]),
        "none of hers is listed to him: {asked:#?}"
    );
    let hidden = refused(&error.expect_err("not his"));
    let nobody = refused(&bob.execute_command(None, "agent create zed").await.expect_err("nobody"));
    assert_eq!(hidden.replace("plain", "_"), nobody.replace("zed", "_"), "alike");
    assert!(hidden.contains("no personality named \"plain\""), "{hidden}");
    let (reply, asked) =
        world.asked(alice.execute_command(None, "agent create plain as Scout")).await;
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "alice: ShowCommand(alice's) yes",
            "alice: ExecuteCommand(alice's) yes",
            // Making the agent, as `AgentManager::create` asks it.
            "alice: CreateAgent(alice's) yes",
        ]),
        "{asked:#?}"
    );
    let reply = reply.expect("hers to use");
    assert_eq!(reply.visibility, CommandVisibility::Private);
    let output = reply.output.unwrap();
    assert!(output.starts_with("Made the agent Scout of plain"), "{output}");
    let scout = world
        .kernel
        .entity_stores()
        .agents
        .list(&World::system(), &Query::all())
        .await
        .unwrap()
        .items
        .into_iter()
        .find(|agent| agent.name.name == "scout")
        .expect("made");
    assert_eq!(scout.name.scope, Scope::SessionScope { session_id: session.id() });
    alice.execute_command(None, "add scout").await.expect("brought in");
    let in_main = world.participants(world.alice, session.id(), main.id()).await;
    assert!(in_main.contains(&ActorId::Agent(scout.id)), "in the channel");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}
