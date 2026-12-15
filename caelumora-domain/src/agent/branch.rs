//! The branch of a thread of an agent's transcript as a piece of work reads it (issue 667): its
//! entries, and what the model of the work is given of them - what an activity of the agent works
//! on, a compaction say -, and what replaces its start when it is compacted (`BranchReplacement`).
//!
//! A [`Branch`] reads the agent's state it is made of (`AgentChannelState::branch`); what an
//! activity changes of it, it brings as data, which the agent writes
//! (`AgentChannelState::compact`).

use super::AgentChannelState;
use crate::actor::ActorId;
use crate::chain::Node;
use crate::channel::ThreadId;
use crate::context::{ContextItem, ContextResolver, KnowledgeRef};
use crate::digest::Digest;
use crate::message::{CallMeasures, Message};
use crate::prompt_catalogue::{PromptCatalogue, PromptError};
use crate::transcript::TranscriptEntry;
use crate::work::Work;
use std::collections::HashSet;
use std::sync::Arc;

/// The branch of a thread of an agent's transcript, as `work` of the agent reads it.
#[derive(Debug, Clone, Copy)]
pub struct Branch<'a> {
    agent_channel_state: &'a AgentChannelState,
    thread: ThreadId,
    work: &'a Work,
    agent: ActorId,
    /// What the notices its model is given are worded by (issue 57).
    catalogue: &'a Arc<PromptCatalogue>,
}

impl<'a> Branch<'a> {
    /// The branch of `thread` of `agent_channel_state`, as `work` of `agent` reads it, its notices
    /// worded by `catalogue`.
    pub(super) fn new(
        agent_channel_state: &'a AgentChannelState,
        thread: ThreadId,
        work: &'a Work,
        agent: ActorId,
        catalogue: &'a Arc<PromptCatalogue>,
    ) -> Self {
        Self { agent_channel_state, thread, work, agent, catalogue }
    }

    /// Its entries, from its root up to its head.
    pub fn entries(
        &self,
    ) -> impl DoubleEndedIterator<Item = &'a Node<TranscriptEntry>> + ExactSizeIterator + Clone
    {
        self.agent_channel_state.record.transcript.entries(self.thread)
    }

    /// The entries a compaction carries over rather than replacing them: the parts of prompt
    /// components given into it, the brief under way (`Transcript::carried_over`, issues 537,
    /// 622).
    pub fn carried_over(&self) -> HashSet<Digest> {
        self.agent_channel_state.record.transcript.carried_over(self.thread)
    }

    /// The size of its model's context, as the last call on it measured it
    /// (`AgentThreadState::used`); `None` where none did, or its model reports none.
    pub fn context_size(&self) -> Option<u64> {
        let part = self.agent_channel_state.thread(self.thread)?;
        part.used?.context_size
    }

    /// Where each of its entries stands in what the work's model is given next, in tokens, and
    /// whether a call measured any of it (`ContextResolver::token_positions`, issue 284): how full
    /// its context is, and where it may be cut. `None` if the work's context cannot be resolved.
    ///
    /// # Errors
    /// `PromptError` if a text it is given cannot be had.
    pub fn token_positions(&self) -> Result<Option<(Vec<u64>, bool)>, PromptError> {
        self.resolver().token_positions(&self.work.context, self.work.turn_id, self.agent)
    }

    /// The conversation up to and including the entry `last`, as a model is given it to work on
    /// the conversation itself - a summary (`ContextResolver::conversation_until`, issue 16).
    /// `None` if the branch holds no entry `last`.
    ///
    /// # Errors
    /// `PromptError` if the text of a notice cannot be had.
    pub fn conversation_until(
        &self,
        last: Digest,
    ) -> Result<Option<Vec<ContextItem>>, PromptError> {
        let frame = &self.work.context.frame;
        let turn = self.work.turn_id;
        self.resolver().conversation_until(last, frame.profile, frame.time_zone, turn, self.agent)
    }

    /// What resolves what the work's model is given of the branch.
    fn resolver(&self) -> ContextResolver<'a> {
        ContextResolver::of(&self.agent_channel_state.record, self.thread, self.catalogue)
    }
}

/// What replaces the start of a branch of an agent's transcript when it is compacted (issues 16,
/// 284): what an activity brings, which the agent writes (`AgentChannelState::compact`).
#[derive(Debug, Clone)]
pub struct BranchReplacement {
    /// What stands for the part replaced: a summary, then what is given again, each given to read
    /// with the knowledge it is, if it is one.
    pub messages: Vec<(Message, Option<KnowledgeRef>)>,
    /// The measures of the calls that wrote it whose answers stand in no message (issue 514).
    pub further_calls: Vec<CallMeasures>,
    /// The first entry kept as it stands; `None`: none.
    pub keep_from: Option<Digest>,
}
