//! What a chain of a state folds as it is written, as `JsonStates` keeps it (issues 379, 657):
//! beside the chain, in its directory, the items in segments of the chain's positions
//! (`items-<from>.json`), each with the message it is about, and `folded.json` - the chain's
//! document and up to where it is folded. Written after the chain, so that a crash leaves the chain
//! folded short at most (`FoldedDocument::end`), which is folded anew as its state is next loaded.
//! Slow where it has to be: a message is looked for in every segment, a fitting rewrites every
//! one, which a database's indexes are for.

use super::chains::{segment_before, segment_of, SEGMENT};
use super::{delete_if_exists, read_json_opt, to_backend_error, write_json_atomic};
use caelumora_domain::chain::Position;
use caelumora_domain::message::MessageId;
use caelumora_domain::query::{FieldPath, Filter};
use caelumora_domain::store::state::FoldedItem;
use caelumora_domain::store::StoreResult;
use caelumora_store::{FoldedDocument, FoldedWrite};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use tokio::fs;

/// An item as a segment keeps it.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct KeptItem {
    at: Position,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    about: Option<MessageId>,
    item: Value,
}

/// The chain's document as `folded.json` keeps it.
#[derive(Debug, Serialize, Deserialize)]
struct KeptDocument {
    document: Value,
    end: Position,
}

fn items_path(dir: &Path, from: Position) -> PathBuf {
    dir.join(format!("items-{from}.json"))
}

fn document_path(dir: &Path) -> PathBuf {
    dir.join("folded.json")
}

async fn read_items(dir: &Path, from: Position) -> StoreResult<Vec<KeptItem>> {
    Ok(read_json_opt(&items_path(dir, from)).await?.unwrap_or_default())
}

/// The document folded of the chain in `dir`, with up to where it is folded; `None` if nothing is.
pub(super) async fn document(dir: &Path) -> StoreResult<Option<FoldedDocument>> {
    let kept: Option<KeptDocument> = read_json_opt(&document_path(dir)).await?;
    Ok(kept.map(|kept| FoldedDocument { document: kept.document, end: kept.end }))
}

/// Writes `folded` beside the chain in `dir`: each item in its segment, over what is there, then
/// the document.
pub(super) async fn write(dir: &Path, folded: FoldedWrite) -> StoreResult<()> {
    fs::create_dir_all(dir).await.map_err(to_backend_error)?;
    let mut by_segment: BTreeMap<Position, Vec<KeptItem>> = BTreeMap::new();
    for FoldedItem { at, about, item } in folded.items {
        by_segment.entry(segment_of(at)).or_default().push(KeptItem { at, about, item });
    }
    for (from, items) in by_segment {
        let mut kept: BTreeMap<Position, KeptItem> =
            read_items(dir, from).await?.into_iter().map(|item| (item.at, item)).collect();
        kept.extend(items.into_iter().map(|item| (item.at, item)));
        write_json_atomic(&items_path(dir, from), &kept.into_values().collect::<Vec<_>>()).await?;
    }
    let FoldedDocument { document, end } = folded.document;
    write_json_atomic(&document_path(dir), &KeptDocument { document, end }).await
}

/// Puts `folded` in place of everything folded of the chain in `dir`: first removes the document,
/// so that a crash before the end leaves nothing folded, and the chain to be folded anew.
pub(super) async fn replace(dir: &Path, folded: FoldedWrite) -> StoreResult<()> {
    let kept = document(dir).await?.map_or(Position::START, |kept| kept.end);
    let end = kept.max(folded.document.end);
    delete_if_exists(&document_path(dir)).await?;
    let mut segment = Position::START;
    while segment < end {
        delete_if_exists(&items_path(dir, segment)).await?;
        segment = segment.after(SEGMENT);
    }
    write(dir, folded).await
}

/// The items folded of the chain in `dir`, up to where it is folded, about one of `about`, every
/// one for `None`, in the order of their positions.
pub(super) async fn items(
    dir: &Path,
    about: Option<&[MessageId]>,
) -> StoreResult<Vec<(Position, Value)>> {
    let end = document(dir).await?.map_or(Position::START, |kept| kept.end);
    let mut found = Vec::new();
    let mut segment = Position::START;
    while segment < end {
        let read = read_items(dir, segment).await?;
        let asked = read.into_iter().filter(|kept| {
            kept.at < end
                && about.is_none_or(|about| kept.about.is_some_and(|of| about.contains(&of)))
        });
        found.extend(asked.map(|kept| (kept.at, kept.item)));
        segment = segment.after(SEGMENT);
    }
    Ok(found)
}

/// The items folded of the chain in `dir` at the positions `range` holds, up to where it is folded,
/// newest first, those that meet `filter`, at most `limit`: read backwards segment by segment.
pub(super) async fn items_before(
    dir: &Path,
    range: Range<Position>,
    filter: Option<&Filter<FieldPath>>,
    limit: usize,
) -> StoreResult<Vec<(Position, Value)>> {
    let end = document(dir).await?.map_or(Position::START, |kept| kept.end);
    let range = range.start..range.end.min(end);
    let mut found = Vec::new();
    if range.is_empty() {
        return Ok(found);
    }
    let mut segment = range.end.previous().map(segment_of);
    while let Some(from) = segment.filter(|_| found.len() < limit) {
        let read = read_items(dir, from).await?;
        let held = read.into_iter().rev().filter(|kept| range.contains(&kept.at));
        let meeting = held.filter(|kept| filter.is_none_or(|filter| filter.matches(&kept.item)));
        found.extend(meeting.map(|kept| (kept.at, kept.item)));
        segment = segment_before(from).filter(|_| from > range.start);
    }
    found.truncate(limit);
    Ok(found)
}
