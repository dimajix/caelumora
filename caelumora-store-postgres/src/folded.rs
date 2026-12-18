//! What a chain of a state folds as it is written, as the Postgres store keeps it (issues 379,
//! 657): the items in `state_folded_items`, each as it stands, by the chain's key and its position,
//! found by the message it is about through an index, and the chain's document with up to where it
//! is folded in `state_chains`, beside its head. Written in the transaction of the put, or of the
//! folding anew, which holds the chain's row so that no put comes between.

use crate::chains::{failed, position, seq};
use crate::connection::sql;
use crate::filter::Condition;
use crate::states::{columns, OF_PART};
use caelumora_domain::chain::Position;
use caelumora_domain::message::MessageId;
use caelumora_domain::query::{FieldPath, Filter};
use caelumora_domain::store::state::PartKey;
use caelumora_domain::store::StoreResult;
use caelumora_store::{FoldedDocument, FoldedWrite};
use serde_json::Value;
use sqlx::postgres::{PgConnection, PgPool};
use sqlx::types::Json;
use std::ops::Range;

/// Writes `folded` - what the chain `part` folded of the nodes new to it - over what is there: the
/// items, then the chain's document.
pub(crate) async fn write(
    conn: &mut PgConnection,
    part: PartKey,
    folded: FoldedWrite,
) -> StoreResult<()> {
    if !folded.items.is_empty() {
        let seqs: Vec<i64> = folded.items.iter().map(|item| seq(item.at)).collect();
        let about: Vec<Option<String>> =
            folded.items.iter().map(|item| item.about.map(|id| id.to_string())).collect();
        let items: Vec<Value> = folded.items.into_iter().map(|item| item.item).collect();
        let upsert =
            "INSERT INTO state_folded_items (kind, channel_id, holder, part, seq, about, item) \
            SELECT $1, $2, $3, $4, seq, about, item FROM UNNEST($5::bigint[], $6::text[], $7::jsonb[]) AS given(seq, about, item) \
            ON CONFLICT (kind, channel_id, holder, part, seq) DO UPDATE SET about = EXCLUDED.about, item = EXCLUDED.item";
        let mut query = sqlx::query(upsert);
        for value in columns(part) {
            query = query.bind(value);
        }
        query.bind(seqs).bind(about).bind(items).execute(&mut *conn).await.map_err(failed(part))?;
    }
    let upsert = "INSERT INTO state_chains (kind, channel_id, holder, part, folded, folded_end) VALUES ($1, $2, $3, $4, $5, $6) \
        ON CONFLICT (kind, channel_id, holder, part) DO UPDATE SET folded = EXCLUDED.folded, folded_end = EXCLUDED.folded_end";
    let mut query = sqlx::query(upsert);
    for value in columns(part) {
        query = query.bind(value);
    }
    let FoldedDocument { document, end } = folded.document;
    query.bind(Json(document)).bind(seq(end)).execute(&mut *conn).await.map_err(failed(part))?;
    Ok(())
}

/// Holds the row of the chain `part`, made if it is not there, until the transaction of `conn`
/// ends: what the put of the chain's head waits for, and what folding it anew begins with.
pub(crate) async fn hold(conn: &mut PgConnection, part: PartKey) -> StoreResult<()> {
    let insert =
        "INSERT INTO state_chains (kind, channel_id, holder, part) VALUES ($1, $2, $3, $4) \
        ON CONFLICT DO NOTHING";
    let mut query = sqlx::query(insert);
    for value in columns(part) {
        query = query.bind(value);
    }
    query.execute(&mut *conn).await.map_err(failed(part))?;
    let statement = format!("SELECT 1 FROM state_chains WHERE {OF_PART} FOR UPDATE");
    let mut query = sqlx::query(sql(statement));
    for value in columns(part) {
        query = query.bind(value);
    }
    query.execute(&mut *conn).await.map_err(failed(part))?;
    Ok(())
}

/// Puts `folded` in place of everything folded of the chain `part`.
pub(crate) async fn replace(
    conn: &mut PgConnection,
    part: PartKey,
    folded: FoldedWrite,
) -> StoreResult<()> {
    let statement = format!("DELETE FROM state_folded_items WHERE {OF_PART}");
    let mut query = sqlx::query(sql(statement));
    for value in columns(part) {
        query = query.bind(value);
    }
    query.execute(&mut *conn).await.map_err(failed(part))?;
    write(conn, part, folded).await
}

/// The document folded of the chain `part`, with up to where it is folded; `None` if nothing is -
/// also where its head is there and nothing folded of it.
pub(crate) async fn document(pool: &PgPool, part: PartKey) -> StoreResult<Option<FoldedDocument>> {
    let statement = format!("SELECT folded, folded_end FROM state_chains WHERE {OF_PART}");
    let mut query = sqlx::query_as(sql(statement));
    for value in columns(part) {
        query = query.bind(value);
    }
    let row: Option<(Option<Value>, Option<i64>)> =
        query.fetch_optional(pool).await.map_err(failed(part))?;
    Ok(row.and_then(|(document, end)| {
        Some(FoldedDocument { document: document?, end: position(end?) })
    }))
}

/// The items folded of the chain `part` about one of `about`, every one for `None`, in the order of
/// their positions: through the index of the message each is about.
pub(crate) async fn items(
    pool: &PgPool,
    part: PartKey,
    about: Option<&[MessageId]>,
) -> StoreResult<Vec<(Position, Value)>> {
    let asked = about.map_or("", |_| " AND about = ANY($5)");
    let statement =
        format!("SELECT seq, item FROM state_folded_items WHERE {OF_PART}{asked} ORDER BY seq");
    let mut query = sqlx::query_as(sql(statement));
    for value in columns(part) {
        query = query.bind(value);
    }
    if let Some(about) = about {
        query = query.bind(about.iter().map(ToString::to_string).collect::<Vec<_>>());
    }
    let rows: Vec<(i64, Value)> = query.fetch_all(pool).await.map_err(failed(part))?;
    Ok(rows.into_iter().map(|(at, item)| (position(at), item)).collect())
}

/// The items folded of the chain `part` at the positions `range` holds, newest first, those that
/// meet `filter` as far as SQL judges it (`Condition`), at most `limit`.
pub(crate) async fn items_before(
    pool: &PgPool,
    part: PartKey,
    range: Range<Position>,
    filter: Option<&Filter<FieldPath>>,
    limit: usize,
) -> StoreResult<Vec<(Position, Value)>> {
    let condition = filter.map(|filter| Condition::of(filter, "item", 8));
    let meeting = condition.as_ref().map_or("true", |condition| condition.sql.as_str());
    let statement = format!(
        "SELECT seq, item FROM state_folded_items WHERE {OF_PART} AND seq >= $5 AND seq < $6 AND {meeting} ORDER BY seq DESC LIMIT $7"
    );
    let mut query = sqlx::query_as(sql(statement));
    for value in columns(part) {
        query = query.bind(value);
    }
    let query = query
        .bind(seq(range.start))
        .bind(seq(range.end))
        .bind(i64::try_from(limit).unwrap_or(i64::MAX));
    let query = match &condition {
        Some(condition) => condition.bound(query),
        None => query,
    };
    let rows: Vec<(i64, Value)> = query.fetch_all(pool).await.map_err(failed(part))?;
    Ok(rows.into_iter().map(|(at, item)| (position(at), item)).collect())
}
