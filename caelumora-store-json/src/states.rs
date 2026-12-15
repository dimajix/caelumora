//! The states as JSON files (issues 193, 657), where a `StateLayout` puts them (issue 554), each by
//! its kind and its key: in the directory of its channel, below that of its kind, under the name of
//! its holder - `channel` for the channel's own -, its document as `<holder>.json` and its parts
//! beside it, each in a directory `<holder>.<part>` - a chain (`chains`) and what it folds
//! (`folded`), or values kept by digest, a file `<digest>.json` each.
//!
//! A document is kept as a snapshot and a journal: the state as it was last written whole in
//! `<holder>.json`, and what changed since as one line per put in `<holder>.jsonl`. A put appends a
//! line, or writes a new snapshot and empties the journal once the journal is at least as large as
//! the snapshot and `journal_floor`. What a crash leaves is read as it is: a torn last line is
//! dropped, a journal that survived its snapshot replays onto it without effect, since replaying is
//! idempotent, and parts written before a first snapshot that never came are gone with the next
//! first put.

use super::chains::{self, JsonChain};
use super::folded;
use super::layout::{entries_in, StateLayout};
use super::{delete_if_exists, make_parent, read_json_opt, to_backend_error, write_json_atomic};
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::chain::{Node, Order, Position};
use caelumora_domain::channel::ChannelId;
use caelumora_domain::digest::Digest;
use caelumora_domain::message::MessageId;
use caelumora_domain::query::{FieldPath, Filter};
use caelumora_domain::store::state::{ChainReader, Fold, PartKey, StateKey, StateKind};
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_store::states::fold_anew;
use caelumora_store::{FoldedDocument, JournaledDocument, StateStore, StateWrite};
use futures::TryStreamExt;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::fs;
use tokio::fs::OpenOptions;
use tokio::io::AsyncWriteExt;
use tracing::{debug, warn};

/// A journal is folded into its snapshot once it is at least as large as
/// the snapshot, and at least this large (issue 193): small states are not
/// written whole at every other put. `journal_floor` of the configuration.
pub const DEFAULT_JOURNAL_FLOOR: u64 = 64 * 1024;

/// The name a state's files have in the directory of its kind for the state of a channel itself.
const OF_THE_CHANNEL: &str = "channel";

/// The states in JSON files, where a layout puts them: the state store of a backend over files.
#[derive(Debug)]
pub struct JsonStates {
    layout: Arc<dyn StateLayout>,
    journal_floor: u64,
}

impl JsonStates {
    /// The states where `layout` puts them, a journal folded into its snapshot once it is
    /// `journal_floor` large, if that is more than the snapshot.
    pub fn new(layout: Arc<dyn StateLayout>, journal_floor: u64) -> Self {
        Self { layout, journal_floor }
    }

    /// The directory of the states of `kind` in the channel of `key`, and the name of the files of
    /// the state `key` in it.
    async fn place(&self, kind: StateKind, key: StateKey) -> StoreResult<(PathBuf, String)> {
        let dir = self.layout.channel(key.channel()).await?.join(kind.name());
        let name = key.holder().map_or_else(|| OF_THE_CHANNEL.to_string(), |of| of.to_string());
        Ok((dir, name))
    }

    /// The snapshot of the state `key` of `kind`.
    async fn snapshot(&self, kind: StateKind, key: StateKey) -> StoreResult<PathBuf> {
        let (dir, name) = self.place(kind, key).await?;
        Ok(dir.join(format!("{name}.json")))
    }

    /// The directory of the part `part`.
    async fn part(&self, part: PartKey) -> StoreResult<PathBuf> {
        let (dir, name) = self.place(part.kind(), part.state_key()).await?;
        Ok(dir.join(format!("{name}.{}", part.name())))
    }

    /// The directory of the part `part`, as it is read: `None` while no snapshot of its state is
    /// stored, so that what a crash left before a first snapshot is not taken for what the state
    /// holds.
    async fn held_part(&self, part: PartKey) -> StoreResult<Option<PathBuf>> {
        if size_of(&self.snapshot(part.kind(), part.state_key()).await?).await?.is_none() {
            return Ok(None);
        }
        self.part(part).await.map(Some)
    }

    /// The entry of the state `key` of `kind` in the index of the work under way (issue 388): an
    /// empty file `<kind>.<channel_id>.<holder>`.
    fn under_way_path(&self, kind: StateKind, key: StateKey) -> PathBuf {
        let name = key.holder().map_or_else(|| OF_THE_CHANNEL.to_string(), |of| of.to_string());
        self.layout.under_way().join(format!("{kind}.{}.{name}", key.channel()))
    }

    /// Removes what a crash left of the state `key` of `kind` before its first snapshot: every file
    /// and directory of its name.
    async fn forget_left(&self, kind: StateKind, key: StateKey) -> StoreResult<()> {
        let (dir, name) = self.place(kind, key).await?;
        remove_named(&dir, &name).await
    }

    /// Writes `document` - or `changes`, as a line of its journal - as the document of the state
    /// whose snapshot is at `path`: as a line, or - if there is no snapshot yet, or the journal is
    /// as large as the snapshot and `journal_floor` - as a new snapshot, after which the journal is
    /// emptied. The sizes are asked of the file system every time; nothing is kept between puts.
    async fn store_document(
        &self,
        path: &Path,
        document: &Value,
        changes: &Value,
    ) -> StoreResult<()> {
        make_parent(path).await?;
        let journal = journal_path(path);
        let journal_len = size_of(&journal).await?.unwrap_or(0);
        match size_of(path).await? {
            Some(snapshot_len) if journal_len < snapshot_len.max(self.journal_floor) => {
                debug!("Appending to the journal {}", journal.display());
                let whole = cut_torn(&journal, journal_len).await?;
                append_line(&journal, whole, changes).await
            }
            _ => {
                debug!("Writing the snapshot {}", path.display());
                write_json_atomic(path, document).await?;
                delete_if_exists(&journal).await.map(drop)
            }
        }
    }

    /// Takes out of the index of the work under way every entry whose kind, channel and holder, as
    /// written in its name, `matches`.
    async fn leave_under_way(&self, matches: impl Fn(&str, &str, &str) -> bool) -> StoreResult<()> {
        for (name, path) in under_way_entries(&self.layout.under_way()).await? {
            if let Some((kind, channel, holder)) = split_entry(&name) {
                if matches(kind, channel, holder) {
                    delete_if_exists(&path).await?;
                }
            }
        }
        Ok(())
    }
}

/// The journal of the state whose snapshot is at `path`: `<holder>.jsonl`.
fn journal_path(path: &Path) -> PathBuf {
    path.with_extension("jsonl")
}

/// The size of the file at `path`, `None` if there is none.
async fn size_of(path: &Path) -> StoreResult<Option<u64>> {
    match fs::metadata(path).await {
        Ok(metadata) => Ok(Some(metadata.len())),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(to_backend_error(err)),
    }
}

/// Creates the empty file `path` unless it exists, and the directory it lies in.
async fn create_if_missing(path: &Path) -> StoreResult<()> {
    make_parent(path).await?;
    match OpenOptions::new().write(true).create_new(true).open(path).await {
        Ok(_) => Ok(()),
        Err(err) if err.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(err) => Err(to_backend_error(err)),
    }
}

async fn delete_dir_if_exists(path: &Path) -> StoreResult<bool> {
    match fs::remove_dir_all(path).await {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
        Err(err) => Err(to_backend_error(err)),
    }
}

/// Removes every file and directory in `dir` named `name` or `name.<anything>`.
async fn remove_named(dir: &Path, name: &str) -> StoreResult<()> {
    let prefix = format!("{name}.");
    let entries: Vec<_> = entries_in(dir.to_path_buf()).try_collect().await?;
    for entry in entries {
        let found = entry.file_name();
        if found.to_str().is_some_and(|found| found == name || found.starts_with(&prefix)) {
            let path = entry.path();
            match entry.file_type().await.map_err(to_backend_error)?.is_dir() {
                true => delete_dir_if_exists(&path).await?,
                false => delete_if_exists(&path).await?,
            };
        }
    }
    Ok(())
}

/// The entries of the index of the work under way in `dir`, each by its name; none if there is no
/// index.
async fn under_way_entries(dir: &Path) -> StoreResult<Vec<(String, PathBuf)>> {
    let named = entries_in(dir.to_path_buf())
        .map_ok(|entry| (entry.file_name().to_string_lossy().into_owned(), entry.path()));
    named.try_collect().await
}

/// Cuts the journal at `journal`, `len` bytes long, back to after its last whole line, should a
/// crash have torn its last one, so that the next line does not join it. Returns how long it is
/// then.
async fn cut_torn(journal: &Path, len: u64) -> StoreResult<u64> {
    if len == 0 {
        return Ok(0);
    }
    let text = fs::read(journal).await.map_err(to_backend_error)?;
    if text.ends_with(b"\n") {
        return Ok(len);
    }
    let whole = text.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1) as u64;
    warn!("The journal {} ends in a torn line, left by a crash; it is cut", journal.display());
    let file = OpenOptions::new().write(true).open(journal).await.map_err(to_backend_error)?;
    file.set_len(whole).await.map_err(to_backend_error)?;
    Ok(whole)
}

/// The kind, the channel and the holder an entry of the index of the work under way names.
fn split_entry(name: &str) -> Option<(&str, &str, &str)> {
    let (kind, rest) = name.split_once('.')?;
    let (channel, holder) = rest.split_once('.')?;
    Some((kind, channel, holder))
}

/// The document whose snapshot is at `path`, with the lines of its journal; `None` if there is no
/// snapshot. A last line the journal does not end with a newline and that does not parse is what a
/// crash during an append left, and is dropped; any other line that does not parse is a corrupt
/// state.
async fn read_document(path: &Path) -> StoreResult<Option<JournaledDocument>> {
    let Some(snapshot) = read_json_opt::<Value>(path).await? else { return Ok(None) };
    let journal = journal_path(path);
    let text = match fs::read_to_string(&journal).await {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
        Err(err) => return Err(to_backend_error(err)),
    };
    let torn = !text.is_empty() && !text.ends_with('\n');
    let lines: Vec<&str> = text.lines().collect();
    let mut read = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        match serde_json::from_str(line) {
            Ok(changes) => read.push(changes),
            Err(err) if torn && at + 1 == lines.len() => {
                warn!(
                    "The journal {} ends in a torn line, left by a crash; it is dropped: {}",
                    journal.display(),
                    err
                );
            }
            Err(err) => {
                return Err(StoreError::Unreadable {
                    what: format!("line {} of the journal of a stored state: {err}", at + 1),
                })
            }
        }
    }
    Ok(Some(JournaledDocument { snapshot, journal: read }))
}

/// Appends `changes` as one line to the journal at `journal`, which is `len_before` bytes long.
/// Should the write fail, the journal is cut back to what it was, so that a torn line is never
/// followed by a good one.
async fn append_line(journal: &Path, len_before: u64, changes: &Value) -> StoreResult<()> {
    let mut line = serde_json::to_vec(changes).map_err(to_backend_error)?;
    line.push(b'\n');
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(journal)
        .await
        .map_err(to_backend_error)?;
    // A tokio file hands the write to a blocking task: flushed, it is done
    // before the put returns, and the next put sees the journal's size.
    let written = match file.write_all(&line).await {
        Ok(()) => file.flush().await,
        Err(err) => Err(err),
    };
    if let Err(err) = written {
        let _ = file.set_len(len_before).await;
        return Err(to_backend_error(err));
    }
    Ok(())
}

/// The states by their core (issue 657).
#[async_trait]
impl StateStore for JsonStates {
    async fn document(
        &self,
        kind: StateKind,
        key: StateKey,
    ) -> StoreResult<Option<JournaledDocument>> {
        let path = self.snapshot(kind, key).await?;
        debug!("Reading the state {}", path.display());
        read_document(&path).await
    }

    /// What a crash left of a state never stored first, then the values kept, the chains, what they
    /// fold, then the document. The index of the work under way is entered before the document and
    /// left after it: what a crash leaves between the two is a session started for nothing, never
    /// work that is not started.
    async fn write(&self, kind: StateKind, key: StateKey, write: StateWrite) -> StoreResult<()> {
        let snapshot = self.snapshot(kind, key).await?;
        if size_of(&snapshot).await?.is_none() {
            self.forget_left(kind, key).await?;
        }
        for (part, values) in write.kept {
            let dir = self.part(PartKey::new(kind, key, part)).await?;
            fs::create_dir_all(&dir).await.map_err(to_backend_error)?;
            for (digest, value) in values {
                let path = dir.join(format!("{digest}.json"));
                if size_of(&path).await?.is_none() {
                    write_json_atomic(&path, &value).await?;
                }
            }
        }
        for (chain, added) in write.chains {
            let chain = PartKey::new(kind, key, chain);
            chains::append(&self.part(chain).await?, chain, added.nodes, added.head).await?;
        }
        for (chain, taken) in write.folded {
            folded::write(&self.part(PartKey::new(kind, key, chain)).await?, taken).await?;
        }
        let under_way = self.under_way_path(kind, key);
        if write.under_way {
            create_if_missing(&under_way).await?;
            self.store_document(&snapshot, &write.document, &write.changes).await
        } else {
            self.store_document(&snapshot, &write.document, &write.changes).await?;
            delete_if_exists(&under_way).await.map(drop)
        }
    }

    fn chain(&self, chain: PartKey) -> Box<dyn ChainReader + '_> {
        Box::new(StateChain { states: self, chain })
    }

    async fn kept(
        &self,
        part: PartKey,
        digests: &[Digest],
    ) -> StoreResult<BTreeMap<Digest, Value>> {
        let Some(dir) = self.held_part(part).await? else { return Ok(BTreeMap::new()) };
        let mut found = BTreeMap::new();
        for digest in digests {
            if let Some(value) = read_json_opt(&dir.join(format!("{digest}.json"))).await? {
                found.insert(*digest, value);
            }
        }
        Ok(found)
    }

    async fn items(
        &self,
        chain: PartKey,
        about: Option<&[MessageId]>,
    ) -> StoreResult<Vec<(Position, Value)>> {
        let Some(dir) = self.held_part(chain).await? else { return Ok(Vec::new()) };
        folded::items(&dir, about).await
    }

    /// Judges `filter` on every item it reads.
    async fn items_before(
        &self,
        chain: PartKey,
        range: Range<Position>,
        filter: Option<&Filter<FieldPath>>,
        limit: usize,
    ) -> StoreResult<Vec<(Position, Value)>> {
        let Some(dir) = self.held_part(chain).await? else { return Ok(Vec::new()) };
        folded::items_before(&dir, range, filter, limit).await
    }

    async fn folded(&self, chain: PartKey) -> StoreResult<Option<FoldedDocument>> {
        let Some(dir) = self.held_part(chain).await? else { return Ok(None) };
        folded::document(&dir).await
    }

    /// Not under a lock, unlike what the core asks - a deviation named here: the JSON store has
    /// none for a state, which has one writer, also across the programs over the same files, which
    /// hold a session apart (`SessionLocks`, issue 554). Folding anew is what that writer does as
    /// it loads the state; a `rebuild` from elsewhere may meet one of its puts.
    async fn refold(&self, chain: PartKey, fold: &dyn Fold) -> StoreResult<()> {
        let dir = self.part(chain).await?;
        let all = Position::START..Position::MAX;
        let nodes = JsonChain::new(dir.clone()).nodes(all, Order::OldestFirst, None).await?;
        folded::replace(&dir, fold_anew(chain, fold, &nodes)?).await
    }

    async fn under_way(&self, kind: StateKind) -> StoreResult<Vec<ChannelId>> {
        let mut channels = HashSet::new();
        for (name, _) in under_way_entries(&self.layout.under_way()).await? {
            let named =
                split_entry(&name).and_then(|(of, channel, _)| Some((of, channel.parse().ok()?)));
            let Some((of, channel)) = named else {
                warn!("The index of the work under way holds a file that names no channel: {name}");
                continue;
            };
            if of == kind.name() {
                channels.insert(channel);
            }
        }
        Ok(channels.into_iter().collect())
    }

    async fn delete_channel(&self, channel: ChannelId) -> StoreResult<()> {
        debug!("Deleting the states of channel {}", channel);
        delete_dir_if_exists(&self.layout.channel(channel).await?).await?;
        let channel = channel.to_string();
        self.leave_under_way(|_, of, _| of == channel).await
    }

    async fn delete_held_by(&self, holder: ActorId) -> StoreResult<()> {
        let name = holder.to_string();
        for channel in self.layout.every_channel().await? {
            let kinds: Vec<_> = entries_in(channel).try_collect().await?;
            for kind in kinds {
                remove_named(&kind.path(), &name).await?;
            }
        }
        self.leave_under_way(|_, _, of| of == name).await
    }
}

/// A chain of a state, read where its directory is when it is read.
struct StateChain<'a> {
    states: &'a JsonStates,
    chain: PartKey,
}

impl StateChain<'_> {
    /// The chain as kept in its directory; `None` while the state has no snapshot.
    async fn kept(&self) -> StoreResult<Option<JsonChain>> {
        let dir = self.states.held_part(self.chain).await?;
        Ok(dir.map(JsonChain::new))
    }
}

/// An empty chain while the state has no snapshot.
#[async_trait]
impl ChainReader for StateChain<'_> {
    async fn head(&self) -> StoreResult<Value> {
        let Some(kept) = self.kept().await? else { return Ok(Value::Null) };
        kept.head().await
    }

    async fn end(&self) -> StoreResult<Position> {
        let Some(kept) = self.kept().await? else { return Ok(Position::START) };
        kept.end().await
    }

    async fn nodes(
        &self,
        range: Range<Position>,
        order: Order,
        limit: Option<usize>,
    ) -> StoreResult<Vec<Node<Value>>> {
        let Some(kept) = self.kept().await? else { return Ok(Vec::new()) };
        kept.nodes(range, order, limit).await
    }

    async fn about(&self, messages: &[MessageId]) -> StoreResult<Vec<Node<Value>>> {
        let Some(kept) = self.kept().await? else { return Ok(Vec::new()) };
        kept.about(messages).await
    }
}

#[cfg(test)]
mod tests {
    use super::super::layout::{entries_in, RuntimeLayout};
    use super::*;
    use caelumora_domain::actor::testing::context_in;
    use caelumora_domain::actor::{ActorEvent, ActorId, Envelope, EventContext};
    use caelumora_domain::agent::{AgentChannelState, AgentId};
    use caelumora_domain::channel::{ChannelState, ThreadId};
    use caelumora_domain::content::testing::make_content_ref;
    use caelumora_domain::history::{Attendance, Audience, Reader, Recorded};
    use caelumora_domain::message::testing::{id, make_message};
    use caelumora_domain::message::Message;
    use caelumora_domain::store::state::State;
    use caelumora_domain::turn::TurnState;
    use caelumora_domain::user::UserId;
    use caelumora_store::history::{Histories, HistoryStore};
    use futures::TryStreamExt;
    use std::fs as std_fs;
    use tempfile::tempdir;

    /// The states under `dir`, laid out as the JSON store lays them out.
    fn states(dir: &Path) -> Arc<JsonStates> {
        floored(dir, DEFAULT_JOURNAL_FLOOR)
    }

    /// `states`, a journal folded into its snapshot once it is `journal_floor` large.
    fn floored(dir: &Path, journal_floor: u64) -> Arc<JsonStates> {
        Arc::new(JsonStates::new(Arc::new(RuntimeLayout::new(dir).unwrap()), journal_floor))
    }

    /// The snapshot of the state of `agent` in `channel`.
    async fn snapshot_of(states: &JsonStates, agent: AgentId, channel: ChannelId) -> PathBuf {
        states.snapshot(AgentChannelState::KIND, (agent, channel).into()).await.unwrap()
    }

    /// A layout that puts everything of a channel into a directory of its own, three levels down,
    /// and makes no directory itself, unlike that of the JSON store.
    #[derive(Debug)]
    struct Nested(PathBuf);

    impl Nested {
        fn channels(&self) -> PathBuf {
            self.0.join("one").join("two")
        }
    }

    #[async_trait]
    impl StateLayout for Nested {
        async fn channel(&self, channel: ChannelId) -> StoreResult<PathBuf> {
            Ok(self.channels().join(channel.to_string()))
        }

        async fn every_channel(&self) -> StoreResult<Vec<PathBuf>> {
            entries_in(self.channels()).map_ok(|entry| entry.path()).try_collect().await
        }

        fn under_way(&self) -> PathBuf {
            self.0.join("elsewhere").join("under_way")
        }
    }

    /// The states are kept wherever a layout puts them: nothing of the store assumes the places
    /// of the JSON store's own - written, read, listed as under way and deleted there.
    #[tokio::test]
    async fn a_layout_of_its_own_keeps_the_states_as_well() {
        let dir = tempdir().unwrap();
        let layout = Arc::new(Nested(dir.path().to_path_buf()));
        let states = JsonStates::new(layout, DEFAULT_JOURNAL_FLOOR);
        let store: &dyn StateStore = &states;
        let (agent, channel) = (AgentId::new(), ChannelId::new());
        let mut history = ChannelState::new(channel);
        history.push(&context_in(channel), make_message(id(1)));
        store.put(channel, &mut history).await.unwrap();
        let mut planning = AgentChannelState::default();
        planning.threads.entry(ThreadId::default()).or_default().turn = Some(TurnState::default());
        said(&mut planning, 1, 3);
        store.put((agent, channel), &mut planning).await.unwrap();

        let stored = store.get::<ChannelState>(channel).await.unwrap().expect("stored");
        assert_eq!(stored.history().digest(), history.history().digest(), "its history");
        assert!(same(&read(&states, agent, channel).await, &planning), "the agent's");
        let under_way = store.under_way(AgentChannelState::KIND).await.unwrap();
        assert_eq!(under_way, [channel], "listed as under way");
        assert!(dir.path().join("one").join("two").join(channel.to_string()).is_dir());
        assert!(!dir.path().join("runtime").exists(), "nothing of the store's own places");

        store.delete_held_by(ActorId::Agent(agent)).await.unwrap();
        let gone = store.get::<AgentChannelState>((agent, channel)).await.unwrap();
        assert!(gone.is_none(), "deleted by its holder, through every channel");
        store.delete_channel(channel).await.unwrap();
        assert!(store.get::<ChannelState>(channel).await.unwrap().is_none(), "and its channel");
    }

    #[tokio::test]
    async fn keeps_the_index_of_the_work_under_way() {
        let dir = tempdir().unwrap();

        // Read from the files: a store opened anew over them, as after a
        // restart, finds what was under way.
        let (agent, channel) = (AgentId::new(), ChannelId::new());
        let mut planning = AgentChannelState::default();
        planning.threads.entry(ThreadId::default()).or_default().turn = Some(TurnState::default());
        let written: Arc<dyn StateStore> = states(dir.path());
        written.put((agent, channel), &mut planning).await.unwrap();
        assert_eq!(states(dir.path()).under_way(AgentChannelState::KIND).await.unwrap(), [channel]);
    }

    /// The lines of the journal of the agent channel state of `agent` in
    /// `channel`, `None` if there is no journal.
    async fn journal_lines(
        states: &JsonStates,
        agent: AgentId,
        channel: ChannelId,
    ) -> Option<usize> {
        std_fs::read_to_string(journal_file(states, agent, channel).await)
            .ok()
            .map(|text| text.lines().count())
    }

    async fn journal_file(states: &JsonStates, agent: AgentId, channel: ChannelId) -> PathBuf {
        journal_path(&snapshot_of(states, agent, channel).await)
    }

    /// A state with messages `from..to` in its transcript, taken in as an
    /// agent takes them in from its channel's history - moving where it
    /// stands in it (issue 440) -, each with an attachment its transcript
    /// numbers, which grows its document with them.
    fn said(state: &mut AgentChannelState, from: u128, to: u128) {
        for n in from..to {
            let attached = make_content_ref(&format!("{n}.txt"), n.to_string().as_bytes());
            let mut message = Message { attachments: vec![attached], ..make_message(id(n)) };
            state.record.attachments.number(&mut message);
            state.record.transcript.push(ThreadId::default(), message);
            state.last_message = Some(id(n));
            state.heard.took(Position::new(n as u64));
        }
    }

    fn same(a: &AgentChannelState, b: &AgentChannelState) -> bool {
        serde_json::to_value(a).unwrap() == serde_json::to_value(b).unwrap()
    }

    /// The state of `agent` in `channel` as `states` reads it.
    async fn read(states: &JsonStates, agent: AgentId, channel: ChannelId) -> AgentChannelState {
        let store: &dyn StateStore = states;
        store.get((agent, channel)).await.unwrap().expect("stored")
    }

    #[tokio::test]
    async fn a_put_appends_what_changed_to_the_journal_and_a_get_replays_it() {
        let dir = tempdir().unwrap();
        let opened = states(dir.path());
        let store: &dyn StateStore = &*opened;
        let (agent, channel) = (AgentId::new(), ChannelId::new());
        let mut state = AgentChannelState::default();
        said(&mut state, 1, 3);
        store.put((agent, channel), &mut state).await.unwrap();
        assert_eq!(
            journal_lines(&opened, agent, channel).await,
            None,
            "the first put is the snapshot"
        );
        let snapshot = std_fs::metadata(snapshot_of(&opened, agent, channel).await).unwrap().len();

        said(&mut state, 3, 5);
        store.put((agent, channel), &mut state).await.unwrap();
        state.asleep = true;
        store.put((agent, channel), &mut state).await.unwrap();
        assert_eq!(journal_lines(&opened, agent, channel).await, Some(2), "one line per put");
        assert_eq!(
            std_fs::metadata(snapshot_of(&opened, agent, channel).await).unwrap().len(),
            snapshot,
            "the snapshot is untouched"
        );

        // Read from the files, by a store opened anew, as after a restart.
        let loaded = read(&states(dir.path()), agent, channel).await;
        assert!(same(&loaded, &state), "{loaded:?}");
        assert_eq!(loaded.record.transcript.messages(ThreadId::default()).len(), 4);
        assert_eq!(
            (loaded.last_message, loaded.heard.next()),
            (Some(id(4)), Position::new(5)),
            "where it stands in its channel's history (issue 440)"
        );
    }

    #[tokio::test]
    async fn the_journal_is_folded_into_the_snapshot_once_it_is_as_large() {
        let dir = tempdir().unwrap();
        let states = floored(dir.path(), 0);
        let store: &dyn StateStore = &*states;
        let (agent, channel) = (AgentId::new(), ChannelId::new());
        let mut state = AgentChannelState::default();
        said(&mut state, 1, 2);
        store.put((agent, channel), &mut state).await.unwrap();
        let path = snapshot_of(&states, agent, channel).await;
        let snapshot = std_fs::metadata(&path).unwrap().len();

        // Small puts go to the journal until it is as large as the snapshot.
        let mut puts = 0;
        while journal_lines(&states, agent, channel).await.is_some() || puts == 0 {
            store.put((agent, channel), &mut state).await.unwrap();
            puts += 1;
            assert!(puts < 1000, "the journal is never folded");
        }
        assert!(puts > 1, "the journal was used first");
        assert_eq!(
            std_fs::metadata(&path).unwrap().len(),
            snapshot,
            "the snapshot is the same state again"
        );

        said(&mut state, 2, 40);
        store.put((agent, channel), &mut state).await.unwrap();
        assert!(
            journal_lines(&states, agent, channel).await.is_some(),
            "a large put still goes to the journal"
        );
        store.put((agent, channel), &mut state).await.unwrap();
        assert_eq!(
            journal_lines(&states, agent, channel).await,
            None,
            "and the next one folds it, the journal being larger than the snapshot"
        );
        assert!(std_fs::metadata(&path).unwrap().len() > snapshot);
        assert!(same(&read(&states, agent, channel).await, &state));
    }

    #[tokio::test]
    async fn a_torn_last_line_is_dropped_and_a_corrupt_line_before_is_not() {
        let dir = tempdir().unwrap();
        let states = states(dir.path());
        let store: &dyn StateStore = &*states;
        let (agent, channel) = (AgentId::new(), ChannelId::new());
        let mut state = AgentChannelState::default();
        said(&mut state, 1, 2);
        store.put((agent, channel), &mut state).await.unwrap();
        said(&mut state, 2, 3);
        store.put((agent, channel), &mut state).await.unwrap();
        let before = read(&states, agent, channel).await;

        let journal = journal_file(&states, agent, channel).await;
        let good = std_fs::read_to_string(&journal).unwrap();
        std_fs::write(&journal, format!("{good}[{{\"transcript\": {{\"entr")).unwrap();
        let loaded = read(&states, agent, channel).await;
        assert!(same(&loaded, &before), "as of the last put that completed");
        let mut going_on = loaded;
        going_on.asleep = true;
        store.put((agent, channel), &mut going_on).await.unwrap();
        let after = read(&states, agent, channel).await;
        assert!(same(&after, &going_on), "the torn line cut before the next is appended");
        std_fs::write(&journal, &good).unwrap();

        std_fs::write(&journal, format!("not json\n{good}")).unwrap();
        let corrupt = store.get::<AgentChannelState>((agent, channel)).await.unwrap_err();
        assert!(
            matches!(
                corrupt,
                StoreError::Unreadable { what: ref m }
                    if m.contains("line 1") && !m.contains("not json")
            ),
            "{corrupt}"
        );
    }

    #[tokio::test]
    async fn a_journal_that_survived_its_snapshot_replays_without_effect() {
        let dir = tempdir().unwrap();
        let states = states(dir.path());
        let store: &dyn StateStore = &*states;
        let (agent, channel) = (AgentId::new(), ChannelId::new());
        let mut state = AgentChannelState::default();
        said(&mut state, 1, 2);
        store.put((agent, channel), &mut state).await.unwrap();
        said(&mut state, 2, 3);
        store.put((agent, channel), &mut state).await.unwrap();
        said(&mut state, 3, 4);
        store.put((agent, channel), &mut state).await.unwrap();
        let journal = journal_file(&states, agent, channel).await;
        let lines = std_fs::read_to_string(&journal).unwrap();
        assert!(lines.lines().count() > 1, "a line older than the snapshot's last: {lines}");

        // As if the crash came after the snapshot and before the journal was emptied.
        let folding: Arc<dyn StateStore> = floored(dir.path(), 0);
        folding.put((agent, channel), &mut state).await.unwrap();
        assert!(!journal.exists());
        std_fs::write(&journal, &lines).unwrap();

        let loaded = read(&states, agent, channel).await;
        assert!(same(&loaded, &state), "{loaded:?}");
        said(&mut state, 4, 5);
        store.put((agent, channel), &mut state).await.unwrap();
        assert!(
            same(&read(&states, agent, channel).await, &state),
            "and what comes after it is applied"
        );
    }

    /// A crash after the chain and before what it folds leaves it folded short, which is folded
    /// anew as the state is loaded - who takes part with it (issue 659) -; one after the nodes and
    /// before the head leaves nodes that are not there.
    #[tokio::test]
    async fn a_chain_folded_short_and_nodes_past_its_head_are_what_a_crash_leaves() {
        let dir = tempdir().unwrap();
        let states = states(dir.path());
        let store: &dyn StateStore = &*states;
        let histories = Histories::over(Arc::<JsonStates>::clone(&states));
        let channel = ChannelId::new();
        let context = context_in(channel);
        let mut state = ChannelState::new(channel);
        state.extend(&context, vec![make_message(id(1)), make_message(id(2))]);
        let alice = ActorId::User(UserId::new());
        state.enter(joined(alice, &context));
        store.put(channel, &mut state).await.unwrap();
        let history = states
            .part(PartKey::new(ChannelState::KIND, channel.into(), ChannelState::HISTORY))
            .await
            .unwrap();
        let read = |file: &str| {
            serde_json::from_str::<Value>(&std_fs::read_to_string(history.join(file)).unwrap())
                .unwrap()
        };
        let write = |file: &str, value: &Value| {
            std_fs::write(history.join(file), value.to_string()).unwrap()
        };
        let page = async || {
            let page = histories.page(channel, &Reader::Channel, Position::START, None, 10, None);
            page.await.unwrap().items.len()
        };

        // As if the crash came after the chain and its head, before what it folds.
        let mut items = read("items-0.json");
        items.as_array_mut().unwrap().truncate(1);
        write("items-0.json", &items);
        let mut folded = read("folded.json");
        folded["end"] = serde_json::json!(1);
        folded["document"] = serde_json::to_value(Attendance::default()).unwrap();
        write("folded.json", &folded);
        assert_eq!(page().await, 1, "folded short");
        let mut loaded = store.get::<ChannelState>(channel).await.unwrap().expect("stored");
        assert_eq!(loaded.history().end().get(), 3, "the chain whole");
        assert_eq!(page().await, 3, "folded anew as the state is loaded");
        assert_eq!(read("folded.json")["end"], serde_json::json!(3));
        let line = ThreadId::line(channel);
        assert_eq!(
            loaded.attendance().memberships(alice).into_keys().collect::<Vec<_>>(),
            [line],
            "who took part, with it"
        );
        loaded.push(&context, make_message(id(4)));
        store.put(channel, &mut loaded).await.unwrap();
        assert_eq!(page().await, 4, "and folded on by the put");

        // As if the crash came after the nodes, before the head.
        let mut chain = read("chain-0.json");
        let mut past = chain[3].clone();
        past["seq"] = serde_json::json!(4);
        chain.as_array_mut().unwrap().push(past);
        write("chain-0.json", &chain);
        let mut loaded = store.get::<ChannelState>(channel).await.unwrap().expect("stored");
        assert_eq!(loaded.history().end().get(), 4, "what lies past the head is not there");
        loaded.push(&context, make_message(id(5)));
        store.put(channel, &mut loaded).await.unwrap();
        let said = histories.said(channel, &Reader::Channel, id(5)).await.unwrap();
        assert_eq!(said.map(|(at, _)| at.get()), Some(4), "and the next entry takes its place");
        let stored = store.get::<ChannelState>(channel).await.unwrap().expect("stored");
        assert_eq!(stored.history().digest(), loaded.history().digest());
    }

    /// Issue 659: what a chain folds that its holder cannot take in, a channel's attendance torn,
    /// is folded anew from the chain as its writer loads the state, and refused to whom reads it
    /// beside the writer.
    #[tokio::test]
    async fn a_fold_that_cannot_be_taken_in_is_folded_anew_as_the_state_is_loaded() {
        let dir = tempdir().unwrap();
        let states = states(dir.path());
        let store: &dyn StateStore = &*states;
        let channel = ChannelId::new();
        let context = context_in(channel);
        let mut state = ChannelState::new(channel);
        let alice = ActorId::User(UserId::new());
        state.enter(joined(alice, &context));
        store.put(channel, &mut state).await.unwrap();
        let history = states
            .part(PartKey::new(ChannelState::KIND, channel.into(), ChannelState::HISTORY))
            .await
            .unwrap();
        let folded = history.join("folded.json");
        let mut torn: Value =
            serde_json::from_str(&std_fs::read_to_string(&folded).unwrap()).unwrap();
        torn["document"] = serde_json::json!("no attendance");
        std_fs::write(&folded, torn.to_string()).unwrap();

        let beside = store.get_document::<ChannelState>(channel).await;
        assert!(matches!(beside, Err(StoreError::Unreadable { .. })), "refused beside the writer");
        let loaded = store.get::<ChannelState>(channel).await.unwrap().expect("stored");
        let memberships = loaded.attendance().memberships(alice);
        assert_eq!(memberships.into_keys().collect::<Vec<_>>(), [ThreadId::line(channel)]);
        let read = store.get_document::<ChannelState>(channel).await.unwrap().expect("stored");
        assert!(!read.attendance().memberships(alice).is_empty(), "and kept so");
    }

    /// Issue 659: a chain whose node cannot be read as an entry of its kind is reported as what the
    /// store keeps but cannot read (`Unreadable`), not as a store that failed.
    #[tokio::test]
    async fn a_node_that_cannot_be_read_is_unreadable() {
        let dir = tempdir().unwrap();
        let states = states(dir.path());
        let store: &dyn StateStore = &*states;
        let channel = ChannelId::new();
        let mut state = ChannelState::new(channel);
        state.extend(&context_in(channel), vec![make_message(id(1))]);
        store.put(channel, &mut state).await.unwrap();
        let history = states
            .part(PartKey::new(ChannelState::KIND, channel.into(), ChannelState::HISTORY))
            .await
            .unwrap();
        let file = history.join("chain-0.json");
        let mut chain: Value =
            serde_json::from_str(&std_fs::read_to_string(&file).unwrap()).unwrap();
        chain[0]["entry"] = serde_json::json!("no entry");
        std_fs::write(&file, chain.to_string()).unwrap();

        let refused = store.get::<ChannelState>(channel).await;
        assert!(matches!(refused, Err(StoreError::Unreadable { .. })), "{refused:?}");
    }

    /// `participant` joining, recorded where `context` says.
    fn joined(participant: ActorId, context: &EventContext) -> Recorded {
        let joined = ActorEvent::ParticipantJoined {
            participant,
            name: participant.to_string(),
            into_channel: false,
        };
        let envelope = Envelope::new(context.clone(), joined);
        Recorded::of(&envelope, participant, Audience::Everybody).expect("a join is recorded")
    }

    /// What a crash left of a state before its first snapshot - its parts written, its document
    /// not - is gone with the next first put, so that it is not taken for what the new state holds.
    #[tokio::test]
    async fn what_a_crash_left_before_a_first_snapshot_is_gone_with_the_next() {
        let dir = tempdir().unwrap();
        let states = states(dir.path());
        let store: &dyn StateStore = &*states;
        let (agent, channel) = (AgentId::new(), ChannelId::new());
        let mut left = AgentChannelState::default();
        said(&mut left, 1, 4);
        store.put((agent, channel), &mut left).await.unwrap();
        // As if the crash came after the transcript, before the first snapshot.
        std_fs::remove_file(snapshot_of(&states, agent, channel).await).unwrap();

        let mut anew = AgentChannelState::default();
        said(&mut anew, 7, 8);
        store.put((agent, channel), &mut anew).await.unwrap();
        let read = read(&states, agent, channel).await;
        let held: Vec<_> =
            read.record.transcript.messages(ThreadId::default()).iter().map(|m| m.id).collect();
        assert_eq!(held, [id(7)], "nothing of what was left");

        // A chain folded as it is written: what is folded of it is not read before.
        let histories = Histories::over(Arc::<JsonStates>::clone(&states));
        let context = context_in(channel);
        let mut left = ChannelState::new(channel);
        left.extend(&context, (1..=3).map(|n| make_message(id(n))).collect());
        store.put(channel, &mut left).await.unwrap();
        let snapshot = states.snapshot(ChannelState::KIND, channel.into()).await.unwrap();
        std_fs::remove_file(snapshot).unwrap();
        let mut anew = ChannelState::new(channel);
        anew.push(&context, make_message(id(7)));
        store.put(channel, &mut anew).await.unwrap();
        let page = histories.page(channel, &Reader::Channel, Position::START, None, 10, None);
        let items: Vec<_> = page
            .await
            .unwrap()
            .items
            .iter()
            .filter_map(|item| item.context.position)
            .map(|seq| seq.get())
            .collect();
        assert_eq!(items, [0], "only the new state's");
        let said = histories.said(channel, &Reader::Channel, id(1)).await.unwrap();
        assert!(said.is_none(), "nothing of what was left");
    }

    #[tokio::test]
    async fn deleting_a_channels_state_removes_its_journal_and_its_parts_too() {
        let dir = tempdir().unwrap();
        let states = states(dir.path());
        let store: &dyn StateStore = &*states;
        let channel = ChannelId::new();
        let mut state = ChannelState::new(channel);
        store.put(channel, &mut state).await.unwrap();
        state.extend(&context_in(channel), vec![make_message(id(1))]);
        store.put(channel, &mut state).await.unwrap();
        let snapshot = states.snapshot(ChannelState::KIND, channel.into()).await.unwrap();
        let history = states
            .part(PartKey::new(ChannelState::KIND, channel.into(), ChannelState::HISTORY))
            .await
            .unwrap();
        assert!(journal_path(&snapshot).exists());
        assert!(history.exists());
        store.delete_channel(channel).await.unwrap();
        assert!(!journal_path(&snapshot).exists() && !snapshot.exists());
        assert!(!history.exists(), "and its history");
    }
}
