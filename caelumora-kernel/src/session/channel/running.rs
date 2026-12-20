//! The tasks of the actors a channel's `run` runs, with their inboxes (issue 689): started,
//! delivered to, let leave and waited for by `run` alone, whose `JoinSet` they end with (issue
//! 91).

use super::inbox::{Behind, Inbox, InboxReceiver};
use super::STOP_GRACE;
use crate::session::transport::{InMemoryEventSender, OriginEventSender};
use caelumora_api::actor::Actor;
use caelumora_domain::actor::{ActorId, Envelope};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::history::Heard;
use caelumora_security::SecurityContext;
use futures::future;
use std::collections::HashMap;
use std::sync::{Arc, Weak};
use tokio::sync::mpsc::Sender;
use tokio::sync::oneshot;
use tokio::task::{AbortHandle, JoinSet};
use tokio::time;
use tokio_util::task::TaskTracker;
use tracing::{debug, error, info, warn};

/// The tasks of the actors `run` runs, with their inboxes: started, delivered to, let leave and
/// waited for by `run` alone, whose `JoinSet` they end with (issue 91). Apart from the table of
/// the channel's participants (`ChannelLoop::actors`), which says who takes part and is read from
/// anywhere.
pub(super) struct RunningActors {
    /// The channel they run in, as its warnings name it.
    channel_id: ChannelId,
    /// What the actors started send into, to `run`.
    output: Sender<Envelope>,
    /// What an inbox opened behind the history's end reads on from.
    behind: Weak<dyn Behind>,
    /// The actors whose tasks run, leaving or not.
    actors: HashMap<ActorId, RunningActor>,
    /// Their tasks, owned here, so that they end with `run`'s.
    tasks: JoinSet<ActorId>,
}

/// The task of a running actor and its inbox.
struct RunningActor {
    abort_handle: AbortHandle,
    /// What to wait on for the task to end: tracked inside its task, so that one aborted counts as
    /// ended too.
    task: TaskTracker,
    /// Whether it runs with its inbox, or leaves.
    phase: Phase,
    /// Whether it has turns of its own, as it said as its task started (`Actor::turns`).
    has_turns: bool,
    /// Whom `run` answers once its task has ended, with every other actor it was asked to wait for
    /// with it (`end_all`): each answered as the last of them has ended.
    ended: Vec<Arc<Ended>>,
}

/// Where the task of a running actor stands: running with its inbox, or leaving without one.
enum Phase {
    /// Running, delivered to through its inbox.
    Running(Inbox),
    /// Told to leave (issue 262): its inbox closed - nothing is delivered to it, though what it
    /// sends is still taken -, its task still running - the step it was in, its farewell -, and
    /// `run` announcing the removal once the task has ended, as `Leaving` says.
    Leaving(Leaving),
}

/// Whom `run` answers once every actor it was asked to wait for (`end_all`) has ended: held by each
/// of them while its task runs - what it sends until then is routed first -, and answered as the
/// last lets go of it, its task ended by itself or aborted after `STOP_GRACE` (`let_go`); at once
/// if none runs. Never answered if `run` ends first, as no change under way then is.
struct Ended(oneshot::Sender<()>);

impl Ended {
    /// Lets go of `ended`, held by an actor whose task has ended: whoever asked is answered once
    /// the last lets go of it.
    fn let_go(ended: Arc<Self>) {
        if let Some(Ended(carried_out)) = Arc::into_inner(ended) {
            let _ = carried_out.send(());
        }
    }
}

/// How an actor that was told to leave leaves the channel: on whose behalf it was removed, in whose
/// name `run` announces it (issue 262), what it was called as it left, the position from which on
/// nothing was delivered to it (issue 417), and whom `run` answers once it announced it - each who
/// asked for its leave while it was leaving (issue 593).
pub(super) struct Leaving {
    pub(super) remover: SecurityContext,
    pub(super) name: String,
    pub(super) until: Position,
    pub(super) carried_out: Vec<oneshot::Sender<()>>,
}

/// A task that ended: how its actor left, if it was leaving. Whoever waits with `end_all` is
/// answered as the last `TaskEnded` they wait for is dropped, after `run` announced its leave.
pub(super) struct TaskEnded {
    pub(super) id: ActorId,
    pub(super) leaving: Option<Leaving>,
    /// Whom it answers as it is dropped, with the other tasks they wait for.
    ended: Vec<Arc<Ended>>,
}

impl Drop for TaskEnded {
    fn drop(&mut self) {
        for ended in self.ended.drain(..) {
            Ended::let_go(ended);
        }
    }
}

impl RunningActors {
    /// None running yet; what the actors started send goes to `output`, their inboxes behind
    /// `behind`.
    pub(super) fn new(
        channel_id: ChannelId,
        output: Sender<Envelope>,
        behind: Weak<dyn Behind>,
    ) -> Self {
        Self { channel_id, output, behind, actors: HashMap::new(), tasks: JoinSet::new() }
    }

    /// Starts the task of `actor`, its inbox opened with `heard`, the history read up to `end`:
    /// behind if `heard` lies before it, so that the actor reads on from there before what is
    /// delivered from now on (issue 223).
    pub(super) fn start(&mut self, actor: Arc<dyn Actor>, heard: Heard, end: Position) {
        let id = actor.id();
        let has_turns = actor.turns().is_some();
        let behind = Weak::clone(&self.behind);
        let (inbox, actor_rx) =
            Inbox::open(id, actor.event_filter(), actor.takes(), heard, end, behind);
        let actor_rx: Box<InboxReceiver> = Box::new(actor_rx);
        // It sends only in its own name (issue 228).
        let output = Box::new(InMemoryEventSender::new(self.output.clone()));
        let actor_tx = Box::new(OriginEventSender::new(id, output));
        let task = TaskTracker::new();
        // Tracked inside the `JoinSet`'s task: a task that is aborted counts as ended, too.
        let abort_handle = self.tasks.spawn(task.track_future(async move {
            let result = actor.run(actor_rx, actor_tx).await;
            if let Err(e) = result {
                error!("Actor {} stopped with an error: {:#}", actor.id(), e)
            }
            id
        }));
        let phase = Phase::Running(inbox);
        let running = RunningActor { abort_handle, task, phase, has_turns, ended: Vec::new() };
        self.actors.insert(id, running);
    }

    /// Whether the task of `id` runs, leaving or not: whether what it sends still enters.
    pub(super) fn runs(&self, id: ActorId) -> bool {
        self.actors.contains_key(&id)
    }

    /// Whether the actor of `id` was told to leave and its task has not ended.
    pub(super) fn is_leaving(&self, id: ActorId) -> bool {
        self.actors.get(&id).is_some_and(|actor| matches!(actor.phase, Phase::Leaving(_)))
    }

    /// Whether the actor of `id` has turns of its own, leaving or not: as it said as its task
    /// started (`Actor::turns`).
    pub(super) fn has_turns(&self, id: ActorId) -> bool {
        self.actors.get(&id).is_some_and(|actor| actor.has_turns)
    }

    /// Whether what is delivered reaches the actor of `id`: its task runs, and it is not leaving.
    pub(super) fn delivers_to(&self, id: ActorId) -> bool {
        matches!(self.actors.get(&id), Some(RunningActor { phase: Phase::Running(_), .. }))
    }

    /// Delivers each of `deliveries` to its actor; not to one leaving, whose inbox is closed.
    pub(super) fn deliver(&self, deliveries: impl IntoIterator<Item = (ActorId, Envelope)>) {
        for (target_id, envelope) in deliveries {
            if let Some(RunningActor { phase: Phase::Running(inbox), .. }) =
                self.actors.get(&target_id)
            {
                debug!(to = %target_id, "Forwarding {}", envelope.describe());
                inbox.deliver(envelope);
            }
        }
    }

    /// Has the actor of `id` leave as `leaving` says, aborted after `STOP_GRACE`; `leaving` back
    /// if none runs. Its inbox is closed; told to end by whoever lets it go (`Actor::end`), the
    /// actor ends its task itself once its state is stored consistent, and only if it does not - a
    /// tool that hangs - is it aborted. Asked for again while it was leaving, it leaves as asked
    /// last, and whoever asked before is answered with it.
    pub(super) fn leave(&mut self, id: ActorId, mut leaving: Leaving) -> Option<Leaving> {
        let Some(actor) = self.actors.get_mut(&id) else {
            return Some(leaving);
        };
        if let Phase::Leaving(earlier) = &mut actor.phase {
            leaving.carried_out.append(&mut earlier.carried_out);
        }
        // Its inbox, if it ran, dropped: closed.
        actor.phase = Phase::Leaving(leaving);
        let channel = self.channel_id;
        abort_unless_stopped(
            vec![actor.task.clone()],
            vec![actor.abort_handle.clone()],
            format!("Actor {id} did not stop by itself after leaving channel {channel}: aborted"),
        );
        info!("Actor {} is stopping: it left channel {}", id, channel);
        None
    }

    /// Takes the task of `id` out, its inbox closed, without waiting for it: a delegate let go.
    pub(super) fn forget(&mut self, id: ActorId) {
        self.actors.remove(&id);
    }

    /// Has `carried_out` answered once every task running now has ended, aborting the rest after
    /// `STOP_GRACE`: each ends its task itself once its state is stored consistent, and only one
    /// that does not, as a tool that hangs, is aborted. Answered at once if none runs.
    pub(super) fn end_all(&mut self, carried_out: oneshot::Sender<()>) {
        let ended = Arc::new(Ended(carried_out));
        let mut tasks = Vec::with_capacity(self.actors.len());
        let mut aborts = Vec::with_capacity(self.actors.len());
        for actor in self.actors.values_mut() {
            actor.ended.push(Arc::clone(&ended));
            tasks.push(actor.task.clone());
            aborts.push(actor.abort_handle.clone());
        }
        Ended::let_go(ended);
        let warning = format!(
            "Not every actor of channel {} ended by itself: the rest is aborted",
            self.channel_id
        );
        abort_unless_stopped(tasks, aborts, warning);
    }

    /// Takes out the actor of `id` if it is leaving and its task's end not yet seen: one starting
    /// again under its id.
    pub(super) fn take_left(&mut self, id: ActorId) -> Option<TaskEnded> {
        if !self.is_leaving(id) {
            return None;
        }
        self.actors.remove(&id).map(|actor| actor.ended(id))
    }

    /// The next task that ended, taken out; pending while none runs. A task taken out before
    /// (`forget`) is passed over.
    pub(super) async fn next_ended(&mut self) -> TaskEnded {
        loop {
            let Some(ended) = self.tasks.join_next_with_id().await else {
                return future::pending().await;
            };
            let task = match &ended {
                Ok((task, _)) => *task,
                Err(e) => e.id(),
            };
            let found = self.actors.iter().find(|(_, actor)| actor.abort_handle.id() == task);
            if let Some(id) = found.map(|(id, _)| *id) {
                if let Some(actor) = self.actors.remove(&id) {
                    return actor.ended(id);
                }
            }
        }
    }
}

impl RunningActor {
    /// That its task, of the actor `id`, has ended.
    fn ended(self, id: ActorId) -> TaskEnded {
        let leaving = match self.phase {
            Phase::Leaving(leaving) => Some(leaving),
            Phase::Running(_) => None,
        };
        TaskEnded { id, leaving, ended: self.ended }
    }
}

/// How the tests of the channel count the tasks it started, past what `run` asks of the part.
#[cfg(test)]
impl RunningActors {
    /// How many tasks it holds whose end it has not seen: those taken out (`forget`) among them.
    pub(super) fn tasks(&self) -> usize {
        self.tasks.len()
    }
}

/// Aborts the tasks `aborts` names unless those `tasks` track have ended by themselves within
/// `STOP_GRACE` (`stopped`), logging `warning` then: for actors told to leave or to stop, which
/// `run` keeps routing meanwhile.
fn abort_unless_stopped(tasks: Vec<TaskTracker>, aborts: Vec<AbortHandle>, warning: String) {
    tokio::spawn(async move {
        if !stopped(&tasks).await {
            warn!("{warning}");
            for abort in aborts {
                abort.abort();
            }
        }
    });
}

/// Waits until the tasks `tasks` track have ended, at most `STOP_GRACE`, and returns whether they
/// did (issue 187).
async fn stopped(tasks: &[TaskTracker]) -> bool {
    for task in tasks {
        task.close();
    }
    time::timeout(STOP_GRACE, future::join_all(tasks.iter().map(TaskTracker::wait))).await.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::channel::testing::{Listener, Told};
    use crate::session::channel::ChannelLoop;
    use crate::testing::StandIn;
    use caelumora_domain::actor::{ActorEvent, ActorState, EventContext};
    use caelumora_domain::agent::AgentId;
    use std::time::Duration;
    use tokio::sync::mpsc;

    /// What the test holds of an actor it started: its id, what is delivered to it and how it is
    /// told to end its task.
    struct Started {
        id: ActorId,
        told: Told,
    }

    /// Nothing running, in a channel of its own; what the actors send goes nowhere.
    fn none() -> RunningActors {
        let (output, _) = mpsc::channel(10);
        RunningActors::new(ChannelId::new(), output, Weak::<ChannelLoop>::new())
    }

    /// An actor started among `running`, which `hangs` or not (`Listener`).
    fn started(running: &mut RunningActors, hangs: bool) -> Started {
        let id = ActorId::Agent(AgentId::new());
        let (actor, told) = Listener::new(id);
        let actor = if hangs { actor.hanging() } else { actor };
        running.start(Arc::new(actor), Heard::default(), Position::START);
        Started { id, told }
    }

    /// A leave on behalf of nobody in particular, answering `carried_out`.
    fn leaving(carried_out: Vec<oneshot::Sender<()>>) -> Leaving {
        let remover = SecurityContext::system();
        Leaving { remover, name: "listener".to_string(), until: Position::START, carried_out }
    }

    fn said() -> Envelope {
        Envelope::new(EventContext::default(), ActorEvent::WakeupRequested)
    }

    /// The next task that ends among `running`, within a second.
    async fn next_ended(running: &mut RunningActors) -> TaskEnded {
        time::timeout(Duration::from_secs(1), running.next_ended()).await.expect("a task ends")
    }

    #[tokio::test]
    async fn a_started_actor_is_delivered_to_until_its_task_ends() {
        let mut running = none();
        let mut it = started(&mut running, false);
        assert!(running.runs(it.id) && !running.is_leaving(it.id), "it runs, not leaving");
        assert!(running.delivers_to(it.id), "delivered to");

        running.deliver([(it.id, said()), (ActorId::Agent(AgentId::new()), said())]);
        let delivered = time::timeout(Duration::from_secs(1), it.told.delivered.recv()).await;
        assert!(matches!(delivered, Ok(Some(_))), "delivered to it; to one that runs not, nothing");

        it.told.stop();
        let ended = next_ended(&mut running).await;
        assert!(ended.id == it.id && ended.leaving.is_none(), "it ended, not leaving");
        assert!(!running.runs(it.id), "and runs no longer");
        assert!(!running.delivers_to(it.id), "nor is delivered to");
    }

    #[tokio::test]
    async fn an_actor_leaving_runs_on_without_an_inbox_until_its_task_ends() {
        let mut running = none();
        let nobody = ActorId::Agent(AgentId::new());
        assert!(running.leave(nobody, leaving(Vec::new())).is_some(), "none runs: handed back");
        let (first, _) = oneshot::channel();
        let (again, _) = oneshot::channel();
        let mut it = started(&mut running, false);

        assert!(running.leave(it.id, leaving(vec![first])).is_none(), "it leaves");
        assert!(running.runs(it.id) && running.is_leaving(it.id), "running on, leaving");
        assert!(!running.delivers_to(it.id), "delivered to no longer");
        running.deliver([(it.id, said())]);
        assert!(running.leave(it.id, leaving(vec![again])).is_none(), "asked again");

        let mut ended = next_ended(&mut running).await;
        assert_eq!(ended.id, it.id, "its inbox closed, it ended by itself");
        let left = ended.leaving.take().expect("as it left");
        assert_eq!(left.carried_out.len(), 2, "whoever asked, both");
        assert!(
            it.told.delivered.try_recv().is_err(),
            "nothing delivered to it once it was leaving"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_actor_that_does_not_end_as_it_leaves_is_aborted_after_the_grace() {
        let mut running = none();
        let it = started(&mut running, true);
        assert!(running.leave(it.id, leaving(Vec::new())).is_none(), "it leaves");

        let ended = time::timeout(STOP_GRACE * 2, running.next_ended()).await;
        let ended = ended.expect("aborted after the grace");
        assert!(ended.id == it.id && ended.leaving.is_some(), "it, as it left");
    }

    #[tokio::test]
    async fn a_task_taken_out_is_passed_over_as_it_ends() {
        let mut running = none();
        let (forgotten, other) = (started(&mut running, false), started(&mut running, false));
        running.forget(forgotten.id);
        assert!(!running.runs(forgotten.id), "taken out");

        forgotten.told.stop();
        other.told.stop();
        assert_eq!(next_ended(&mut running).await.id, other.id, "the other alone");
        let more = time::timeout(Duration::from_millis(50), running.next_ended()).await;
        assert!(more.is_err(), "none runs: pending");
    }

    #[tokio::test]
    async fn ending_all_is_answered_once_the_last_of_their_ends_is_dropped() {
        let mut running = none();
        let (carried_out, mut answered) = oneshot::channel();
        running.end_all(carried_out);
        assert!(answered.try_recv().is_ok(), "none runs: at once");

        let (one, two) = (started(&mut running, false), started(&mut running, false));
        let (carried_out, mut answered) = oneshot::channel();
        running.end_all(carried_out);
        one.told.stop();
        two.told.stop();
        let first = next_ended(&mut running).await;
        let second = next_ended(&mut running).await;
        assert!(answered.try_recv().is_err(), "not while their ends are being taken in");
        drop(first);
        assert!(answered.try_recv().is_err(), "nor before the last");
        drop(second);
        assert!(answered.try_recv().is_ok(), "once the last is dropped");
    }

    #[tokio::test]
    async fn whether_an_actor_has_turns_is_as_it_said_as_it_started_also_as_it_leaves() {
        let mut running = none();
        let without = started(&mut running, false);
        assert!(!running.has_turns(without.id), "an actor without turns");
        let id = ActorId::Agent(AgentId::new());
        let with = StandIn::new(id, "agent", ActorState::Idle);
        running.start(Arc::new(with), Heard::default(), Position::START);
        assert!(running.has_turns(id), "one with turns");

        assert!(running.leave(id, leaving(Vec::new())).is_none(), "it leaves");
        assert!(running.has_turns(id), "leaving, it still has them: what it sends still enters");
        assert!(!running.has_turns(ActorId::Agent(AgentId::new())), "one that runs not");
    }

    #[tokio::test]
    async fn only_an_actor_leaving_is_taken_out_as_left() {
        let mut running = none();
        let other = started(&mut running, false);
        let it = started(&mut running, false);
        assert!(running.take_left(it.id).is_none(), "not leaving: left where it is");
        assert!(running.runs(it.id), "running on");

        assert!(running.leave(it.id, leaving(Vec::new())).is_none(), "it leaves");
        let left = running.take_left(it.id).expect("leaving");
        assert!(left.id == it.id && left.leaving.is_some(), "as it left");
        assert!(!running.runs(it.id), "taken out");

        other.told.stop();
        assert_eq!(next_ended(&mut running).await.id, other.id, "its task's end passed over");
    }
}
