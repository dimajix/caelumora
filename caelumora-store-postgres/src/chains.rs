//! A chain of a state, as the Postgres store keeps it (issues 379, 380, 657): a row per node in
//! `state_chain_nodes`, by the state's key, the chain's name and the node's position (`seq`), each
//! with the message it is about, which an index finds it by, and its head in `state_chains`. A put
//! writes both in the transaction of the state, so that no node is there past what its head was
//! written with.

use crate::connection::{sql, Connection};
use async_trait::async_trait;
use caelumora_domain::chain::{Node, Order, Position};
use caelumora_domain::message::MessageId;
use caelumora_domain::store::state::ChainReader;
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_store::kept_chain::new_nodes;
use serde_json::Value;
use sqlx::postgres::PgConnection;
use sqlx::types::Json;
use std::ops::Range;
use std::sync::Arc;

/// The condition that names a state by its key - its kind, its channel, its holder - and a part of
/// it by its name, bound as the first four parameters.
pub(crate) const OF_PART: &str = "kind = $1 AND channel_id = $2 AND holder = $3 AND part = $4";

/// The key of a state and the name of one of its parts, as the columns keep them.
pub(crate) type PartKey = [String; 4];

/// The position after the last node of the chain `key` names, which `name` names where it fails.
async fn end(conn: &mut PgConnection, key: &PartKey, name: &str) -> StoreResult<Position> {
    let statement =
        format!("SELECT COALESCE(MAX(seq) + 1, 0) FROM state_chain_nodes WHERE {OF_PART}");
    let mut query = sqlx::query_scalar(sql(statement));
    for value in key {
        query = query.bind(value);
    }
    let end: i64 = query.fetch_one(&mut *conn).await.map_err(failed(name))?;
    Ok(position(end))
}

/// Writes `nodes` - what the holder's chain added since it was stored, each with the message it is
/// about - and its `head` into the chain `key` names, which `name` names where it fails: the
/// nodes, then the head.
///
/// # Errors
/// If they do not fit what is kept (`new_nodes`), or cannot be written.
pub(crate) async fn append(
    conn: &mut PgConnection,
    key: &PartKey,
    name: &str,
    nodes: Vec<(Node<Value>, Option<MessageId>)>,
    head: Value,
) -> StoreResult<()> {
    let kept_end = end(conn, key, name).await?;
    let nodes = nodes.into_iter().map(|(node, about)| {
        let Node { seq, digest, parent, entry } = node;
        Node { seq, digest, parent, entry: (entry, about) }
    });
    let added = new_nodes(kept_end, nodes.collect())
        .map_err(|e| StoreError::Backend(format!("what {name} added does not fit: {e}")))?;
    if !added.is_empty() {
        let seqs: Vec<i64> = added.iter().map(|node| seq(node.seq)).collect();
        let about: Vec<Option<String>> =
            added.iter().map(|node| node.entry.1.map(|id| id.to_string())).collect();
        let rows: Vec<Value> = added
            .into_iter()
            .map(|Node { seq, digest, parent, entry: (entry, _) }| {
                serde_json::to_value(Node { seq, digest, parent, entry })
            })
            .collect::<Result<_, _>>()
            .map_err(|e| StoreError::Backend(format!("{name} cannot be written: {e}")))?;
        let insert = "INSERT INTO state_chain_nodes (kind, channel_id, holder, part, seq, about, node) \
            SELECT $1, $2, $3, $4, seq, about, node FROM UNNEST($5::bigint[], $6::text[], $7::jsonb[]) AS given(seq, about, node)";
        let mut query = sqlx::query(insert);
        for value in key {
            query = query.bind(value);
        }
        query.bind(seqs).bind(about).bind(rows).execute(&mut *conn).await.map_err(failed(name))?;
    }
    let upsert = "INSERT INTO state_chains (kind, channel_id, holder, part, head) VALUES ($1, $2, $3, $4, $5) \
        ON CONFLICT (kind, channel_id, holder, part) DO UPDATE SET head = EXCLUDED.head";
    let mut query = sqlx::query(upsert);
    for value in key {
        query = query.bind(value);
    }
    query.bind(Json(head)).execute(&mut *conn).await.map_err(failed(name))?;
    Ok(())
}

/// The nodes of the chain `key` names at the positions `range` holds, in the order `order`, at
/// most `limit`.
pub(crate) async fn nodes(
    conn: &mut PgConnection,
    key: &PartKey,
    name: &str,
    range: Range<Position>,
    order: Order,
    limit: Option<usize>,
) -> StoreResult<Vec<Node<Value>>> {
    let direction = match order {
        Order::OldestFirst => "ASC",
        Order::NewestFirst => "DESC",
    };
    let statement = format!(
        "SELECT node FROM state_chain_nodes WHERE {OF_PART} AND seq >= $5 AND seq < $6 ORDER BY seq {direction} LIMIT $7"
    );
    let mut query = sqlx::query_scalar(sql(statement));
    for value in key {
        query = query.bind(value);
    }
    let limit = limit.and_then(|limit| i64::try_from(limit).ok());
    let nodes: Vec<Json<Node<Value>>> = query
        .bind(seq(range.start))
        .bind(seq(range.end))
        .bind(limit)
        .fetch_all(&mut *conn)
        .await
        .map_err(failed(name))?;
    Ok(nodes.into_iter().map(|Json(node)| node).collect())
}

/// A chain of a state, read over a connection of the store's pool call by call.
pub(crate) struct PgChain {
    connection: Arc<Connection>,
    key: PartKey,
    name: String,
}

impl PgChain {
    /// The chain `key` names, which `name` names where it fails.
    pub(crate) fn new(connection: Arc<Connection>, key: PartKey, name: String) -> Self {
        Self { connection, key, name }
    }
}

#[async_trait]
impl ChainReader for PgChain {
    async fn head(&self) -> StoreResult<Value> {
        let statement = format!("SELECT head FROM state_chains WHERE {OF_PART}");
        let mut query = sqlx::query_scalar(sql(statement));
        for value in &self.key {
            query = query.bind(value);
        }
        let pool = self.connection.pool().await?;
        let head: Option<Option<Value>> =
            query.fetch_optional(pool).await.map_err(failed(&self.name))?;
        Ok(head.flatten().unwrap_or(Value::Null))
    }

    async fn end(&self) -> StoreResult<Position> {
        let mut conn = self.connection.acquire().await?;
        end(&mut conn, &self.key, &self.name).await
    }

    async fn nodes(
        &self,
        range: Range<Position>,
        order: Order,
        limit: Option<usize>,
    ) -> StoreResult<Vec<Node<Value>>> {
        let mut conn = self.connection.acquire().await?;
        nodes(&mut conn, &self.key, &self.name, range, order, limit).await
    }

    /// Through the index of the message each node is about.
    async fn about(&self, messages: &[MessageId]) -> StoreResult<Vec<Node<Value>>> {
        let statement = format!(
            "SELECT node FROM state_chain_nodes WHERE {OF_PART} AND about = ANY($5) ORDER BY seq"
        );
        let mut query = sqlx::query_scalar(sql(statement));
        for value in &self.key {
            query = query.bind(value);
        }
        let pool = self.connection.pool().await?;
        let nodes: Vec<Json<Node<Value>>> = query
            .bind(messages.iter().map(ToString::to_string).collect::<Vec<_>>())
            .fetch_all(pool)
            .await
            .map_err(failed(&self.name))?;
        Ok(nodes.into_iter().map(|Json(node)| node).collect())
    }
}

/// `position` as a column keeps it.
pub(crate) fn seq(position: Position) -> i64 {
    i64::try_from(position.get()).unwrap_or(i64::MAX)
}

/// The position a column keeps.
pub(crate) fn position(seq: i64) -> Position {
    Position::new(u64::try_from(seq).unwrap_or(0))
}

/// An error of the database, as the failure of what `name` names.
pub(crate) fn failed(name: &str) -> impl FnOnce(sqlx::Error) -> StoreError + '_ {
    move |err| StoreError::Backend(format!("{name}: {err}"))
}
