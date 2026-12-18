//! Messages: what an actor says in a channel - its text, its reasoning, its attachments, its tool
//! calls and results -, with the rules by which a message is heard, published, modified,
//! reclassified, fitted into its channel and taken back, and goes on as it streams in, and what a
//! model's calls report and use (`CallMeasures`, `TokenUsage`).
use crate::actor::ActorId;
use crate::confidentiality::{Classification, Visibility};
use crate::content::ContentRef;
use crate::digest::Digest;
use crate::inquiry::InquiryId;
use crate::mention::MentionDirectory;
use crate::operation::{CallVisibility, Invoker};
use crate::tool::{ToolCall, ToolCallResult};
use crate::user::UserId;
use crate::work::TurnId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::iter;

define_id!(MessageId);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum MessageRole {
    User,
    Assistant,
    System,
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub timestamp: DateTime<Utc>,
    pub sender_id: ActorId,
    pub sender_name: String,
    pub role: MessageRole,
    /// How sensitive the message is and for whom (issue 133): set by its
    /// sender - for a user the channel's, unless they classify it
    /// otherwise; for an agent its turn's label, the join of what the turn
    /// has seen (issue 168) - and checked by the channel it enters, which admits only what may flow
    /// into it. So a message is never classified above its channel; one
    /// classified below is released to a wider audience.
    pub classification: Classification,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    /// What was said together with `content` (issue 282), each classified on its own; a message may
    /// carry attachments alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<ContentRef>,
    /// Who sees `reasoning` (issues 61, 133): the model's reasoning may
    /// weigh what the answer would not disclose, so the agent keeps it to
    /// its owner once its turn saw what only they may see.
    #[serde(default, skip_serializing_if = "Visibility::is_channel")]
    pub reasoning_visibility: Visibility,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_results: Vec<ToolCallResult>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub metadata: HashMap<String, String>,
    /// True for a step of a plan under way - its answer, a tool call or
    /// result - rather than the answer itself. Kept like every message, in
    /// the transcript and both histories (issue 258); but no other
    /// participant hears it (`is_heard`), and it is not part of the answer a
    /// `TurnFinished` carries.
    pub internal: bool,
    /// The turn that produced it (issue 235) - an agent's turn, or the work of an external agent
    /// (`Work::turn_id`) - so that which messages of an agent belong together can be told from the
    /// messages alone. `None` for a user's message, one of the kernel outside a turn, and one
    /// stored before it was kept. Set by the turn as it makes the message its own, never taken over
    /// by a modification (`modify`): a changed message stays in the turn it was produced in. Not
    /// covered by the digest, like `timestamp`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<TurnId>,
    /// The participants `content` mentions by name, by their handles - whom it draws into its
    /// thread (issue 602) -, resolved once as the message entered the channel (see
    /// `crate::mention`). Stored rather than re-parsed so that a later rename cannot change whom
    /// a past message mentioned.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<ActorId>,
    /// Everyone `content` addresses: those it mentions by name, and everyone a group handle
    /// (`@all`, `@channel`) addressed as it entered the channel (issues 401, 602) - whom a
    /// moderator asks, and whom it mentions as a frontend shows it. Resolved and stored with
    /// `mentions`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addressees: Vec<ActorId>,
    /// The questions its writer declines by saying it instead of answering them (issues 165,
    /// 690): those shown to them and open in its thread, as their actor knew them when they sent
    /// it - so that a message said before questions were put to them declines none of them. The
    /// agent that asked declines those of them that are its open ones, put to the writer, as it
    /// hears the message (`ToolStep::spoken`). Not covered by the digest: what the model sees is
    /// the decline its call is answered by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declines: Vec<InquiryId>,
    /// The measures of the model call that produced the message (issue 514); `None` for a
    /// message no call produced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measures: Option<CallMeasures>,
    /// When the message was last modified (issue 234), `None` if it never
    /// was. Set where what stands is read - from the changes a chain
    /// recorded after the message - never by its sender, and not covered by
    /// the digest: the change is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<DateTime<Utc>>,
    /// When the message was taken back by its author (issue 234), `None` if
    /// it was not. A message taken back is read without what it said - no
    /// content, reasoning, tool calls or results. Set like `modified`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked: Option<DateTime<Utc>>,
    /// The message this one tells of, if it is a notice (issue 236): made
    /// by an external agent, in the name of that message's sender, to tell
    /// its remote agent that a message it was given was modified or taken
    /// back. Said by nobody, so never in a history - only in the transcript
    /// of the external agent that gave it. Not covered by the digest: its
    /// content says what was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice_of: Option<MessageId>,
    /// What the message was produced from (issues 06, 417, 426), with
    /// `context_frame`: the digest of the transcript its sender's model was
    /// given - or what an external agent's remote agent was given in the
    /// call it came of - before it, `None` if that was empty. Set on what an
    /// agent sends, not on what it keeps in its transcript, and recorded
    /// with the message in its channel's history; only its owner sees it,
    /// so it is never published (`published`). Not covered by the digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_transcript: Option<Digest>,
    /// The digest of the frame around `context_transcript` (`FrameRef`),
    /// which its sender keeps once by digest (`TranscriptStore::frame`).
    /// `None` for a message no turn produced: whether the message was
    /// produced from a context at all (`produced_from`). Set and left out
    /// with `context_transcript`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_frame: Option<Digest>,
}

// No `Default`: a message has no classification that would be right
// everywhere, and a forgotten one must not pass silently (issue 133).
impl Message {
    /// An empty system message classified `classification`, for the other
    /// fields to be filled in with `..`.
    pub fn new(classification: Classification) -> Self {
        Message {
            id: MessageId::default(),
            sender_id: ActorId::None,
            sender_name: "".to_string(),
            role: MessageRole::System,
            classification,
            content: None,
            reasoning: None,
            attachments: Vec::new(),
            reasoning_visibility: Visibility::Channel,
            tool_calls: Vec::new(),
            tool_results: Vec::new(),
            timestamp: Utc::now(),
            metadata: HashMap::new(),
            internal: false,
            turn_id: None,
            mentions: Vec::new(),
            addressees: Vec::new(),
            declines: Vec::new(),
            measures: None,
            context_transcript: None,
            context_frame: None,
            modified: None,
            revoked: None,
            notice_of: None,
        }
    }
}

impl Message {
    /// Resolves whom its content mentions by name and whom it addresses (`mentions`,
    /// `addressees`, issues 29, 594, 602) by the handles of `directory`, said where `present` take
    /// part (`MentionDirectory::resolve`) - a group handle addressing them but its sender, whom it
    /// asks nothing of: as it enters the channel, which keeps them so; neither for a message
    /// without content.
    pub fn resolve_mentions(&mut self, directory: &MentionDirectory, present: &[ActorId]) {
        let others: Vec<ActorId> =
            present.iter().copied().filter(|id| *id != self.sender_id).collect();
        let resolved = self.content.as_deref().map(|content| directory.resolve(content, &others));
        (self.mentions, self.addressees) = resolved.unwrap_or_default();
    }

    /// Whether it addresses a user (issues 557, 594), by name or as one of everyone: what a view
    /// of the line shows them of another thread (`Envelope::addresses`); an agent addressed there
    /// is told in its thread.
    pub fn addresses_a_user(&self) -> bool {
        self.addressees.iter().any(|addressed| matches!(addressed, ActorId::User(_)))
    }

    /// About how many tokens the message takes in a model's context (issue
    /// 284): its text, its reasoning, its calls and their results, as
    /// `estimated_tokens` estimates. For where no call measured it - on the
    /// message as the model is given it, whose reasoning is there only if
    /// it is given back (`ContextResolver::token_positions`).
    pub fn estimated_tokens(&self) -> u64 {
        let bytes = self.content.as_deref().map_or(0, str::len)
            + self.reasoning.as_deref().map_or(0, str::len)
            + self
                .tool_calls
                .iter()
                .map(|call| call.function_name.len() + call.arguments.to_string().len())
                .sum::<usize>()
            + self.tool_results.iter().map(|result| result.content.len()).sum::<usize>();
        estimated_tokens(bytes)
    }

    /// The message as produced from the context whose transcript has the
    /// digest `transcript` and whose frame has the digest `frame` (issue
    /// 426): what an agent sends of what it said.
    pub fn produced_from_context(self, transcript: Option<Digest>, frame: Digest) -> Message {
        Message { context_transcript: transcript, context_frame: Some(frame), ..self }
    }

    /// What the message was produced from, if it was: the digest of the
    /// transcript before it and that of the frame around it (issue 426).
    pub fn produced_from(&self) -> Option<(Option<Digest>, Digest)> {
        self.context_frame.map(|frame| (self.context_transcript, frame))
    }

    /// The message as its sender publishes it to a channel (issues 54, 133): as everybody is
    /// given it, who sees as far as the channel and invoked none of its calls (`as_seen_by`).
    /// `None` if nothing is left to show.
    pub fn published(&self) -> Option<Message> {
        self.as_seen_by(ActorId::None, Visibility::Channel)
    }

    /// The person whose call it carries (issue 645): who invoked a call or result of it
    /// (`Invoker::Person`) - a person's call turn carries the call of one person -; `None` for a
    /// message of no person's call.
    pub(crate) fn invoked_by(&self) -> Option<UserId> {
        let calls = self.tool_calls.iter().map(|call| &call.invoker);
        let results = self.tool_results.iter().map(|result| &result.invoker);
        calls.chain(results).find_map(|invoker| match invoker {
            Invoker::Person(person) => Some(*person),
            Invoker::Model | Invoker::Agent => None,
        })
    }

    /// The message as `reader` is given it, who sees as far as `visibility` (issues 54, 133, 628,
    /// 645, 651): each part as far as it is shown to them (`Visibility::shown_to`), still marked
    /// as it is - its reasoning; a tool call or result whose call is not shown left out, a call
    /// whose arguments are not has them withheld with the description made of them
    /// (`ToolCall::withhold_arguments`), a result whose result is not emptied - with the record of
    /// the answers to its questions and what it gave and showed its model -, but the calls
    /// `reader` invoked, and their results, whole: who asked for a call sees what it did, as its
    /// owner's model does. What it was produced from and what its tools read or wrote
    /// (`ToolCallResult::knowledge`, issue 538) are dropped for every reader: whoever may read
    /// what the agent saw reads them. `None` if nothing is left to show.
    pub(crate) fn as_seen_by(&self, reader: ActorId, visibility: Visibility) -> Option<Message> {
        let theirs = |of: &Invoker| match (reader, of) {
            (ActorId::User(user), Invoker::Person(person)) => user == *person,
            _ => false,
        };
        let shown = |part: Visibility, of: &Invoker| part.shown_to(visibility) || theirs(of);
        let mut message = Message { context_transcript: None, context_frame: None, ..self.clone() };
        if !message.reasoning_visibility.shown_to(visibility) {
            message.reasoning = None;
        }
        message.tool_calls.retain(|c| shown(c.visibility.call, &c.invoker));
        for call in &mut message.tool_calls {
            if !shown(call.visibility.arguments, &call.invoker) {
                call.withhold_arguments();
            }
        }
        message.tool_results.retain(|r| shown(r.visibility.call, &r.invoker));
        for result in &mut message.tool_results {
            result.knowledge.clear();
            if !shown(result.visibility.result, &result.invoker) {
                result.content.clear();
                result.answers = None;
                result.files.clear();
                result.shown.clear();
            }
        }
        let empty = message.content.as_deref().is_none_or(str::is_empty)
            && message.reasoning.as_deref().is_none_or(str::is_empty)
            && message.attachments.is_empty()
            && message.tool_calls.is_empty()
            && message.tool_results.is_empty();
        (!empty).then_some(message)
    }

    /// Whether it carries reasoning that is its owner's (issue 628): reasoning that is not empty,
    /// which only whoever may read its sender's context is given.
    pub fn has_owners_reasoning(&self) -> bool {
        let reasoning = self.reasoning.as_deref().is_some_and(|r| !r.is_empty());
        reasoning && !self.reasoning_visibility.is_channel()
    }

    /// Whether it carries a part only its owner sees (issue 651) - its reasoning, or a call,
    /// arguments or a result not published -, which whoever may read its sender's context is given
    /// beside what is published (`as_seen_by`).
    pub fn has_owners_parts(&self) -> bool {
        let calls = self.tool_calls.iter().map(|call| call.visibility);
        let results = self.tool_results.iter().map(|result| result.visibility);
        self.has_owners_reasoning() || calls.chain(results).any(|v| v != CallVisibility::SHOWN)
    }

    /// What a model is given of the message where what it said may not be given (issue 258): which
    /// tools it called and how they ended - a result's status as its content
    /// (`ToolResultStatus::as_content`) -, without its content, reasoning, attachments, arguments
    /// and the descriptions made of them, what the calls returned or what they read, classified
    /// `classification`. For a turn given up
    /// because its channel was lowered below it (issue 141), whose content its owner never
    /// released. `None` if nothing is left: no call, no result.
    pub fn names_only(&self, classification: &Classification) -> Option<Message> {
        if self.tool_calls.is_empty() && self.tool_results.is_empty() {
            return None;
        }
        let mut message = Message {
            content: None,
            reasoning: None,
            attachments: Vec::new(),
            context_transcript: None,
            context_frame: None,
            classification: classification.clone(),
            ..self.clone()
        };
        for call in &mut message.tool_calls {
            call.withhold_arguments();
        }
        for result in &mut message.tool_results {
            result.content = result.status.as_content(None);
            result.answers = None;
            result.files.clear();
            result.shown.clear();
            result.knowledge.clear();
            result.classification = classification.clone();
        }
        Some(message)
    }

    /// The content the message carries (issue 282): its attachments, and what its tool results
    /// gave and showed their model (issue 512).
    pub fn carried(&self) -> impl Iterator<Item = &ContentRef> {
        self.attachments.iter().chain(
            self.tool_results.iter().flat_map(|result| result.files.iter().chain(&result.shown)),
        )
    }

    /// The same, to change: the copy a transcript numbers, or a model is given with content.
    pub fn carried_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut ContentRef> {
        self.attachments.iter_mut().chain(
            self.tool_results
                .iter_mut()
                .flat_map(|result| result.files.iter_mut().chain(&mut result.shown)),
        )
    }

    /// The join of how the message and each of its tool results are classified
    /// (`Classification::join_all`): what whoever is given it, results included, has seen. `None`
    /// if they have no compartment in common.
    pub fn classification_with_results(&self) -> Option<Classification> {
        let results = self.tool_results.iter().map(|result| &result.classification);
        Classification::join_all(iter::once(&self.classification).chain(results))
    }

    /// Whether the message says anything in words or attachments (issue 282): what may ask someone
    /// to respond - a person's call alone asks nobody (issue 587). `Filter::saying` as a condition.
    pub fn says_something(&self) -> bool {
        self.content.as_deref().is_some_and(|c| !c.is_empty()) || !self.attachments.is_empty()
    }

    /// Whether a participant hears anything of the message when someone else said it (issue 224):
    /// whether it was said or answered in words or attachments (issue 282), or carries a call or a
    /// result that is heard - a public act, as its operation declares it (`carries_heard`, issues
    /// 587, 652) -, and is no inner step of a plan. Not a tool message of an agent's work, nor a
    /// message without any of them. That nobody hears their own message is the channel's to see
    /// to: it delivers nothing back to its sender. `Filter::heard` as a condition.
    pub fn is_heard(&self) -> bool {
        !self.internal && (self.says_something() || self.carries_heard())
    }

    /// Whether it is a turn's answer (AGENT-TURN.md *What leaves the agent*, issue 619): not a step
    /// of a plan, calling no tool and carrying no result.
    pub fn is_answer(&self) -> bool {
        !self.internal && self.tool_calls.is_empty() && self.tool_results.is_empty()
    }

    /// What a participant hears of the message when someone else said it (`is_heard`), the same
    /// live and on catching up, for every kind of agent: its words and attachments - and its calls
    /// and results that are heard, which are what was done in the channel (issues 587, 652), where
    /// the others are the work its answer tells of -, in the role it was said in: the role a model
    /// is given it in is the `ContextResolver`'s to say (`ModelProfile::as_said`). `None` if there
    /// is nothing to hear.
    pub fn as_heard(&self) -> Option<Message> {
        if !self.is_heard() {
            return None;
        }
        let mut heard = self.clone();
        heard.tool_calls.retain(|call| call.heard);
        heard.tool_results.retain(|result| result.heard);
        Some(heard)
    }

    /// Whether the message carries a call or a result that is heard (issue 652): a public act, as
    /// its operation declared it (`ToolCall::heard`) - a person's own call (issue 587) among them.
    pub fn carries_heard(&self) -> bool {
        self.tool_calls.iter().any(|call| call.heard)
            || self.tool_results.iter().any(|result| result.heard)
    }

    /// Modifies the message as it stands by `modified`, the same message as it reads from now on
    /// (issue 234), and returns whether it did: only one not taken back, by the same sender in the
    /// same role. It keeps its place, its id and the time it was said, and takes over what
    /// `modified` says - content, reasoning and attachments, which it may remove and add (issue
    /// 282) - how it is classified, whom it mentions, and when it was modified (`modified`, its
    /// `timestamp`). Its tool calls and results stay those it was said with: a call and its result
    /// would come apart.
    pub fn modify(&mut self, modified: &Message) -> bool {
        let applies = modified.id == self.id
            && self.revoked.is_none()
            && modified.sender_id == self.sender_id
            && modified.role == self.role;
        if applies {
            self.content = modified.content.clone();
            self.reasoning = modified.reasoning.clone();
            self.attachments = modified.attachments.clone();
            self.reasoning_visibility = modified.reasoning_visibility;
            self.classification = modified.classification.clone();
            self.mentions = modified.mentions.clone();
            self.addressees = modified.addressees.clone();
            self.modified = Some(modified.timestamp);
        }
        applies
    }

    /// Classifies the message as it stands `classification` from now on
    /// (issue 133), and returns whether it did: only one not taken back,
    /// which says nothing any more that could be released (issue 239).
    pub fn reclassify(&mut self, classification: &Classification) -> bool {
        let applies = self.revoked.is_none();
        if applies {
            self.classification = classification.clone();
        }
        applies
    }

    /// Fits the message as it stands into a channel lowered to `channel`
    /// (`Classification::fitted_into`), and returns whether that changed it: its classification and
    /// that of each of its attachments, which its channel bounds alike (issue 282).
    pub fn fit_into(&mut self, channel: &Classification) -> bool {
        let mut changed = false;
        for classification in iter::once(&mut self.classification)
            .chain(self.attachments.iter_mut().map(|a| &mut a.classification))
        {
            let fitted = classification.fitted_into(channel);
            changed |= fitted != *classification;
            *classification = fitted;
        }
        changed
    }

    /// Takes the message as it stands back, as of `at` (issue 234), and returns whether it did:
    /// only one not taken back already. It keeps its place and its id, and loses what it said -
    /// content, reasoning, attachments, tool calls and results, mentions.
    pub fn revoke(&mut self, at: DateTime<Utc>) -> bool {
        let applies = self.revoked.is_none();
        if applies {
            self.content = None;
            self.reasoning = None;
            self.attachments.clear();
            self.tool_calls.clear();
            self.tool_results.clear();
            self.mentions.clear();
            self.addressees.clear();
            self.revoked = Some(at);
        }
        applies
    }

    /// Appends the text of `piece`, the next piece of this message streaming in (issue 626), and
    /// returns whether it did: only if both carry text alone (`is_text_alone`), of the same
    /// sender, role and turn, both of a step of a plan or neither, classified alike and with
    /// their reasoning seen by the same. Its content and reasoning go on with those of `piece`; it
    /// keeps its id and the time it was said.
    pub(crate) fn append(&mut self, piece: &Message) -> bool {
        let applies = self.is_text_alone()
            && piece.is_text_alone()
            && piece.sender_id == self.sender_id
            && piece.sender_name == self.sender_name
            && piece.role == self.role
            && piece.turn_id == self.turn_id
            && piece.internal == self.internal
            && piece.classification == self.classification
            && piece.reasoning_visibility == self.reasoning_visibility;
        if applies {
            let texts =
                [(&mut self.content, &piece.content), (&mut self.reasoning, &piece.reasoning)];
            for (text, more) in texts {
                if let Some(more) = more {
                    text.get_or_insert_default().push_str(more);
                }
            }
        }
        applies
    }

    /// Whether it carries text alone - content, reasoning or neither -, as a piece of a message
    /// streaming in does: nothing said with it, called or answered, resolved, declined, measured,
    /// changed or produced from a context. Every field is named, so that a new one is decided here.
    fn is_text_alone(&self) -> bool {
        let Message {
            id: _,
            timestamp: _,
            sender_id: _,
            sender_name: _,
            role: _,
            classification: _,
            content: _,
            reasoning: _,
            reasoning_visibility: _,
            internal: _,
            turn_id: _,
            attachments,
            tool_calls,
            tool_results,
            metadata,
            mentions,
            addressees,
            declines,
            measures,
            modified,
            revoked,
            notice_of,
            context_transcript,
            context_frame,
        } = self;
        attachments.is_empty()
            && tool_calls.is_empty()
            && tool_results.is_empty()
            && metadata.is_empty()
            && mentions.is_empty()
            && addressees.is_empty()
            && declines.is_empty()
            && measures.is_none()
            && modified.is_none()
            && revoked.is_none()
            && notice_of.is_none()
            && context_transcript.is_none()
            && context_frame.is_none()
    }
}

/// About how many tokens `bytes` of text take in a model's context (issue
/// 284): four bytes a token, rounded up - for where no call measured it.
pub fn estimated_tokens(bytes: usize) -> u64 {
    u64::try_from(bytes).unwrap_or(u64::MAX).div_ceil(4)
}

/// What a call of a language model reports of itself (issue 514): the tokens it was given and
/// answered with, how long it took, how many tokens its context held - each `None` where the
/// model does not report it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallMeasures {
    /// The tokens of the context the call was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    /// The tokens of its answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    /// How long the model read the context, in nanoseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_duration: Option<u64>,
    /// How long it wrote the answer, in nanoseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_duration: Option<u64>,
    /// How long the whole call took, in nanoseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_duration: Option<u64>,
    /// How many tokens the model's context held in the call (issue 209): what `prompt_tokens`
    /// and `completion_tokens` fill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_size: Option<u64>,
}

/// What an agent's model calls used (issue 209), summed from the measures
/// of each call (`CallMeasures`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    /// How many calls reported their tokens - all but the call of a summary that came back
    /// empty, whose compaction fails, and one whose message an `EmitOutProcessor` drops (issue
    /// 514).
    pub calls: u64,
    /// The prompt tokens of all calls: every call is given the whole
    /// context again, so this is what was consumed, not what is held.
    pub prompt_tokens: u64,
    /// The answer tokens of all calls.
    pub completion_tokens: u64,
    /// How many tokens the context of the last call held; `None` if not
    /// known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_size: Option<u64>,
    /// How many tokens the context holds (issue 284): as counted
    /// (`TokenUsage::counted`), the last call's prompt and answer; after a
    /// compaction, the new branch as estimated then
    /// (`AgentChannel::compact`, issue 390). What was added since is
    /// not in it.
    pub context_tokens: u64,
}

impl TokenUsage {
    /// `usage` with the call `measures` reports counted, if it reported its tokens; `usage` as
    /// it is otherwise. `None`: nothing counted yet.
    pub fn counted(usage: Option<Self>, measures: &CallMeasures) -> Option<Self> {
        if measures.prompt_tokens.is_none() && measures.completion_tokens.is_none() {
            return usage;
        }
        let prompt = measures.prompt_tokens.unwrap_or(0);
        let completion = measures.completion_tokens.unwrap_or(0);
        let usage = usage.unwrap_or(Self {
            calls: 0,
            prompt_tokens: 0,
            completion_tokens: 0,
            context_size: None,
            context_tokens: 0,
        });
        Some(Self {
            calls: usage.calls + 1,
            prompt_tokens: usage.prompt_tokens + prompt,
            completion_tokens: usage.completion_tokens + completion,
            context_size: measures.context_size,
            context_tokens: prompt + completion,
        })
    }

    /// The share of its context the agent holds (issue 573), between 0 and 1: `context_tokens`
    /// against `context_size`, at most all of it, since a compaction's estimate, or a prompt with
    /// its answer, can come to more. `None` if the size is not known.
    pub fn filled(&self) -> Option<f64> {
        let size = self.context_size.filter(|size| *size > 0)?;
        Some((self.context_tokens as f64 / size as f64).min(1.0))
    }
}

#[derive(Debug, Clone)]
pub enum MessageEvent {
    /// A partial piece of a message (e.g., a single sentence or a chunk of tokens)
    Partial(Message),
    /// A complete message that is now ready to be routed/processed
    Complete(Message),
}

/// The tool calls among `messages` that ran - their results have a start
/// (issue 145) - each with its result and the call as the model made it, if
/// it is there. What a turn given up is told to have done.
pub fn executed_calls<'a>(
    messages: &[&'a Message],
) -> Vec<(Option<&'a ToolCall>, &'a ToolCallResult)> {
    let calls: Vec<&ToolCall> = messages.iter().flat_map(|m| &m.tool_calls).collect();
    messages
        .iter()
        .flat_map(|m| &m.tool_results)
        .filter(|result| result.started_at.is_some())
        .map(|result| (calls.iter().copied().find(|c| c.id.is_some() && c.id == result.id), result))
        .collect()
}

/// Messages for the tests of this crate and of others (issue 446): the
/// store suite, which every backend's crate runs, writes them.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;
    use crate::tool::testing::make_tool_call;
    use crate::tool::ToolResultStatus;
    use uuid::Uuid;

    /// A message from a user with id `id`.
    pub fn make_message(id: MessageId) -> Message {
        Message {
            id,
            sender_id: ActorId::None,
            sender_name: "tester".to_string(),
            role: MessageRole::User,
            content: Some("hello".to_string()),
            ..Message::new(Classification::CHANNEL_DEFAULT)
        }
    }

    /// A message with id `id` of the result of a call of `generate_image`, shown to the channel,
    /// that gave its model `files` (issue 512): seen, not said - no attachment of the message.
    pub fn make_generated(id: MessageId, files: Vec<ContentRef>) -> Message {
        let call = ToolCall { id: Some("1".to_string()), ..make_tool_call("generate_image") };
        let result = ToolCallResult {
            files,
            ..ToolCallResult::of(
                &call,
                ToolResultStatus::Ok,
                "generated".to_string(),
                Classification::CHANNEL_DEFAULT,
            )
        };
        Message {
            role: MessageRole::Tool,
            content: None,
            tool_results: vec![result],
            ..make_message(id)
        }
    }

    /// The message id `n`.
    pub fn id(n: u128) -> MessageId {
        MessageId(Uuid::from_u128(n))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::testing::{id, make_message};
    use super::*;
    use crate::agent::AgentId;
    use crate::channel::ChannelId;
    use crate::confidentiality::testing::classified;
    use crate::confidentiality::Confidentiality;
    use crate::content::testing::make_content_ref;
    use crate::context::{KnowledgeRef, KnowledgeSource};
    use crate::session::SessionId;
    use crate::tool::testing::make_tool_call;
    use crate::tool::ToolResultStatus;
    use crate::user::UserId;
    use chrono::Duration;
    use serde_json::Value;

    /// Issue 626: a piece of a message streaming in goes on with the next piece - its reasoning and
    /// its content, each where the piece has some -, if both carry text alone and are of the same
    /// sender, role, turn and step, classified alike and with their reasoning seen by the same.
    #[test]
    fn a_piece_of_a_message_goes_on_with_the_next_piece_of_the_same_message_alone() {
        use crate::digest;
        let talker = ActorId::Agent(AgentId::new());
        let turn_id = Some(TurnId::new());
        let piece = |content: Option<&str>, reasoning: Option<&str>| Message {
            id: MessageId::new(),
            sender_id: talker,
            sender_name: "talker".to_string(),
            role: MessageRole::Assistant,
            turn_id,
            content: content.map(str::to_string),
            reasoning: reasoning.map(str::to_string),
            ..make_message(MessageId::new())
        };
        let mut message = piece(None, Some("think"));
        let id = message.id;
        assert!(message.append(&piece(None, Some("ing"))), "its reasoning goes on");
        assert!(message.append(&piece(Some("Hel"), None)), "its content begins");
        assert!(message.append(&piece(Some("lo"), None)), "and goes on");
        let texts = (message.reasoning.as_deref(), message.content.as_deref());
        assert_eq!(texts, (Some("thinking"), Some("Hello")));
        assert_eq!(message.id, id, "its own id");

        let text = || piece(Some("!"), None);
        let call = || vec![make_tool_call("search")];
        let attachment = || vec![make_content_ref("a.txt", b"a")];
        let metadata = || HashMap::from([("key".to_string(), "value".to_string())]);
        // Any digest: what matters is that the piece names one.
        let digest = Some(digest::message_revoked(None, MessageId::new()));
        for (other, what) in [
            (Message { sender_id: ActorId::Agent(AgentId::new()), ..text() }, "of another"),
            (Message { sender_name: "other".to_string(), ..text() }, "under another name"),
            (Message { role: MessageRole::User, ..text() }, "in another role"),
            (Message { turn_id: Some(TurnId::new()), ..text() }, "of another turn"),
            (Message { internal: true, ..text() }, "of a step of a plan"),
            (Message { classification: Classification::PUBLIC, ..text() }, "classified otherwise"),
            (Message { reasoning_visibility: Visibility::Owner, ..text() }, "seen by fewer"),
            (Message { tool_calls: call(), ..text() }, "with a call"),
            (
                Message { tool_results: vec![result("1", CallVisibility::SHOWN)], ..text() },
                "with a result",
            ),
            (Message { attachments: attachment(), ..text() }, "with an attachment"),
            (Message { metadata: metadata(), ..text() }, "with metadata"),
            (Message { mentions: vec![talker], ..text() }, "mentioning someone"),
            (Message { addressees: vec![talker], ..text() }, "addressing someone"),
            (Message { declines: vec![InquiryId::new()], ..text() }, "declining questions"),
            (Message { measures: Some(CallMeasures::default()), ..text() }, "measured"),
            (Message { modified: Some(Utc::now()), ..text() }, "modified"),
            (Message { revoked: Some(Utc::now()), ..text() }, "taken back"),
            (Message { notice_of: Some(MessageId::new()), ..text() }, "telling of another"),
            (Message { context_transcript: digest, ..text() }, "produced from a transcript"),
            (Message { context_frame: digest, ..text() }, "produced from a frame"),
        ] {
            assert!(!message.append(&other), "not a piece {what}");
        }
        assert_eq!(message.content.as_deref(), Some("Hello"), "unchanged by what it did not take");
        let mut called = Message { tool_calls: call(), ..text() };
        assert!(!called.append(&text()), "nor goes on one that carries more than text");
    }

    /// Issue 514: a model may report the size of its context and no tokens; that is no call
    /// counted.
    #[test]
    fn a_call_is_counted_only_once_it_reported_its_tokens() {
        let sized = CallMeasures { context_size: Some(8192), ..CallMeasures::default() };
        assert_eq!(TokenUsage::counted(None, &sized), None, "nothing counted yet");
        let measured = CallMeasures { prompt_tokens: Some(100), ..sized };
        let usage = TokenUsage::counted(None, &measured);
        assert_eq!(TokenUsage::counted(usage, &sized), usage, "as it was");
        assert_eq!(usage.map(|usage| (usage.calls, usage.prompt_tokens)), Some((1, 100)));
    }

    #[test]
    fn the_share_of_the_context_held_is_known_only_with_its_size_and_at_most_all_of_it() {
        let usage = |context_tokens, context_size| TokenUsage {
            calls: 1,
            prompt_tokens: 0,
            completion_tokens: 0,
            context_size,
            context_tokens,
        };
        assert_eq!(usage(2048, Some(8192)).filled(), Some(0.25), "a share of the size");
        assert_eq!(usage(9000, Some(8192)).filled(), Some(1.0), "at most all of it");
        assert_eq!(usage(2048, None).filled(), None, "no size known");
        assert_eq!(usage(2048, Some(0)).filled(), None, "no size reported");
    }

    fn call(id: &str, visibility: CallVisibility) -> ToolCall {
        ToolCall {
            id: Some(id.to_string()),
            arguments: serde_json::json!({"text": "secret"}),
            visibility,
            description: Some("Write 'secret'".to_string()),
            ..make_tool_call("f")
        }
    }

    fn result(id: &str, visibility: CallVisibility) -> ToolCallResult {
        let started_at = Utc::now();
        ToolCallResult {
            id: Some(id.to_string()),
            tool_name: "f".to_string(),
            content: "secret".to_string(),
            status: Default::default(),
            visibility,
            presentation: Default::default(),
            invoker: Default::default(),
            heard: false,
            classification: Classification::CHANNEL_DEFAULT,
            started_at: Some(started_at),
            finished_at: Some(started_at + Duration::milliseconds(250)),
            answers: None,
            decisions: Vec::new(),
            files: Vec::new(),
            shown: Vec::new(),
            knowledge: Vec::new(),
            steering: None,
        }
    }

    /// Issue 282: what is attached is said with the text, and heard,
    /// published, changed and taken back with it - a message may carry it
    /// alone; what a tool gave or showed its model is the result's, withheld
    /// with it.
    #[test]
    fn what_is_attached_goes_with_what_was_said() {
        let screenshot = make_content_ref("screen.png", b"png");
        let alone =
            Message { content: None, attachments: vec![screenshot.clone()], ..make_message(id(1)) };
        assert!(alone.is_heard(), "an attachment alone is something to hear");
        assert_eq!(
            alone.as_heard().expect("heard").attachments,
            alone.attachments,
            "heard with what was attached"
        );
        assert_eq!(
            alone.published().expect("an attachment alone is something to show").attachments,
            alone.attachments
        );
        assert!(
            alone.names_only(&Classification::PUBLIC).is_none(),
            "nothing of it where what was said may not be given"
        );

        let other = make_content_ref("better.png", b"better");
        let mut message = alone.clone();
        assert!(message.modify(&Message { attachments: vec![other.clone()], ..alone.clone() }));
        assert_eq!(message.attachments, [other], "removed and added as the new version says");
        let lowered = Classification::PUBLIC;
        let mut fitted = message.clone();
        assert!(fitted.fit_into(&lowered), "a lowered channel fits it");
        assert_eq!(
            (&fitted.classification, &fitted.attachments[0].classification),
            (&lowered, &lowered),
            "and what is attached to it, which the channel bounds alike"
        );
        assert!(!fitted.fit_into(&lowered), "fitted once");

        assert!(message.revoke(Utc::now()));
        assert!(
            message.attachments.is_empty() && !message.is_heard(),
            "taken back with what was said"
        );

        let seen = |visibility| ToolCallResult {
            files: vec![make_content_ref("chart.png", b"chart")],
            shown: vec![screenshot.clone()],
            ..result("1", visibility)
        };
        let results = Message {
            role: MessageRole::Tool,
            content: None,
            tool_results: vec![seen(CallVisibility::SHOWN), seen(CallVisibility::WITHOUT_RESULT)],
            ..make_message(id(2))
        };
        let published = results.published().expect("both calls are public");
        assert_eq!(
            (published.tool_results[0].files.len(), published.tool_results[0].shown.len()),
            (1, 1),
            "a public result with what it gave and showed"
        );
        assert!(
            published.tool_results[1].files.is_empty()
                && published.tool_results[1].shown.is_empty(),
            "withheld with the result"
        );
        assert_eq!(
            results.carried().map(|content| content.name.as_str()).collect::<Vec<_>>(),
            ["chart.png", "screen.png", "chart.png", "screen.png"],
            "what each result gave and showed is carried, in their order"
        );
        let given = results.names_only(&Classification::PUBLIC).expect("results");
        assert!(
            given.tool_results.iter().all(|r| r.files.is_empty() && r.shown.is_empty()),
            "how the calls ended, not what they gave"
        );
    }

    #[test]
    fn a_message_is_heard_as_what_was_said_in_words_without_the_tool_traffic() {
        let text = |role: MessageRole, content: Option<&str>| Message {
            role,
            content: content.map(str::to_string),
            ..make_message(MessageId::new())
        };
        let answer = Message {
            tool_calls: vec![call("1", CallVisibility::SHOWN)],
            ..text(MessageRole::Assistant, Some("Let me check."))
        };

        assert!(answer.is_heard());
        let heard = answer.as_heard().expect("an answer in words is heard");
        assert_eq!(
            (heard.role, heard.content.as_deref()),
            (MessageRole::Assistant, Some("Let me check.")),
            "in the role it was said in, which the resolver gives a model as a user's (issue 652)"
        );
        assert!(heard.tool_calls.is_empty(), "without the sender's call");
        assert_eq!(
            (heard.id, heard.sender_id),
            (answer.id, answer.sender_id),
            "the same message, of the same sender"
        );

        let tool = Message {
            tool_results: vec![result("1", CallVisibility::SHOWN)],
            ..text(MessageRole::Tool, None)
        };
        let internal = Message { internal: true, ..text(MessageRole::Assistant, Some("step")) };
        for unheard in [
            tool,
            internal,
            text(MessageRole::Assistant, Some("")),
            text(MessageRole::Assistant, None),
        ] {
            assert!(
                !unheard.is_heard() && unheard.as_heard().is_none(),
                "nothing to hear in {:?}",
                unheard.role
            );
        }
    }

    /// Issues 619, 652: a turn's answer is a message calling no tool and carrying no result, with
    /// words or without, not a step of a plan - told without its role.
    #[test]
    fn a_turns_answer_is_a_message_that_calls_no_tool() {
        let said = || Message { role: MessageRole::Assistant, ..make_message(MessageId::new()) };
        assert!(said().is_answer());
        let empty = Message { content: None, ..said() };
        assert!(empty.is_answer(), "with words or without");

        let calling = Message { tool_calls: vec![call("1", CallVisibility::SHOWN)], ..said() };
        let step = Message { internal: true, ..said() };
        let results = Message {
            role: MessageRole::Tool,
            content: None,
            tool_results: vec![result("1", CallVisibility::SHOWN)],
            ..said()
        };
        for not_one in [calling, step, results] {
            assert!(!not_one.is_answer(), "no answer: {not_one:?}");
        }
    }

    /// Issues 587, 652: a call heard - a public act, as its operation declares it - is what was
    /// done in the channel, heard by the others with its result though it says nothing, and so
    /// asks nobody to respond; whoever made it, a person or an agent, told by the call and not by
    /// the role. A call not heard is the work its maker's answer tells of.
    #[test]
    fn a_heard_call_is_heard_with_its_result_but_says_nothing() {
        let heard_call = ToolCall { heard: true, ..call("1", CallVisibility::SHOWN) };
        let made = Message {
            sender_id: ActorId::User(UserId::new()),
            content: None,
            tool_results: vec![ToolCallResult::of(
                &heard_call,
                ToolResultStatus::Ok,
                "done".to_string(),
                Classification::CHANNEL_DEFAULT,
            )],
            tool_calls: vec![heard_call, call("2", CallVisibility::SHOWN)],
            ..make_message(MessageId::new())
        };
        assert!(!made.says_something(), "no words, no attachments");
        assert!(made.carries_heard() && made.is_heard());
        let heard = made.as_heard().expect("a heard call is heard");
        assert_eq!(
            (heard.tool_calls.len(), heard.tool_results.len()),
            (1, 1),
            "with the call and its result, without the call that is work"
        );
        let of_an_agent = Message {
            sender_id: ActorId::Agent(AgentId::new()),
            role: MessageRole::Assistant,
            ..made.clone()
        };
        assert!(of_an_agent.is_heard(), "an agent's heard call alike");
        let results =
            Message { role: MessageRole::Tool, tool_calls: Vec::new(), ..of_an_agent.clone() };
        let heard = results.as_heard().expect("its result, heard in the tool message apart");
        assert_eq!(heard.tool_results.len(), 1);
        let work = Message {
            tool_calls: vec![call("1", CallVisibility::SHOWN)],
            tool_results: vec![result("1", CallVisibility::SHOWN)],
            ..made
        };
        assert!(!work.carries_heard() && work.as_heard().is_none(), "a person's work alike");
    }

    /// Issue 587: whoever is given a message with results has seen the join of all of it - as a
    /// result classified above the message is; none where they share no compartment.
    #[test]
    fn a_message_is_classified_with_its_results_as_their_join() {
        let internal = Classification::general(Confidentiality::Internal);
        let message = Message {
            tool_results: vec![ToolCallResult {
                classification: internal.clone(),
                ..result("1", CallVisibility::SHOWN)
            }],
            content: None,
            role: MessageRole::Tool,
            classification: Classification::PUBLIC,
            ..make_message(MessageId::new())
        };
        assert_eq!(message.classification_with_results(), Some(internal), "the result's above");
        let apart = Message {
            tool_results: vec![ToolCallResult {
                classification: classified(Confidentiality::Internal, &["hr"]),
                ..result("1", CallVisibility::SHOWN)
            }],
            content: None,
            role: MessageRole::Tool,
            classification: classified(Confidentiality::Internal, &["finance"]),
            ..make_message(MessageId::new())
        };
        assert_eq!(apart.classification_with_results(), None, "no compartment in common");
    }

    /// Issue 538: what a message's tools read or wrote is no part of what anyone else is given of
    /// it - published or given by name only -, whoever may see its results: who may read what the
    /// agent saw reads it.
    #[test]
    fn what_its_tools_read_is_neither_published_nor_given_by_name() {
        let read = KnowledgeRef {
            channel: ChannelId::new(),
            session: SessionId::new(),
            source: KnowledgeSource::History { digest: None, from: None },
            classification: None,
            private: false,
        };
        let shown = ToolCallResult { knowledge: vec![read], ..result("1", CallVisibility::SHOWN) };
        let message = Message {
            tool_calls: vec![call("1", CallVisibility::SHOWN)],
            tool_results: vec![shown],
            ..make_message(MessageId::new())
        };
        let published = message.published().expect("a call and its result the channel sees");
        assert!(published.tool_results[0].knowledge.is_empty(), "not published");
        let named = message.names_only(&Classification::PUBLIC).expect("its call is left");
        assert!(named.tool_results[0].knowledge.is_empty(), "nor given by name");
        assert!(!message.tool_results[0].knowledge.is_empty(), "the message keeps it");
    }

    /// Issue 645: the person who invoked a call is given it whole - its arguments and its result -
    /// though its visibility withholds it from everybody else; a call of the model or of another
    /// person they are given as everybody is.
    #[test]
    fn whoever_invoked_a_call_is_given_it_whole() {
        let (alice, bob) = (UserId::new(), UserId::new());
        let hers =
            |id| ToolCall { invoker: Invoker::Person(alice), ..call(id, CallVisibility::HIDDEN) };
        let message = Message {
            content: None,
            tool_calls: vec![hers("1"), call("2", CallVisibility::HIDDEN)],
            tool_results: vec![ToolCallResult {
                invoker: Invoker::Person(alice),
                knowledge: vec![KnowledgeRef {
                    channel: ChannelId::new(),
                    session: SessionId::new(),
                    source: KnowledgeSource::History { digest: None, from: None },
                    classification: None,
                    private: true,
                }],
                ..result("1", CallVisibility::HIDDEN)
            }],
            ..make_message(MessageId::new())
        };
        assert_eq!(message.invoked_by(), Some(alice));
        assert!(message.published().is_none(), "nothing of it for everybody");
        let seen_by = |person| message.as_seen_by(ActorId::User(person), Visibility::Channel);
        assert!(seen_by(bob).is_none(), "nor for another person");
        let given = seen_by(alice).expect("hers to see");
        assert_eq!(given.tool_calls, [message.tool_calls[0].clone()], "her call whole, alone");
        let result = &given.tool_results[0];
        assert_eq!(result.content, message.tool_results[0].content, "with its result");
        assert!(result.knowledge.is_empty(), "but not what it read, as for everybody");
    }

    #[test]
    fn a_message_is_published_without_what_only_its_owner_sees() {
        use crate::approval::ApprovalDecision;
        use crate::question::{Addressee, GivenAnswers, Question, Questions};
        let message = Message {
            content: None,
            tool_calls: vec![
                call("1", CallVisibility::SHOWN),
                call("2", CallVisibility::CALL_ONLY),
                call("3", CallVisibility::HIDDEN),
                call("4", CallVisibility::WITHOUT_RESULT),
            ],
            ..make_message(MessageId::new())
        };
        let published = message.published().expect("public and call-only calls are left");
        let ids: Vec<_> = published.tool_calls.iter().map(|c| c.id.clone().unwrap()).collect();
        assert_eq!(ids, ["1", "2", "4"], "the hidden call is gone");
        assert_eq!(
            published.tool_calls[0].arguments, message.tool_calls[0].arguments,
            "public as it is"
        );
        assert_eq!(published.tool_calls[1].arguments, Value::Null, "call-only without arguments");
        assert_eq!(published.tool_calls[1].description, None, "nor the description made of them");
        assert_eq!(
            (&published.tool_calls[2].arguments, &published.tool_calls[2].description),
            (&message.tool_calls[3].arguments, &message.tool_calls[3].description),
            "with its arguments where only its result is the owner's"
        );
        assert_eq!(published.id, message.id, "the same message, for the context panel to find");

        let answered = |result: ToolCallResult| {
            let questions = Questions {
                questions: vec![Question {
                    header: "Name".to_string(),
                    question: "Who?".to_string(),
                    choices: Vec::new(),
                    multi_select: false,
                }],
                ask: vec![Addressee::Owner],
                sensitive: false,
            };
            let decisions = vec![ApprovalDecision {
                by: ActorId::None,
                name: "alice".to_string(),
                by_rule: None,
                at: Utc::now(),
            }];
            ToolCallResult {
                answers: Some(GivenAnswers::declined(
                    questions,
                    ActorId::None,
                    "alice".to_string(),
                )),
                decisions,
                ..result
            }
        };
        let results = Message {
            role: MessageRole::Tool,
            content: None,
            tool_results: vec![
                answered(result("1", CallVisibility::SHOWN)),
                answered(result("2", CallVisibility::CALL_ONLY)),
                answered(result("3", CallVisibility::HIDDEN)),
                answered(result("4", CallVisibility::WITHOUT_RESULT)),
            ],
            ..make_message(MessageId::new())
        };
        let published = results.published().expect("public and call-only results are left");
        let contents: Vec<_> = published
            .tool_results
            .iter()
            .map(|r| (r.content.as_str(), r.answers.is_some()))
            .collect();
        assert_eq!(contents, [("secret", true), ("", false), ("", false)], "the hidden result is gone, the call-only one and the one without its result empty, the record of its answers with it");
        assert!(published.tool_results.iter().all(|r| r.decisions.len() == 1), "who approved the call stays with it, its result withheld or not: every user was told (issue 419)");
        let ran = |r: &ToolCallResult| (r.started_at, r.finished_at);
        assert_eq!(
            ran(&published.tool_results[1]),
            ran(&results.tool_results[1]),
            "when it ran is the call's, not the result's"
        );
    }

    #[test]
    fn only_calls_that_started_count_as_executed() {
        let calls = Message {
            tool_calls: vec![call("1", CallVisibility::SHOWN), call("2", CallVisibility::SHOWN)],
            ..make_message(MessageId::new())
        };
        let never_ran = ToolCallResult {
            started_at: None,
            finished_at: None,
            ..result("2", CallVisibility::SHOWN)
        };
        let results = Message {
            tool_results: vec![result("1", CallVisibility::SHOWN), never_ran],
            ..make_message(MessageId::new())
        };
        let executed = executed_calls(&[&calls, &results]);
        assert_eq!(executed.len(), 1);
        assert_eq!(
            (executed[0].0.and_then(|c| c.id.as_deref()), executed[0].1.id.as_deref()),
            (Some("1"), Some("1")),
            "with the call it answers"
        );
    }

    #[test]
    fn a_message_with_nothing_left_to_show_is_not_published() {
        let hidden_only = Message {
            content: None,
            tool_calls: vec![call("1", CallVisibility::HIDDEN)],
            ..make_message(MessageId::new())
        };
        assert!(hidden_only.published().is_none());
        let private_reasoning = Message {
            content: None,
            reasoning: Some("the note says teal".to_string()),
            reasoning_visibility: Visibility::Owner,
            ..make_message(MessageId::new())
        };
        assert!(
            private_reasoning.published().is_none(),
            "private reasoning alone is nothing to show"
        );
        let with_text = Message {
            tool_calls: vec![call("1", CallVisibility::HIDDEN)],
            ..make_message(MessageId::new())
        };
        let published = with_text.published().expect("the text is left");
        assert!(published.tool_calls.is_empty());
        assert_eq!(published.content.as_deref(), Some("hello"));
    }

    /// Issues 628, 651: whoever may read its sender's context is given every part of a message
    /// only its owner sees, marked as theirs still - its reasoning, a hidden call with its
    /// arguments, the arguments and result of a call published -; but not what its tools read,
    /// which nobody is given.
    #[test]
    fn whoever_may_read_its_senders_context_is_given_what_only_its_owner_sees() {
        let read = KnowledgeRef {
            channel: ChannelId::new(),
            session: SessionId::new(),
            source: KnowledgeSource::History { digest: None, from: None },
            classification: None,
            private: true,
        };
        let message = Message {
            content: None,
            reasoning: Some("the note says teal".to_string()),
            reasoning_visibility: Visibility::Owner,
            tool_calls: vec![
                call("1", CallVisibility::HIDDEN),
                call("2", CallVisibility::CALL_ONLY),
            ],
            tool_results: vec![
                ToolCallResult { knowledge: vec![read], ..result("1", CallVisibility::HIDDEN) },
                result("2", CallVisibility::CALL_ONLY),
            ],
            ..make_message(MessageId::new())
        };
        let published = message.published().expect("the call-only call is published");
        assert_eq!(published.tool_calls[0].arguments, Value::Null, "without its arguments");
        assert_eq!(published.tool_results[0].content, "", "and its result");
        let theirs = message.as_seen_by(ActorId::None, Visibility::Owner).expect("all of it");
        assert_eq!(theirs.reasoning.as_deref(), Some("the note says teal"));
        assert_eq!(theirs.reasoning_visibility, Visibility::Owner, "marked as the owner's");
        assert_eq!(theirs.tool_calls, message.tool_calls, "the calls with their arguments");
        let contents: Vec<_> = theirs.tool_results.iter().map(|r| r.content.as_str()).collect();
        assert_eq!(contents, ["secret", "secret"], "and their results");
        assert_eq!(theirs.tool_results[0].visibility, CallVisibility::HIDDEN, "marked so");
        assert!(theirs.tool_results[0].knowledge.is_empty(), "not what its tools read");
        let nothing = Message { content: None, ..make_message(MessageId::new()) };
        assert!(nothing.as_seen_by(ActorId::None, Visibility::Owner).is_none(), "nothing to show");
    }

    /// Issue 651: a message carries a part only its owner sees (`has_owners_parts`) wherever
    /// whoever may read its sender's context is given more of it than everybody, so that the
    /// channel asks for those readers whenever they are given something apart - and none where
    /// all of it is published.
    #[test]
    fn a_part_only_its_owner_sees_is_found_wherever_its_readers_are_given_more() {
        let visibilities = [
            CallVisibility::SHOWN,
            CallVisibility::WITHOUT_RESULT,
            CallVisibility::CALL_ONLY,
            CallVisibility::HIDDEN,
        ];
        let mut messages = vec![
            Message {
                reasoning: Some("hm".to_string()),
                reasoning_visibility: Visibility::Owner,
                ..make_message(MessageId::new())
            },
            Message { reasoning: Some("hm".to_string()), ..make_message(MessageId::new()) },
        ];
        for visibility in visibilities {
            messages.push(Message {
                tool_calls: vec![call("1", visibility)],
                ..make_message(MessageId::new())
            });
            messages.push(Message {
                role: MessageRole::Tool,
                tool_results: vec![result("1", visibility)],
                ..make_message(MessageId::new())
            });
        }
        let json = |seen: Option<Message>| serde_json::to_value(seen).expect("serialized");
        for message in &messages {
            let more = json(message.as_seen_by(ActorId::None, Visibility::Owner))
                != json(message.published());
            assert!(!more || message.has_owners_parts(), "{message:?}");
        }
        let published = [&messages[1], &messages[2], &messages[3]];
        assert!(published.iter().all(|m| !m.has_owners_parts()), "none in what is published");
    }

    #[test]
    fn of_a_message_withheld_only_which_tools_it_called_is_given() {
        use crate::tool::{ToolCall, ToolCallResult, ToolResultStatus};
        let secret = Classification::general(Confidentiality::Confidential);
        let call = ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({ "file": "plans" }),
            description: Some("Read 'plans'".to_string()),
            ..make_tool_call("read")
        };
        let calling = Message {
            content: Some("let me look".to_string()),
            reasoning: Some("hm".to_string()),
            tool_calls: vec![call.clone()],
            role: MessageRole::Assistant,
            classification: secret.clone(),
            ..make_message(MessageId::new())
        };
        let result = ToolCallResult::of(
            &call,
            ToolResultStatus::Ok,
            "the plans".to_string(),
            secret.clone(),
        );
        let answered = Message {
            role: MessageRole::Tool,
            tool_results: vec![result],
            content: None,
            classification: secret.clone(),
            ..make_message(MessageId::new())
        };

        let given = calling.names_only(&Classification::PUBLIC).expect("it called a tool");
        assert_eq!(
            (given.content, given.reasoning, given.classification),
            (None, None, Classification::PUBLIC)
        );
        assert_eq!(
            (
                given.tool_calls[0].function_name.as_str(),
                &given.tool_calls[0].arguments,
                &given.tool_calls[0].description
            ),
            ("read", &Value::Null, &None),
            "its tool alone"
        );
        let given = answered.names_only(&Classification::PUBLIC).expect("a result");
        assert_eq!(
            (given.tool_results[0].status, given.tool_results[0].content.as_str()),
            (ToolResultStatus::Ok, r#"{"status":"ok"}"#),
            "how it ended, not what it returned"
        );
        assert_eq!(given.tool_results[0].classification, Classification::PUBLIC);
        let words = Message {
            content: Some("said".to_string()),
            classification: secret,
            ..make_message(MessageId::new())
        };
        assert!(words.names_only(&Classification::PUBLIC).is_none(), "nothing left of words alone");
    }

    #[test]
    fn labels_are_stored_only_where_they_are_not_public() {
        let public = serde_json::to_value(call("1", CallVisibility::SHOWN)).unwrap();
        assert!(public.get("visibility").is_none());
        let hidden = serde_json::to_value(call("1", CallVisibility::HIDDEN)).unwrap();
        assert_eq!(
            hidden["visibility"],
            serde_json::json!({"call": "owner", "arguments": "owner", "result": "owner"})
        );
        let stored: ToolCall = serde_json::from_value(
            serde_json::json!({"id": "1", "function_name": "f", "arguments": {}}),
        )
        .unwrap();
        assert!(stored.visibility.is_shown(), "a call without labels is public");
        let plain = serde_json::to_value(make_message(MessageId::new())).unwrap();
        assert!(plain.get("reasoning_visibility").is_none());
        assert!(plain.get("turn_id").is_none(), "a message of no turn says nothing of one");
        assert!(plain.get("attachments").is_none(), "nor of attachments, where it has none");
    }

    /// Issue 602: a message keeps whom it mentions by name apart from whom it addresses, a group
    /// handle among them - but its sender, whom it names alone (issue 594) -, and tells whether a
    /// user is among them; one without content mentions and addresses nobody.
    #[test]
    fn a_message_resolves_whom_it_mentions_by_name_and_whom_it_addresses() {
        use crate::mention::MentionDirectory;
        let bob = ActorId::User(UserId::new());
        let sassy = ActorId::Agent(AgentId::new());
        let me = ActorId::User(UserId::new());
        let directory = MentionDirectory::new([(bob, "Bob"), (sassy, "Sassy"), (me, "Me")]);
        let present = [bob, sassy, me];
        let said = |content: &str| Message {
            content: Some(content.to_string()),
            sender_id: me,
            ..make_message(id(1))
        };
        let mut message = said("@bob and @all");
        message.resolve_mentions(&directory, &present);
        assert_eq!(
            (message.mentions.clone(), message.addressees.clone()),
            (vec![bob], vec![bob, sassy]),
            "everyone present but its sender"
        );
        let mut naming_me = said("@all, and @me");
        naming_me.resolve_mentions(&directory, &present);
        assert_eq!(naming_me.addressees, [bob, sassy, me], "its sender by name");
        assert!(naming_me.addresses_a_user(), "Bob, and its sender");
        let mut to_sassy = said("@sassy");
        to_sassy.resolve_mentions(&directory, &present);
        assert!(!to_sassy.addresses_a_user(), "an agent alone");

        message.content = None;
        message.resolve_mentions(&directory, &present);
        assert!(message.mentions.is_empty() && message.addressees.is_empty(), "without content");
    }

    #[test]
    fn a_message_is_modified_and_taken_back_as_it_stands() {
        let turn = TurnId::new();
        let said = Message {
            tool_calls: vec![call("1", CallVisibility::SHOWN)],
            turn_id: Some(turn),
            ..make_message(id(1))
        };
        let public = Classification::general(Confidentiality::Public);
        let when = said.timestamp + Duration::minutes(5);
        let (named, everyone) = (ActorId::System, ActorId::None);
        let modified = Message {
            content: Some("hello, corrected".to_string()),
            classification: public.clone(),
            timestamp: when,
            tool_calls: Vec::new(),
            turn_id: None,
            mentions: vec![named],
            addressees: vec![named, everyone],
            ..said.clone()
        };

        let mut message = said.clone();
        assert!(message.modify(&modified));
        assert_eq!(message.content.as_deref(), Some("hello, corrected"));
        assert_eq!(message.classification, public, "how it is classified, too");
        assert_eq!(
            (message.mentions.clone(), message.addressees.clone()),
            (vec![named], vec![named, everyone]),
            "and whom it mentions and addresses, as resolved anew (issue 602)"
        );
        assert_eq!(
            (message.timestamp, message.modified),
            (said.timestamp, Some(when)),
            "said when it was, modified when it was changed"
        );
        assert_eq!(message.tool_calls.len(), 1, "its calls are not taken over");
        assert_eq!(
            message.turn_id,
            Some(turn),
            "nor its turn: it stays in the one it was produced in"
        );

        let mut other = said.clone();
        assert!(
            !other.modify(&Message { sender_id: ActorId::System, ..modified.clone() }),
            "by another sender"
        );
        assert!(
            !other.modify(&Message { role: MessageRole::Assistant, ..modified.clone() }),
            "in another role"
        );
        assert!(!other.modify(&Message { id: id(2), ..modified.clone() }), "another message");
        assert_eq!(other.content, said.content, "left as it was");

        let released = Classification::PUBLIC;
        let mut other = said.clone();
        assert!(other.reclassify(&released));
        assert_eq!(
            (other.classification, other.modified),
            (released.clone(), None),
            "reclassified, not modified"
        );

        assert!(message.revoke(when));
        assert_eq!(message.revoked, Some(when));
        assert!(
            message.content.is_none() && message.tool_calls.is_empty(),
            "nothing of what it said"
        );
        assert!(message.mentions.is_empty() && message.addressees.is_empty(), "nor whom");
        assert!(!message.is_heard(), "nobody hears it");
        let before = serde_json::to_value(&message).unwrap();
        assert!(
            !message.modify(&modified) && !message.revoke(when) && !message.reclassify(&released),
            "nothing changes it any more"
        );
        assert_eq!(serde_json::to_value(&message).unwrap(), before);
    }
}
