//! Content digests (issue 06): SHA-256 hashes that identify what an agent
//! saw - a chain of messages, a prompt - by their content.
//!
//! A `Digest` is written as 64 lowercase hex digits, in JSON as well, so that
//! stored state stays readable. What goes into a digest is defined here, in
//! one place, with a version tag in front of it, so that the scheme can
//! change without old and new digests ever being mistaken for each other -
//! but for a history's, which covers the serde form of the events it records
//! (`history_chain`), and changes with it.

use crate::actor::ActorId;
use crate::confidentiality::Classification;
use crate::content::ContentRef;
use crate::context::FrameRef;
use crate::history::Recorded;
use crate::ledger::{Change, LedgerKind};
use crate::message::{Message, MessageId};
use crate::tool::{ToolCallResult, ToolSet};
use crate::transcript::TranscriptEntry;
use crate::turn::GivenUpReason;
use crate::work::TurnId;
use chrono::{DateTime, Utc};
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

/// A SHA-256 digest.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Digest([u8; 32]);

impl Digest {
    /// An id derived from the digest, the same each time (issue 408): what
    /// the model is given for an entry of a transcript that is no message is
    /// named by its entry's digest.
    pub(crate) fn as_uuid(&self) -> Uuid {
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&self.0[..16]);
        Uuid::from_bytes(bytes)
    }
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Digest({self})")
    }
}

/// A string that is not 64 hex digits.
#[derive(Debug, thiserror::Error)]
#[error("not a digest: expected 64 hex digits")]
pub struct InvalidDigest;

impl FromStr for Digest {
    type Err = InvalidDigest;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bytes = s.as_bytes();
        if bytes.len() != 64 {
            return Err(InvalidDigest);
        }
        let nibble = |c: u8| match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            b'A'..=b'F' => Ok(c - b'A' + 10),
            _ => Err(InvalidDigest),
        };
        let mut out = [0u8; 32];
        for (i, pair) in bytes.chunks(2).enumerate() {
            out[i] = nibble(pair[0])? << 4 | nibble(pair[1])?;
        }
        Ok(Digest(out))
    }
}

impl Serialize for Digest {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Digest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(Error::custom)
    }
}

/// Feeds values into a hash unambiguously: every value is preceded by its
/// length, so that no two different sequences produce the same input.
pub struct Encoder(Sha256);

impl Encoder {
    /// An encoder of the scheme `scheme`, which names what is digested and
    /// how, so that two schemes never give one digest.
    pub fn new(scheme: &str) -> Self {
        let mut encoder = Encoder(Sha256::new());
        encoder.bytes(scheme.as_bytes());
        encoder
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.0.update((bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
    }

    pub fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }

    fn opt_str(&mut self, s: Option<&str>) {
        match s {
            None => self.0.update([0u8]),
            Some(s) => {
                self.0.update([1u8]);
                self.str(s);
            }
        }
    }

    fn opt_digest(&mut self, digest: Option<&Digest>) {
        match digest {
            None => self.0.update([0u8]),
            Some(d) => {
                self.0.update([1u8]);
                self.0.update(d.0);
            }
        }
    }

    /// A JSON value with the keys of every object sorted, so that the digest
    /// does not depend on the order in which a value was built or parsed.
    fn json(&mut self, value: &Value) {
        let mut out = String::new();
        write_canonical(value, &mut out);
        self.str(&out);
    }

    pub fn finish(self) -> Digest {
        Digest(self.0.finalize().into())
    }
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write_canonical(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// `value` as JSON, for hashing. The types hashed here derive `Serialize`
/// and have no maps with non-string keys, so conversion cannot fail; were it
/// to, hashing `Null` instead would give different contents the same digest,
/// which an integrity check must not do silently.
#[expect(
    clippy::expect_used,
    reason = "the domain types hashed always serialise; a digest of `Null` instead would be wrong silently"
)]
fn to_json<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("hashed domain types serialise to JSON")
}

/// The digest of a chain of messages ending in `message`, whose predecessor chain has the digest
/// `previous` (`None` for the first message).
///
/// It covers what the model sees of a message - id, role, sender, content, reasoning, what each
/// attachment is (`content_seen`), tool calls and results, whether it is internal - and not
/// what only describes it afterwards: timestamps, usage statistics, resolved mentions and metadata.
/// Its predecessor is covered as `previous`.
pub fn message_chain(previous: Option<&Digest>, message: &Message) -> Digest {
    let mut e = Encoder::new("caelumora.message-chain.v3");
    e.opt_digest(previous);
    e.bytes(message.id.0.as_bytes());
    e.json(&to_json(&message.role));
    e.json(&to_json(&message.sender_id));
    e.opt_str(message.content.as_deref());
    e.opt_str(message.reasoning.as_deref());
    e.json(&content_seen(&message.attachments));
    e.json(&to_json(&message.tool_calls));
    e.json(&results_seen(&message.tool_results));
    e.bytes(&[message.internal as u8]);
    e.finish()
}

/// The digest of a chain of messages ending in the modification of one of them to `modified` (issue
/// 234) - in a transcript; a history's older entries were digested so too - whose predecessor chain
/// has the digest `previous`. It covers the message and what the modification takes over that a
/// model sees or that decides where it may go - content, reasoning, what each attachment is and how
/// it is classified, the classification - not when it was made.
pub fn message_modified(previous: Option<&Digest>, modified: &Message) -> Digest {
    let mut e = Encoder::new("caelumora.message-modified.v3");
    e.opt_digest(previous);
    e.bytes(modified.id.0.as_bytes());
    e.opt_str(modified.content.as_deref());
    e.opt_str(modified.reasoning.as_deref());
    e.json(&content_seen(&modified.attachments));
    e.json(&to_json(&modified.attachments.iter().map(|a| &a.classification).collect::<Vec<_>>()));
    e.json(&to_json(&modified.classification));
    e.finish()
}

/// What a model is told of the content `refs` name (issue 282): what each is - its id, name, media
/// type, size and the digest of its bytes - and the number its transcript gave it, not where the
/// bytes lie.
fn content_seen(refs: &[ContentRef]) -> Value {
    to_json(
        &refs
            .iter()
            .map(|r| (r.id, &r.name, &r.media_type, r.size, r.digest, r.number))
            .collect::<Vec<_>>(),
    )
}

/// The tool results `results` as a digest covers them: whole, as they are stored, but for what each
/// gave and showed its model, which counts as attachments count (`content_seen`).
fn results_seen(results: &[ToolCallResult]) -> Value {
    Value::Array(
        results
            .iter()
            .map(|result| {
                let mut seen = to_json(result);
                for (field, refs) in [("files", &result.files), ("shown", &result.shown)] {
                    if !refs.is_empty() {
                        seen[field] = content_seen(refs);
                    }
                }
                seen
            })
            .collect(),
    )
}

/// The digest of a chain of messages ending in `message` taken back (issue
/// 234), as `message_modified`: the message, not when.
pub fn message_revoked(previous: Option<&Digest>, message: MessageId) -> Digest {
    let mut e = Encoder::new("caelumora.message-revoked.v1");
    e.opt_digest(previous);
    e.bytes(message.0.as_bytes());
    e.finish()
}

/// The digest of a chain of messages ending in the reclassification of `message` as
/// `classification` (issue 133) - in a transcript, as a history's older entries were digested
/// (issue 239) - whose predecessor chain has the digest `previous`: in the scheme the history's
/// entry had first, so that every digest recorded names what it named.
pub fn message_reclassified(
    previous: Option<&Digest>,
    message: MessageId,
    classification: &Classification,
) -> Digest {
    let mut e = Encoder::new("caelumora.history-reclassified.v1");
    e.opt_digest(previous);
    e.bytes(message.0.as_bytes());
    e.json(&to_json(classification));
    e.finish()
}

/// The digest of a transcript (issue 50) ending in `entry`, whose predecessor chain has the digest
/// `previous`: a message as `message_chain`, so that every digest recorded before issue 197 names
/// what it named - one given to read (issue 16) alike: the model is given it framed otherwise
/// (issue 539), but a message's id is its own, so that no entry given to read holds a message
/// another entry says; a turn's end (issue 258) by what it says - the turn and, given up, the
/// reason, not the time - in schemes of their own, and where a compaction's part ends (issue 387)
/// by its place alone, a change of who takes part (issue 408) as `taking_part`; a message
/// modified, taken back or reclassified as `message_modified`, `message_revoked` and
/// `message_reclassified`.
pub fn transcript_chain(previous: Option<&Digest>, entry: &TranscriptEntry) -> Digest {
    match entry {
        TranscriptEntry::Message(message) | TranscriptEntry::Given { message, .. } => {
            message_chain(previous, message)
        }
        TranscriptEntry::Modified { message } => message_modified(previous, message),
        TranscriptEntry::Revoked { message, .. } => message_revoked(previous, *message),
        TranscriptEntry::Reclassified { message, classification } => {
            message_reclassified(previous, *message, classification)
        }
        TranscriptEntry::TurnFinished { turn_id, .. } => {
            turn_ended("caelumora.transcript-turn-finished.v1", previous, *turn_id, None)
        }
        TranscriptEntry::TurnGivenUp { turn_id, reason, .. } => {
            turn_ended("caelumora.transcript-turn-given-up.v1", previous, *turn_id, Some(reason))
        }
        TranscriptEntry::Compacted { .. } => {
            let mut e = Encoder::new("caelumora.transcript-compacted.v1");
            e.opt_digest(previous);
            e.finish()
        }
        TranscriptEntry::ParticipantJoined { participant, name, by, by_name, .. } => taking_part(
            "caelumora.transcript-participant-joined.v1",
            previous,
            participant,
            name,
            by,
            by_name,
        ),
        TranscriptEntry::ParticipantLeft { participant, name, by, by_name, .. } => taking_part(
            "caelumora.transcript-participant-left.v1",
            previous,
            participant,
            name,
            by,
            by_name,
        ),
    }
}

/// The digest of a transcript ending in the end of the turn `turn` (issue 258), in `scheme`: the
/// turn and, if it was given up, the `reason` - not the time.
fn turn_ended(
    scheme: &str,
    previous: Option<&Digest>,
    turn: TurnId,
    reason: Option<&GivenUpReason>,
) -> Digest {
    let mut e = Encoder::new(scheme);
    e.opt_digest(previous);
    e.bytes(turn.0.as_bytes());
    if let Some(reason) = reason {
        e.json(&to_json(reason));
    }
    e.finish()
}

/// The digest of a chain ending in someone joining or leaving (issue 408),
/// in `scheme`: who - `participant`, called `name` - and by whose act -
/// `by`, called `by_name` -, as the model is told of it; not when.
fn taking_part(
    scheme: &str,
    previous: Option<&Digest>,
    participant: &ActorId,
    name: &str,
    by: &ActorId,
    by_name: &str,
) -> Digest {
    let mut e = Encoder::new(scheme);
    e.opt_digest(previous);
    e.json(&to_json(participant));
    e.str(name);
    e.json(&to_json(by));
    e.str(by_name);
    e.finish()
}

/// The digest of a history (issue 06) ending in `recorded`, whose predecessor chain has the digest
/// `previous`, in one scheme for every kind of entry (issue 650): of the event it records, as it is
/// recorded (`ActorEvent::as_recorded`) and without the times in it (`timeless`), of who sent it as
/// the head of its envelope names them - the sender, their name then, and who caused it - and of
/// whose word it is and whom it went to, as recorded (issue 417), and the thread it happened in
/// (`Recorded::thread`), which decides with them whom it reached; not of the rest of the head
/// (issue 223), which says when it happened and in which chain of events. A history keeps the
/// digests of its entries as they were made, in the schemes of their time: what goes into this one
/// is the serde form of the event and of every type in it, so that a field added there changes the
/// digests made from then on, without a new tag - nothing compares a digest with one made anew.
pub fn history_chain(previous: Option<&Digest>, recorded: &Recorded) -> Digest {
    let head = &recorded.envelope.context;
    let mut e = Encoder::new("caelumora.history-recorded.v4");
    e.opt_digest(previous);
    e.json(&timeless(to_json(recorded.event())));
    e.json(&to_json(&head.sender_id));
    e.str(&head.sender_name);
    e.json(&to_json(&head.initiator_id));
    e.json(&to_json(&recorded.sender));
    e.json(&to_json(&recorded.recipients));
    e.json(&to_json(&recorded.thread()));
    e.finish()
}

/// The fields of the events a history records that say when something happened - when a message
/// was said, changed or taken back, when a part given stopped being read, when a person answered
/// an approval, when a tool ran: what a digest of a history leaves out (`timeless`). A time a
/// recorded event gains is named here, or the digest covers it (`no_time_is_left_in_a_digest`).
const TIMES: [&str; 6] = ["timestamp", "modified", "revoked", "at", "started_at", "finished_at"];

/// The fields of the events a history records that hold what their author wrote freely - a
/// call's arguments, a message's metadata -, kept whole by `timeless`, whatever field names they
/// use.
const FREE: [&str; 2] = ["arguments", "metadata"];

/// `value` with every time in it replaced by `null` - a field named in `TIMES` whose value is a
/// time -, kept where it is, so that whether there was one stays covered: what happened, not
/// when. What was written freely (`FREE`) is left as it is, times in it too.
fn timeless(mut value: Value) -> Value {
    fn strip(value: &mut Value) {
        let is_time = |field: &Value| {
            field.as_str().is_some_and(|text| text.parse::<DateTime<Utc>>().is_ok())
        };
        match value {
            Value::Object(map) => {
                for (key, field) in map.iter_mut() {
                    if TIMES.contains(&key.as_str()) && is_time(field) {
                        *field = Value::Null;
                    } else if !FREE.contains(&key.as_str()) {
                        strip(field);
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut value);
    value
}

/// The digest of a ledger's chain (issue 92) ending in `change`, made at
/// `origin` after message `after`, whose predecessor chain has the digest
/// `previous` - in the scheme of the ledger's kind: notes (issue 17), memory
/// (issue 62). It covers what a reader learns - the change, where in the
/// conversation it was made and, where the kind says so, the origin - not
/// when it was written.
pub fn ledger_chain<K: LedgerKind>(
    previous: Option<&Digest>,
    change: &Change<K::Id>,
    origin: &K::Origin,
    after: MessageId,
) -> Digest {
    let mut e = Encoder::new(K::SCHEME);
    e.opt_digest(previous);
    e.json(&to_json(change));
    if K::ORIGIN_DIGESTED {
        e.json(&to_json(origin));
    }
    e.bytes(after.0.as_bytes());
    e.finish()
}

/// The digest of the content of a file as it was read (issue 251).
pub fn content(bytes: &[u8]) -> Digest {
    let mut digest = ContentDigest::new(bytes.len() as u64);
    digest.update(bytes);
    digest.finish()
}

/// The digest of content read in parts, as [`content`] gives it of the
/// whole, for content too large to hold at once (issue 273). Its length
/// is known before its first part, as [`content`] hashes it first.
pub struct ContentDigest(Encoder);

impl ContentDigest {
    pub fn new(len: u64) -> Self {
        let mut encoder = Encoder::new("content");
        encoder.0.update(len.to_le_bytes());
        Self(encoder)
    }

    pub fn update(&mut self, part: &[u8]) {
        self.0 .0.update(part);
    }

    pub fn finish(self) -> Digest {
        self.0.finish()
    }
}

/// The digest of a prompt part: the system prompt, or any other text an
/// agent's model is given besides the conversation (issue 47).
pub fn prompt(prompt: &str) -> Digest {
    let mut e = Encoder::new("caelumora.prompt.v1");
    e.str(prompt);
    e.finish()
}

/// The digest of the tool sets a model is offered, in the order it is offered them (issues 137,
/// 194): of each set its name, description and whether it is unavailable, of each of its tools all
/// of it - what the model is told, and how the kernel treats its calls then.
pub fn tool_sets(sets: &[ToolSet]) -> Digest {
    let mut e = Encoder::new("caelumora.tool-sets.v2");
    e.bytes(&(sets.len() as u64).to_le_bytes());
    for set in sets {
        e.str(&set.name);
        e.str(&set.description);
        e.opt_str(set.unavailable.as_deref());
        e.bytes(&(set.tools.len() as u64).to_le_bytes());
        for tool in &set.tools {
            e.json(&to_json(tool));
        }
    }
    e.finish()
}

/// The digest of the frame of a context (issue 426): all of it - the
/// references to its prompt parts, its tools and the knowledge read, the
/// profile and the time zone -, by which it is kept once and a message names
/// it (`Message::context_frame`).
pub fn frame(frame: &FrameRef) -> Digest {
    let mut e = Encoder::new("caelumora.frame.v1");
    e.json(&to_json(frame));
    e.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::testing::make_content_ref;
    use crate::message::testing::make_message;
    use crate::message::{CallMeasures, MessageId, MessageRole};
    use crate::tool::testing::{make_tool_call, make_tool_description};
    use crate::tool::{ToolCall, ToolResultStatus};
    use chrono::{Duration, Utc};
    use serde_json::json;

    fn message(content: &str) -> Message {
        Message { content: Some(content.to_string()), ..make_message(MessageId::new()) }
    }

    #[test]
    fn content_read_in_parts_has_the_digest_of_the_whole() {
        let whole = b"first part, second part";
        let mut parts = ContentDigest::new(whole.len() as u64);
        for part in whole.chunks(5) {
            parts.update(part);
        }
        assert_eq!(parts.finish(), content(whole));
        assert_ne!(content(b"ab"), content(b"ba"));
    }

    #[test]
    fn a_digest_reads_back_what_it_writes() {
        let digest = prompt("You are helpful.");
        let text = digest.to_string();
        assert_eq!(text.len(), 64);
        assert_eq!(text.parse::<Digest>().unwrap(), digest);
        assert_eq!(
            serde_json::from_value::<Digest>(serde_json::to_value(digest).unwrap()).unwrap(),
            digest
        );
        assert!("xyz".parse::<Digest>().is_err());
    }

    #[test]
    fn the_content_is_part_of_the_digest() {
        let original = message("hello");
        let mut changed = original.clone();
        changed.content = Some("hello!".to_string());
        assert_ne!(
            message_chain(None, &original),
            message_chain(None, &changed),
            "same id, other content"
        );

        let mut described = original.clone();
        described.timestamp = Utc::now() + Duration::hours(1);
        described.measures =
            Some(CallMeasures { prompt_tokens: Some(42), ..CallMeasures::default() });
        described.turn_id = Some(TurnId::new());
        assert_eq!(
            message_chain(None, &original),
            message_chain(None, &described),
            "only what the model sees counts"
        );
    }

    /// Issue 282: what each attachment is, a model is told and the digest covers; where its bytes
    /// lie it does not. What a modification takes over of them, how each is classified included, is
    /// covered too.
    #[test]
    fn what_is_attached_is_part_of_the_digest() {
        let attached =
            Message { attachments: vec![make_content_ref("a.png", b"a")], ..message("look") };
        let plain = Message { attachments: Vec::new(), ..attached.clone() };
        assert_ne!(message_chain(None, &attached), message_chain(None, &plain), "with and without");
        let mut other_bytes = attached.clone();
        other_bytes.attachments[0].digest = content(b"b");
        assert_ne!(
            message_chain(None, &attached),
            message_chain(None, &other_bytes),
            "other bytes"
        );
        let mut moved = attached.clone();
        moved.attachments[0].storage = "elsewhere".to_string();
        moved.attachments[0].key = "attachments/elsewhere".to_string();
        assert_eq!(
            message_chain(None, &attached),
            message_chain(None, &moved),
            "where the bytes lie is no part of what was said"
        );
        let mut numbered = attached.clone();
        numbered.attachments[0].number = Some(3);
        assert_ne!(
            message_chain(None, &attached),
            message_chain(None, &numbered),
            "how the model names it"
        );

        let mut released = attached.clone();
        released.attachments[0].classification = Classification::PUBLIC;
        assert_ne!(
            message_modified(None, &attached),
            message_modified(None, &released),
            "a modification covers how each is classified"
        );
        assert_ne!(
            message_modified(None, &attached),
            message_modified(None, &plain),
            "and what is attached"
        );

        let result = |file: ContentRef| Message {
            role: MessageRole::Tool,
            tool_results: vec![ToolCallResult {
                files: vec![file],
                ..ToolCallResult::of(
                    &ToolCall { id: Some("1".to_string()), ..make_tool_call("f") },
                    ToolResultStatus::Ok,
                    String::new(),
                    Classification::CHANNEL_DEFAULT,
                )
            }],
            ..message("")
        };
        let given = result(attached.attachments[0].clone());
        let mut elsewhere = given.clone();
        elsewhere.tool_results[0].files[0].key = "attachments/elsewhere".to_string();
        assert_eq!(
            message_chain(None, &given),
            message_chain(None, &elsewhere),
            "what a tool gave counts as an attachment does"
        );
        let mut other = given.clone();
        other.tool_results[0].files[0].digest = content(b"b");
        assert_ne!(message_chain(None, &given), message_chain(None, &other));
    }

    /// Issue 650: an entry of a history is digested by what it records - a turn's end deferred
    /// or not among it (issue 591) -, who sent it and whom it went to, not by when it happened nor
    /// by the rest of the head of its envelope.
    #[test]
    fn an_entry_of_a_history_is_digested_by_what_happened_not_when() {
        use crate::actor::{ActorEvent, Envelope, EventContext, EventId};
        use crate::channel::ThreadId;
        use crate::history::Audience;
        let digest = |event, context: &EventContext| {
            let envelope = Envelope::new(context.clone(), event);
            let recorded = Recorded::of(&envelope, ActorId::System, Audience::Everybody);
            history_chain(None, &recorded.expect("recorded"))
        };
        let context = EventContext { sender_name: "bob".to_string(), ..EventContext::default() };
        let said = |message: &Message| ActorEvent::CompleteMessageGenerated(message.clone());
        let hello = message("hello");
        let later = Message { timestamp: hello.timestamp + Duration::seconds(5), ..hello.clone() };
        let other_envelope = EventContext { event_id: EventId::new(), ..context.clone() };
        assert_eq!(
            digest(said(&hello), &context),
            digest(said(&later), &other_envelope),
            "not when, nor in which envelope"
        );
        let louder = Message { content: Some("hello!".to_string()), ..hello.clone() };
        assert_ne!(digest(said(&hello), &context), digest(said(&louder), &context), "what");
        let renamed = EventContext { sender_name: "robert".to_string(), ..context.clone() };
        assert_ne!(digest(said(&hello), &context), digest(said(&hello), &renamed), "by whom");
        let elsewhere = EventContext { thread_id: ThreadId::new(), ..context.clone() };
        assert_ne!(digest(said(&hello), &context), digest(said(&hello), &elsewhere), "where");
        let ended = |deferred| ActorEvent::TurnFinished {
            turn_id: TurnId::default(),
            messages: Vec::new(),
            deferred,
        };
        assert_ne!(digest(ended(true), &context), digest(ended(false), &context), "deferred");
    }

    /// Issue 650: what a digest of a history leaves out are the times in it alone - a field of a
    /// name of `TIMES` holding something else is kept, and so is what was written freely, a time
    /// in a tool's arguments too.
    #[test]
    fn only_a_time_is_left_out() {
        let value = json!({
            "at": "2026-12-14T10:00:00Z",
            "revoked": "never",
            "arguments": {"at": "2026-12-15T10:00:00Z"},
            "n": 1
        });
        let left = json!({
            "at": null,
            "revoked": "never",
            "arguments": {"at": "2026-12-15T10:00:00Z"},
            "n": 1
        });
        assert_eq!(timeless(value), left);
    }

    /// Issue 650: no time is left in what a digest of a history covers of any event the history
    /// records, with every kind of time an event can hold (`recorded_events`) - but in what was
    /// written freely: a time a recorded event gains is named in `TIMES`.
    #[test]
    fn no_time_is_left_in_a_digest() {
        use crate::agent::AgentId;
        use crate::history::testing::recorded_events;
        use crate::user::UserId;
        fn times(value: &Value, found: &mut Vec<String>) {
            match value {
                Value::String(text) if text.parse::<DateTime<Utc>>().is_ok() => {
                    found.push(text.clone())
                }
                Value::Object(map) => map
                    .iter()
                    .filter(|(key, _)| !FREE.contains(&key.as_str()))
                    .for_each(|(_, field)| times(field, found)),
                Value::Array(items) => items.iter().for_each(|item| times(item, found)),
                _ => {}
            }
        }
        let (agent, user) = (ActorId::Agent(AgentId::new()), ActorId::User(UserId::new()));
        for (_, event) in recorded_events(agent, user) {
            let mut found = Vec::new();
            times(&timeless(to_json(&event)), &mut found);
            assert!(found.is_empty(), "{}: {found:?}", event.kind());
        }
    }

    #[test]
    fn the_predecessor_is_part_of_the_digest() {
        let m = message("hello");
        let a = prompt("a");
        assert_ne!(message_chain(None, &m), message_chain(Some(&a), &m));
    }

    #[test]
    fn the_order_of_json_keys_does_not_matter() {
        let with = |arguments: Value| Message {
            tool_calls: vec![ToolCall {
                id: Some("1".to_string()),
                arguments,
                ..make_tool_call("f")
            }],
            ..message("")
        };
        let mut m1 = with(json!({"a": 1, "b": {"x": 1, "y": 2}}));
        let mut m2 = with(json!({"b": {"y": 2, "x": 1}, "a": 1}));
        m2.id = m1.id;
        m1.timestamp = m2.timestamp;
        assert_eq!(message_chain(None, &m1), message_chain(None, &m2));
    }

    #[test]
    fn the_tools_offered_are_told_apart_by_what_the_model_is_told() {
        use crate::operation::{OperationDescription, Parameter, Parameters, ValueSchema};
        use crate::tool::ToolSet;
        let first = Parameter::required("a").described("x");
        let second = Parameter::optional("b").taking(ValueSchema::number().described("y"));
        let tool = |name: &str, description: &str| OperationDescription {
            instructions: Some(description.to_string()),
            parameters: Parameters::new([first.clone(), second.clone()]),
            ..make_tool_description(name)
        };
        let set = |name: &str, tools: Vec<OperationDescription>| {
            ToolSet::new(name, format!("the {name} tools"), tools)
        };
        let (a, b) = (tool("a", "does a"), tool("b", "does b"));
        let sets = |tools: Vec<OperationDescription>| tool_sets(&[set("s", tools)]);
        let turned = OperationDescription {
            parameters: Parameters::new([second.clone(), first.clone()]),
            ..a.clone()
        };
        assert_ne!(
            sets(vec![a.clone()]),
            sets(vec![turned]),
            "the order of its parameters does, which a line reads them in"
        );
        assert_ne!(
            sets(vec![a.clone(), b.clone()]),
            sets(vec![b.clone(), a.clone()]),
            "the order they are offered in does"
        );
        assert_ne!(
            sets(vec![a.clone()]),
            sets(vec![tool("a", "does something else")]),
            "the description does"
        );
        assert_ne!(
            sets(vec![a.clone()]),
            sets(vec![OperationDescription { requires_approval: true, ..a.clone() }]),
            "and how its calls are treated"
        );
        assert_ne!(
            tool_sets(&[set("s", vec![a.clone(), b.clone()])]),
            tool_sets(&[set("s", vec![a.clone()]), set("t", vec![b.clone()])]),
            "the grouping does"
        );
        let unavailable =
            ToolSet { unavailable: Some("unreachable".to_string()), ..set("s", Vec::new()) };
        assert_ne!(
            tool_sets(&[set("s", Vec::new())]),
            tool_sets(&[unavailable]),
            "and whether a set is unavailable"
        );
        assert_ne!(tool_sets(&[]), prompt(""), "no tools is not an empty prompt");
    }
}
