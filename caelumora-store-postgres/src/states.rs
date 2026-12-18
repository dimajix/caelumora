//! The states, as the Postgres store keeps them (issues 04, 657): each by its kind and its key -
//! its channel and its holder, '' for the channel's own - in generic tables: its document in
//! `states`, as serde writes it, written whole by every put, with whether it has work under way;
//! its chains (`chains`), what they fold (`folded`), and its values kept by digest in
//! `state_kept_values`. A put writes all of it in one transaction, so that a crash leaves nothing
//! between.

use crate::chains::{self, failed, PgChain};
use crate::connection::sql;
use crate::{folded, PostgresStore};
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::chain::{Order, Position};
use caelumora_domain::channel::ChannelId;
use caelumora_domain::digest::Digest;
use caelumora_domain::message::MessageId;
use caelumora_domain::query::{FieldPath, Filter};
use caelumora_domain::store::state::{ChainReader, Fold, PartKey, StateKey, StateKind};
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_store::states::fold_anew;
use caelumora_store::{FoldedDocument, JournaledDocument, StateStore, StateWrite};
use serde_json::Value;
use sqlx::types::Json;
use std::collections::BTreeMap;
use std::ops::Range;
use std::str::FromStr;
use std::sync::Arc;

/// The tables of the states and their parts, each by `channel_id` and by `holder`.
const TABLES: &[&str] =
    &["states", "state_chains", "state_chain_nodes", "state_folded_items", "state_kept_values"];

/// The condition that names a state by its key, bound as the first three parameters.
const OF_STATE: &str = "kind = $1 AND channel_id = $2 AND holder = $3";

/// The condition that names a state by its key - its kind, its channel, its holder - and a part of
/// it by its name, bound as the first four parameters.
pub(crate) const OF_PART: &str = "kind = $1 AND channel_id = $2 AND holder = $3 AND part = $4";

/// The holder of the state `key` as the column keeps it: '' for the channel's own.
pub(crate) fn holder(key: StateKey) -> String {
    key.holder().map(|holder| holder.to_string()).unwrap_or_default()
}

/// The part `part` as the columns keep it, in the order `OF_PART` binds them.
pub(crate) fn columns(part: PartKey) -> [String; 4] {
    let key = part.state_key();
    [
        part.kind().name().to_string(),
        key.channel().to_string(),
        holder(key),
        part.name().to_string(),
    ]
}

/// The states by their core, each put in one transaction (issue 657).
#[async_trait]
impl StateStore for PostgresStore {
    async fn document(
        &self,
        kind: StateKind,
        key: StateKey,
    ) -> StoreResult<Option<JournaledDocument>> {
        let name = format!("the {kind} of {key}");
        let statement = format!("SELECT body FROM states WHERE {OF_STATE}");
        let pool = self.connection.pool().await?;
        let body: Option<Value> = sqlx::query_scalar(sql(statement))
            .bind(kind.name())
            .bind(key.channel().to_string())
            .bind(holder(key))
            .fetch_optional(pool)
            .await
            .map_err(failed(&name))?;
        Ok(body.map(|snapshot| JournaledDocument { snapshot, journal: Vec::new() }))
    }

    /// The values kept, the chains, what they fold, and the document, in one transaction; what is
    /// marked stored is marked once it is committed.
    async fn write(&self, kind: StateKind, key: StateKey, write: StateWrite) -> StoreResult<()> {
        let name = format!("the {kind} of {key}");
        let mut tx = self.connection.begin().await?;
        for (part, values) in write.kept {
            if values.is_empty() {
                continue;
            }
            let part = PartKey::new(kind, key, part);
            let digests: Vec<String> =
                values.iter().map(|(digest, _)| digest.to_string()).collect();
            let values: Vec<Value> = values.into_iter().map(|(_, value)| value).collect();
            let insert =
                "INSERT INTO state_kept_values (kind, channel_id, holder, part, digest, value) \
                SELECT $1, $2, $3, $4, digest, value FROM UNNEST($5::text[], $6::jsonb[]) AS given(digest, value) \
                ON CONFLICT DO NOTHING";
            let mut query = sqlx::query(insert);
            for value in columns(part) {
                query = query.bind(value);
            }
            query.bind(digests).bind(values).execute(&mut *tx).await.map_err(failed(part))?;
        }
        for (chain, added) in write.chains {
            let chain = PartKey::new(kind, key, chain);
            chains::append(&mut tx, chain, added.nodes, added.head).await?;
        }
        for (chain, taken) in write.folded {
            folded::write(&mut tx, PartKey::new(kind, key, chain), taken).await?;
        }
        let upsert = "INSERT INTO states (kind, channel_id, holder, has_work_under_way, body) VALUES ($1, $2, $3, $4, $5) \
            ON CONFLICT (kind, channel_id, holder) DO UPDATE SET has_work_under_way = EXCLUDED.has_work_under_way, body = EXCLUDED.body";
        sqlx::query(upsert)
            .bind(kind.name())
            .bind(key.channel().to_string())
            .bind(holder(key))
            .bind(write.under_way)
            .bind(Json(write.document))
            .execute(&mut *tx)
            .await
            .map_err(failed(&name))?;
        tx.commit().await.map_err(failed(&name))
    }

    fn chain(&self, chain: PartKey) -> Box<dyn ChainReader + '_> {
        Box::new(PgChain::new(Arc::clone(&self.connection), chain))
    }

    async fn kept(
        &self,
        part: PartKey,
        digests: &[Digest],
    ) -> StoreResult<BTreeMap<Digest, Value>> {
        let statement = format!(
            "SELECT digest, value FROM state_kept_values WHERE {OF_PART} AND digest = ANY($5)"
        );
        let mut query = sqlx::query_as(sql(statement));
        for value in columns(part) {
            query = query.bind(value);
        }
        let wanted: Vec<String> = digests.iter().map(ToString::to_string).collect();
        let pool = self.connection.pool().await?;
        let found: Vec<(String, Value)> =
            query.bind(&wanted).fetch_all(pool).await.map_err(failed(part))?;
        let mut found: BTreeMap<String, Value> = found.into_iter().collect();
        Ok(digests
            .iter()
            .zip(&wanted)
            .filter_map(|(digest, wanted)| found.remove(wanted).map(|value| (*digest, value)))
            .collect())
    }

    async fn items(
        &self,
        chain: PartKey,
        about: Option<&[MessageId]>,
    ) -> StoreResult<Vec<(Position, Value)>> {
        folded::items(self.connection.pool().await?, chain, about).await
    }

    async fn items_before(
        &self,
        chain: PartKey,
        range: Range<Position>,
        filter: Option<&Filter<FieldPath>>,
        limit: usize,
    ) -> StoreResult<Vec<(Position, Value)>> {
        let pool = self.connection.pool().await?;
        folded::items_before(pool, chain, range, filter, limit).await
    }

    async fn folded(&self, chain: PartKey) -> StoreResult<Option<FoldedDocument>> {
        folded::document(self.connection.pool().await?, chain).await
    }

    /// In one transaction, which holds the chain's row first, so that no put comes between: the
    /// nodes read, and what folding them made put in place of what was folded.
    async fn refold(&self, chain: PartKey, fold: &dyn Fold) -> StoreResult<()> {
        let mut tx = self.connection.begin().await?;
        folded::hold(&mut tx, chain).await?;
        let all = Position::START..Position::MAX;
        let nodes = chains::nodes(&mut tx, chain, all, Order::OldestFirst, None).await?;
        folded::replace(&mut tx, chain, fold_anew(chain, fold, &nodes)?).await?;
        tx.commit().await.map_err(failed(chain))
    }

    /// Read from the partial index of `has_work_under_way`.
    async fn under_way(&self, kind: StateKind) -> StoreResult<Vec<ChannelId>> {
        let pool = self.connection.pool().await?;
        let name = "the index of the work under way";
        let channels: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT channel_id FROM states WHERE kind = $1 AND has_work_under_way",
        )
        .bind(kind.name())
        .fetch_all(pool)
        .await
        .map_err(failed(name))?;
        channels
            .iter()
            .map(|channel| {
                ChannelId::from_str(channel).map_err(|_| {
                    StoreError::Backend(format!("{name} holds a channel that is none"))
                })
            })
            .collect()
    }

    async fn delete_channel(&self, channel: ChannelId) -> StoreResult<()> {
        let name = format!("the states of channel {channel}");
        delete(self, "channel_id", channel.to_string(), &name).await
    }

    async fn delete_held_by(&self, holder: ActorId) -> StoreResult<()> {
        let name = format!("the states of {holder}");
        delete(self, "holder", holder.to_string(), &name).await
    }
}

/// Deletes the rows of every table of the states whose `column` is `value`, in one transaction.
async fn delete(store: &PostgresStore, column: &str, value: String, name: &str) -> StoreResult<()> {
    let mut tx = store.connection.begin().await?;
    for table in TABLES {
        sqlx::query(sql(format!("DELETE FROM {table} WHERE {column} = $1")))
            .bind(&value)
            .execute(&mut *tx)
            .await
            .map_err(failed(name))?;
    }
    tx.commit().await.map_err(failed(name))
}
