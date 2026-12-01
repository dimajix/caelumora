//! A chain of a state, as `JsonStates` keeps it (issues 379, 380, 657): per chain a directory
//! beside its state's snapshot, with the nodes in segments of `SEGMENT` positions
//! (`chain-<from>.json`), each with the message it is about, and `head.json`, which says where the
//! chain ends and what its head is. A put writes the segments, then the head: nodes a crash left
//! past the head's end are not there. What is folded of a chain lies beside it (`folded`). Slow
//! where it has to be - a message is looked for in every segment -, which a database's indexes are
//! for.

use super::{read_json_opt, to_backend_error, write_json_atomic};
use async_trait::async_trait;
use caelumora_domain::chain::{Node, Order, Position};
use caelumora_domain::message::MessageId;
use caelumora_domain::store::state::ChainReader;
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_store::kept_chain::new_nodes;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use tokio::fs;
use tracing::debug;

/// How many positions of a chain, or of what is folded of it, one file holds.
pub(super) const SEGMENT: u64 = 256;

/// Where a chain stands: its head, as written, and the position after its last node.
#[derive(Debug, Default, Serialize, Deserialize)]
struct ChainHead {
    head: Value,
    end: Position,
}

/// A node as a segment keeps it: with the message it is about, which it is found by.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeptNode {
    #[serde(flatten)]
    node: Node<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    about: Option<MessageId>,
}

/// The position of the first entry of the segment that holds `seq`.
pub(super) fn segment_of(seq: Position) -> Position {
    Position::new(seq.get() - seq.get() % SEGMENT)
}

/// The segment before the one from `segment`; `None` before the first.
pub(super) fn segment_before(segment: Position) -> Option<Position> {
    segment.get().checked_sub(SEGMENT).map(Position::new)
}

fn segment_path(dir: &Path, from: Position) -> PathBuf {
    dir.join(format!("chain-{from}.json"))
}

fn head_path(dir: &Path) -> PathBuf {
    dir.join("head.json")
}

/// Where the chain in `dir` stands; at its start, with no head, if none is kept there.
async fn read_head(dir: &Path) -> StoreResult<ChainHead> {
    Ok(read_json_opt(&head_path(dir)).await?.unwrap_or_default())
}

/// The nodes of the segment from `from`, as written - past the head's end too, if a crash left
/// some.
async fn read_segment(dir: &Path, from: Position) -> StoreResult<Vec<KeptNode>> {
    Ok(read_json_opt(&segment_path(dir, from)).await?.unwrap_or_default())
}

/// Writes `nodes` - what a chain added since it was stored, each with the message it is about -
/// and its `head` into the chain kept in `dir`, which `name` names where it fails: the segments,
/// then the head.
///
/// # Errors
/// If they do not fit (`new_nodes`), or cannot be written.
pub(super) async fn append(
    dir: &Path,
    name: &str,
    nodes: Vec<(Node<Value>, Option<MessageId>)>,
    head: Value,
) -> StoreResult<()> {
    fs::create_dir_all(dir).await.map_err(to_backend_error)?;
    let kept_end = read_head(dir).await?.end;
    let nodes = nodes.into_iter().map(|(node, about)| {
        let seq = node.seq;
        let kept = KeptNode { node, about };
        Node { seq, digest: kept.node.digest, parent: kept.node.parent, entry: kept }
    });
    let added = new_nodes(kept_end, nodes.collect())
        .map_err(|e| StoreError::Backend(format!("what {name} added does not fit: {e}")))?;
    let end = kept_end.after(added.len() as u64);
    let mut by_segment: BTreeMap<Position, Vec<KeptNode>> = BTreeMap::new();
    for node in added {
        by_segment.entry(segment_of(node.seq)).or_default().push(node.entry);
    }
    for (from, nodes) in by_segment {
        let mut stored = read_segment(dir, from).await?;
        stored.retain(|kept| kept.node.seq < kept_end);
        stored.extend(nodes);
        debug!("Writing the entries of {} from position {}", name, from);
        write_json_atomic(&segment_path(dir, from), &stored).await?;
    }
    write_json_atomic(&head_path(dir), &ChainHead { head, end }).await
}

/// A chain kept in a directory, as a store's reader reads it (`StateStore::chain`).
pub(super) struct JsonChain {
    dir: PathBuf,
}

impl JsonChain {
    /// The chain kept in `dir`.
    pub(super) fn new(dir: PathBuf) -> Self {
        Self { dir }
    }
}

#[async_trait]
impl ChainReader for JsonChain {
    async fn head(&self) -> StoreResult<Value> {
        Ok(read_head(&self.dir).await?.head)
    }

    async fn end(&self) -> StoreResult<Position> {
        Ok(read_head(&self.dir).await?.end)
    }

    /// Reads the segments the range reaches, forwards or backwards, until `limit`.
    async fn nodes(
        &self,
        range: Range<Position>,
        order: Order,
        limit: Option<usize>,
    ) -> StoreResult<Vec<Node<Value>>> {
        let end = range.end.min(read_head(&self.dir).await?.end);
        let held = range.start..end;
        let limit = limit.unwrap_or(usize::MAX);
        let mut nodes = Vec::new();
        if held.is_empty() {
            return Ok(nodes);
        }
        let mut segment = match order {
            Order::OldestFirst => Some(segment_of(held.start)),
            Order::NewestFirst => held.end.previous().map(segment_of),
        };
        while let Some(from) = segment.filter(|_| nodes.len() < limit) {
            let mut read = read_segment(&self.dir, from).await?;
            if order == Order::NewestFirst {
                read.reverse();
            }
            nodes.extend(read.into_iter().map(|kept| kept.node).filter(|n| held.contains(&n.seq)));
            segment = match order {
                Order::OldestFirst => Some(from.after(SEGMENT)).filter(|next| *next < held.end),
                Order::NewestFirst => segment_before(from).filter(|_| from > held.start),
            };
        }
        nodes.truncate(limit);
        Ok(nodes)
    }

    /// Looks in every segment.
    async fn about(&self, messages: &[MessageId]) -> StoreResult<Vec<Node<Value>>> {
        let end = read_head(&self.dir).await?.end;
        let mut found = Vec::new();
        let mut segment = Position::START;
        while segment < end {
            let read = read_segment(&self.dir, segment).await?;
            let about = read.into_iter().filter(|kept| {
                kept.node.seq < end && kept.about.is_some_and(|of| messages.contains(&of))
            });
            found.extend(about.map(|kept| kept.node));
            segment = segment.after(SEGMENT);
        }
        Ok(found)
    }
}
