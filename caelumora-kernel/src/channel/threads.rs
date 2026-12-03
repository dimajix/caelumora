//! Opening and closing the threads of a running channel (issue 557): a thread is opened at a
//! message of another, with its founders, closed once nobody takes part in it any more, and built
//! again from the channel's state as the channel starts - with the checks that ask it, of the
//! channel's state, whether the channel runs or not (issue 659).

use super::thread::Thread;
use super::{require_entering, Answer, ChannelError, ChannelLoop, ChannelLoopChange, ThreadSpec};
use anyhow::Result;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::channel::{
    Channel, ChannelId, ChannelState, Circle, Opening, ThreadId, ThreadOrigin, ThreadState,
};
use caelumora_domain::history::Reader;
use caelumora_domain::store::Stored;
use caelumora_security::{AccessPolicy, ActionType, Enforcement, SecurityContext};
use caelumora_store::history::HistoryStore;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use tracing::{info, warn};

impl ChannelLoop {
    /// Builds the channel's open threads as it starts (`ChannelState::threads`), its line among
    /// them, each with a moderator of its own.
    ///
    /// # Errors
    /// `SessionError::InvalidComponents` if the channel's components make no moderator.
    pub(super) async fn build_threads(
        &self,
        threads: &BTreeMap<ThreadId, ThreadState>,
    ) -> Result<()> {
        let mut built = HashMap::new();
        for (id, state) in threads.iter().filter(|(_, state)| !state.closed) {
            let thread = Thread::new(self.moderator().await?, state.opening.clone());
            built.insert(*id, Arc::new(thread));
        }
        self.threads.store(Arc::new(built));
        Ok(())
    }

    /// Where `thread` hangs (issue 602): the message of another thread it was opened at; `None` for
    /// the line, or a thread the channel does not hold open.
    pub(crate) fn origin_of(&self, thread: ThreadId) -> Option<ThreadOrigin> {
        self.thread(thread)?.opening().map(|opening| opening.origin)
    }

    /// The agents `thread` owns (issue 598, `Opening::owned`), as the channel's state keeps them;
    /// none for the line, a thread closed - with them, since the closing deletes them first -, or
    /// one the channel never opened.
    pub(crate) async fn owned_by(&self, thread: ThreadId) -> Vec<AgentId> {
        let owned =
            |state: &ChannelState| state.opening(thread).map(|opening| opening.owned.clone());
        self.state.read(owned).await.unwrap_or_default()
    }

    /// How many open threads that own an agent lie above `actor` (issue 597,
    /// `ChannelState::ownership_depth`): how deep a sub-agent it is.
    pub async fn ownership_depth(&self, actor: ActorId) -> usize {
        self.state.read(|state| state.ownership_depth(actor)).await
    }

    /// How many agents are owned by open threads, not let go, in the tree `actor` belongs to (issue
    /// 597, `ChannelState::owned_in_tree`): the sub-agents open in it.
    pub async fn owned_in_tree(&self, actor: ActorId) -> usize {
        self.state.read(|state| state.owned_in_tree(actor)).await
    }

    /// The threads open in the channel but its line, each with how it was opened (issue 595), in
    /// the order of their ids, so that a list of them stays as it is.
    pub(crate) fn openings(&self) -> Vec<(ThreadId, Opening)> {
        let threads = self.threads.load();
        let opened =
            threads.iter().filter_map(|(id, held)| held.opening().map(|o| (*id, o.clone())));
        opened.collect::<BTreeMap<_, _>>().into_iter().collect()
    }

    /// Whether `thread` is open in the channel: something may be said in it, and a thread opened at
    /// it. Whoever closes it holds it until `run` closed it (`procedure::thread::Close`).
    pub(crate) fn is_open(&self, thread: ThreadId) -> bool {
        self.thread(thread).is_some()
    }

    /// The threads `participant`, as the channel lists it, takes part in: where its actor runs, or
    /// else where its ranges of attendance are open, or else - one without a membership: a deleted
    /// agent resting, its leave recorded (issue 669), or one left out as the channel started -
    /// where it would take part again as it is started (`rejoining`); none for one the channel does
    /// not list, or whose history cannot be read. For whoever lets them go or has them follow their
    /// agent, to hold those threads meanwhile, so that nobody closes them (issues 593, 602).
    pub(crate) async fn threads_taken_part_in(&self, participant: ActorId) -> BTreeSet<ThreadId> {
        if !self.channel().lists(participant) {
            return BTreeSet::new();
        }
        if let Some(actor) = self.actors.load().get(&participant) {
            return BTreeSet::clone(&actor.threads.load());
        }
        if let Some(threads) = self.attending().await.remove(&participant) {
            return threads;
        }
        self.rejoining(participant).await.map(|(_, threads)| threads).unwrap_or_default()
    }

    /// Opens thread `thread` of the channel at the origin and with the circle `spec` names, on
    /// behalf of `context`, if they may (`require_opening`), for a procedure that holds it
    /// (`procedure::thread::open`), which asked it ahead and takes its founders in after: `run`
    /// takes it into the channel, with a moderator of its own built here, and announces it
    /// (`ThreadOpened`) in the name of `context`'s caller - after whatever was sent into the
    /// channel before, which `run` takes first, the message with the call that opened it among
    /// them - and before the founders' joins, which are handed to it after. Taken in at once while
    /// `run` has not run, as an actor is (`adopt`). What `run` answers once it opened it.
    ///
    /// # Errors
    /// As `require_opening`; as building its moderator: `SessionError::InvalidComponents` if the
    /// channel's components make none.
    pub(crate) async fn open_thread(
        &self,
        context: &SecurityContext,
        thread: ThreadId,
        spec: &ThreadSpec,
    ) -> Result<Answer> {
        let origin = spec.origin;
        let open = self.is_open(origin.thread);
        let access = self.policies.access_policy();
        require_opening(access.as_ref(), context, &self.channel(), origin, open).await?;
        let opening = spec.opening(context.caller_id);
        let opened = Arc::new(Thread::new(self.moderator().await?, Some(opening.clone())));
        let answer =
            self.change_runs(ChannelLoopChange::Open(thread, opening, opened, context.clone()));
        info!("Thread {} opened in channel {} by {}", thread, self.id, context.caller_id);
        Ok(answer)
    }

    /// Takes into `thread`, just opened, the author of the message it hangs at, as far as the
    /// thread draws them in (issue 602, `ChannelLoop::draw_in`): where its circle is open, one who
    /// takes part in the channel - so that whoever opened it at a message asks its author there.
    /// For the procedure that opened it, once its founders are in (`procedure::thread::open`); the
    /// join is announced in the name of `context`'s caller, who opened it. What `run` answers once
    /// it drew them in - nobody for a message not in the history.
    pub(crate) async fn draw_in_author(
        &self,
        context: &SecurityContext,
        thread: ThreadId,
    ) -> Answer {
        let author = match self.origin_of(thread) {
            Some(origin) => self.message(origin.message).await.map(|said| said.sender_id),
            None => None,
        };
        self.request(ChannelLoopChange::DrawIn(
            thread,
            author.into_iter().collect(),
            context.clone(),
        ))
    }

    /// Closes `thread` on behalf of `context` (issue 557), for a procedure that holds it
    /// (`procedure::thread::Close`), or takes back opening it (`procedure::thread::open`): nothing
    /// more is said in it. Asked as `require_closing` asks it, with nobody leaving: whoever takes
    /// part is let go first, and letting them go holds the thread until they have left (issue
    /// 593). `run` closes it, announces it (`ThreadClosed`) in the name of `context`'s caller and
    /// keeps it as closed in the channel's state, and answers then; from then on what is sent into
    /// it is not let in (`Rejection::ThreadClosed`) - unless it drew someone in since it was asked
    /// (issue 602), which `run` asks again. `false` if it is not open - never opened, closed
    /// already, or the channel's line, which is never closed -, or the channel stopped before
    /// closing it. An actor that does not end even when aborted has letting it go give up after
    /// `LEAVE_GRACE` (`left`): its leave, announced late, may then follow the closing - logged, as
    /// such an actor is a bug.
    ///
    /// # Errors
    /// As `require_closing`.
    pub(crate) async fn close_thread(
        &self,
        context: &SecurityContext,
        thread: ThreadId,
    ) -> Result<bool> {
        if !self.require_closing(context, thread, &[]).await? {
            return Ok(false);
        }
        let closing = self.request(ChannelLoopChange::Close(thread, context.clone()));
        if !closing.carried_out().await {
            return Ok(false);
        }
        // Left open by `run`: someone it drew in meanwhile takes part (issue 602). Nobody else
        // closes it: whoever closes it holds it.
        if self.is_open(thread) {
            return Err(ChannelError::ThreadNotEmpty { thread, channel: self.id }.into());
        }
        info!("Thread {} of channel {} is closed by {}", thread, self.id, context.caller_id);
        Ok(true)
    }

    /// Whether `thread` is open, and may be closed on behalf of `context` once those `leaving` have
    /// left it, as `require_closing` asks it of the channel's state - and refused, beside, while an
    /// actor runs in it and takes part (`runs_anyone_in`): asked ahead by a closing that lets them
    /// go first (`procedure::thread::Close`, issue 598), and by `close_thread` itself.
    ///
    /// # Errors
    /// As `require_closing`; `ChannelError::ThreadNotEmpty` if an actor runs in it.
    pub(crate) async fn require_closing(
        &self,
        context: &SecurityContext,
        thread: ThreadId,
        leaving: &[ActorId],
    ) -> Result<bool> {
        let opening = self.thread(thread).and_then(|open| open.opening().cloned());
        let access = self.policies.access_policy();
        let attending = self.attending().await;
        let channel = self.channel();
        let opening = opening.as_ref();
        let access = access.as_ref();
        if !require_closing(access, context, &channel, thread, opening, leaving, &attending).await?
        {
            return Ok(false);
        }
        if self.runs_anyone_in(thread, leaving) {
            return Err(ChannelError::ThreadNotEmpty { thread, channel: self.id }.into());
        }
        Ok(true)
    }

    /// Whether an actor runs in `thread` and takes part in it, its delegate aside, which goes as it
    /// is closed (issue 557), and those `leaving` aside, whom a closing lets go first (issue 598):
    /// what keeps it from being closed, asked as closing is asked and again as `run` closes it,
    /// since it may have drawn someone in meanwhile (issue 602).
    pub(super) fn runs_anyone_in(&self, thread: ThreadId, leaving: &[ActorId]) -> bool {
        let delegate = ActorId::Delegate(thread);
        let actors = self.actors.load();
        actors.iter().any(|(id, actor)| {
            *id != delegate && !leaving.contains(id) && actor.takes_part_in(thread)
        })
    }
}

/// Nothing if `context` may open a thread of `channel` at `origin`, the thread `origin` names open
/// as `open` says - asked by `ChannelLoop::open_thread` as it opens it, and ahead by
/// `procedure::thread::open`, before its founders are taken into the session: first whether they
/// may open one at all (`OpenThread`, asked of `access`); then that a person opens one only at the
/// channel's line (issue 557: a person branches once, deeper threads come from agents); then that
/// the thread `origin` names is open. Whether its message is in that thread is not asked here: a
/// tool opens a thread while the message with its call may still be on its way into the channel,
/// which records it before the thread's opening all the same; of a person, the procedure asks it
/// (`require_origin`, issue 595).
///
/// # Errors
/// `ChannelError::Forbidden`, `NotAtTheLine` or `ThreadNotOpen`.
pub(crate) async fn require_opening(
    access: &dyn AccessPolicy,
    context: &SecurityContext,
    channel: &Channel,
    origin: ThreadOrigin,
    open: bool,
) -> Result<()> {
    let id = channel.id;
    access
        .require(context, ActionType::OpenThread(&channel.security_attributes), |refused| {
            ChannelError::Forbidden { action: "opening a thread in", channel: id, refused }
        })
        .await?;
    if matches!(context.caller_id, ActorId::User(_)) && origin.thread != ThreadId::line(id) {
        return Err(ChannelError::NotAtTheLine { channel: id }.into());
    }
    if !open {
        return Err(ChannelError::ThreadNotOpen { thread: origin.thread, channel: id }.into());
    }
    Ok(())
}

/// That the message a person opens a thread at was said where it is to hang, in the history of
/// `channel` as `histories` keep it, as far as their view of it reaches (issue 595) - but for the
/// reasoning that is an agent's owner's, which a message of nothing else does not hang a thread at
/// (issue 630); asked by `procedure::thread::open` beside `require_opening`, whether the channel
/// runs or not. Not of an agent: a tool opens a thread while the message with its call may still be
/// on its way. A store that cannot be read is logged, and the message not found.
///
/// # Errors
/// `ChannelError::MessageNotFound`.
pub(crate) async fn require_origin(
    histories: &dyn HistoryStore,
    channel: ChannelId,
    context: &SecurityContext,
    origin: ThreadOrigin,
) -> Result<()> {
    let person @ ActorId::User(_) = context.caller_id else { return Ok(()) };
    let reader = Reader::participant(person);
    let said = match histories.said(channel, &reader, origin.message).await {
        Ok(said) => said,
        Err(e) => {
            warn!("Cannot read message {} of channel {}: {}", origin.message, channel, e);
            None
        }
    };
    if !said.is_some_and(|(_, item)| item.thread() == Some(origin.thread)) {
        return Err(ChannelError::MessageNotFound { message: origin.message, channel }.into());
    }
    Ok(())
}

/// Whether `thread` of `channel`, opened as `opening` says - `None` for the line, or a thread not
/// open -, may be closed on behalf of `context` once those `leaving` have left it (issues 557,
/// 598), by who takes part as `attending` says, whether the channel runs or not: of whoever opened
/// it - the same caller - or else whoever may change the channel (`UpdateChannel`, asked of
/// `access`); refused while anyone else the channel lists has a membership there, so that nobody is
/// left in a thread closed. `false`, asking nothing, if it is not open.
///
/// # Errors
/// `ChannelError::Forbidden` if `context` may not close it, `ThreadNotEmpty` if anyone else takes
/// part in it.
pub(crate) async fn require_closing(
    access: &dyn AccessPolicy,
    context: &SecurityContext,
    channel: &Channel,
    thread: ThreadId,
    opening: Option<&Opening>,
    leaving: &[ActorId],
    attending: &HashMap<ActorId, BTreeSet<ThreadId>>,
) -> Result<bool> {
    let Some(opening) = opening else { return Ok(false) };
    if opening.by != context.caller_id {
        let changing = ActionType::update(Channel::KIND, &channel.security_attributes);
        access
            .require(context, changing, |refused| ChannelError::Forbidden {
                action: "closing a thread of",
                channel: channel.id,
                refused,
            })
            .await?;
    }
    let listed = channel.participants.iter().map(|listed| listed.actor_id());
    let taking_part = listed
        .filter(|listed| !leaving.contains(listed))
        .any(|listed| attending.get(&listed).is_some_and(|there| there.contains(&thread)));
    if taking_part {
        return Err(ChannelError::ThreadNotEmpty { thread, channel: channel.id }.into());
    }
    Ok(true)
}

/// Whether `thread` of `channel` draws in `participant`, who takes part in `threads` - the circles
/// of the channel's threads as `circle_of` gives them - and may take part in several threads
/// (`several`) (issue 602): as they may come into it (`require_entering`), and take part in a
/// thread whose circle is open - who takes part in closed circles alone, a sub-agent, stays in
/// them. Whether the channel runs or not.
pub(crate) fn draws_in(
    participant: ActorId,
    thread: ThreadId,
    channel: ChannelId,
    threads: &BTreeSet<ThreadId>,
    circle_of: impl Fn(ThreadId) -> Option<Circle>,
    several: bool,
) -> bool {
    let entering =
        require_entering(threads, participant, thread, channel, circle_of(thread), several);
    entering.is_ok() && threads.iter().any(|there| circle_of(*there) == Some(Circle::Open))
}
