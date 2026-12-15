//! How an agent's data in a channel is resolved into what a receiver is given (issues 47, 387,
//! `ContextResolver`): the context a reference names, for its model's next call as for a message
//! produced earlier, the conversation alone for a model to work on, and the transcript's messages
//! for a remote agent that keeps its own conversation.

use super::profile::another_participant;
use super::{ContextItem, ContextRef, FrameRef, ModelProfile, PromptAt, SenderStyle};
use crate::actor::ActorId;
use crate::agent::AgentChannelRecord;
use crate::chain::Node;
use crate::channel::ThreadId;
use crate::confidentiality::Classification;
use crate::digest::Digest;
use crate::kept::Kept;
use crate::message::{Message, MessageId, MessageRole};
use crate::operation::Invoker;
use crate::prompt_catalogue::{context, PromptCatalogue, PromptError, PromptTexts, KERNEL};
use crate::tool::ToolSet;
use crate::transcript::{as_they_stand, carried_over, Transcript, TranscriptEntry};
use crate::turn::GivenUpReason;
use crate::value::time_zone::TimeZone;
use crate::work::TurnId;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::mem;
use std::sync::Arc;

/// A context resolved (issues 06, 47): what the model of an agent was given
/// for a message, in the order it was given it, and the tools it was offered
/// (issue 137), with the reference it was resolved from (issue 119).
#[derive(Debug, Clone)]
pub struct ResolvedContext {
    /// What the history recorded for the message.
    pub reference: ContextRef,
    pub items: Vec<ContextItem>,
    /// The tools offered, in their sets (issue 194).
    pub tool_sets: Vec<ToolSet>,
}

/// Resolves an agent's data in a channel - its transcript, the texts of its
/// prompt parts and the sets of tools it was offered - into what a receiver
/// is given: its model, the context a reference names; the remote agent of
/// an external agent, the transcript's messages (issue 529). One
/// implementation for the model call, for telling afterwards what the model
/// saw, for measuring how much of its context it fills (issue 284), for the
/// conversation a model works on - a summary of it (issue 537) -, and for the
/// remote agent.
#[derive(Debug, Clone, Copy)]
pub struct ContextResolver<'a> {
    transcript: TranscriptSource<'a>,
    prompts: &'a Kept<String>,
    offered_tools: &'a Kept<Vec<ToolSet>>,
    /// The texts of the notices it gives the model (issue 57), each worded
    /// in the variant of the context it resolves.
    catalogue: &'a Arc<PromptCatalogue>,
}

/// What a `ContextResolver` reads the transcript a reference names from
/// (issue 380): the part of it an agent's state holds - the branch of the
/// thread it resolves for -, or a path loaded from the store.
#[derive(Debug, Clone, Copy)]
enum TranscriptSource<'a> {
    Held(&'a Transcript, ThreadId),
    Path(&'a [Node<TranscriptEntry>]),
}

impl<'a> TranscriptSource<'a> {
    /// All of its entries.
    fn entries(self) -> Vec<&'a Node<TranscriptEntry>> {
        match self {
            TranscriptSource::Held(transcript, thread) => transcript.entries(thread).collect(),
            TranscriptSource::Path(path) => path.iter().collect(),
        }
    }

    /// The entries of the path `digest` names, up to and including its
    /// entry; `None` if it holds no such entry.
    fn prefix(self, digest: &Digest) -> Option<Vec<&'a Node<TranscriptEntry>>> {
        match self {
            TranscriptSource::Held(transcript, _) => transcript.prefix(digest),
            TranscriptSource::Path(path) => path
                .iter()
                .position(|node| node.digest == *digest)
                .map(|at| path[..=at].iter().collect()),
        }
    }
}

/// What the model is given of a transcript, entry by entry, and of the frame
/// around it.
struct GivenPath<'a> {
    /// What it is given before the first entry: the parts at `PromptAt::Start`.
    leading: Vec<ContextItem>,
    /// For each entry what it is given of it - its message, where a turn
    /// given up ended, the prompt parts placed after it.
    entries: Vec<(&'a Node<TranscriptEntry>, Vec<ContextItem>)>,
    /// What it is given after everything: the parts at `PromptAt::End`.
    trailing: Vec<ContextItem>,
}

impl GivenPath<'_> {
    /// All of it, in the order the model is given it, without the entries
    /// `left_out` leaves out.
    fn items(self, left_out: impl Fn(&Node<TranscriptEntry>) -> bool) -> Vec<ContextItem> {
        let mut items = self.leading;
        let entries = self.entries.into_iter().filter(|(node, _)| !left_out(node));
        items.extend(entries.flat_map(|(_, given)| given));
        items.extend(self.trailing);
        items
    }
}

impl<'a> ContextResolver<'a> {
    /// The resolver over an agent's `record` in `thread` (issue 653), its transcript as the record
    /// holds it: what the next call of its model and how full its context is are resolved against -
    /// the head of the thread's branch. Its notices are worded by `catalogue`.
    pub fn of(
        record: &'a AgentChannelRecord,
        thread: ThreadId,
        catalogue: &'a Arc<PromptCatalogue>,
    ) -> Self {
        Self {
            transcript: TranscriptSource::Held(&record.transcript, thread),
            prompts: &record.prompts,
            offered_tools: &record.offered_tools,
            catalogue,
        }
    }

    /// The resolver over what was loaded from the store for an older
    /// message's context - which may lie on a branch the state does not
    /// hold, and name texts it no longer holds -: the path `path` of its
    /// transcript (`TranscriptStore::path`, issue 380), the `prompts` and
    /// the `offered_tools` it names (`TranscriptStore::named_by`, issue
    /// 383).
    /// Its notices are worded by `catalogue`.
    pub fn on_path(
        path: &'a [Node<TranscriptEntry>],
        prompts: &'a Kept<String>,
        offered_tools: &'a Kept<Vec<ToolSet>>,
        catalogue: &'a Arc<PromptCatalogue>,
    ) -> Self {
        Self { transcript: TranscriptSource::Path(path), prompts, offered_tools, catalogue }
    }

    /// What the model of `agent` is given, or was given, for the message
    /// `reference` is for, produced in the turn `turn` - the next one of the
    /// turn under way (`Work::context` of its `TurnState`) or one recorded in
    /// the history: the transcript it names, whose messages of `turn` are
    /// the turn's own (`Message::turn_id`, issue 241), with the prompt parts
    /// where they were placed, and the tools it was offered. `None` if what
    /// it names is not here - a transcript that is not a prefix of this
    /// one, a prompt or a set of tools that was never recorded, or a prompt
    /// whose entry is not in the prefix.
    ///
    /// # Errors
    /// `PromptError` if the text of a notice cannot be had.
    pub fn resolve(
        &self,
        reference: &ContextRef,
        turn: TurnId,
        agent: ActorId,
    ) -> Result<Option<ResolvedContext>, PromptError> {
        let Some(given) = self.given_path(reference, turn, agent)? else {
            return Ok(None);
        };
        // The system prompt: the parts at the start in the role of one - a part placed there for
        // want of an entry to follow is none of it.
        let system_prompt =
            given.leading.iter().take_while(|part| part.role() == MessageRole::System).count();
        let mut items = given.items(|_| false);
        reference.frame.profile.place_system_messages(&mut items[system_prompt..]);
        let tool_sets = match &reference.frame.tools {
            Some(digest) => match self.offered_tools.get(digest) {
                Some(sets) => sets.clone(),
                None => return Ok(None),
            },
            None => Vec::new(),
        };
        Ok(Some(ResolvedContext { reference: reference.clone(), items, tool_sets }))
    }

    /// The transcript it reads - the branch of the thread it resolves for, or the path it was made
    /// on - up to and including its entry `last`, as the model of `agent` is given it in the turn
    /// `turn` - each message framed by `profile` at `time_zone` -, without any prompt part: none of
    /// a frame, none given into the transcript (`TranscriptEntry::part_of`, issue 537), of which a
    /// compaction keeps those that still stand, nor what else a compaction of what it reads
    /// carries over: the brief under way (`carried_over`, issue 622). What a model is handed to
    /// work on the conversation itself, a summary say (issue 16). `None` if what it reads holds no
    /// entry `last`.
    ///
    /// # Errors
    /// `PromptError` if the text of a notice cannot be had.
    pub fn conversation_until(
        &self,
        last: Digest,
        profile: ModelProfile,
        time_zone: TimeZone,
        turn: TurnId,
        agent: ActorId,
    ) -> Result<Option<Vec<ContextItem>>, PromptError> {
        let reference = ContextRef {
            transcript: Some(last),
            frame: FrameRef { profile, time_zone, ..FrameRef::default() },
        };
        let read = self.transcript.entries();
        if !read.iter().any(|node| node.digest == last) {
            return Ok(None);
        }
        let Some(given) = self.given_path(&reference, turn, agent)? else {
            return Ok(None);
        };
        let carried = carried_over(read);
        let mut items =
            given.items(|node| node.entry.part_of().is_some() || carried.contains(&node.digest));
        // No system prompt: every message is the conversation's.
        profile.place_system_messages(&mut items);
        Ok(Some(items))
    }

    /// Where each entry of the transcript `reference` names stands in what
    /// the model of `agent` is given for it, in turn `turn`, in tokens (issue
    /// 284): how many it is given before the entry, and as a last element how
    /// many in all; and whether a call of its model measured any of it.
    /// `None` as for `resolve`.
    ///
    /// Measured before a message of the model of `agent` added where it
    /// stands - after the compaction that began the path's branch
    /// (`TranscriptEntry::Compacted`, issue 387), whose copies and summary
    /// carry the measures of calls made on another branch: its call's
    /// `prompt_tokens`, which count everything the call was given before it,
    /// the system prompt as well. Read from the transcript alone: what is
    /// given to the model is built from it, never from the history.
    /// Elsewhere estimated
    /// (`ContextItem::estimated_tokens`) from what the model is given of
    /// each entry, as `resolve` gives it, a message's reasoning only where
    /// its rule gives it back: on from each measured position, back from
    /// the first; from nothing if none is.
    ///
    /// # Errors
    /// As `resolve`.
    pub fn token_positions(
        &self,
        reference: &ContextRef,
        turn: TurnId,
        agent: ActorId,
    ) -> Result<Option<(Vec<u64>, bool)>, PromptError> {
        let Some(GivenPath { leading, entries, trailing }) =
            self.given_path(reference, turn, agent)?
        else {
            return Ok(None);
        };
        let size = |items: &[ContextItem]| {
            items.iter().map(|item| item.estimated_tokens(&reference.frame.profile)).sum::<u64>()
        };
        let added_from = entries
            .iter()
            .rposition(|(node, _)| matches!(node.entry, TranscriptEntry::Compacted { .. }))
            .map_or(0, |at| at + 1);
        let measured: Vec<Option<u64>> = entries
            .iter()
            .enumerate()
            .map(|(at, (node, _))| match &node.entry {
                TranscriptEntry::Message(message)
                    if at >= added_from && message.sender_id == agent =>
                {
                    message.measures.and_then(|measures| measures.prompt_tokens)
                }
                _ => None,
            })
            .collect();
        let mut positions = vec![size(&leading); entries.len() + 1];
        let first = measured.iter().position(Option::is_some);
        if let Some(first) = first {
            positions[first] = measured[first].unwrap_or_default();
            for at in (0..first).rev() {
                positions[at] = positions[at + 1].saturating_sub(size(&entries[at].1));
            }
        }
        for at in first.unwrap_or(0)..entries.len() {
            if let Some(before) = measured[at] {
                positions[at] = before;
            }
            positions[at + 1] = positions[at] + size(&entries[at].1);
        }
        // What stands after everything counts in all, behind every entry. A
        // call's measure counts what stood at its end then, which is not on
        // the path: an estimate the larger by that.
        if let Some(all) = positions.last_mut() {
            *all += size(&trailing);
        }
        Ok(Some((positions, first.is_some())))
    }

    /// What a receiver that keeps its own conversation - the remote agent
    /// of an external agent - is given of the transcript it reads (the
    /// branch of the thread it resolves for, or the path it was made on),
    /// for `agent`:
    /// its messages as they stand (`Transcript::messages`) and, where
    /// someone joined or left the channel, what it is told of that (issue
    /// 408), each framed by `profile` at `time_zone` and worded in its
    /// variant.
    ///
    /// # Errors
    /// `PromptError` if the text of a notice cannot be had.
    pub fn given_messages(
        &self,
        profile: &ModelProfile,
        agent: ActorId,
        time_zone: TimeZone,
    ) -> Result<Vec<Message>, PromptError> {
        let texts = profile.texts(self.catalogue);
        let mut given = Vec::new();
        for (node, message) in as_they_stand(self.transcript.entries()) {
            let message = match message {
                Some(message) => {
                    framed(profile, &texts, &node.entry, message, agent, false, time_zone)?
                }
                None => match participant_notice(
                    &texts,
                    &node.entry,
                    &node.digest,
                    agent,
                    profile.sender_style,
                )? {
                    Some(notice) => profile.as_said(notice, agent, false, time_zone),
                    None => continue,
                },
            };
            given.push(message);
        }
        Ok(given)
    }

    /// What the model of `agent` is given of the transcript `reference`
    /// names, in turn `turn`, entry by entry, with the prompt parts where
    /// they were placed - before `ModelProfile::place_system_messages`.
    /// `None` as for `resolve`, and if a part's entry is not on the path.
    fn given_path(
        &self,
        reference: &ContextRef,
        turn: TurnId,
        agent: ActorId,
    ) -> Result<Option<GivenPath<'a>>, PromptError> {
        let prefix = match reference.transcript.as_ref() {
            Some(digest) => match self.transcript.prefix(digest) {
                Some(prefix) => prefix,
                None => return Ok(None),
            },
            None => Vec::new(),
        };
        let path: Vec<_> = as_they_stand(prefix).collect();
        // The turns given up because the channel was lowered below them:
        // what they read may not flow into it, and nobody released it (issue
        // 141), so the model is given which tools they called and nothing
        // else (issue 258).
        let lowered: HashMap<TurnId, &Classification> =
            path.iter().filter_map(|(node, _)| node.entry.lowered_turn()).collect();
        let profile = &reference.frame.profile;
        // As the context was recorded: in the variant its model was given.
        let texts = profile.texts(self.catalogue);
        // The parts at `at`.
        let placed_at = |at: PromptAt| -> Option<Vec<ContextItem>> {
            reference
                .frame
                .prompts
                .iter()
                .filter(|p| p.at == at)
                .map(|p| {
                    Some(ContextItem::Prompt {
                        digest: p.text,
                        role: p.role,
                        text: self.prompts.get(&p.text)?.clone(),
                        classification: p.classification.clone(),
                    })
                })
                .collect()
        };
        let Some(leading) = placed_at(PromptAt::Start) else { return Ok(None) };
        let Some(trailing) = placed_at(PromptAt::End) else { return Ok(None) };
        let mut placed = leading.len() + trailing.len();
        let time_zone = reference.frame.time_zone;
        let mut path: Vec<_> = path
            .into_iter()
            .map(|(node, message)| {
                let in_turn = message.as_ref().is_some_and(|m| m.turn_id == Some(turn));
                let message = message.and_then(|m| match m.turn_id.and_then(|t| lowered.get(&t)) {
                    Some(channel) => m.names_only(channel),
                    None => Some(m),
                });
                (node, message, in_turn)
            })
            .collect();
        profile.leave_out_images(path.iter_mut().filter_map(|(_, message, _)| message.as_mut()));
        let mut entries = Vec::with_capacity(path.len());
        for (node, message, in_turn) in path {
            let mut given = Vec::new();
            // The end of a turn is no message; one given up is told where it
            // stands, and so is who joined or left. A part may have been
            // placed after any of them.
            if let Some(message) = message {
                given.push(ContextItem::Conversation {
                    message: framed(
                        profile,
                        &texts,
                        &node.entry,
                        message,
                        agent,
                        in_turn,
                        time_zone,
                    )?,
                });
            }
            if let TranscriptEntry::TurnGivenUp { turn_id, reason, at } = &node.entry {
                given.push(ContextItem::Conversation {
                    message: profile.as_said(
                        given_up_notice(&texts, *turn_id, reason, *at)?,
                        agent,
                        false,
                        time_zone,
                    ),
                });
            }
            if let Some(notice) =
                participant_notice(&texts, &node.entry, &node.digest, agent, profile.sender_style)?
            {
                given.push(ContextItem::Conversation {
                    message: profile.as_said(notice, agent, false, time_zone),
                });
            }
            let Some(parts) = placed_at(PromptAt::After(node.digest)) else { return Ok(None) };
            placed += parts.len();
            given.extend(parts);
            entries.push((node, given));
        }
        // Every part was placed, none after what is not there.
        Ok((placed == reference.frame.prompts.len()).then_some(GivenPath {
            leading,
            entries,
            trailing,
        }))
    }
}

/// `message`, which `entry` records, as `profile` gives it to the model of `agent` in `time_zone`,
/// `in_turn` if the turn under way produced it: what was given to read as such
/// (`ModelProfile::given_to_read`, worded by `texts`, issue 539), what was said as said
/// (`ModelProfile::as_said`) - the calls of others in words first (`calls_in_words`, issues 587,
/// 652).
///
/// # Errors
/// `PromptError` if a text cannot be had.
fn framed(
    profile: &ModelProfile,
    texts: &PromptTexts,
    entry: &TranscriptEntry,
    message: Message,
    agent: ActorId,
    in_turn: bool,
    time_zone: TimeZone,
) -> Result<Message, PromptError> {
    match entry {
        TranscriptEntry::Given { source, .. } => {
            profile.given_to_read(message, source.as_ref(), agent, in_turn, texts)
        }
        _ => {
            let message = calls_in_words(texts, message, agent)?;
            Ok(profile.as_said(message, agent, in_turn, time_zone))
        }
    }
}

/// `message` with the calls it carries that the model of `agent` did not make told in words
/// instead - and the results of such calls, which a tool message carries apart from the call -, a
/// model taking calls only from itself, and results only of its own calls (issues 587, 645, 652).
/// Another participant's message - a person's or an agent's - has the calls heard in it, public
/// acts as their operations declared them, worded as theirs with their results
/// (`kernel.calls_made`), which its model is given as another's message
/// (`ModelProfile::as_said`); the agent's own message has what its turn carried out on a person's
/// word (`ToolCall::invoker`, `ToolCallResult::invoker`) worded as such (`kernel.calls_invoked`)
/// and given as a system message, never as what the agent said. Any other call - the agent's own,
/// or another's work, which a history read from elsewhere still holds - as it is. The one wording
/// of such calls in a model's context, and in what it reads of another channel.
///
/// # Errors
/// `PromptError` if the text cannot be had.
pub fn calls_in_words(
    texts: &PromptTexts,
    mut message: Message,
    agent: ActorId,
) -> Result<Message, PromptError> {
    let another = another_participant(message.sender_id, agent);
    let told = |heard: bool, invoker: &Invoker| if another { heard } else { !invoker.is_model() };
    let (theirs, own): (Vec<_>, Vec<_>) = mem::take(&mut message.tool_calls)
        .into_iter()
        .partition(|call| told(call.heard, &call.invoker));
    let (their_results, own_results): (Vec<_>, Vec<_>) = mem::take(&mut message.tool_results)
        .into_iter()
        .partition(|result| told(result.heard, &result.invoker));
    message.tool_calls = own;
    message.tool_results = own_results;
    if theirs.is_empty() && their_results.is_empty() {
        return Ok(message);
    }
    let result_of = |id: &Option<String>| {
        their_results.iter().find(|r| r.id.is_some() && r.id == *id).map(|r| r.content.clone())
    };
    let mut calls: Vec<_> = theirs
        .iter()
        .map(|call| {
            context! {
                name => call.function_name.clone(),
                arguments => call.arguments.to_string(),
                result => result_of(&call.id),
            }
        })
        .collect();
    let apart =
        their_results.iter().filter(|r| !theirs.iter().any(|c| c.id.is_some() && c.id == r.id));
    calls.extend(
        apart.map(|r| context! { name => r.tool_name.clone(), result => r.content.clone() }),
    );
    let text = message.content.take();
    let key = if another {
        "calls_made"
    } else {
        message.role = MessageRole::System;
        "calls_invoked"
    };
    message.content = Some(texts.render(&format!("{KERNEL}.{key}"), context! { text, calls })?);
    Ok(message)
}

/// What the model is told of the turn `turn`, given up at `at` for `reason` (issue 258), where its
/// end stands: why, and that what its tools did stays done, worded by `texts` (`kernel.given_up`).
/// A fixed text of the kernel's, which says nothing of the conversation; its id is the turn's, so
/// that it is the same each time it is resolved.
fn given_up_notice(
    texts: &PromptTexts,
    turn: TurnId,
    reason: &GivenUpReason,
    at: DateTime<Utc>,
) -> Result<Message, PromptError> {
    let cause = texts.render(&reason.cause_key(), ())?;
    let lowered = matches!(reason, GivenUpReason::Lowered { .. });
    Ok(Message {
        id: MessageId(turn.0),
        timestamp: at,
        role: MessageRole::System,
        content: Some(texts.render(&format!("{KERNEL}.given_up"), context! { cause, lowered })?),
        internal: true,
        turn_id: Some(turn),
        ..Message::new(Classification::PUBLIC)
    })
}

/// What the model of `agent` is told of `entry`, whose digest is `digest`, if someone joined or
/// left the channel (issue 408): who, and who made them, named in `style` as the senders of
/// messages are - the agent itself as "you" -, worded by `texts` (`kernel.participant_joined`,
/// `…_left`). A fixed text of the kernel's, marked as the channel's notice, so that it reads as no
/// participant's, given as a system message where the model keeps one
/// (`ModelProfile::place_system_messages`); its id is the entry's, so that it is the same each time
/// it is resolved. `None` for any other entry.
fn participant_notice(
    texts: &PromptTexts,
    entry: &TranscriptEntry,
    digest: &Digest,
    agent: ActorId,
    style: SenderStyle,
) -> Result<Option<Message>, PromptError> {
    let (key, participant, name, by, by_name, at) = match entry {
        TranscriptEntry::ParticipantJoined { participant, name, by, by_name, at } => {
            ("participant_joined", participant, name, by, by_name, at)
        }
        TranscriptEntry::ParticipantLeft { participant, name, by, by_name, at } => {
            ("participant_left", participant, name, by, by_name, at)
        }
        _ => return Ok(None),
    };
    let text = texts.render(
        &format!("{KERNEL}.{key}"),
        context! {
            participant => style.of(name),
            you => *participant == agent,
            by => style.of(by_name),
            by_you => *by == agent,
            by_self => by == participant,
            by_system => *by == ActorId::System,
        },
    )?;
    Ok(Some(Message {
        id: MessageId(digest.as_uuid()),
        timestamp: *at,
        role: MessageRole::System,
        content: Some(text),
        sender_id: ActorId::System,
        ..Message::new(Classification::PUBLIC)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{AgentChannelRecord, AgentChannelState, AgentId, BranchReplacement};
    use crate::content::testing::make_content_ref;
    use crate::content::ContentRef;
    use crate::context::testing::text;
    use crate::context::{FrameRef, PromptRef, ReasoningHistory, SenderFormat, SystemMessages};
    use crate::digest;
    use crate::digest::prompt;
    use crate::message::{CallMeasures, TokenUsage};
    use crate::operation::OperationDescription;
    use crate::prompt_catalogue::testing::kernel_catalogue;
    use crate::prompt_catalogue::{PromptVariant, KERNEL_PROMPTS};
    use crate::tool::testing::{make_tool_call, make_tool_description};
    use crate::tool::{ToolCall, ToolCallResult, ToolResultStatus};
    use crate::transcript::GivenSource;
    use crate::turn::TurnState;
    use crate::user::UserId;
    use crate::work::Work;
    use std::fs;

    fn contents(items: &[ContextItem]) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                ContextItem::Prompt { text, .. } => format!("prompt:{text}"),
                ContextItem::Conversation { message } => {
                    message.content.clone().unwrap_or_default()
                }
            })
            .collect()
    }

    #[test]
    fn a_context_is_resolved_with_the_senders_marked_as_its_profile_says() {
        let agent = ActorId::Agent(AgentId::new());
        let alice = Message {
            sender_id: ActorId::User(UserId::new()),
            sender_name: "Alice".to_string(),
            role: MessageRole::User,
            ..text("question")
        };
        let mut record = AgentChannelRecord::default();
        record.transcript.push(ThreadId::default(), alice.clone());
        record.transcript.push(
            ThreadId::default(),
            Message { sender_id: agent, role: MessageRole::Assistant, ..text("answer") },
        );
        let reference = |sender_format| ContextRef {
            transcript: record.transcript.digest(ThreadId::default()),
            frame: FrameRef {
                profile: ModelProfile { sender_format, ..ModelProfile::default() },
                ..FrameRef::default()
            },
        };

        let resolver = ContextResolver::of(&record, ThreadId::default(), kernel_catalogue());
        let seen = resolver
            .resolve(&reference(SenderFormat::Prefix), TurnId::new(), agent)
            .unwrap()
            .expect("resolved");
        assert_eq!(
            contents(&seen.items),
            ["@alice: question", "answer"],
            "what the model is given, and the context panel shows"
        );
        assert_eq!(
            record.transcript.messages(ThreadId::default())[0].content,
            alice.content,
            "the transcript keeps it as received"
        );
        let seen = resolver
            .resolve(&reference(SenderFormat::None), TurnId::new(), agent)
            .unwrap()
            .expect("resolved");
        assert_eq!(contents(&seen.items), ["question", "answer"]);
    }

    /// Issue 465: a model is given along the newest of the images of its context, the last of a
    /// message first; of the others it is told alone, and what a turn given up for a lowered
    /// channel carried, which it is not given, takes no place among them. The transcript keeps
    /// every one as it was.
    #[test]
    fn a_model_is_given_along_the_newest_images_and_told_of_the_others_alone() {
        let agent = ActorId::Agent(AgentId::new());
        let image = |name: &str| make_content_ref(name, b"x");
        let said = |attachments: Vec<ContentRef>| Message {
            role: MessageRole::User,
            attachments,
            ..text("look")
        };
        let call = ToolCall { id: None, ..make_tool_call("draw") };
        let lowered = TurnId::new();
        let mut state = AgentChannelState::default();
        state.record.transcript.push(ThreadId::default(), said(vec![image("first.png")]));
        state
            .record
            .transcript
            .push(ThreadId::default(), said(vec![image("second.png"), image("third.png")]));
        state.record.transcript.push(
            ThreadId::default(),
            Message {
                role: MessageRole::Tool,
                turn_id: Some(lowered),
                tool_results: vec![ToolCallResult {
                    files: vec![image("withheld.png")],
                    ..ToolCallResult::of(
                        &call,
                        Default::default(),
                        "drawn".to_string(),
                        Classification::PUBLIC,
                    )
                }],
                ..text("")
            },
        );
        state.record.transcript.record(
            ThreadId::default(),
            TranscriptEntry::TurnGivenUp {
                turn_id: lowered,
                reason: GivenUpReason::Lowered { channel: Classification::PUBLIC },
                at: Utc::now(),
            },
        );
        let resolver = ContextResolver::of(&state.record, ThreadId::default(), kernel_catalogue());
        let reference = |max_images| ContextRef {
            transcript: state.record.transcript.digest(ThreadId::default()),
            frame: FrameRef {
                profile: ModelProfile { max_images, ..ModelProfile::default() },
                ..FrameRef::default()
            },
        };
        let items = |max_images| {
            resolver.resolve(&reference(max_images), TurnId::new(), agent).unwrap().unwrap().items
        };
        let given = |max_images| {
            let profile = ModelProfile { max_images, ..ModelProfile::default() };
            let mut names = Vec::new();
            for item in items(max_images) {
                if let ContextItem::Conversation { message } = item {
                    names.extend(
                        message
                            .carried()
                            .filter(|content| profile.gives_along(content))
                            .map(|content| content.name.to_string()),
                    );
                }
            }
            names
        };
        let tokens = |max_images| {
            *resolver
                .token_positions(&reference(max_images), TurnId::new(), agent)
                .unwrap()
                .unwrap()
                .0
                .last()
                .unwrap()
        };

        assert_eq!(given(2), ["second.png", "third.png"], "the newest");
        assert_eq!(given(1), ["third.png"], "the last of a message first");
        assert_eq!(given(3), ["first.png", "second.png", "third.png"], "none withheld counted");
        assert!(given(0).is_empty(), "a model that sees none");
        let first_note = |max_images| contents(&items(max_images))[0].clone();
        assert!(first_note(2).ends_with(", not shown]"), "told of it alone: {}", first_note(2));
        assert!(!first_note(3).ends_with(", not shown]"), "{}", first_note(3));
        let two_fewer = tokens(3) - tokens(1);
        assert!(
            (1500..1536).contains(&two_fewer),
            "two images less, two notes longer: {two_fewer}"
        );
        assert!(
            state
                .record
                .transcript
                .messages(ThreadId::default())
                .iter()
                .flat_map(Message::carried)
                .all(|c| !c.left_out),
            "the transcript's copy keeps nothing of it"
        );
    }

    /// Issue 465: an image a result showed again is the newest, and pushes an older one out.
    #[test]
    fn an_image_shown_again_counts_as_the_newest() {
        let agent = ActorId::Agent(AgentId::new());
        let old = make_content_ref("old.png", b"x");
        let later = make_content_ref("later.png", b"y");
        let said = |attachment: &ContentRef| Message {
            role: MessageRole::User,
            attachments: vec![attachment.clone()],
            ..text("look")
        };
        let call = ToolCall { id: None, ..make_tool_call("view_attachment") };
        let mut record = AgentChannelRecord::default();
        record.transcript.push(ThreadId::default(), said(&old));
        record.transcript.push(ThreadId::default(), said(&later));
        record.transcript.push(
            ThreadId::default(),
            Message {
                role: MessageRole::Tool,
                tool_results: vec![ToolCallResult {
                    shown: vec![old.clone()],
                    ..ToolCallResult::of(
                        &call,
                        Default::default(),
                        "shown".to_string(),
                        Classification::PUBLIC,
                    )
                }],
                ..text("")
            },
        );
        let profile = ModelProfile { max_images: 1, ..ModelProfile::default() };
        let reference = ContextRef {
            transcript: record.transcript.digest(ThreadId::default()),
            frame: FrameRef { profile, ..FrameRef::default() },
        };
        let resolved = ContextResolver::of(&record, ThreadId::default(), kernel_catalogue())
            .resolve(&reference, TurnId::new(), agent)
            .unwrap()
            .unwrap();
        let carried: Vec<(String, bool)> = resolved
            .items
            .iter()
            .filter_map(|item| match item {
                ContextItem::Conversation { message } => Some(message),
                ContextItem::Prompt { .. } => None,
            })
            .flat_map(Message::carried)
            .map(|content| (content.name.to_string(), profile.gives_along(content)))
            .collect();
        assert_eq!(
            carried,
            [
                ("old.png".to_string(), false),
                ("later.png".to_string(), false),
                ("old.png".to_string(), true)
            ],
            "the one shown again alone, not where it was attached"
        );
    }

    #[test]
    fn who_joined_or_left_is_told_where_it_happened_as_the_channel_s_notice() {
        let agent = ActorId::Agent(AgentId::new());
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let at = Utc::now();
        let mut state = AgentChannelState::default();
        state.record.transcript.push(
            ThreadId::default(),
            Message {
                sender_id: alice,
                sender_name: "Alice".to_string(),
                role: MessageRole::User,
                ..text("hello")
            },
        );
        let joined = |participant: ActorId, name: &str, by: ActorId, by_name: &str| {
            TranscriptEntry::ParticipantJoined {
                participant,
                name: name.to_string(),
                by,
                by_name: by_name.to_string(),
                at,
            }
        };
        let left = |participant: ActorId, name: &str, by: ActorId, by_name: &str| {
            TranscriptEntry::ParticipantLeft {
                participant,
                name: name.to_string(),
                by,
                by_name: by_name.to_string(),
                at,
            }
        };
        state.record.transcript.record(ThreadId::default(), joined(bob, "Bob", alice, "Alice"));
        state
            .record
            .transcript
            .record(ThreadId::default(), joined(agent, "Helper", alice, "Alice"));
        state.record.transcript.record(ThreadId::default(), joined(bob, "Bob", bob, "Bob"));
        state
            .record
            .transcript
            .record(ThreadId::default(), joined(agent, "Helper", ActorId::System, "system"));
        state.record.transcript.record(ThreadId::default(), left(bob, "Bob", alice, "Alice"));
        state.record.transcript.record(ThreadId::default(), left(bob, "Bob", bob, "Bob"));
        state
            .record
            .transcript
            .record(ThreadId::default(), left(bob, "Bob", ActorId::System, "system"));
        let reference = ContextRef {
            transcript: state.record.transcript.digest(ThreadId::default()),
            frame: FrameRef {
                profile: ModelProfile {
                    sender_format: SenderFormat::Prefix,
                    ..ModelProfile::default()
                },
                ..FrameRef::default()
            },
        };

        let resolver = ContextResolver::of(&state.record, ThreadId::default(), kernel_catalogue());
        let seen = resolver.resolve(&reference, TurnId::new(), agent).unwrap().expect("resolved");
        assert_eq!(
            contents(&seen.items),
            [
                "@alice: hello",
                "Channel notice: @alice added @bob to the channel.",
                "Channel notice: @alice added you to the channel.",
                "Channel notice: @bob joined the channel.",
                "Channel notice: You were added to the channel.",
                "Channel notice: @alice removed @bob from the channel.",
                "Channel notice: @bob left the channel.",
                "Channel notice: @bob was removed from the channel.",
            ],
            "in the order it happened, unmarked by any participant"
        );
        assert!(
            seen.items[1..].iter().all(|item| item.role() == MessageRole::User),
            "not as a system message, which the model would move (issue 49)"
        );
        let again = resolver.resolve(&reference, TurnId::new(), agent).unwrap().expect("resolved");
        assert_eq!(ids(&seen.items), ids(&again.items), "the same each time it is resolved");
    }

    /// Issues 587, 652: a call heard - a person's own, with its result, an agent's, its result
    /// in the tool message apart - is given in its maker's words, marked as theirs, as a user
    /// message: a model takes calls and results only of its own.
    #[test]
    fn a_heard_call_is_given_in_words_as_its_makers_message() {
        let agent = ActorId::Agent(AgentId::new());
        let alice = ActorId::User(UserId::new());
        let helper = ActorId::Agent(AgentId::new());
        let call = ToolCall {
            id: Some("c1".to_string()),
            arguments: serde_json::json!({ "command": "ls" }),
            heard: true,
            ..make_tool_call("run_command")
        };
        let result = ToolCallResult::of(
            &call,
            ToolResultStatus::Ok,
            r#"{"output":"notes.md\n"}"#.to_string(),
            Classification::PUBLIC,
        );
        let mut record = AgentChannelRecord::default();
        let thread = ThreadId::default();
        record.transcript.push(
            thread,
            Message {
                sender_id: alice,
                sender_name: "Alice".to_string(),
                role: MessageRole::User,
                content: None,
                tool_calls: vec![call.clone()],
                tool_results: vec![result.clone()],
                ..text("")
            },
        );
        let by_helper = |message: Message| Message {
            sender_id: helper,
            sender_name: "Helper".to_string(),
            content: None,
            ..message
        };
        let calling = Message { role: MessageRole::Assistant, tool_calls: vec![call], ..text("") };
        let answered = Message { role: MessageRole::Tool, tool_results: vec![result], ..text("") };
        record.transcript.push(thread, by_helper(calling));
        record.transcript.push(thread, by_helper(answered));
        let reference = ContextRef {
            transcript: record.transcript.digest(thread),
            frame: FrameRef {
                profile: ModelProfile {
                    sender_format: SenderFormat::Prefix,
                    ..ModelProfile::default()
                },
                ..FrameRef::default()
            },
        };
        let seen = ContextResolver::of(&record, thread, kernel_catalogue())
            .resolve(&reference, TurnId::new(), agent)
            .unwrap()
            .expect("resolved");
        assert_eq!(
            contents(&seen.items),
            [
                concat!(
                    "@alice: I called `run_command` with {\"command\":\"ls\"}, and it answered:\n",
                    r#"{"output":"notes.md\n"}"#
                ),
                "@helper: I called `run_command` with {\"command\":\"ls\"}.",
                concat!(
                    "@helper: `run_command`, which I called, answered:\n",
                    r#"{"output":"notes.md\n"}"#
                ),
            ]
        );
        for item in &seen.items {
            let ContextItem::Conversation { message } = item else { panic!("a message") };
            assert!(message.tool_calls.is_empty() && message.tool_results.is_empty(), "in words");
            assert_eq!(message.role, MessageRole::User, "as a user message");
        }
    }

    /// Issue 652: what a history read from elsewhere gives - read by no participant of it
    /// (`ActorId::None`) - has every heard call in words, a person's or an agent's, and an agent's
    /// result apart; another's work stays a call, not told as an act of theirs, nor is a call a
    /// person invoked of an agent's operation not declared heard.
    #[test]
    fn a_history_read_from_elsewhere_tells_every_heard_call_in_words() {
        use crate::operation::Invoker;
        let helper = ActorId::Agent(AgentId::new());
        let texts = PromptTexts::new(Arc::clone(kernel_catalogue()), None);
        let heard =
            ToolCall { id: Some("1".to_string()), heard: true, ..make_tool_call("announce") };
        let work = ToolCall { id: Some("2".to_string()), ..make_tool_call("noop") };
        let invoked =
            ToolCall { invoker: Invoker::Person(UserId::new()), ..make_tool_call("load_skill") };
        let calling = Message {
            sender_id: helper,
            role: MessageRole::Assistant,
            content: None,
            tool_calls: vec![heard.clone(), work, invoked],
            ..text("")
        };
        let told = calls_in_words(&texts, calling, ActorId::None).unwrap();
        let content = told.content.as_deref().unwrap_or_default();
        assert!(content.starts_with("I called `announce`"), "the heard call in words: {content}");
        let kept: Vec<_> = told.tool_calls.iter().map(|c| c.function_name.as_str()).collect();
        assert_eq!(kept, ["noop", "load_skill"], "the work and the call invoked as they are");
        let result = ToolCallResult::of(
            &heard,
            ToolResultStatus::Ok,
            "done".to_string(),
            Default::default(),
        );
        let answered = Message {
            sender_id: helper,
            role: MessageRole::Tool,
            content: None,
            tool_results: vec![result],
            ..text("")
        };
        let told = calls_in_words(&texts, answered, ActorId::None).unwrap();
        assert_eq!(
            told.content.as_deref(),
            Some("`announce`, which I called, answered:\ndone"),
            "its result apart"
        );
    }

    /// Issue 645: what the agent's own call turn carried out on a person's word - its message
    /// carrying the call, then the one carrying its result - is given to its model in words, as
    /// system text, never as calls of its own.
    #[test]
    fn a_call_the_agent_made_on_a_persons_word_is_given_in_words() {
        use crate::operation::Invoker;
        let agent = ActorId::Agent(AgentId::new());
        let invoker = Invoker::Person(UserId::new());
        let call = ToolCall {
            id: Some("c1".to_string()),
            arguments: serde_json::json!({ "name": "triage" }),
            invoker,
            ..make_tool_call("load_skill")
        };
        let result = ToolCallResult::of(
            &call,
            ToolResultStatus::Ok,
            "loaded".to_string(),
            Classification::PUBLIC,
        );
        let mut record = AgentChannelRecord::default();
        let thread = ThreadId::default();
        let by_agent = |message: Message| Message {
            sender_id: agent,
            sender_name: "Helper".to_string(),
            ..message
        };
        record.transcript.push(
            thread,
            by_agent(Message {
                role: MessageRole::Assistant,
                content: None,
                tool_calls: vec![call],
                ..text("")
            }),
        );
        record.transcript.push(
            thread,
            by_agent(Message {
                role: MessageRole::Tool,
                content: None,
                tool_results: vec![result],
                ..text("")
            }),
        );
        let reference =
            ContextRef { transcript: record.transcript.digest(thread), frame: FrameRef::default() };
        let seen = ContextResolver::of(&record, thread, kernel_catalogue())
            .resolve(&reference, TurnId::new(), agent)
            .unwrap()
            .expect("resolved");
        assert_eq!(
            contents(&seen.items),
            [
                "On a person's word, you called `load_skill` with {\"name\":\"triage\"}.",
                "`load_skill`, which you called on a person's word, answered:\nloaded",
            ]
        );
        for item in &seen.items {
            let ContextItem::Conversation { message } = item else { panic!("a message") };
            assert!(message.tool_calls.is_empty() && message.tool_results.is_empty(), "in words");
            // System text, given as a user message where the model keeps none there.
            let said = matches!(message.role, MessageRole::Assistant | MessageRole::Tool);
            assert!(!said, "never as the agent's own: {message:?}");
        }
    }

    #[test]
    fn a_remote_agent_is_given_the_messages_framed_and_the_notices_as_system_messages() {
        let agent = ActorId::Agent(AgentId::new());
        let alice = ActorId::User(UserId::new());
        let mut record = AgentChannelRecord::default();
        record.transcript.push(
            ThreadId::default(),
            Message {
                sender_id: alice,
                sender_name: "Alice".to_string(),
                role: MessageRole::User,
                ..text("hello")
            },
        );
        record.transcript.record(
            ThreadId::default(),
            TranscriptEntry::ParticipantJoined {
                participant: agent,
                name: "Helper".to_string(),
                by: alice,
                by_name: "Alice".to_string(),
                at: Utc::now(),
            },
        );
        record.transcript.push(
            ThreadId::default(),
            Message { sender_id: agent, role: MessageRole::Assistant, ..text("hi") },
        );
        let profile =
            ModelProfile { sender_format: SenderFormat::Prefix, ..ModelProfile::default() };

        let told: Vec<_> = ContextResolver::of(&record, ThreadId::default(), kernel_catalogue())
            .given_messages(&profile, agent, Default::default())
            .unwrap()
            .into_iter()
            .map(|message| (message.role, message.content.unwrap_or_default()))
            .collect();
        assert_eq!(
            told,
            [
                (MessageRole::User, "@alice: hello".to_string()),
                (
                    MessageRole::System,
                    "Channel notice: @alice added you to the channel.".to_string()
                ),
                (MessageRole::Assistant, "hi".to_string()),
            ],
            "framed as the model is given them, the notice kept a system message"
        );
    }

    /// Issue 539: what is given to read is framed by the resolver, whoever gave it - a system
    /// message where the model keeps one, never marked as said, who gave it worded if another
    /// participant did, a brief as one, telling what goes back of the work (issue 619) -, for the
    /// agent's model as for a remote agent.
    #[test]
    fn what_is_given_to_read_is_framed_as_given_whoever_gave_it() {
        let agent = ActorId::Agent(AgentId::new());
        let alice = ActorId::User(UserId::new());
        let mut record = AgentChannelRecord::default();
        record.transcript.push(
            ThreadId::default(),
            Message {
                sender_id: alice,
                sender_name: "Alice".to_string(),
                role: MessageRole::User,
                ..text("hello")
            },
        );
        // A skill alice gave with `/skill`, one the agent loaded itself, written as a user's.
        record.transcript.give(
            ThreadId::default(),
            Message {
                sender_id: alice,
                sender_name: "Alice".to_string(),
                role: MessageRole::System,
                ..text("[Skill: notes]\nCollect.")
            },
            None,
        );
        record.transcript.give(
            ThreadId::default(),
            Message { sender_id: agent, role: MessageRole::User, ..text("[Skill: plan]\nOrder.") },
            None,
        );
        // A brief alice delegated to it (issue 619).
        record.transcript.give(
            ThreadId::default(),
            Message {
                sender_id: alice,
                sender_name: "Alice".to_string(),
                role: MessageRole::User,
                ..text("Find it.")
            },
            Some(GivenSource::Brief),
        );
        let profile = |system_messages| ModelProfile {
            sender_format: SenderFormat::Prefix,
            system_messages,
            ..ModelProfile::default()
        };
        let resolved = |system_messages| {
            let reference = ContextRef {
                transcript: record.transcript.digest(ThreadId::default()),
                frame: FrameRef { profile: profile(system_messages), ..FrameRef::default() },
            };
            let resolver = ContextResolver::of(&record, ThreadId::default(), kernel_catalogue());
            let items = resolver
                .resolve(&reference, TurnId::new(), agent)
                .unwrap()
                .expect("resolved")
                .items;
            let roles = items.iter().map(ContextItem::role);
            roles.zip(contents(&items)).collect::<Vec<_>>()
        };
        let given = |role| {
            [
                (MessageRole::User, "@alice: hello".to_string()),
                (role, "@alice gave you this to read:\n[Skill: notes]\nCollect.".to_string()),
                (role, "[Skill: plan]\nOrder.".to_string()),
                (
                    role,
                    "@alice gave you this brief:\nFind it.\nOnly your answer to it - your last \
                     message, calling no tool - is given back to @alice, and it is all @alice \
                     reads of your work: make it complete and concise."
                        .to_string(),
                ),
            ]
        };
        assert_eq!(
            resolved(SystemMessages::Anywhere),
            given(MessageRole::System),
            "unmarked as said, who gave it worded"
        );
        assert_eq!(
            resolved(SystemMessages::OnlyAtStart),
            given(MessageRole::User),
            "as a user message where the model keeps no system message there"
        );

        let told: Vec<_> = ContextResolver::of(&record, ThreadId::default(), kernel_catalogue())
            .given_messages(&profile(SystemMessages::OnlyAtStart), agent, Default::default())
            .unwrap()
            .into_iter()
            .map(|message| (message.role, message.content.unwrap_or_default()))
            .collect();
        assert_eq!(
            told,
            given(MessageRole::System),
            "worded so for a remote agent too, whose agent takes the text"
        );
    }

    /// The ids of the messages among `items`.
    fn ids(items: &[ContextItem]) -> Vec<MessageId> {
        items
            .iter()
            .filter_map(|item| match item {
                ContextItem::Conversation { message } => Some(message.id),
                ContextItem::Prompt { .. } => None,
            })
            .collect()
    }

    #[test]
    fn prompt_parts_are_resolved_where_they_were_placed() {
        let mut record = AgentChannelRecord::default();
        let (earlier, question) = (text("earlier"), text("question"));
        let after_earlier = record.transcript.push(ThreadId::default(), earlier.clone());
        assert_eq!(after_earlier, None);
        let before_question = record.transcript.push(ThreadId::default(), question.clone());
        let whole = record.transcript.digest(ThreadId::default());
        for part in ["system", "notes"] {
            record.prompts.keep(prompt(part), || part.to_string());
        }
        let reference = ContextRef {
            transcript: whole,
            frame: FrameRef {
                prompts: vec![
                    PromptRef {
                        text: prompt("system"),
                        role: MessageRole::System,
                        at: PromptAt::Start,
                        classification: None,
                    },
                    PromptRef {
                        text: prompt("notes"),
                        role: MessageRole::User,
                        at: PromptAt::after(before_question),
                        classification: None,
                    },
                ],
                tools: None,
                knowledge: Vec::new(),
                profile: ModelProfile::default(),
                time_zone: Default::default(),
            },
        };

        let resolver = ContextResolver::of(&record, ThreadId::default(), kernel_catalogue());
        let turn = TurnId::new();
        let seen = resolver
            .resolve(&reference, turn, ActorId::None)
            .unwrap()
            .expect("everything it names is here");
        assert_eq!(contents(&seen.items), ["prompt:system", "earlier", "prompt:notes", "question"]);

        let mut elsewhere = reference.clone();
        elsewhere.frame.prompts[1].at = PromptAt::After(prompt("not an entry"));
        assert!(
            resolver.resolve(&elsewhere, turn, ActorId::None).unwrap().is_none(),
            "a part after an entry that is not in the prefix"
        );
        let mut forgotten = reference;
        forgotten.frame.prompts[0].text = prompt("never recorded");
        assert!(
            resolver.resolve(&forgotten, turn, ActorId::None).unwrap().is_none(),
            "a part whose text was not kept"
        );
    }

    #[test]
    fn the_context_is_measured_by_the_calls_made_on_it_and_estimated_as_the_model_is_given_it() {
        let agent = ActorId::Agent(AgentId::new());
        let measure = |state: &AgentChannelState| {
            let turn = state.turn(ThreadId::default()).unwrap();
            ContextResolver::of(&state.record, ThreadId::default(), kernel_catalogue())
                .token_positions(&turn.work.context, turn.work.turn_id, agent)
                .unwrap()
                .unwrap()
        };
        // Its reasoning: 100 tokens, as many as it produced in all.
        let call = |prompt: u64, content: &str| Message {
            sender_id: agent,
            role: MessageRole::Assistant,
            measures: Some(CallMeasures {
                prompt_tokens: Some(prompt),
                completion_tokens: Some(101),
                ..CallMeasures::default()
            }),
            reasoning: Some("r".repeat(400)),
            ..text(content)
        };
        let mut state = AgentChannelState::default();
        state.record.transcript.push(ThreadId::default(), text("hello"));
        begin(
            &mut state,
            ModelProfile { reasoning_history: ReasoningHistory::Never, ..ModelProfile::default() },
        );
        assert_eq!(measure(&state), (vec![0, 2], false), "nothing measured: \"hello\" estimated");

        let first = call(100, "call");
        state.said(ThreadId::default(), first.clone());
        state.said(
            ThreadId::default(),
            Message { sender_id: agent, role: MessageRole::Tool, ..text(&"x".repeat(40)) },
        );
        assert_eq!(measure(&state), (vec![98, 100, 101, 111], true),
            "before the call as it measured, back from it and on from it estimated - the call as the model is given it, without its reasoning");
        state
            .thread_mut(ThreadId::default())
            .turn
            .as_mut()
            .unwrap()
            .work
            .context
            .frame
            .profile
            .reasoning_history = ReasoningHistory::CurrentTurn;
        assert_eq!(measure(&state).0[2], 201, "with it where it is given back");

        let kept_from = state
            .record
            .transcript
            .entries(ThreadId::default())
            .find(|n| n.entry.message().is_some_and(|m| m.id == first.id))
            .map(|n| n.digest);
        let summary = Message {
            sender_id: agent,
            measures: Some(CallMeasures {
                prompt_tokens: Some(500),
                completion_tokens: Some(8),
                ..CallMeasures::default()
            }),
            ..text("summary")
        };
        state
            .compact(
                ThreadId::default(),
                agent,
                BranchReplacement {
                    messages: vec![(summary, None)],
                    further_calls: Vec::new(),
                    keep_from: kept_from,
                },
                kernel_catalogue(),
            )
            .expect("compacted");
        assert_eq!(measure(&state), (vec![0, 2, 103, 113, 113], false), "neither the summary's call nor the copy measure the new branch, and where the compaction's part ends gives nothing");

        state.said(ThreadId::default(), call(60, "done"));
        let (positions, measured) = measure(&state);
        assert!(measured, "a call on the new branch measures it");
        assert_eq!(
            positions[4..],
            [60, 161],
            "before it as it measured, then it as the model is given it"
        );

        let mut others = AgentChannelState::default();
        others.record.transcript.push(ThreadId::default(), text("hello"));
        begin(&mut others, ModelProfile::default());
        others.record.transcript.push(
            ThreadId::default(),
            Message { sender_id: ActorId::Agent(AgentId::new()), ..call(70, "theirs") },
        );
        others.thread_mut(ThreadId::default()).turn.as_mut().unwrap().work.context.transcript =
            others.record.transcript.digest(ThreadId::default());
        assert!(
            !measure(&others).1,
            "a call of another agent's model does not measure this one's context"
        );
    }

    /// A turn of `state` begun on its transcript as it stands.
    fn begin(state: &mut AgentChannelState, profile: ModelProfile) {
        let context = ContextRef {
            transcript: state.record.transcript.digest(ThreadId::default()),
            frame: FrameRef { profile, ..FrameRef::default() },
        };
        let work = Work { turn_id: TurnId::new(), context, ..Default::default() };
        state.thread_mut(ThreadId::default()).turn =
            Some(TurnState { work, ..TurnState::default() });
    }

    /// A prompt part `text` in `role` after the end of `state`'s turn so
    /// far, its text kept.
    fn place(state: &mut AgentChannelState, role: MessageRole, text: &str) {
        state.record.prompts.keep(prompt(text), || text.to_string());
        let turn = state.thread_mut(ThreadId::default()).turn.as_mut().unwrap();
        turn.work.context.frame.prompts.push(PromptRef {
            text: prompt(text),
            role,
            at: PromptAt::after(turn.work.context.transcript),
            classification: None,
        });
    }

    /// Issue 537: a part at the end stands after everything a call is given - after a part placed
    /// after the last entry too -, and moves on as the turn says more: what each message was
    /// produced from had it last. It counts in all, behind every entry.
    #[test]
    fn a_part_at_the_end_is_given_last_in_every_call() {
        let agent = ActorId::Agent(AgentId::new());
        let mut state = AgentChannelState::default();
        state.record.transcript.push(ThreadId::default(), text("question"));
        begin(&mut state, ModelProfile::default());
        state.record.prompts.keep(prompt("[Time]"), || "[Time]".to_string());
        state
            .thread_mut(ThreadId::default())
            .turn
            .as_mut()
            .unwrap()
            .work
            .context
            .frame
            .prompts
            .push(PromptRef {
                text: prompt("[Time]"),
                role: MessageRole::User,
                at: PromptAt::End,
                classification: None,
            });
        place(&mut state, MessageRole::User, "step 1");
        let resolved = |state: &AgentChannelState, context: &ContextRef| {
            let turn_id = state.turn(ThreadId::default()).unwrap().work.turn_id;
            let resolver =
                ContextResolver::of(&state.record, ThreadId::default(), kernel_catalogue());
            contents(&resolver.resolve(context, turn_id, agent).unwrap().expect("resolved").items)
        };
        let next = |state: &AgentChannelState| {
            state.turn(ThreadId::default()).unwrap().work.context.clone()
        };
        assert_eq!(
            resolved(&state, &next(&state)),
            ["question", "prompt:step 1", "prompt:[Time]"],
            "after the part placed after the last entry"
        );

        let first = state.said(ThreadId::default(), Message { sender_id: agent, ..text("first") });
        assert_eq!(
            resolved(&state, &next(&state)),
            ["question", "prompt:step 1", "first", "prompt:[Time]"],
            "moved on with the turn"
        );
        let produced_from = state.context_of(&first).expect("sent with what it was produced from");
        assert_eq!(
            resolved(&state, &produced_from),
            ["question", "prompt:step 1", "prompt:[Time]"],
            "what the message was produced from had it last"
        );

        let turn_id = state.turn(ThreadId::default()).unwrap().work.turn_id;
        let positions = |context: &ContextRef| {
            let resolver =
                ContextResolver::of(&state.record, ThreadId::default(), kernel_catalogue());
            resolver.token_positions(context, turn_id, agent).unwrap().expect("measured").0
        };
        let with = positions(&next(&state));
        let mut without_it = next(&state);
        without_it.frame.prompts.retain(|p| p.at != PromptAt::End);
        let without = positions(&without_it);
        let entries = without.len() - 1;
        assert_eq!(with[..entries], without[..entries], "behind every entry");
        assert!(with[entries] > without[entries], "counted in all");
    }

    #[test]
    fn a_turn_under_way_is_resolved_from_the_transcript_it_says_into() {
        let agent = ActorId::Agent(AgentId::new());
        let own = |content: &str| Message {
            sender_id: agent,
            reasoning: Some(format!("why {content}")),
            ..text(content)
        };
        let mut state = AgentChannelState::default();
        state.record.transcript.push(ThreadId::default(), own("earlier"));
        state.record.transcript.push(ThreadId::default(), text("question"));

        begin(&mut state, ModelProfile::default());
        // Instructions of the kernel among the turn's messages: one before them, one after the
        // first.
        place(&mut state, MessageRole::User, "step 1");
        let first = state.said(ThreadId::default(), own("first"));
        place(&mut state, MessageRole::User, "step 2");
        let second = state.said(ThreadId::default(), own("second"));

        let (next, turn_id) = state
            .turn(ThreadId::default())
            .map(|t| (t.work.context.clone(), t.work.turn_id))
            .unwrap();
        let current = ContextResolver::of(&state.record, ThreadId::default(), kernel_catalogue())
            .resolve(&next, turn_id, agent)
            .unwrap()
            .expect("the transcript holds the turn's messages");
        assert_eq!(
            contents(&current.items),
            ["earlier", "question", "prompt:step 1", "first", "prompt:step 2", "second"]
        );
        let reasoning = current
            .items
            .iter()
            .map(|item| {
                matches!(item, ContextItem::Conversation { message } if message.reasoning.is_some())
            })
            .collect::<Vec<_>>();
        assert_eq!(
            reasoning,
            [false, false, false, true, false, true],
            "the turn's own reasoning, not an earlier turn's"
        );

        // What each message was produced from, sent with it as it was said
        // (issues 260, 417), resolves to what the model was given for it -
        // while the turn is under way and once it ended.
        let seen = |state: &AgentChannelState, message: &Message| {
            let context = state.context_of(message).expect("sent with what it was produced from");
            contents(
                &ContextResolver::of(&state.record, ThreadId::default(), kernel_catalogue())
                    .resolve(&context, turn_id, agent)
                    .unwrap()
                    .expect("everything it names is here")
                    .items,
            )
        };
        assert_eq!(
            seen(&state, &second),
            ["earlier", "question", "prompt:step 1", "first", "prompt:step 2"]
        );
        assert_eq!(
            state.record.transcript.digest(ThreadId::default()),
            next.transcript,
            "the turn's context names the transcript's head"
        );
        state.thread_mut(ThreadId::default()).turn = None;
        assert_eq!(seen(&state, &first), ["earlier", "question", "prompt:step 1"]);
        assert_eq!(
            seen(&state, &second),
            ["earlier", "question", "prompt:step 1", "first", "prompt:step 2"]
        );
    }

    #[test]
    fn usage_sums_the_agent_s_own_calls_on_every_branch_and_in_its_turn() {
        let agent = ActorId::Agent(AgentId::new());
        let call = |sender: ActorId, prompt: u64, completion: u64, size: Option<u64>| Message {
            sender_id: sender,
            measures: Some(CallMeasures {
                prompt_tokens: Some(prompt),
                completion_tokens: Some(completion),
                context_size: size,
                ..CallMeasures::default()
            }),
            ..text("answer")
        };
        let mut state = AgentChannelState::default();
        assert_eq!(
            state.thread(ThreadId::default()).and_then(|part| part.used),
            None,
            "no call yet"
        );

        begin(&mut state, ModelProfile::default());
        state.said(ThreadId::default(), call(agent, 100, 10, Some(4096)));
        // Heard: it carries its sender's tokens.
        let heard = call(ActorId::Agent(AgentId::new()), 5000, 500, Some(8192));
        state.perceive(ThreadId::default(), vec![heard]);
        state.said(ThreadId::default(), call(agent, 200, 20, Some(4096)));
        state.record.transcript.record(
            ThreadId::default(),
            TranscriptEntry::TurnGivenUp {
                turn_id: TurnId::new(),
                reason: GivenUpReason::Left,
                at: Utc::now(),
            },
        );
        // A branch no longer active - as an external agent's earlier calls
        // are (`start_anew`) - counts as well.
        state.record.transcript.start_anew(ThreadId::default());
        begin(&mut state, ModelProfile::default());
        state.said(ThreadId::default(), call(agent, 300, 30, None));

        assert_eq!(state.thread(ThreadId::default()).and_then(|part| part.used), Some(TokenUsage {
            calls: 3,
            prompt_tokens: 600,
            completion_tokens: 60,
            context_size: None,
            context_tokens: 330,
        }), "not the other agent's call; the turn given up and the one under way count, the context as the last call measured it, its answer included");
    }

    /// Issue 57: a context is worded in the variant of the texts it was
    /// recorded with - for the next call of the model and for what it saw,
    /// asked afterwards, alike.
    #[test]
    fn a_context_is_worded_in_the_variant_it_was_recorded_with() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("kernel.yaml"), "given_up_cause:\n  left: you walked out\n")
            .unwrap();
        let mut catalogue = PromptCatalogue::new();
        catalogue.add(KERNEL, KERNEL_PROMPTS).unwrap();
        catalogue.add_variant("gemma4", dir.path()).unwrap();
        let catalogue = Arc::new(catalogue);
        let mut record = AgentChannelRecord::default();
        record.transcript.record(
            ThreadId::default(),
            TranscriptEntry::TurnGivenUp {
                turn_id: TurnId::new(),
                reason: GivenUpReason::Left,
                at: Utc::now(),
            },
        );
        let worded = |profile| {
            let reference = ContextRef {
                transcript: record.transcript.digest(ThreadId::default()),
                frame: FrameRef { profile, ..FrameRef::default() },
            };
            contents(
                &ContextResolver::of(&record, ThreadId::default(), &catalogue)
                    .resolve(&reference, TurnId::new(), ActorId::None)
                    .unwrap()
                    .expect("resolved")
                    .items,
            )
        };
        let gemma = ModelProfile {
            prompt_texts: Some(PromptVariant::new("gemma4").unwrap()),
            ..ModelProfile::default()
        };
        assert!(worded(gemma)[0].contains("because you walked out."), "{:?}", worded(gemma));
        assert!(
            worded(ModelProfile::default())[0].contains("because you left the channel."),
            "the default where it was recorded without one"
        );
    }

    #[test]
    fn the_tools_offered_are_resolved_from_their_set() {
        use crate::operation::{Parameter, Parameters};
        let mut record = AgentChannelRecord::default();
        let echo = OperationDescription {
            instructions: Some("echoes".to_string()),
            parameters: Parameters::new([Parameter::required("text").described("what")]),
            requires_approval: true,
            ..make_tool_description("echo")
        };
        let offered = vec![ToolSet::new("echo", "echoes", vec![echo])];
        let digest = digest::tool_sets(&offered);
        record.offered_tools.keep(digest, || offered.clone());

        let resolver = ContextResolver::of(&record, ThreadId::default(), kernel_catalogue());
        let with = |tools| ContextRef {
            frame: FrameRef { tools, ..FrameRef::default() },
            ..ContextRef::default()
        };
        assert_eq!(
            resolver
                .resolve(&with(Some(digest)), TurnId::new(), ActorId::None)
                .unwrap()
                .expect("the set is kept")
                .tool_sets,
            offered
        );
        assert!(resolver
            .resolve(&with(None), TurnId::new(), ActorId::None)
            .unwrap()
            .expect("no tools offered")
            .tool_sets
            .is_empty());
        assert!(
            resolver
                .resolve(&with(Some(prompt("never recorded"))), TurnId::new(), ActorId::None)
                .unwrap()
                .is_none(),
            "a set that was not kept"
        );
    }

    #[test]
    fn a_system_message_stays_where_it_is_only_where_the_model_keeps_it() {
        use MessageRole::{System, User};
        let mut state = AgentChannelState::default();
        state
            .record
            .transcript
            .push(ThreadId::default(), Message { role: MessageRole::User, ..text("question") });
        state.record.transcript.push(
            ThreadId::default(),
            Message { role: MessageRole::System, ..text("an old instruction") },
        );

        let roles = |system_messages| {
            let mut state = state.clone();
            state.record.prompts.keep(prompt("system prompt"), || "system prompt".to_string());
            begin(&mut state, ModelProfile { system_messages, ..ModelProfile::default() });
            state
                .thread_mut(ThreadId::default())
                .turn
                .as_mut()
                .unwrap()
                .work
                .context
                .frame
                .prompts
                .push(PromptRef {
                    text: prompt("system prompt"),
                    role: MessageRole::System,
                    at: PromptAt::Start,
                    classification: None,
                });
            place(&mut state, MessageRole::System, "instruction");
            let next = state.turn(ThreadId::default()).unwrap().work.context.clone();
            ContextResolver::of(&state.record, ThreadId::default(), kernel_catalogue())
                .resolve(&next, TurnId::new(), ActorId::None)
                .unwrap()
                .expect("everything it names is here")
                .items
                .iter()
                .map(ContextItem::role)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            roles(SystemMessages::OnlyAtStart),
            [System, User, User, User],
            "only the system prompt stays one"
        );
        assert_eq!(roles(SystemMessages::Anywhere), [System, User, System, System]);
        assert_eq!(SystemMessages::default(), SystemMessages::OnlyAtStart);
    }

    /// Issue 539: the system prompt is the parts at the start alone - what begins the transcript,
    /// a summary given after a compaction, or a notice of who joined, is none of it, nor is what
    /// is placed after it -, so that a model that merges the system messages takes none of it for
    /// its instructions.
    #[test]
    fn what_begins_the_transcript_is_no_part_of_the_system_prompt() {
        use MessageRole::{System, User};
        let agent = ActorId::Agent(AgentId::new());
        let mut state = AgentChannelState::default();
        state.record.transcript.record(
            ThreadId::default(),
            TranscriptEntry::ParticipantJoined {
                participant: agent,
                name: "Helper".to_string(),
                by: ActorId::System,
                by_name: "system".to_string(),
                at: Utc::now(),
            },
        );
        state.record.transcript.give(
            ThreadId::default(),
            text("[Summary of the conversation so far]\nAsked."),
            None,
        );
        let roles = |system_messages| {
            let mut state = state.clone();
            state.record.prompts.keep(prompt("system prompt"), || "system prompt".to_string());
            begin(&mut state, ModelProfile { system_messages, ..ModelProfile::default() });
            state
                .thread_mut(ThreadId::default())
                .turn
                .as_mut()
                .unwrap()
                .work
                .context
                .frame
                .prompts
                .push(PromptRef {
                    text: prompt("system prompt"),
                    role: MessageRole::System,
                    at: PromptAt::Start,
                    classification: None,
                });
            place(&mut state, MessageRole::System, "the plan");
            let next = state.turn(ThreadId::default()).unwrap().work.context.clone();
            let resolver =
                ContextResolver::of(&state.record, ThreadId::default(), kernel_catalogue());
            let items = resolver.resolve(&next, TurnId::new(), agent).unwrap().expect("resolved");
            items.items.iter().map(ContextItem::role).collect::<Vec<_>>()
        };
        assert_eq!(
            roles(SystemMessages::OnlyAtStart),
            [System, User, User, User],
            "the notice, the summary and the plan after the system prompt as user messages"
        );
        assert_eq!(roles(SystemMessages::Anywhere), [System, System, System, System]);
    }

    /// Issue 539: what a model is handed to work on the conversation has no system prompt, so that
    /// a summary that begins it is a user message where the model keeps system messages only at
    /// the start.
    #[test]
    fn the_conversation_alone_has_no_system_prompt() {
        use MessageRole::{Assistant, System, User};
        let agent = ActorId::Agent(AgentId::new());
        let mut record = AgentChannelRecord::default();
        record.transcript.give(
            ThreadId::default(),
            text("[Summary of the conversation so far]\nAsked."),
            None,
        );
        record.transcript.push(
            ThreadId::default(),
            Message { sender_id: agent, role: MessageRole::Assistant, ..text("ok") },
        );
        let last = record.transcript.digest(ThreadId::default()).expect("an entry");
        let roles = |system_messages| {
            let profile = ModelProfile { system_messages, ..ModelProfile::default() };
            let resolver = ContextResolver::of(&record, ThreadId::default(), kernel_catalogue());
            let items = resolver
                .conversation_until(last, profile, TimeZone::UTC, TurnId::new(), agent)
                .unwrap()
                .expect("the transcript holds it");
            items.iter().map(ContextItem::role).collect::<Vec<_>>()
        };
        assert_eq!(roles(SystemMessages::OnlyAtStart), [User, Assistant], "no system prompt");
        assert_eq!(roles(SystemMessages::Anywhere), [System, Assistant]);
    }

    #[test]
    fn a_context_is_resolved_with_the_messages_as_they_stood_when_it_was_taken() {
        let mut record = AgentChannelRecord::default();
        let question = text("question");
        let after_question = {
            record.transcript.push(ThreadId::default(), question.clone());
            record.transcript.digest(ThreadId::default())
        };
        record.transcript.push(ThreadId::default(), text("aside"));
        let then = ContextRef {
            transcript: record.transcript.digest(ThreadId::default()),
            ..ContextRef::default()
        };
        record.prompts.keep(prompt("notes"), || "notes".to_string());

        let at = Utc::now();
        let corrected = Message {
            content: Some("question, corrected".to_string()),
            timestamp: at,
            ..question.clone()
        };
        record
            .transcript
            .record_change(ThreadId::default(), TranscriptEntry::Modified { message: corrected });
        let aside = record.transcript.messages(ThreadId::default())[1].id;
        record
            .transcript
            .record_change(ThreadId::default(), TranscriptEntry::Revoked { message: aside, at });
        let notes = PromptRef {
            text: prompt("notes"),
            role: MessageRole::User,
            at: PromptAt::after(after_question),
            classification: None,
        };
        let now = ContextRef {
            transcript: record.transcript.digest(ThreadId::default()),
            frame: FrameRef { prompts: vec![notes], ..FrameRef::default() },
        };

        let resolver = ContextResolver::of(&record, ThreadId::default(), kernel_catalogue());
        assert_eq!(
            contents(
                &resolver
                    .resolve(&then, TurnId::new(), ActorId::None)
                    .unwrap()
                    .expect("resolved")
                    .items
            ),
            ["question", "aside"],
            "what the model saw then"
        );
        assert_eq!(
            contents(
                &resolver
                    .resolve(&now, TurnId::new(), ActorId::None)
                    .unwrap()
                    .expect("resolved")
                    .items
            ),
            ["question, corrected", "prompt:notes"],
            "what stands now"
        );
    }
}
