//! The transcripts of the agents (issue 380), as the Postgres store keeps them: per agent and
//! channel a chain in `transcript_entries`, each node with the message it holds or changes, by
//! which it is found, and its head in `transcripts`. Beside them what the agent's model was given
//! (issues 383, 426) - the prompt texts, the tool sets and the frames -, each once by its kind
//! (`KeptKind`) and digest in `kept_values`: a value there already is not written again.

use crate::chains::{failed, Chains, Entry};
use crate::PostgresStore;
use async_trait::async_trait;
use caelumora_domain::agent::{AgentChannelState, AgentId};
use caelumora_domain::chain::{Node, Position};
use caelumora_domain::channel::{ChannelId, ThreadId};
use caelumora_domain::digest::Digest;
use caelumora_domain::kept::{Kept, KeptKind};
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_domain::transcript::{known, Transcript, TranscriptEntry};
use caelumora_store::transcript::{kept_to_write, transcript_of, TranscriptStore};
use serde::Serialize;
use serde_json::Value;
use sqlx::postgres::PgConnection;
use std::collections::{BTreeMap, HashSet};

/// The chains of the transcripts, by agent and channel, each with the head
/// of every thread, by its position.
const TRANSCRIPTS: Chains<TranscriptEntry, BTreeMap<ThreadId, Position>> =
    Chains::new("transcript_entries", "transcripts", &["agent_id", "channel_id"], true);

/// The tables of the transcripts and of what was given, each by agent and
/// channel: what goes with an agent's state in a channel.
pub(crate) const TABLES: &[&str] = &["transcripts", "transcript_entries", "kept_values"];

impl Entry for TranscriptEntry {
    fn about(&self) -> Option<MessageId> {
        self.message().map(|message| message.id).or_else(|| self.changed())
    }
}

/// The key of the transcript of `agent` in `channel`.
fn key(agent: AgentId, channel: ChannelId) -> [String; 2] {
    [agent.to_string(), channel.to_string()]
}

/// Writes what `state`, that of `agent` in `channel`, kept and added since
/// it was stored: the prompt texts, the tool sets and the frames, which
/// what follows names, then the transcript. Marks nothing: that is for
/// when the transaction is committed (`stored`).
pub(crate) async fn append(
    conn: &mut PgConnection,
    agent: AgentId,
    channel: ChannelId,
    state: &AgentChannelState,
) -> StoreResult<()> {
    let name = transcript_of(agent, channel);
    let key = key(agent, channel);
    write_kept(conn, AgentChannelState::PROMPTS, &key, &name, &state.prompts).await?;
    write_kept(conn, AgentChannelState::OFFERED_TOOLS, &key, &name, &state.offered_tools).await?;
    write_kept(conn, AgentChannelState::FRAMES, &key, &name, &state.frames).await?;
    if let Some(changes) = state.transcript.changes() {
        TRANSCRIPTS.append(conn, &key, &name, changes.entries, changes.heads).await?;
    }
    Ok(())
}

/// Marks what `append` wrote of `state` stored.
pub(crate) fn stored(state: &mut AgentChannelState) {
    state.prompts.mark_stored();
    state.offered_tools.mark_stored();
    state.frames.mark_stored();
    state.transcript.mark_stored();
}

/// The transcript of `agent` in `channel`, as its state holds it: the
/// branch of every thread, read back from its head; empty if none is kept.
pub(crate) async fn load(
    conn: &mut PgConnection,
    agent: AgentId,
    channel: ChannelId,
) -> StoreResult<Transcript> {
    let (key, name) = (key(agent, channel), transcript_of(agent, channel));
    let heads = TRANSCRIPTS.head(conn, &key, &name).await?;
    let mut branches = BTreeMap::new();
    for (thread, at) in heads {
        branches.insert(thread, TRANSCRIPTS.path_to(conn, &key, &name, at).await?);
    }
    let end = TRANSCRIPTS.end(conn, &key, &name).await?;
    Transcript::loaded(end, branches)
        .map_err(|e| StoreError::Backend(format!("{name} cannot be read: {e}")))
}

/// Writes what `kept` added since it was last stored as values of `kind`, each digest once.
async fn write_kept<V: Serialize + Clone>(
    conn: &mut PgConnection,
    kind: KeptKind<V>,
    key: &[String; 2],
    name: &str,
    kept: &Kept<V>,
) -> StoreResult<()> {
    let changes = kept_to_write(kind, kept, name)?;
    if changes.is_empty() {
        return Ok(());
    }
    let digests: Vec<String> = changes.iter().map(|(digest, _)| digest.to_string()).collect();
    let values: Vec<Value> = changes.into_iter().map(|(_, value)| value).collect();
    let insert = "INSERT INTO kept_values (agent_id, channel_id, kind, digest, value) SELECT $1, $2, $3, digest, value FROM UNNEST($4::text[], $5::jsonb[]) AS given(digest, value) \
        ON CONFLICT DO NOTHING";
    sqlx::query(insert)
        .bind(&key[0])
        .bind(&key[1])
        .bind(kind.name())
        .bind(digests)
        .bind(values)
        .execute(&mut *conn)
        .await
        .map_err(failed(name))?;
    Ok(())
}

#[async_trait]
impl TranscriptStore for PostgresStore {
    async fn path(
        &self,
        agent: AgentId,
        channel: ChannelId,
        digest: Digest,
    ) -> StoreResult<Option<Vec<Node<TranscriptEntry>>>> {
        let mut conn = self.connection.acquire().await?;
        TRANSCRIPTS
            .path(&mut conn, &key(agent, channel), &transcript_of(agent, channel), digest)
            .await
    }

    /// The nodes about it, from the one that holds it on.
    async fn message(
        &self,
        agent: AgentId,
        channel: ChannelId,
        id: MessageId,
    ) -> StoreResult<Option<Message>> {
        let mut conn = self.connection.acquire().await?;
        let nodes = TRANSCRIPTS
            .about(&mut conn, &key(agent, channel), &transcript_of(agent, channel), &[id])
            .await?;
        Ok(known(nodes.iter(), id))
    }

    async fn in_transcript(
        &self,
        agent: AgentId,
        channel: ChannelId,
        ids: &[MessageId],
    ) -> StoreResult<HashSet<MessageId>> {
        let mut conn = self.connection.acquire().await?;
        let nodes = TRANSCRIPTS
            .about(&mut conn, &key(agent, channel), &transcript_of(agent, channel), ids)
            .await?;
        Ok(nodes.iter().filter_map(|node| node.entry.message().map(|message| message.id)).collect())
    }

    async fn kept_values(
        &self,
        agent: AgentId,
        channel: ChannelId,
        kind: &'static str,
        digests: &[Digest],
    ) -> StoreResult<BTreeMap<Digest, Value>> {
        let pool = self.connection.pool().await?;
        let key = key(agent, channel);
        let wanted: Vec<String> = digests.iter().map(ToString::to_string).collect();
        let found: Vec<(String, Value)> = sqlx::query_as("SELECT digest, value FROM kept_values WHERE agent_id = $1 AND channel_id = $2 AND kind = $3 AND digest = ANY($4)")
            .bind(&key[0])
            .bind(&key[1])
            .bind(kind)
            .bind(&wanted)
            .fetch_all(pool)
            .await
            .map_err(failed(&transcript_of(agent, channel)))?;
        let mut found: BTreeMap<String, Value> = found.into_iter().collect();
        Ok(digests
            .iter()
            .zip(&wanted)
            .filter_map(|(digest, wanted)| found.remove(wanted).map(|value| (*digest, value)))
            .collect())
    }
}
