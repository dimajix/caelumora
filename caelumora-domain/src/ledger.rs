//! A ledger: entries of text that are added, updated, removed and reclassified, kept as a chain of
//! those changes with the numbers handed out for new entries.
//!
//! An agent's notes and its memory are ledgers. They work alike and differ only in what they are
//! called and in where a change is recorded to have been made, which a [`LedgerKind`] says.
//!
//! What stands now is the chain read from start to end. A new version of an entry keeps its
//! number. The number of an entry is handed out once and never given twice: a reader may have read
//! it before it was removed.

use crate::chain::Chain;
use crate::confidentiality::Classification;
use crate::digest;
use crate::digest::Digest;
use crate::message::MessageId;
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fmt::Debug;

/// What makes a ledger of one kind: the number of its entries, where a
/// change is recorded to have been made, and how its chain is digested.
pub trait LedgerKind {
    /// The number of an entry: 1 for the first, counting on. Small, because
    /// a model has to repeat it to name the entry.
    type Id: Copy + Eq + Debug + Serialize + DeserializeOwned + From<u32> + Into<u32>;
    /// Where a change was made, recorded with it; what an entry stands with
    /// is where it was added.
    type Origin: Clone + PartialEq + Debug + Serialize + DeserializeOwned;
    /// The scheme of the chain's digest (`crate::digest::ledger_chain`).
    const SCHEME: &'static str;
    /// Whether the origin is part of what a reader learns, and so of the
    /// digest.
    const ORIGIN_DIGESTED: bool;
}

/// A change to a ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change<Id> {
    /// An entry, classified as the turn that wrote it had seen (issues 133,
    /// 168): what the agent derives carries its turn's label, at most its
    /// channel's classification, and a later change of the channel changes
    /// none of its entries.
    Add {
        id: Id,
        text: String,
        classification: Classification,
    },
    /// The entry `id` says `text` from now on (issue 302), classified as the
    /// turn that wrote it had seen, as a new entry is: a release of the old
    /// text does not carry over. It stands where it was updated.
    Update {
        id: Id,
        text: String,
        classification: Classification,
    },
    Remove {
        id: Id,
    },
    /// The entry `id` is classified `classification` from now on (issue
    /// 133): released, or raised.
    Reclassify {
        id: Id,
        classification: Classification,
    },
}

/// An entry of a [`Ledger`]'s chain: a change and where it was made; its
/// node carries the digest of the chain up to and including it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct LedgerEntry<K: LedgerKind> {
    pub change: Change<K::Id>,
    pub origin: K::Origin,
    /// The message the change follows: the last one of the turn that made
    /// it (`MessageId::default()` if there was none).
    pub after: MessageId,
    pub written_at: DateTime<Utc>,
}

// By hand: the kind is a marker, and a derived `Clone` would ask it to be
// `Clone` too.
impl<K: LedgerKind> Clone for LedgerEntry<K> {
    fn clone(&self) -> Self {
        Self {
            change: self.change.clone(),
            origin: self.origin.clone(),
            after: self.after,
            written_at: self.written_at,
        }
    }
}

/// An entry of a ledger as it stands now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct Item<K: LedgerKind> {
    pub id: K::Id,
    pub text: String,
    /// The label of the turn that wrote it, unless it was reclassified
    /// since (issues 133, 168).
    pub classification: Classification,
    /// Where it was added, or last updated.
    pub origin: K::Origin,
    /// The message it follows: the one its text was written after.
    pub after: MessageId,
    pub written_at: DateTime<Utc>,
}

/// A ledger: the chain of its changes and the numbers handed out for its new entries.
///
/// A number is handed out (`reserve`) before its entry is added, so that turns adding at the same
/// time never get the same one. It is kept with the ledger, so that whoever hands out the next
/// counts on from it. An entry is new only of a number handed out and not given yet (`is_new`).
#[derive(Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct Ledger<K: LedgerKind> {
    chain: Chain<LedgerEntry<K>>,
    /// The highest number handed out; 0 while none is.
    reserved: u32,
}

// By hand: the kind is a marker, and derived implementations would ask it to have them too.
impl<K: LedgerKind> Default for Ledger<K> {
    fn default() -> Self {
        Self { chain: Chain::default(), reserved: 0 }
    }
}

impl<K: LedgerKind> Clone for Ledger<K> {
    fn clone(&self) -> Self {
        Self { chain: self.chain.clone(), reserved: self.reserved }
    }
}

impl<K: LedgerKind> Ledger<K> {
    /// Hands out the number after the highest handed out.
    pub fn reserve(&mut self) -> K::Id {
        self.reserved += 1;
        K::Id::from(self.reserved)
    }

    /// Whether an entry of `id` would be new: its number handed out, and not given to an entry.
    pub fn is_new(&self, id: K::Id) -> bool {
        (1..=self.reserved).contains(&id.into()) && !self.has_given(id)
    }

    /// Appends `change`, made at `origin` in the turn that ended with message `after`.
    ///
    /// The number of an entry it adds counts as handed out, so that it is never handed out again.
    pub fn push(&mut self, change: Change<K::Id>, origin: K::Origin, after: MessageId) {
        if let Some(id) = added(&change) {
            self.reserved = self.reserved.max(id);
        }
        self.chain.push_with(
            LedgerEntry { change, origin, after, written_at: Utc::now() },
            |previous, entry| {
                digest::ledger_chain::<K>(previous, &entry.change, &entry.origin, entry.after)
            },
        );
    }

    /// The digest of the chain up to its last change; `None` while it has none.
    pub fn digest(&self) -> Option<Digest> {
        self.chain.digest()
    }

    /// The entries as they stand: every entry that was not removed, oldest
    /// first.
    pub fn current(&self) -> Vec<Item<K>> {
        let mut items: Vec<Item<K>> = Vec::new();
        for node in self.chain.entries() {
            let entry = &node.entry;
            fold(&mut items, &entry.change, &entry.origin, entry.after, entry.written_at);
        }
        items
    }

    /// The ledger as it stands with `staged` - changes not part of it yet,
    /// each with where it is made: a turn's, until the turn completes
    /// (issue 156) - as if they had been appended.
    pub fn with_staged<'c>(
        &self,
        staged: impl IntoIterator<Item = (&'c Change<K::Id>, K::Origin)>,
    ) -> Staged<K>
    where
        K::Id: 'c,
    {
        let mut items = self.current();
        let now = Utc::now();
        for (change, origin) in staged {
            fold(&mut items, change, &origin, MessageId::default(), now);
        }
        Staged { items }
    }

    /// Whether `id` was ever given to an entry, one removed since included.
    fn has_given(&self, id: K::Id) -> bool {
        let id: u32 = id.into();
        self.chain.entries().any(|e| added(&e.entry.change) == Some(id))
    }
}

/// The number of the entry `change` adds, if it adds one.
fn added<Id: Copy + Into<u32>>(change: &Change<Id>) -> Option<u32> {
    match change {
        Change::Add { id, .. } => Some((*id).into()),
        Change::Update { .. } | Change::Remove { .. } | Change::Reclassify { .. } => None,
    }
}

/// Folds `change`, made at `origin` after message `after` at `written_at`,
/// into `items`: what stands before it becomes what stands after it.
fn fold<K: LedgerKind>(
    items: &mut Vec<Item<K>>,
    change: &Change<K::Id>,
    origin: &K::Origin,
    after: MessageId,
    written_at: DateTime<Utc>,
) {
    match change {
        Change::Add { id, text, classification } => items.push(Item {
            id: *id,
            text: text.clone(),
            classification: classification.clone(),
            origin: origin.clone(),
            after,
            written_at,
        }),
        Change::Update { id, text, classification } => {
            if let Some(item) = items.iter_mut().find(|i| i.id == *id) {
                item.text = text.clone();
                item.classification = classification.clone();
                item.origin = origin.clone();
                item.after = after;
                item.written_at = written_at;
            }
        }
        Change::Remove { id } => items.retain(|i| i.id != *id),
        Change::Reclassify { id, classification } => {
            if let Some(item) = items.iter_mut().find(|i| i.id == *id) {
                item.classification = classification.clone();
            }
        }
    }
}

/// A ledger as it stands with changes not part of it yet (see
/// [`Ledger::with_staged`]). An entry added by one of them follows
/// `MessageId::default()` and was written when this was made: where it
/// will follow and when it will be written is known only once it is
/// appended.
#[derive(Debug, Clone)]
pub struct Staged<K: LedgerKind> {
    items: Vec<Item<K>>,
}

impl<K: LedgerKind> Staged<K> {
    /// The entries as they stand, oldest first.
    pub fn current(&self) -> &[Item<K>] {
        &self.items
    }

    /// Entry `id`, if it stands.
    pub fn get(&self, id: K::Id) -> Option<&Item<K>> {
        self.items.iter().find(|i| i.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::confidentiality::Confidentiality;

    /// The number of an entry of the ledger of these tests.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    struct EntryId(u32);

    impl From<u32> for EntryId {
        fn from(n: u32) -> Self {
            EntryId(n)
        }
    }

    impl From<EntryId> for u32 {
        fn from(id: EntryId) -> Self {
            id.0
        }
    }

    /// The kind of the ledger of these tests: where a change was made records nothing.
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Entries {}

    impl LedgerKind for Entries {
        type Id = EntryId;
        type Origin = ();
        const SCHEME: &'static str = "caelumora.test-chain.v1";
        const ORIGIN_DIGESTED: bool = false;
    }

    type EntryLedger = Ledger<Entries>;

    fn add(id: u32, text: &str) -> Change<EntryId> {
        Change::Add {
            id: EntryId(id),
            text: text.to_string(),
            classification: Classification::CHANNEL_DEFAULT,
        }
    }

    fn push(ledger: &mut EntryLedger, change: Change<EntryId>, after: MessageId) {
        ledger.push(change, (), after);
    }

    #[test]
    fn what_stands_is_the_chain_read_from_start_to_end() {
        let mut ledger = EntryLedger::default();
        push(&mut ledger, add(1, "The user likes tea."), MessageId::new());
        push(&mut ledger, add(2, "The user lives in Berlin."), MessageId::new());
        push(&mut ledger, Change::Remove { id: EntryId(1) }, MessageId::new());
        push(&mut ledger, add(3, "The user likes coffee."), MessageId::new());

        let texts: Vec<String> = ledger.current().into_iter().map(|n| n.text).collect();
        assert_eq!(texts, ["The user lives in Berlin.", "The user likes coffee."]);
    }

    #[test]
    fn an_entry_is_new_only_of_a_number_handed_out_and_not_given() {
        let mut ledger = EntryLedger::default();
        assert!(!ledger.is_new(EntryId(1)), "nothing handed out yet");
        let handed_out = (ledger.reserve(), ledger.reserve());
        assert_eq!(handed_out, (EntryId(1), EntryId(2)), "counted from 1");
        push(&mut ledger, add(1, "a"), MessageId::new());
        push(&mut ledger, Change::Remove { id: EntryId(1) }, MessageId::new());

        let new = [0, 1, 2, 3].map(|id| ledger.is_new(EntryId(id)));
        assert_eq!(new, [false, false, true, false], "handed out, and 1 given though removed");
    }

    #[test]
    fn a_number_added_is_never_handed_out_again() {
        let mut ledger = EntryLedger::default();
        push(&mut ledger, add(5, "added without being handed out"), MessageId::new());

        assert!(!ledger.is_new(EntryId(5)), "given");
        assert_eq!(ledger.reserve(), EntryId(6), "counted on from what was added");
    }

    #[test]
    fn a_ledger_is_stored_with_its_numbers() {
        let mut ledger = EntryLedger::default();
        let id = ledger.reserve();
        push(&mut ledger, add(id.0, "a"), MessageId::new());
        ledger.reserve();

        let mut stored: EntryLedger =
            serde_json::from_value(serde_json::to_value(&ledger).unwrap()).unwrap();
        assert_eq!(stored.digest(), ledger.digest(), "the same ledger");
        assert_eq!(stored.current(), ledger.current(), "the same entries");
        assert_eq!(stored.reserve(), EntryId(3), "counted on from what was stored");
    }

    #[test]
    fn a_reclassified_entry_keeps_its_number_and_text() {
        let mut ledger = EntryLedger::default();
        push(&mut ledger, add(1, "a"), MessageId::new());
        let released = Classification::general(Confidentiality::Public);
        push(
            &mut ledger,
            Change::Reclassify { id: EntryId(1), classification: released.clone() },
            MessageId::new(),
        );
        let current = ledger.current();
        assert_eq!(
            (current[0].id, current[0].text.as_str(), &current[0].classification),
            (EntryId(1), "a", &released)
        );
    }

    #[test]
    fn an_updated_entry_keeps_its_number_and_place_and_stands_where_it_was_updated() {
        let mut ledger = EntryLedger::default();
        push(&mut ledger, add(1, "The user likes tea."), MessageId::new());
        push(&mut ledger, add(2, "The user lives in Berlin."), MessageId::new());
        let released = Classification::general(Confidentiality::Public);
        push(
            &mut ledger,
            Change::Reclassify { id: EntryId(1), classification: released },
            MessageId::new(),
        );
        let later = MessageId::new();
        let internal = Classification::general(Confidentiality::Internal);
        push(
            &mut ledger,
            Change::Update {
                id: EntryId(1),
                text: "The user likes coffee.".to_string(),
                classification: internal.clone(),
            },
            later,
        );
        push(
            &mut ledger,
            Change::Update {
                id: EntryId(7),
                text: "nothing".to_string(),
                classification: internal.clone(),
            },
            MessageId::new(),
        );

        let current = ledger.current();
        let texts: Vec<(EntryId, &str)> = current.iter().map(|n| (n.id, n.text.as_str())).collect();
        assert_eq!(
            texts,
            [(EntryId(1), "The user likes coffee."), (EntryId(2), "The user lives in Berlin.")],
            "in its place; no entry for a number that does not stand"
        );
        assert_eq!(
            (&current[0].classification, current[0].after),
            (&internal, later),
            "as the turn that updated it, which the release did not cover"
        );

        let staged = [Change::Update {
            id: EntryId(2),
            text: "The user lives in Hamburg.".to_string(),
            classification: internal,
        }];
        let standing = ledger.with_staged(staged.iter().map(|c| (c, ())));
        assert_eq!(
            standing.get(EntryId(2)).map(|n| n.text.as_str()),
            Some("The user lives in Hamburg.")
        );
    }

    #[test]
    fn the_digest_covers_removals_and_the_place_in_the_conversation() {
        let after = MessageId::new();
        let mut noted = EntryLedger::default();
        push(&mut noted, add(1, "a"), after);
        let before_removal = noted.digest();
        push(&mut noted, Change::Remove { id: EntryId(1) }, after);
        assert_ne!(noted.digest(), before_removal);

        let mut elsewhere = EntryLedger::default();
        push(&mut elsewhere, add(1, "a"), MessageId::new());
        assert_ne!(elsewhere.digest(), before_removal, "the same entry after another message");

        let loaded: EntryLedger =
            serde_json::from_value(serde_json::to_value(&noted).unwrap()).unwrap();
        assert_eq!(loaded.digest(), noted.digest());
        assert_eq!(loaded.current(), noted.current());
    }

    #[test]
    fn staged_changes_stand_as_if_appended() {
        let mut ledger = EntryLedger::default();
        push(&mut ledger, add(1, "a"), MessageId::new());
        push(&mut ledger, add(2, "b"), MessageId::new());
        let released = Classification::general(Confidentiality::Public);
        let staged = [
            add(3, "c"),
            Change::Remove { id: EntryId(1) },
            Change::Reclassify { id: EntryId(3), classification: released.clone() },
            add(4, "d"),
            Change::Remove { id: EntryId(4) },
        ];
        let standing = ledger.with_staged(staged.iter().map(|c| (c, ())));

        let texts: Vec<&str> = standing.current().iter().map(|n| n.text.as_str()).collect();
        assert_eq!(texts, ["b", "c"]);
        assert_eq!(standing.get(EntryId(3)).map(|n| &n.classification), Some(&released));
        assert!(standing.get(EntryId(4)).is_none());
        assert_eq!(ledger.current().len(), 2, "the ledger itself is unchanged");
    }
}
