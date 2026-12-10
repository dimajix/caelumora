//! The actors of a channel's participants and the handles by which a mention names them, kept
//! together (`ChannelActors`): read from anywhere, changed by the channel alone.

use super::{ChannelParticipant, ResolvedParticipant, ThreadChange};
use arc_swap::ArcSwap;
use caelumora_api::actor::Actor;
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::{Channel, ThreadId};
use caelumora_domain::mention::MentionDirectory;
use caelumora_domain::value::name::Name;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use tracing::warn;

/// The actor of a channel's participant, with the participant it was built
/// from, resolved, and the threads it takes part in.
#[derive(Debug, Clone)]
pub(super) struct ChannelActor {
    pub(super) actor: Arc<dyn Actor>,
    pub(super) participant: ResolvedParticipant,
    /// The threads it takes part in (issues 557, 602): whose moderators may ask it, and what of the
    /// channel is delivered to it - an agent's. Shared with its runtime
    /// (`ParticipantRuntime::threads`), and changed by the channel alone, as it takes the actor
    /// into a further thread or lets it go from one.
    pub(super) threads: Arc<ArcSwap<BTreeSet<ThreadId>>>,
}

impl ChannelActor {
    /// Whether it takes part in `thread` (issue 602): whether the thread's moderator may ask it,
    /// and what happens there is delivered to it.
    pub(super) fn takes_part_in(&self, thread: ThreadId) -> bool {
        self.threads.load().contains(&thread)
    }

    /// Takes part in `thread`, or no longer, as `change` says, in the threads its runtime shares,
    /// and tells whether that changed anything: nothing where it takes part so already.
    pub(super) fn follow(&self, thread: ThreadId, change: ThreadChange) -> bool {
        let joins = matches!(change, ThreadChange::Joins { .. });
        if self.takes_part_in(thread) == joins {
            return false;
        }
        self.threads.rcu(|threads| {
            let mut threads = BTreeSet::clone(threads);
            match change {
                ThreadChange::Joins { .. } => threads.insert(thread),
                ThreadChange::Leaves => threads.remove(&thread),
            };
            threads
        });
        true
    }
}

/// The actors of a channel's participants.
pub(super) type Actors = HashMap<ActorId, ChannelActor>;

/// The actors of the channel's participants and the handles by which a mention names them, kept
/// together: read from anywhere, changed by the channel alone.
///
/// The actors are those of the participants and of the channel's internal actors (issue 420),
/// each with what it was built from - what its context in the channel follows from; replaced as a
/// whole when someone joins or leaves (issue 46), so that every reader sees one set. Filled as the
/// channel is built, and changed by `run` alone once it runs (issue 659). The handles are built
/// anew of the actors' names whenever the actors change.
#[derive(Debug)]
pub(super) struct ChannelActors {
    actors: ArcSwap<Actors>,
    mentions: ArcSwap<MentionDirectory>,
}

impl ChannelActors {
    /// Nobody taken in.
    pub(super) fn new() -> Self {
        Self {
            actors: ArcSwap::from_pointee(HashMap::new()),
            mentions: ArcSwap::from_pointee(MentionDirectory::default()),
        }
    }

    /// Takes `actor` in under its id, the handles built anew of those `channel` keeps not
    /// internal.
    pub(super) fn take_in(&self, actor: ChannelActor, channel: &Channel) {
        let id = actor.actor.id();
        self.actors.rcu(|actors| {
            let mut actors = HashMap::clone(actors);
            actors.insert(id, actor.clone());
            actors
        });
        self.store_mentions(None, channel);
    }

    /// Takes the actor of `id` out, the handles built anew: what was taken in, if anything -
    /// nothing changed if nothing was.
    pub(super) fn take_out(&self, id: ActorId, channel: &Channel) -> Option<ChannelActor> {
        let taken_out = self.get(id)?;
        self.actors.rcu(|actors| {
            let mut actors = HashMap::clone(actors);
            actors.remove(&id);
            actors
        });
        self.store_mentions(None, channel);
        Some(taken_out)
    }

    /// Builds the handles anew, `renamed` called by the name given - nothing if it is not taken
    /// in.
    pub(super) fn rename(&self, renamed: Option<(ActorId, &Name)>, channel: &Channel) {
        if renamed.is_none_or(|(id, _)| self.actors.load().contains_key(&id)) {
            self.store_mentions(renamed, channel);
        }
    }

    /// The actor taken in under `id`.
    pub(super) fn get(&self, id: ActorId) -> Option<ChannelActor> {
        self.actors.load().get(&id).cloned()
    }

    /// Whether `actor` is the one taken in under its id.
    pub(super) fn holds(&self, actor: &Arc<dyn Actor>) -> bool {
        self.actors.load().get(&actor.id()).is_some_and(|it| Arc::ptr_eq(&it.actor, actor))
    }

    /// The actors taken in now, as one snapshot.
    pub(super) fn snapshot(&self) -> Arc<Actors> {
        self.actors.load_full()
    }

    /// The participants among them, not the actors `channel` keeps internal (issue 420).
    pub(super) fn participants(&self, channel: &Channel) -> Vec<ChannelParticipant> {
        self.actors
            .load()
            .values()
            .filter(|running| !channel.is_internal(running.actor.id()))
            .map(|ChannelActor { actor: a, .. }| {
                let name = a.name();
                let handle = name.handle();
                ChannelParticipant { id: a.id(), name, handle }
            })
            .collect()
    }

    /// The participants taking part in `thread`, not the internal actors.
    pub(super) fn taking_part_in(&self, thread: ThreadId, channel: &Channel) -> Vec<ActorId> {
        self.actors
            .load()
            .values()
            .filter(|running| running.takes_part_in(thread))
            .map(|running| running.actor.id())
            .filter(|id| !channel.is_internal(*id))
            .collect()
    }

    /// The handles of the participants, by which a mention is resolved.
    pub(super) fn mentions(&self) -> Arc<MentionDirectory> {
        self.mentions.load_full()
    }

    /// Builds the handles of the participants from the names of the actors taken in - `renamed`
    /// called by the name given - and keeps them, warning of a handle that is not one
    /// participant's.
    fn store_mentions(&self, renamed: Option<(ActorId, &Name)>, channel: &Channel) {
        let mentions = mention_directory(&self.actors.load(), channel, renamed);
        for handle in mentions.ambiguous() {
            warn!(
                "Channel {}: handle @{} is not a single participant's; mentioning it addresses more than one",
                channel.id, handle
            );
        }
        self.mentions.store(Arc::new(mentions));
    }
}

/// Whom of `actors`, those of `channel`, a mention can name: its participants, not its internal
/// actors (issue 420), by their names - that of `renamed` the one given.
fn mention_directory(
    actors: &Actors,
    channel: &Channel,
    renamed: Option<(ActorId, &Name)>,
) -> MentionDirectory {
    let name_of = |running: &ChannelActor| match renamed {
        Some((participant, name)) if participant == running.actor.id() => name.clone(),
        _ => running.actor.name(),
    };
    let names: Vec<(ActorId, Name)> = actors
        .values()
        .filter(|running| !channel.is_internal(running.actor.id()))
        .map(|running| (running.actor.id(), name_of(running)))
        .collect();
    MentionDirectory::new(names.iter().map(|(id, name)| (*id, name.as_str())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::StandIn;
    use caelumora_domain::actor::ActorState;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::approval::{ApprovalStrategy, Approver};
    use caelumora_domain::channel::testing::make_channel;
    use caelumora_domain::channel::InternalActor;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::user::UserId;
    use std::collections::HashSet;

    fn name(name: &str) -> Name {
        Name::new(name).expect("a name")
    }

    /// The actor `id` of `channel`, called `called`, taking part in `threads`.
    fn taken(id: ActorId, called: &str, threads: &[ThreadId], channel: &Channel) -> ChannelActor {
        ChannelActor {
            actor: Arc::new(StandIn::new(id, called, ActorState::Idle)),
            participant: ResolvedParticipant::approver(channel.session_id, channel.id),
            threads: Arc::new(ArcSwap::from_pointee(threads.iter().copied().collect())),
        }
    }

    #[test]
    fn what_is_taken_in_or_out_changes_the_handles_with_it() {
        let channel = make_channel(SessionId::new(), "c");
        let line = ThreadId::line(channel.id);
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::Agent(AgentId::new()));
        let actors = ChannelActors::new();
        actors.take_in(taken(alice, "Alice", &[line], &channel), &channel);
        actors.take_in(taken(bob, "Bob", &[line], &channel), &channel);
        assert_eq!(actors.mentions().lookup("alice"), [alice]);
        assert_eq!(actors.snapshot().len(), 2);

        let taken_out = actors.take_out(alice, &channel).expect("taken in");
        assert_eq!(taken_out.actor.id(), alice, "what was taken in");
        assert!(actors.get(alice).is_none() && actors.get(bob).is_some());
        assert!(actors.mentions().lookup("alice").is_empty(), "its handle gone with it");
        assert!(actors.take_out(alice, &channel).is_none(), "nothing to take out twice");
        actors.rename(Some((bob, &name("Robert"))), &channel);
        assert!(actors.take_out(alice, &channel).is_none());
        assert_eq!(
            actors.mentions().lookup("robert"),
            [bob],
            "nothing taken out: the handles kept"
        );
    }

    #[test]
    fn a_rename_builds_the_handles_anew_where_the_actor_is_taken_in() {
        let channel = make_channel(SessionId::new(), "c");
        let alice = ActorId::User(UserId::new());
        let actors = ChannelActors::new();
        actors.take_in(taken(alice, "Alice", &[], &channel), &channel);

        actors.rename(Some((alice, &name("Carol"))), &channel);
        assert_eq!(actors.mentions().lookup("carol"), [alice], "by the name given");
        assert!(actors.mentions().lookup("alice").is_empty());
        let stranger = ActorId::User(UserId::new());
        actors.rename(Some((stranger, &name("Dave"))), &channel);
        assert!(actors.mentions().lookup("dave").is_empty(), "not taken in: nothing");
        assert_eq!(actors.mentions().lookup("carol"), [alice], "the handles as they were");
        actors.rename(None, &channel);
        assert_eq!(actors.mentions().lookup("alice"), [alice], "built anew of the actors' names");
    }

    #[test]
    fn the_participants_are_the_actors_not_internal_to_the_channel() {
        let approver = Approver::new(ApprovalStrategy::Any);
        let channel = Channel {
            internal_actors: vec![InternalActor::Approver(approver.clone())],
            ..make_channel(SessionId::new(), "c")
        };
        let line = ThreadId::line(channel.id);
        let thread = ThreadId::new();
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::Agent(AgentId::new()));
        let delegate = ActorId::Delegate(thread);
        let approver = ActorId::Approver(approver.id);
        let actors = ChannelActors::new();
        actors.take_in(taken(alice, "Alice", &[line], &channel), &channel);
        actors.take_in(taken(bob, "Bob", &[line, thread], &channel), &channel);
        actors.take_in(taken(delegate, "Delegate", &[thread], &channel), &channel);
        actors.take_in(taken(approver, "Approver", &[line, thread], &channel), &channel);

        let participants: HashSet<_> =
            actors.participants(&channel).into_iter().map(|p| p.id).collect();
        assert_eq!(participants, HashSet::from([alice, bob]), "not the delegate, not the approver");
        assert_eq!(actors.taking_part_in(thread, &channel), [bob], "there, not the internal ones");
        assert!(actors.mentions().lookup("delegate").is_empty(), "nor can they be mentioned");
        assert!(actors.mentions().lookup("approver").is_empty());

        // Internal as the channel handed in lists it: of one that does not, a participant.
        let unlisted = Channel { internal_actors: Vec::new(), ..channel.clone() };
        let participants: HashSet<_> =
            actors.participants(&unlisted).into_iter().map(|p| p.id).collect();
        assert!(participants.contains(&approver), "as the channel says");
    }

    #[test]
    fn the_table_holds_the_actor_taken_in_not_another_of_its_id() {
        let channel = make_channel(SessionId::new(), "c");
        let alice = ActorId::User(UserId::new());
        let actors = ChannelActors::new();
        let taken_in = taken(alice, "Alice", &[], &channel);
        actors.take_in(taken_in.clone(), &channel);
        assert!(actors.holds(&taken_in.actor));
        let other = taken(alice, "Alice", &[], &channel);
        assert!(!actors.holds(&other.actor), "another of the same id");
    }

    #[test]
    fn an_actor_follows_a_thread_and_tells_whether_that_changed_anything() {
        let channel = make_channel(SessionId::new(), "c");
        let thread = ThreadId::new();
        let bob = taken(ActorId::Agent(AgentId::new()), "Bob", &[], &channel);
        let joins = ThreadChange::Joins { several: true };

        assert!(bob.follow(thread, joins), "joined");
        assert!(bob.takes_part_in(thread));
        assert!(!bob.follow(thread, joins), "taking part already");
        assert!(bob.follow(thread, ThreadChange::Leaves), "left");
        assert!(!bob.takes_part_in(thread));
        assert!(!bob.follow(thread, ThreadChange::Leaves), "taking no part already");
    }
}
