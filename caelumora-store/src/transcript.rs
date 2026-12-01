//! An agent's transcript as a store keeps it (issue 380): every branch it ever had, written by the
//! put of the agent's state in the channel (`StateStore::put`), while the agent's actor holds only
//! what its heads reach. The `TranscriptStore` is the read side, for whoever reads what lies on an
//! older branch - and of the prompt texts and tool sets placed beside it (issue 383), which are
//! written by the same put, and held by the actor only while its turns under way name them, and of
//! the frames the contexts of its messages had (issue 426), held only until they are stored.

use crate::StateStore;
use async_trait::async_trait;
use caelumora_domain::agent::{AgentChannelState, AgentId};
use caelumora_domain::chain::{self, Node};
use caelumora_domain::channel::ChannelId;
use caelumora_domain::context::ContextRef;
use caelumora_domain::digest::Digest;
use caelumora_domain::kept::{Kept, KeptKind};
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::store::state::{ChainReader, State};
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_domain::tool::ToolSet;
use caelumora_domain::transcript::{known, TranscriptEntry};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Debug;
use std::sync::Arc;

/// The read side of the transcripts a store keeps (issue 380), each of an
/// agent in a channel, with the prompt texts, the tool sets and the frames
/// its model was given beside it (issues 383, 426). All are written with the
/// agent's state in the channel; what is read here is as fresh as what was
/// put. A transcript no store holds reads as empty. A digest may be there
/// twice in a transcript - a holder dedupes only within its window -, and
/// names the same content either time; a text, a set of tools or a frame is
/// kept once by its digest, written again as the same.
#[async_trait]
pub trait TranscriptStore: Debug + Send + Sync {
    /// The path from the root up to the entry with the digest `digest`, on
    /// whichever branch: what the context of a message names (`ContextRef`).
    /// `None` if the transcript holds no such entry.
    async fn path(
        &self,
        agent: AgentId,
        channel: ChannelId,
        digest: Digest,
    ) -> StoreResult<Option<Vec<Node<TranscriptEntry>>>>;

    /// The message `id` as the transcript holds it, on whichever branch: as
    /// it was first recorded, with every change of it recorded since. What
    /// the remote side of an external agent was given of it (issue 236).
    /// `None` if the transcript holds it nowhere.
    async fn message(
        &self,
        agent: AgentId,
        channel: ChannelId,
        id: MessageId,
    ) -> StoreResult<Option<Message>>;

    /// Those of the messages `ids` the transcript holds, on whichever
    /// branch: which of what the agent heard was passed on to it (issue
    /// 196).
    async fn in_transcript(
        &self,
        agent: AgentId,
        channel: ChannelId,
        ids: &[MessageId],
    ) -> StoreResult<HashSet<MessageId>>;

    /// The values of the kind named `kind` of those of `digests` that are kept, each by its digest,
    /// as they were written (issue 657); read typed by `kept`.
    async fn kept_values(
        &self,
        agent: AgentId,
        channel: ChannelId,
        kind: &'static str,
        digests: &[Digest],
    ) -> StoreResult<BTreeMap<Digest, Value>>;
}

/// What is read of values kept by digest, typed, and composed of them.
impl dyn TranscriptStore + '_ {
    /// The values of `kind` - the prompt texts, the tool sets or the frames of `agent` in
    /// `channel` (issues 383, 426) - of those of `digests` that are kept, each by its digest.
    ///
    /// # Errors
    /// Whatever reading them fails with, or `Backend` if one is not of its kind.
    pub async fn kept<V: DeserializeOwned>(
        &self,
        agent: AgentId,
        channel: ChannelId,
        kind: KeptKind<V>,
        digests: &[Digest],
    ) -> StoreResult<BTreeMap<Digest, V>> {
        let values = self.kept_values(agent, channel, kind.name(), digests).await?;
        let typed = values.into_iter().map(|(digest, value)| {
            let value = serde_json::from_value(value).map_err(|e| {
                StoreError::Backend(format!(
                    "the {kind} {digest} kept beside {} cannot be read: {e}",
                    transcript_of(agent, channel)
                ))
            })?;
            Ok((digest, value))
        });
        typed.collect()
    }

    /// The context a message of `agent` in `channel` was produced from, as
    /// it names it (`Message::produced_from`, issue 426): the digest
    /// `transcript` of the transcript before it, and the frame `frame`
    /// names, read. `None` if the frame is not kept.
    ///
    /// # Errors
    /// As `kept`.
    pub async fn context(
        &self,
        agent: AgentId,
        channel: ChannelId,
        transcript: Option<Digest>,
        frame: Digest,
    ) -> StoreResult<Option<ContextRef>> {
        let mut frames = self.kept(agent, channel, AgentChannelState::FRAMES, &[frame]).await?;
        Ok(frames.remove(&frame).map(|frame| ContextRef { transcript, frame }))
    }

    /// The prompt texts and the tool sets `references` name, of `agent` in `channel`, with nothing
    /// pending (issue 383): what a context is resolved with besides its transcript
    /// (`ContextResolver`). What they name and is not kept is not there.
    ///
    /// # Errors
    /// As `kept`.
    pub async fn named_by(
        &self,
        agent: AgentId,
        channel: ChannelId,
        references: &[&ContextRef],
    ) -> StoreResult<(Kept<String>, Kept<Vec<ToolSet>>)> {
        let texts: Vec<Digest> = references
            .iter()
            .flat_map(|reference| reference.frame.prompts.iter().map(|prompt| prompt.text))
            .collect();
        let offers: Vec<Digest> =
            references.iter().filter_map(|reference| reference.frame.tools).collect();
        let prompts = self.kept(agent, channel, AgentChannelState::PROMPTS, &texts).await?;
        let offered = self.kept(agent, channel, AgentChannelState::OFFERED_TOOLS, &offers).await?;
        Ok((Kept::stored(prompts), Kept::stored(offered)))
    }
}

/// Reads into `state`, that of `agent` in `channel` as a store loaded it, the prompt texts and the
/// tool sets its turns under way name, in all its threads (issues 383, 602): what a turn cut off by
/// a crash is resumed with. A state between turns holds none.
pub async fn load_named_by_turns(
    transcripts: &dyn TranscriptStore,
    agent: AgentId,
    channel: ChannelId,
    state: &mut AgentChannelState,
) -> StoreResult<()> {
    let contexts: Vec<&ContextRef> = state.turns().map(|turn| &turn.work.context).collect();
    if contexts.is_empty() {
        return Ok(());
    }
    let (prompts, offered_tools) = transcripts.named_by(agent, channel, &contexts).await?;
    state.prompts = prompts;
    state.offered_tools = offered_tools;
    Ok(())
}

/// What `kept` of `kind` added since it was last stored, each value as a store writes it beside
/// the transcript `transcript` names (issue 657).
///
/// # Errors
/// `Backend` if a value cannot be written.
pub fn kept_to_write<V: Serialize + Clone>(
    kind: KeptKind<V>,
    kept: &Kept<V>,
    transcript: &str,
) -> StoreResult<Vec<(Digest, Value)>> {
    let values = kept.changes().into_iter().map(|(digest, value)| {
        let value = serde_json::to_value(value).map_err(|e| {
            StoreError::Backend(format!(
                "the {kind} {digest} kept beside {transcript} cannot be written: {e}"
            ))
        })?;
        Ok((digest, value))
    });
    values.collect()
}

/// How a transcript is named where something about it fails.
pub fn transcript_of(agent: AgentId, channel: ChannelId) -> String {
    format!("the transcript of agent {agent} in channel {channel}")
}

/// The read side of the transcripts over the core of a `StateStore` (issue 657), the same for every
/// backend that keeps the states by it: the chain of an agent's state in a channel
/// (`AgentChannelState::TRANSCRIPT`), folded as it is read (`known`), and the values kept by digest
/// beside it.
#[derive(Debug)]
pub struct Transcripts {
    states: Arc<dyn StateStore>,
}

impl Transcripts {
    /// The transcripts `states` keeps.
    pub fn over(states: Arc<dyn StateStore>) -> Self {
        Self { states }
    }

    /// What is kept of the transcript of `agent` in `channel`.
    fn chain(&self, agent: AgentId, channel: ChannelId) -> StoreResult<Box<dyn ChainReader + '_>> {
        let key = (agent, channel).into();
        self.states.chain(AgentChannelState::KIND, key, AgentChannelState::TRANSCRIPT)
    }

    /// The nodes of the transcript of `agent` in `channel` about one of `ids`, in the order they
    /// were added.
    async fn about(
        &self,
        agent: AgentId,
        channel: ChannelId,
        ids: &[MessageId],
    ) -> StoreResult<Vec<Node<TranscriptEntry>>> {
        let nodes = self.chain(agent, channel)?.about(ids).await?;
        typed(agent, channel, nodes)
    }
}

/// `nodes`, kept of the transcript of `agent` in `channel`, each with its entry read.
fn typed(
    agent: AgentId,
    channel: ChannelId,
    nodes: Vec<Node<Value>>,
) -> StoreResult<Vec<Node<TranscriptEntry>>> {
    let typed = nodes.into_iter().map(|node| node.read().map_err(|e| unread(agent, channel, &e)));
    typed.collect()
}

/// That what is kept of the transcript of `agent` in `channel` cannot be read, as `why` tells.
fn unread(agent: AgentId, channel: ChannelId, why: &str) -> StoreError {
    StoreError::Backend(format!("{} cannot be read: {why}", transcript_of(agent, channel)))
}

#[async_trait]
impl TranscriptStore for Transcripts {
    async fn path(
        &self,
        agent: AgentId,
        channel: ChannelId,
        digest: Digest,
    ) -> StoreResult<Option<Vec<Node<TranscriptEntry>>>> {
        let path = chain::path(&*self.chain(agent, channel)?, digest).await;
        let path = path.map_err(|e| unread(agent, channel, &e.to_string()))?;
        path.map(|path| typed(agent, channel, path)).transpose()
    }

    /// The nodes about it, from the one that holds it on.
    async fn message(
        &self,
        agent: AgentId,
        channel: ChannelId,
        id: MessageId,
    ) -> StoreResult<Option<Message>> {
        Ok(known(self.about(agent, channel, &[id]).await?.iter(), id))
    }

    async fn in_transcript(
        &self,
        agent: AgentId,
        channel: ChannelId,
        ids: &[MessageId],
    ) -> StoreResult<HashSet<MessageId>> {
        let nodes = self.about(agent, channel, ids).await?;
        Ok(nodes.iter().filter_map(|node| node.entry.message().map(|message| message.id)).collect())
    }

    async fn kept_values(
        &self,
        agent: AgentId,
        channel: ChannelId,
        kind: &'static str,
        digests: &[Digest],
    ) -> StoreResult<BTreeMap<Digest, Value>> {
        self.states.kept(AgentChannelState::KIND, (agent, channel).into(), kind, digests).await
    }
}
