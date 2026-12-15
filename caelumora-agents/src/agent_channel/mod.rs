//! An agent's part of one channel (issue 653): its `AgentChannel` - its state there, as the domain
//! stores it (`AgentChannelState`), and the rules by which it is kept -, and what it knows on a
//! branch (`Known`).

mod known;
#[cfg(test)]
mod tests;

pub(crate) use known::Known;

use caelumora_api::runtime::ActorRuntime;
use caelumora_domain::actor::{ActorEvent, ActorId, Envelope, RetryRefused};
use caelumora_domain::agent::{
    AgentChannelState, AgentId, AgentThreadState, Batch, BatchTaken, Branch, BranchReplacement,
    Taking, ToAnswer,
};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::{ThreadId, ThreadOrigin};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{
    ContextRef, ContextResolver, KnowledgeRef, KnowledgeSource, PromptAt, PromptRef,
};
use caelumora_domain::course::{AfterStep, Course, ToolStep, UnrunResults};
use caelumora_domain::digest::Digest;
use caelumora_domain::external_agent::RemoteState;
use caelumora_domain::history::Heard;
use caelumora_domain::message::{executed_calls, Message, MessageId, MessageRole, TokenUsage};
use caelumora_domain::prompt_catalogue::PromptCatalogue;
use caelumora_domain::store::StoreResult;
use caelumora_domain::tool::ToolSet;
use caelumora_domain::transcript::{as_they_stand, parts_as_given, GivenSource, TranscriptEntry};
use caelumora_domain::turn::{GivenUpReason, TurnState};
use caelumora_domain::work::{TurnId, Work};
use chrono::Utc;
use known::alike;
use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::sync::Arc;
use tracing::warn;

/// An agent's part of one channel (issue 653): its state there, as the domain stores it, and the
/// rules by which it is kept - the threads it takes part in, its turns, and how what it hears,
/// says and is given is recorded -, with what it recorded to tell the channel. The one owner of
/// the agent's state in its channel, of either kind of agent: its actor loads the state into it
/// and stores it from it (`ActorRuntime::load_channel_state`, `store_channel_state`).
#[derive(Debug, Clone, Default)]
pub struct AgentChannel {
    state: AgentChannelState,
    /// What the agent recorded that its channel is to be told of (issue 417), each with the thread
    /// whose branch it was recorded on, where it is told (issue 602): what it was given to read,
    /// where it stopped reading a part given (issue 537), a compaction of its context - for the
    /// channel's history to hold what the agent saw where it saw it. Taken by its actor after every
    /// step and sent (`take_told`); not stored: one cut off by a crash is in the transcript alone.
    to_tell: Vec<(ThreadId, ActorEvent)>,
}

impl AgentChannel {
    /// The agent's part of a channel whose state was loaded as `state`, with nothing to tell yet.
    pub fn new(state: AgentChannelState) -> Self {
        Self { state, to_tell: Vec::new() }
    }

    /// Its state, as the domain stores it and the kernel reads it: what is stored of it, and what
    /// reads it - its record, its turns.
    pub fn state(&self) -> &AgentChannelState {
        &self.state
    }

    /// Stores its state through `runtime` (`ActorRuntime::store_channel_state`): what was stored
    /// is marked so, and what its history holds before its window is let go.
    ///
    /// # Errors
    /// If it cannot be stored; nothing is let go then.
    pub(crate) async fn store(&mut self, runtime: &dyn ActorRuntime) -> StoreResult<()> {
        runtime.store_channel_state(&mut self.state).await
    }

    /// Records that it took in its channel's history up to `heard` (issue 223).
    pub(crate) fn catch_up_to(&mut self, heard: Heard) {
        self.state.heard = heard;
    }

    /// Holds `asked`, what it was asked, to answer it later (`Batch::hold`, issue 645).
    pub(crate) fn hold_asked(&mut self, asked: ToAnswer) {
        self.state.batch.hold(asked);
    }

    /// What it answers now of `taken` and of what it holds, the threads of `waiting` waiting
    /// (`Batch::take`).
    pub(crate) fn take_asked(&mut self, taken: BatchTaken, waiting: &BTreeSet<ThreadId>) -> Taking {
        self.state.batch.take(taken, waiting)
    }

    /// What an external agent keeps of the remote side (issue 179), to change it by its own rules.
    pub(crate) fn remote_mut(&mut self) -> &mut RemoteState {
        &mut self.state.remote
    }

    /// The agent falls asleep (issue 602): once the turn that ends in sleep is taken over.
    pub(crate) fn sleep(&mut self) {
        self.state.asleep = true;
    }

    /// Wakes the agent; `true` if it slept.
    pub(crate) fn wake(&mut self) -> bool {
        mem::take(&mut self.state.asleep)
    }

    /// Takes in that it left its channel: gone, it sleeps no more and answers nothing it was
    /// asked - a participant that joins again opens awake, asked nothing.
    pub(crate) fn left(&mut self) {
        self.state.asleep = false;
        self.state.batch = Batch::default();
    }

    /// The agent's part of `thread`, to change it; begun empty if it has none yet.
    pub(crate) fn thread_mut(&mut self, thread: ThreadId) -> &mut AgentThreadState {
        self.state.threads.entry(thread).or_default()
    }

    /// The threads it holds a part or a branch of (issue 602).
    pub(crate) fn threads_held(&self) -> BTreeSet<ThreadId> {
        self.state.threads.keys().copied().chain(self.state.record.transcript.threads()).collect()
    }

    /// Takes in that it was taken into `thread` (issue 602), in the membership `membership` (issue
    /// 659): its branch there, new to it, begins as its branch of the thread `thread` hangs at
    /// stood at `origin`'s message, forked (`Transcript::fork`), or at the root without such a
    /// branch - or for the line, which hangs nowhere; a thread it holds already keeps its branch.
    /// Its part there belongs to that membership from then on. `None` - a join it took in without
    /// the position it was recorded at, which every join recorded carries - leaves the part's
    /// membership as it was.
    pub(crate) fn join_thread(
        &mut self,
        thread: ThreadId,
        origin: Option<ThreadOrigin>,
        membership: Option<Position>,
    ) {
        if !self.threads_held().contains(&thread) {
            if let Some(origin) = origin {
                self.state.record.transcript.fork(thread, origin);
            }
        }
        if let Some(membership) = membership {
            self.thread_mut(thread).membership = Some(membership);
        }
    }

    /// The threads it holds whose part belongs to another membership than its participant has
    /// there now, `now` (`ActorRuntime::memberships`), or to none it took in (issue 659), each with
    /// the membership there now - none where it takes part no longer: it was let go from them, or
    /// let go and taken in again, since what it stored there began, and work under way there is not
    /// to be resumed.
    pub(crate) fn stale_threads(
        &self,
        now: &BTreeMap<ThreadId, Position>,
    ) -> Vec<(ThreadId, Option<Position>)> {
        let membership =
            |thread: ThreadId| self.state.thread(thread).and_then(|part| part.membership);
        let held =
            self.threads_held().into_iter().map(|thread| (thread, now.get(&thread).copied()));
        held.filter(|(thread, now)| now.is_none() || membership(*thread) != *now).collect()
    }

    /// Renews its parts of the `stale` threads (`stale_threads`, issue 659), whose membership
    /// ended or changed since what it stored there began, as taking in the leave or the join it
    /// missed would have: a thread it was let go from it leaves (`leave_thread`); in another
    /// membership its part keeps its branch and belongs to the new one (`join_thread`), and what it
    /// was asked there before is let go (`Batch::let_go`, issue 645). What was under way there is
    /// given up before.
    pub(crate) fn renew_memberships(&mut self, stale: &[(ThreadId, Option<Position>)]) {
        for (thread, now) in stale.iter().copied() {
            match now {
                Some(now) => {
                    self.state.batch.let_go(thread);
                    self.join_thread(thread, None, Some(now));
                }
                None => self.leave_thread(thread),
            }
        }
    }

    /// Takes in that it was let go from `thread` (issue 602): its part and its branch there go,
    /// and what it was asked there and is yet to answer (`Batch::let_go`) - what it held stays in
    /// its store, what its calls there used with it.
    pub(crate) fn leave_thread(&mut self, thread: ThreadId) {
        self.state.threads.remove(&thread);
        self.state.batch.let_go(thread);
        self.start_anew(thread);
    }

    /// Begins the branch of `thread` anew, the one before kept (`Transcript::start_anew`): the
    /// remote side of an external agent was sent all of it with its call (issue 205), or the agent
    /// left the thread. Returns the new branch's head.
    pub(crate) fn start_anew(&mut self, thread: ThreadId) -> Option<Digest> {
        self.state.record.transcript.start_anew(thread)
    }

    /// The branch of `thread` in its transcript, as `work` of the agent `agent` reads it, its
    /// notices worded by `catalogue` (issue 667): what an activity of the work works on.
    pub(crate) fn branch<'a>(
        &'a self,
        thread: ThreadId,
        work: &'a Work,
        agent: AgentId,
        catalogue: &'a Arc<PromptCatalogue>,
    ) -> Branch<'a> {
        Branch::new(&self.state, thread, work, ActorId::Agent(agent), catalogue)
    }

    /// As `turn`, to change it.
    pub(crate) fn turn_mut(&mut self, thread: ThreadId) -> Option<&mut TurnState> {
        self.state.threads.get_mut(&thread).and_then(|part| part.turn.as_mut())
    }

    /// The thread of the turn under way whose id is `turn`, if one is.
    pub(crate) fn thread_of(&self, turn: TurnId) -> Option<ThreadId> {
        let of = |(thread, part): (&ThreadId, &AgentThreadState)| {
            part.turn.as_ref().filter(|under_way| under_way.work.turn_id == turn).map(|_| *thread)
        };
        self.state.threads.iter().find_map(of)
    }

    /// The thread of the turn the agent goes on with as it resumes (issue 75): the first stored
    /// under way that goes on by itself (`AgentThreadState::has_work_under_way`) - one at a time
    /// (issue 557) -, while it sleeps none but a person's call (issue 645), which it carries out
    /// asleep: it takes no answer up before it is woken. Every other turn waits.
    pub(crate) fn resumes_in(&self) -> Option<ThreadId> {
        let goes_on = |(thread, part): (&ThreadId, &AgentThreadState)| {
            part.has_work_under_way().then_some(*thread)
        };
        let awake = |(thread, _): &(&ThreadId, &AgentThreadState)| self.goes_on_in(**thread);
        self.state.threads.iter().filter(awake).find_map(goes_on)
    }

    /// Whether a turn of `thread` may go on as the agent stands: awake, any; asleep, a person's
    /// call alone, which it carries out asleep (issue 645) - it takes no answer up before it is
    /// woken.
    pub(crate) fn goes_on_in(&self, thread: ThreadId) -> bool {
        !self.state.asleep || self.state.turn(thread).is_some_and(TurnState::is_call)
    }

    /// Makes a loaded state fit to run from (issue 75): its part of every thread
    /// (`AgentThreadState::prepare_resume`), each answering a call left without its result by what
    /// `unrun` makes of its turn. Returns how many calls were answered so.
    pub(crate) fn prepare_resume(&mut self, unrun: impl Fn(&TurnState) -> UnrunResults) -> usize {
        self.state.threads.values_mut().map(|part| part.prepare_resume(&unrun)).sum()
    }

    /// Takes in what it perceived of what others said (issues 196, 206), the same for both kinds of
    /// agent - what passed its perceive processors - onto the branch of `thread`, which a turn
    /// under way there has then seen (issue 168), their attachments numbered (issue 282). What was
    /// offered to it is in its channel's history. It stands at `last`, the last message it heard,
    /// whatever its processors let pass (`AgentChannelState::last_message`).
    pub(crate) fn perceive(
        &mut self,
        thread: ThreadId,
        last: MessageId,
        mut perceived: Vec<Message>,
    ) {
        self.state.last_message = Some(last);
        perceived.iter_mut().for_each(|message| self.state.record.attachments.number(message));
        self.state.record.transcript.extend(thread, perceived.clone());
        // A turn under way in the thread has seen it, and its next message
        // is produced from the transcript with it (issue 260).
        if let Some(turn) = self.turn_mut(thread) {
            perceived.iter().for_each(|m| turn.work.see_message(m));
        }
        self.move_to_head(thread);
    }

    /// Takes in `modified`, a change of a message it heard or said, into its
    /// transcript (`Transcript::modify`), the attachments it adds numbered
    /// (issue 282) - one it keeps keeps its number -, if the transcript
    /// takes it: what it does not take is given no number. `false` as for
    /// `Transcript::modify`.
    pub(crate) fn modify(&mut self, mut modified: Message) -> bool {
        if !self.state.record.transcript.takes(&modified) {
            return false;
        }
        self.state.record.attachments.number(&mut modified);
        self.record_change(TranscriptEntry::Modified { message: modified })
    }

    /// Records `change` - a modification, a taking back or a reclassification of a message, of the
    /// whole channel - on every branch that holds the message (`Transcript::holding`): at once,
    /// but on the branch of a turn whose step's calls have no results yet - one set aside, waiting
    /// for a person (issue 602) - after the step's tool message, since nothing may stand between
    /// calls and their results. `false`, and nothing is recorded, if no branch holds it.
    pub(crate) fn record_change(&mut self, change: TranscriptEntry) -> bool {
        let holding = self.state.record.transcript.holding(&change);
        for &thread in &holding {
            match self.in_step(thread) {
                Some(step) => step.put_aside(AfterStep::Noted { entry: change.clone() }),
                None => self.state.record.transcript.record_change(thread, change.clone()),
            }
        }
        !holding.is_empty()
    }

    /// Takes note of `announced`, which the agent is told of rather than hears - who joined or left
    /// (issue 408) -, the same for both kinds of agent: into the branch of the thread it happened
    /// in, where its model is told of it (`TranscriptEntry::of_announced`). A turn under way there
    /// has seen it, as what is heard (`perceive`). Any other event is not noted.
    ///
    /// While the calls of a step of that turn run, it is put aside and written after the step's
    /// tool message, as what the turn is given (`given`, issue 482).
    pub(crate) fn note_announced(&mut self, announced: &Envelope) {
        let thread = announced.context.thread_id;
        let Some(told) = TranscriptEntry::of_announced(announced) else {
            warn!("An event that is not announced was to be noted");
            return;
        };
        if let Some(step) = self.in_step(thread) {
            step.put_aside(AfterStep::Noted { entry: told });
            return;
        }
        self.note(thread, told);
    }

    /// Records `told`, who joined or left or a change of a message put aside after a step, into
    /// the branch of `thread`, and moves the turn under way there, if any, on past it.
    fn note(&mut self, thread: ThreadId, told: TranscriptEntry) {
        if told.changed().is_some() {
            self.state.record.transcript.record_change(thread, told);
        } else {
            self.state.record.transcript.record(thread, told);
        }
        self.move_to_head(thread);
    }

    /// Records `message`, said by the turn under way in `thread` (issues 136, 260): the
    /// turn's from now on (`Message::turn_id`, issue 235), whoever built it,
    /// into the branch of `thread`, and into the turn's answer unless it is a step
    /// (`TurnState::answer`), and the context moved on past it. Kept as it
    /// is said, so that nothing of it waits for the turn's end. Once it ends
    /// a step - its calls have their results -, what came to the turn while
    /// they ran follows it (`write_after_step`). Returns the message
    /// as the agent sends it: with what it was produced from - the turn's
    /// context as it stood, its frame kept once by digest (issue 426) - for
    /// its channel's history to hold (issue 417); its attachments numbered
    /// on the transcript's copy alone (issue 282).
    /// Between turns, which says nothing, it is recorded as heard would be,
    /// without a context.
    pub(crate) fn said(&mut self, thread: ThreadId, mut message: Message) -> Message {
        let part = self.thread_mut(thread);
        if let Some(measures) = &message.measures {
            part.used = TokenUsage::counted(part.used, measures);
        }
        if let Some(turn) = &part.turn {
            message.turn_id = Some(turn.work.turn_id);
        }
        self.state.last_message = Some(message.id);
        let mut numbered = message.clone();
        self.state.record.attachments.number(&mut numbered);
        self.state.record.transcript.push(thread, numbered);
        let Some(turn) = self.turn_mut(thread) else {
            tracing::warn!("A message was said by an agent without a turn under way");
            return message;
        };
        let context = turn.work.context.clone();
        if !message.internal {
            turn.answer.push(message.clone());
        }
        self.move_to_head(thread);
        self.produced_from(message, &context)
    }

    /// `message` as it is sent, with what it was produced from (issue 417): `context`, its frame
    /// kept once by digest (issue 426) - what a turn said, and what came of an external agent's
    /// call.
    pub(crate) fn produced_from(&mut self, message: Message, context: &ContextRef) -> Message {
        let frame = self.state.record.keep_frame(&context.frame);
        message.produced_from_context(context.transcript, frame)
    }

    /// Keeps the text of a prompt part once by digest (`AgentChannelRecord::keep_prompt`), given
    /// in `role` at `at`, its text classified `classification`; returns what names it.
    pub(crate) fn keep_prompt(
        &mut self,
        role: MessageRole,
        text: String,
        at: PromptAt,
        classification: Option<Classification>,
    ) -> PromptRef {
        self.state.record.keep_prompt(role, text, at, classification)
    }

    /// Records `notice`, telling the remote agent of an external agent of a change of a message
    /// on the branch of `thread` (issue 236): a notice of the same message not given yet - on the
    /// branch still, which begins anew with every call - is changed to it, keeping its id; else
    /// it goes onto the branch.
    pub(crate) fn give_notice(&mut self, thread: ThreadId, mut notice: Message) {
        let messages = self.state.record.transcript.messages(thread);
        let pending =
            messages.iter().find(|m| m.notice_of.is_some() && m.notice_of == notice.notice_of);
        match pending {
            Some(pending) => {
                notice.id = pending.id;
                self.modify(notice);
            }
            None => {
                self.state.record.transcript.push(thread, notice);
            }
        }
    }

    /// Records `message`, given to the agent to read in the turn under way in `thread` (issue 22) -
    /// a skill loaded for it - as the knowledge `knowledge`, if it is knowledge (issue 389): the
    /// turn's from now on (`Message::turn_id`), into the branch of `thread` as what it was given
    /// (`TranscriptEntry::Given`, issue 16), for its channel to be told as given
    /// (`ActorEvent::MessageGiven`, issue 417) - the agent did not produce it -, the knowledge
    /// recorded with the turn, and the turn's context moved on past it, so that what the turn says
    /// next is produced from it. Not published: it is what the agent read, not what it said.
    /// Between turns it is recorded as heard would be, still as given.
    ///
    /// Knowledge given already (`given_already`) is not given a second time (issue
    /// 541): the model has it before it. Its knowledge is recorded with the turn all the same, and
    /// `false` answered; `true` where it is given. What is no knowledge is always given.
    ///
    /// While the calls of a step run, it is put aside and written after the step's tool message
    /// (`ToolStep::after_step`, issue 389): what a call gives is taken over as it ends, and nothing
    /// stands between the calls and their results, which the models refuse. Knowledge put aside
    /// twice is given once, after the step.
    pub(crate) fn given(
        &mut self,
        thread: ThreadId,
        message: Message,
        knowledge: Option<KnowledgeRef>,
    ) -> bool {
        let stands =
            knowledge.as_ref().is_some_and(|k| self.given_already(thread, &message, &k.source));
        if let Some(step) = self.in_step(thread) {
            step.put_aside(AfterStep::Given { message, knowledge });
            return !stands;
        }
        let source =
            knowledge.as_ref().map(|knowledge| GivenSource::Knowledge(knowledge.source.clone()));
        if let (Some(turn), Some(knowledge)) = (self.turn_mut(thread), knowledge) {
            turn.work.record_knowledge(knowledge);
        }
        if !stands {
            self.give_as(thread, message, source);
        }
        !stands
    }

    /// Records `message`, a brief delegated to the agent in `thread` (issues 557, 619), as given
    /// (`GivenSource::Brief`), as `given` records what is no knowledge - put aside while the calls
    /// of a step run. A delegation gives its next brief only once the turn answering the one
    /// before has ended, so no brief is known to come during a step; it is put aside all the same,
    /// since nothing may stand between calls and their results.
    pub(crate) fn given_brief(&mut self, thread: ThreadId, message: Message) {
        match self.in_step(thread) {
            Some(step) => step.put_aside(AfterStep::Brief { message }),
            None => self.give_as(thread, message, Some(GivenSource::Brief)),
        }
    }

    /// The tool step of the turn under way in `thread`, until it is collected: what comes to the
    /// turn is put aside to be written after the step's tool message (`ToolStep::after_step`,
    /// issue 389).
    fn in_step(&mut self, thread: ThreadId) -> Option<&mut ToolStep> {
        self.turn_mut(thread)?.tool_step_mut()
    }

    /// Writes what came to the turn under way in `thread` while the calls of its step ran -
    /// `after_step`, taken out of the step as it was collected -, after the step's tool message:
    /// what it was given (`given`, issue 389), a brief (`given_brief`), who joined or left
    /// (`note_announced`, issue 482) and a change of a message (`record_change`, issue 602).
    pub(crate) fn write_after_step(&mut self, thread: ThreadId, after_step: Vec<AfterStep>) {
        for put_aside in after_step {
            match put_aside {
                AfterStep::Given { message, knowledge } => {
                    self.given(thread, message, knowledge);
                }
                AfterStep::Brief { message } => self.given_brief(thread, message),
                AfterStep::Noted { entry } => self.note(thread, entry),
            }
        }
    }

    /// What the agent knows on the branch of `thread` (`Known`, issue 667): what it was given and
    /// what it holds whole, as its model sees it.
    pub(crate) fn known(&self, thread: ThreadId) -> Known {
        Known::of(self.state.record.transcript.entries(thread))
    }

    /// Whether `message`, giving the knowledge `source`, is given already on the branch of
    /// `thread`, or put aside by the turn under way there (`Known::given_already`, issue 541).
    pub(crate) fn given_already(
        &self,
        thread: ThreadId,
        message: &Message,
        source: &KnowledgeSource,
    ) -> bool {
        self.known(thread).given_already(self.state.turn(thread), message, source)
    }

    /// Makes `parts` - each the id of a prompt component and the message of its part - what
    /// stands of the parts of prompt components on the branch of `thread`, as the model is
    /// given them (`parts_as_given`), at the start of the turn under way there (issue 537). A part
    /// stands where its component's message stands with the same text and classification: it
    /// stays where it is. One that changed or is new is given (`TranscriptEntry::Given`, as `given`
    /// gives). One that stands and whose component has none like it now - it changed, it holds
    /// nothing, its component failed open, or the agent's personality no longer has the
    /// component - is taken back (`TranscriptEntry::Revoked`), so that the model is never given
    /// what no longer holds, for its channel to be told as withdrawn
    /// (`ActorEvent::MessageWithdrawn`).
    pub(crate) fn give_parts(&mut self, thread: ThreadId, parts: Vec<(String, Message)>) {
        let standing: Vec<(String, Message)> =
            parts_as_given(self.state.record.transcript.entries(thread))
                .into_iter()
                .filter_map(|(node, message)| Some((node.entry.part_of()?.to_string(), message)))
                .collect();
        let among = |(component, message): &(String, Message), others: &[(String, Message)]| {
            others.iter().any(|(c, other)| c == component && alike(message, other))
        };
        let at = Utc::now();
        for stood in &standing {
            if !among(stood, &parts)
                && self.record_change(TranscriptEntry::Revoked { message: stood.1.id, at })
            {
                let withdrawn = ActorEvent::MessageWithdrawn { message: stood.1.id, at };
                self.to_tell.push((thread, withdrawn));
            }
        }
        for part in parts {
            if !among(&part, &standing) {
                let (component, message) = part;
                self.give_as(thread, message, Some(GivenSource::Part(component)));
            }
        }
        // Moved on also where it was only taken back.
        self.move_to_head(thread);
    }

    /// Records `message`, given to the agent as `source`, as `given` describes: the turn's, seen
    /// by it, into the transcript, for the channel to be told.
    fn give_as(&mut self, thread: ThreadId, mut message: Message, source: Option<GivenSource>) {
        if let Some(turn) = self.turn_mut(thread) {
            message.turn_id = Some(turn.work.turn_id);
            turn.work.see_message(&message);
        }
        self.state.record.transcript.give(thread, message.clone(), source);
        self.state.last_message = Some(message.id);
        self.to_tell.push((thread, ActorEvent::MessageGiven { message }));
        self.move_to_head(thread);
    }

    /// Moves the context of the turn under way in `thread`, if any, on to the head of the
    /// thread's branch (issue 260): what the turn produces next is produced from all its branch
    /// holds. The one place a rule moves it, after it recorded on the branch.
    fn move_to_head(&mut self, thread: ThreadId) {
        let head = self.state.record.transcript.digest(thread);
        if let Some(turn) = self.turn_mut(thread) {
            turn.work.context.transcript = head;
        }
    }

    /// Replaces the context of the turn under way in `thread` of `actor` - the agent whose state
    /// this is - (issue 16): the branch of `thread` begins anew with the messages of
    /// `replacement` - what stands for the older messages: a summary, the skills given again, each
    /// given to read with the knowledge it is, if it is one -, what it carries over that stands
    /// before the entries kept - the parts of prompt components and the brief under way
    /// (`Transcript::carried_over`, issues 537, 622) -, and the entries of its branch from its
    /// `keep_from` on - `None`: none - as they stand (`Transcript::compact`). The turn's context
    /// moves to the new head, and the history records the compaction (`ContextCompacted`),
    /// then the replacement as messages the agent was given. Returns the heads of the transcript
    /// before and after.
    ///
    /// The calls of its model that wrote the replacement are counted (issue 514): those whose
    /// measures a message of the replacement carries, and its `further_calls`, whose answers stand
    /// in no message.
    ///
    /// Nothing is removed: every reference recorded before resolves to what it did. The replacement
    /// is seen by the turn; whose it is (`Message::turn_id`) is the caller's to say (issue 284).
    /// The prompt parts the turn placed after an entry are carried over (issue 284) to where the
    /// entry stands on the new branch: one after an entry kept, or after one carried over, follows
    /// its copy, one after an entry replaced follows the replacement.
    ///
    /// How full the new branch is, it estimates as the model is given it,
    /// its notices worded by `catalogue`.
    ///
    /// `None`, and nothing changes, without a turn under way, or if the
    /// transcript is not compacted (`Transcript::compact`).
    pub(crate) fn compact(
        &mut self,
        thread: ThreadId,
        actor: ActorId,
        replacement: BranchReplacement,
        catalogue: &Arc<PromptCatalogue>,
    ) -> Option<(Digest, Digest)> {
        let BranchReplacement { messages: replacement, further_calls, keep_from } = replacement;
        let part = self.state.threads.get_mut(&thread)?;
        let turn = part.turn.as_mut()?;
        // A compaction comes before a call of the model, or is the one call of a person's call
        // turn (issue 645), whose step holds no other call: what is put aside to be given during a
        // step (issue 389) waits in the step, and is written after the replacement.
        debug_assert!(turn.tool_step().is_none_or(|step| step.calls().len() == 1));
        let from = self.state.record.transcript.digest(thread)?;
        let given = replacement
            .iter()
            .map(|(message, knowledge)| {
                let source = knowledge.as_ref().map(|knowledge| knowledge.source.clone());
                (message.clone(), source.map(GivenSource::Knowledge))
            })
            .collect();
        let moved = self.state.record.transcript.compact(thread, given, keep_from)?;
        let to = self.state.record.transcript.digest(thread)?;
        let compacted = ActorEvent::ContextCompacted { turn_id: turn.work.turn_id, from, to };
        self.to_tell.push((thread, compacted));
        for (message, knowledge) in replacement {
            turn.work.see_message(&message);
            if let Some(measures) = &message.measures {
                part.used = TokenUsage::counted(part.used, measures);
            }
            if let Some(knowledge) = knowledge {
                turn.work.record_knowledge(knowledge);
            }
            self.state.last_message = Some(message.id);
            self.to_tell.push((thread, ActorEvent::MessageGiven { message }));
        }
        for measures in &further_calls {
            part.used = TokenUsage::counted(part.used, measures);
        }
        turn.work.context.frame.prompts.retain_mut(|prompt| match prompt.at {
            PromptAt::Start | PromptAt::End => true,
            PromptAt::After(after) => {
                moved.get(&after).map(|now| prompt.at = PromptAt::after(*now)).is_some()
            }
        });
        self.move_to_head(thread);
        // How full the new branch is: no call measured it yet, and those counted above measured the
        // old one. Estimated once, here, with what the turn's model is given next (issue 390) - a
        // text that cannot be had leaves it unestimated, and fails the next call of the model.
        let estimated = self
            .state
            .turn(thread)
            .and_then(|turn| {
                ContextResolver::of(&self.state.record, thread, catalogue)
                    .token_positions(&turn.work.context, turn.work.turn_id, actor)
                    .ok()
                    .flatten()
            })
            .and_then(|(positions, _)| positions.last().copied());
        let used = self.state.threads.get_mut(&thread).and_then(|part| part.used.as_mut());
        if let (Some(used), Some(estimated)) = (used, estimated) {
            used.context_tokens = estimated;
        }
        Some((from, to))
    }

    /// What answering again instead of the message `id` of the agent `own`
    /// takes back (issue 234): the message, and what follows it on the
    /// branch of `thread` - which may only be the rest of its
    /// turn (`Message::turn_id`, issue 241), besides changes to what was
    /// said. So the message is its last answer, and the model is given the
    /// transcript as it stood before it, in what stands of it now. Every id
    /// returned is what it announces as taken back: its channel's history
    /// holds every message it said (issue 417).
    ///
    /// # Errors
    /// Why it does not answer again: the message is not an answer of its
    /// own its model is still given, something else was said or recorded
    /// since, or what would be taken back holds calls of tools that ran -
    /// their effect stays, and the model would no longer know of it.
    pub(crate) fn retried(
        &self,
        thread: ThreadId,
        id: MessageId,
        own: ActorId,
    ) -> Result<Vec<MessageId>, RetryRefused> {
        let mut path = as_they_stand(self.state.record.transcript.entries(thread))
            .skip_while(|(_, m)| m.as_ref().is_none_or(|m| m.id != id));
        let Some((_, Some(message))) = path.next() else { return Err(RetryRefused::NotItsAnswer) };
        let Some(turn) = message
            .turn_id
            .filter(|_| message.sender_id == own && message.role == MessageRole::Assistant)
        else {
            return Err(RetryRefused::NotItsAnswer);
        };
        let mut taken_back = vec![message.id];
        for (node, standing) in path {
            match (&node.entry, standing) {
                (
                    TranscriptEntry::Modified { .. }
                    | TranscriptEntry::Revoked { .. }
                    | TranscriptEntry::Reclassified { .. },
                    _,
                ) => {}
                // Its own turn's end.
                (TranscriptEntry::TurnFinished { turn_id, .. }, _) if *turn_id == turn => {}
                // Taken back already.
                (TranscriptEntry::Message(_), None) => {}
                (TranscriptEntry::Message(_), Some(step)) if step.turn_id == Some(turn) => {
                    if !executed_calls(&[&step]).is_empty() {
                        return Err(RetryRefused::CallsRan);
                    }
                    taken_back.push(step.id);
                }
                // Anything else since - a compaction too: the message may be
                // in a summary already (issue 387) -, someone who joined or
                // left as well.
                (
                    TranscriptEntry::Message(_)
                    | TranscriptEntry::Given { .. }
                    | TranscriptEntry::TurnFinished { .. }
                    | TranscriptEntry::TurnGivenUp { .. }
                    | TranscriptEntry::Compacted { .. }
                    | TranscriptEntry::ParticipantJoined { .. }
                    | TranscriptEntry::ParticipantLeft { .. },
                    _,
                ) => return Err(RetryRefused::NotLast),
            }
        }
        Ok(taken_back)
    }

    /// Every classification the remote agent of an external agent was
    /// given in this channel (issue 236), with those of what it is given
    /// now: every entry of the branch of `thread` that records
    /// something of a message, recorded as given
    /// (`RemoteState::give_classified`). Every branch before was the
    /// thread's when its call was made - the branch starts anew with each
    /// (`Transcript::start_anew`) -, so what it was given before is recorded
    /// already, and only the branch is read (issue 376).
    pub(crate) fn classifications_given(&mut self, thread: ThreadId) -> &[Classification] {
        for classification in self
            .state
            .record
            .transcript
            .entries(thread)
            .filter_map(|node| node.entry.classification())
        {
            self.state.remote.give_classified(classification);
        }
        &self.state.remote.given_classifications
    }

    /// Begins a turn (issue 85) in `thread` that does `work` - begun by whoever answers
    /// (`Work::new`): the envelope it answers and why it was asked to (issue 439), whose authority
    /// it acts with, the channel's classification and its session's time zone (issue 424) as it
    /// began, and how the agent's model is given its context (`Work::given_as`, issues 49, 63).
    /// The turn adds what only it knows: the branch of `thread` the model is given first, which the
    /// turn has seen (issue 168). What the turn is offered is added once it is begun
    /// (`offer_tools`), since what may be called depends on the work. All but the envelope and the
    /// authority hold for the whole turn - also one resumed after the model's configuration
    /// changed - so that what it reads, publishes and remembers is judged alike, and what its
    /// model is given too. Whatever a previous turn left behind in `thread` is gone. Returns the
    /// turn's id (issue 235).
    ///
    /// A turn begun has the agent awake (issue 235): one is begun asleep for a retry accepted.
    pub(crate) fn begin_turn(&mut self, thread: ThreadId, work: Work) -> TurnId {
        self.state.asleep = false;
        self.begin(thread, work)
    }

    /// Begins a turn in `thread` that does `work`, as `begin_turn` and `begin_call_turn` describe.
    fn begin(&mut self, thread: ThreadId, mut work: Work) -> TurnId {
        work.context.transcript = self.state.record.transcript.digest(thread);
        self.state.record.transcript.messages(thread).iter().for_each(|m| work.see_message(m));
        let turn_id = work.turn_id;
        let turn = TurnState { work, ..TurnState::default() };
        if self.thread_mut(thread).turn.replace(turn).is_some() {
            tracing::warn!("A turn was begun while another was under way in its thread; the other ends without an end recorded");
        }
        turn_id
    }

    /// Offers the turn under way in `thread` - its model, or the person whose call it carries out
    /// (issue 645) - the tools in `tool_sets` (issues 137, 194, 290): kept once by digest and named
    /// by the turn's context. Once: a model's turn right after it was begun and before its context
    /// is built, a person's call turn as their call is made - what it offers holds for the whole
    /// turn, also one resumed after the agent's tools changed. A turn offered tools already keeps
    /// them; without a turn, nothing is offered.
    pub(crate) fn offer_tools(&mut self, thread: ThreadId, tool_sets: Vec<ToolSet>) {
        let turn = self.state.turn(thread);
        if turn.is_none_or(|turn| turn.work.context.frame.tools.is_some()) {
            tracing::warn!("Tools were offered with no turn under way, or to a turn offered tools already; nothing is offered");
            return;
        }
        let offered = self.state.record.keep_offer(tool_sets);
        if let Some(turn) = self.turn_mut(thread) {
            turn.work.context.frame.tools = offered;
        }
    }

    /// Begins a turn that carries out a person's call of one of the agent's operations (issue 645),
    /// as `begin_turn` does, but leaving a sleeping agent asleep, which carries it out so: its
    /// course is the call (`Course::Call`), whose one tool step its actor enters once the call is
    /// admitted; its model is never asked - what the turn is offered is the person's, as their
    /// call is made (`offer_tools`).
    pub(crate) fn begin_call_turn(&mut self, thread: ThreadId, work: Work) -> TurnId {
        let turn_id = self.begin(thread, work);
        if let Some(turn) = self.turn_mut(thread) {
            turn.course = Course::call();
        }
        turn_id
    }

    /// Whether the agent answers anew after its turn `turn`, given up (issue
    /// 259): the turn's end is the last thing on the branch of `thread` in the
    /// transcript, and it was given up for a reason that may be answered
    /// again (`GivenUpReason::may_be_answered_again`). Nothing is taken
    /// back: what the turn said stays.
    ///
    /// # Errors
    /// `NotLast` if something followed the turn's end; `Ended` if it was
    /// given up for another reason, or taken over; `NotItsAnswer` if the
    /// transcript holds no end of that turn.
    pub(crate) fn answers_again_after(
        &self,
        thread: ThreadId,
        turn: TurnId,
    ) -> Result<(), RetryRefused> {
        let ended = |entry: &TranscriptEntry| entry.ended_turn() == Some(turn);
        match self.state.record.transcript.last(thread).map(|node| &node.entry) {
            Some(TranscriptEntry::TurnGivenUp { turn_id, reason, .. }) if *turn_id == turn => {
                if reason.may_be_answered_again() {
                    Ok(())
                } else {
                    Err(RetryRefused::Ended)
                }
            }
            Some(entry) if ended(entry) => Err(RetryRefused::Ended),
            _ if self.state.record.transcript.entries(thread).any(|node| ended(&node.entry)) => {
                Err(RetryRefused::NotLast)
            }
            _ => Err(RetryRefused::NotItsAnswer),
        }
    }

    /// Takes the turn under way in `thread` over (issues 06, 258): takes it out of the thread and
    /// records its end, `TurnFinished`, after what it said on the branch of `thread` - which is in
    /// the transcript already (`said`, issue 260). Returns the turn; `None`, and nothing recorded,
    /// without one. What the turn carried out, and how it ended, the channel's history records from
    /// what the agent sends; what it staged for a system service, its notes among it, the kernel
    /// commits.
    pub(crate) fn finish_turn(&mut self, thread: ThreadId) -> Option<TurnState> {
        let turn = self.state.threads.get_mut(&thread)?.turn.take()?;
        let finished = TranscriptEntry::TurnFinished { turn_id: turn.work.turn_id, at: Utc::now() };
        self.state.record.transcript.record(thread, finished);
        Some(turn)
    }

    /// Gives the turn under way in `thread` up for `reason` (issue 258): takes it out of the
    /// thread and records its end, `TurnGivenUp`, after what it said on the branch of `thread`,
    /// which stays - also for a turn that said nothing. What it staged is not applied. Returns the
    /// turn; `None`, and nothing recorded, without one.
    pub(crate) fn give_up_turn(
        &mut self,
        thread: ThreadId,
        reason: GivenUpReason,
    ) -> Option<TurnState> {
        let turn = self.state.threads.get_mut(&thread)?.turn.take()?;
        let turn_id = turn.work.turn_id;
        let given_up = TranscriptEntry::TurnGivenUp { turn_id, reason, at: Utc::now() };
        self.state.record.transcript.record(thread, given_up);
        Some(turn)
    }

    /// What the agent recorded that its channel is to be told of, each in its thread (`to_tell`),
    /// taken.
    pub(crate) fn take_told(&mut self) -> Vec<(ThreadId, ActorEvent)> {
        mem::take(&mut self.to_tell)
    }
}
