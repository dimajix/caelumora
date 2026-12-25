//! An agent's memory as a turn sees and changes it (issues 62, 518).
//!
//! The memory is the plugin's to keep and to decide about: a work reads what it may recall where
//! it reads from through the `MemoryReader` of its situation, and a turn reserves the number of a
//! new entry through the `MemoryWriter` it is given. What a turn changes a tool's call stages with
//! its output (`ToolOutput::stage`), and the plugin commits it when the turn completes, checking
//! every change and deriving where it was made. [`TurnMemory`] is the logic on top: remembering,
//! updating, forgetting and reclassifying, each only of what the turn sees - an entry recalled
//! here, or one it remembered itself -, each giving the change to stage, so that a tool can answer
//! its model at once. The `agent_memory` component uses it for its tools.

use caelumora_agent_internal::tool::{ToolError, ToolResult};
use caelumora_agent_internal::turn::Turn;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::ledger::Change;
use caelumora_memory_domain::extension::{MemoryReader, MemoryWriter};
use caelumora_memory_domain::memory::{MemoryChange, MemoryId};
use std::sync::Arc;

/// An agent's memory as a turn sees it: every function takes the view of the turn, and gives the
/// change a call stages.
pub(crate) struct TurnMemory;

impl TurnMemory {
    /// Remembers `text`, classified as the turn has seen so far (`Situation::label`, issue 168):
    /// committed when the turn completes. Returns its number, and the change to stage.
    ///
    /// As a note's, the number is reserved at once by the plugin, which keeps the agent's numbers
    /// (`MemoryWriter::reserve_id`), instead of being derived from the memory and the turn's staged
    /// changes: several actors of one agent - in other channels and sessions - remember at the same
    /// time, and would otherwise hand out the same number. Deliberately the exception to "commit,
    /// don't write" (issues 19, 607).
    ///
    /// # Errors
    /// `ExecutionFailed` where the memory cannot be reached - a turn in no session -, or no number
    /// can be reserved.
    pub(crate) async fn remember(
        turn: &Turn<'_>,
        text: String,
    ) -> ToolResult<(MemoryId, MemoryChange)> {
        let reserved = Self::writer(turn).await?.reserve_id().await;
        let id = reserved.map_err(|e| {
            ToolError::ExecutionFailed(format!("no number could be reserved for the entry: {e}"))
        })?;
        let classification = turn.situation().label();
        Ok((id, MemoryChange(Change::Add { id, text, classification })))
    }

    /// Updates entry `id` - one the turn sees (`knows`) - to say `text` when the turn completes
    /// (issue 302): classified as the turn has seen so far and written in its channel, as an entry
    /// it remembers is, and recalled from then on where one remembered here would be. Returns the
    /// change to stage, `None` if there is no such entry.
    ///
    /// # Errors
    /// `ExecutionFailed` where what the turn staged cannot be read.
    pub(crate) async fn update(
        turn: &Turn<'_>,
        id: MemoryId,
        text: String,
    ) -> ToolResult<Option<MemoryChange>> {
        if !Self::knows(turn, id).await? {
            return Ok(None);
        }
        let classification = turn.situation().label();
        Ok(Some(MemoryChange(Change::Update { id, text, classification })))
    }

    /// Forgets entry `id` - one the turn sees (`knows`) - when the turn completes. Returns the
    /// change to stage, `None` if there is no such entry.
    ///
    /// # Errors
    /// As `update`.
    pub(crate) async fn forget(turn: &Turn<'_>, id: MemoryId) -> ToolResult<Option<MemoryChange>> {
        let known = Self::knows(turn, id).await?;
        Ok(known.then_some(MemoryChange(Change::Remove { id })))
    }

    /// Reclassifies entry `id` as `classification` (issue 133) - one the turn sees (`knows`) - if
    /// the kernel lets the agent (`MemoryWriter::may_reclassify`): never above the turn's channel.
    /// Committed when the turn completes; from then on the entry is recalled where its new
    /// classification may be read. Returns the change to stage.
    ///
    /// # Errors
    /// `InvalidParameter` if there is no such entry here, `PermissionDenied` if the policy refuses,
    /// or as `remember` and `update`.
    pub(crate) async fn reclassify(
        turn: &Turn<'_>,
        id: MemoryId,
        classification: Classification,
    ) -> ToolResult<MemoryChange> {
        if !Self::knows(turn, id).await? {
            return Err(ToolError::InvalidParameter(format!(
                "there is no entry #{id} you remember here"
            )));
        }
        if !Self::writer(turn).await?.may_reclassify(&classification).await {
            return Err(ToolError::PermissionDenied(format!(
                "reclassifying entry #{id} as {classification}"
            )));
        }
        Ok(MemoryChange(Change::Reclassify { id, classification }))
    }

    /// Whether entry `id` stands as the turn sees it, and is the turn's to change: recalled here
    /// (`MemoryReader::recalled`), or remembered in the turn - and not forgotten in it since.
    async fn knows(turn: &Turn<'_>, id: MemoryId) -> ToolResult<bool> {
        let reader = turn.situation().reader::<dyn MemoryReader>().await;
        let mut known = reader.is_some_and(|memory| memory.recalled().iter().any(|m| m.id == id));
        let staged = turn.staged::<MemoryChange>().map_err(|e| {
            ToolError::ExecutionFailed(format!("what the turn remembered cannot be read: {e}"))
        })?;
        for MemoryChange(change) in staged {
            match change {
                Change::Add { id: added, .. } if added == id => known = true,
                Change::Remove { id: removed } if removed == id => known = false,
                _ => {}
            }
        }
        Ok(known)
    }

    /// The writer of the agent's memory bound to the turn's work.
    async fn writer(turn: &Turn<'_>) -> ToolResult<Arc<dyn MemoryWriter>> {
        turn.writer::<dyn MemoryWriter>()
            .await
            .ok_or_else(|| ToolError::ExecutionFailed("your memory cannot be reached here".into()))
    }
}
