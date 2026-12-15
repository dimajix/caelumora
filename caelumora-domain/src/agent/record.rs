//! What an agent saw and was given in one channel (issue 653): its `AgentChannelRecord` - the
//! transcript, what its contexts name by digest, the numbers it gave attachments -, which the
//! kernel reads of the agent and contexts are resolved from.

use super::{AgentChannelState, AttachmentIndex};
use crate::confidentiality::Classification;
use crate::context::{ContextRef, FrameRef, PromptAt, PromptRef};
use crate::digest;
use crate::digest::Digest;
use crate::kept::Kept;
use crate::message::MessageRole;
use crate::store::state::Part;
use crate::tool::ToolSet;
use crate::transcript::Transcript;
use crate::work::Work;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// What an agent saw and was given in one channel (issue 653): its transcript - a branch per
/// thread -, the prompt texts, tool sets and frames its contexts name, kept by digest, and the
/// numbers it gave attachments. What the kernel reads of the agent, and contexts are resolved
/// from (`ContextResolver::of`).
///
/// Part of the agent's state in the channel (`AgentChannelState::record`): the numbers of its
/// attachments stand in the state's document; the transcript and what is kept by digest are not
/// part of it, but kept apart by a store and written with the state (`State::parts`).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AgentChannelRecord {
    /// What the agent's model is given of the conversation: its own
    /// messages in full, internal steps included, and what others said
    /// (issue 50). Of an external agent, what the remote agent was given,
    /// in the order it was given (issue 179). A branch for every thread it
    /// takes part in (issue 602), each as a store loads it: not part of the
    /// state's document, but a tree a store keeps apart (issue 380), written
    /// with the state and read on its own (`TranscriptStore`).
    #[serde(skip)]
    pub transcript: Transcript,
    /// The numbers its transcript gives the attachments it holds (issue
    /// 282): how its model names them.
    #[serde(default, skip_serializing_if = "AttachmentIndex::is_empty")]
    pub attachments: AttachmentIndex,
    /// The prompt parts the agent was given in this channel - the system
    /// prompt, notes, ... - by digest, each kept once: what the `FrameRef`s
    /// of its contexts point to (issues 06, 47). Written by the store apart
    /// from the document, before everything that names them, and read by
    /// digest (`TranscriptStore::prompts`, issue 383); a state loaded holds
    /// those its turns under way name.
    #[serde(skip)]
    pub(crate) prompts: Kept<String>,
    /// The tool sets the agent's model was offered in this channel, by
    /// digest, each offer kept once: what the `FrameRef`s of its contexts
    /// point to (issues 137, 194). Kept as the prompt parts are.
    #[serde(skip)]
    pub(crate) offered_tools: Kept<Vec<ToolSet>>,
    /// The frames of the contexts the agent's messages in this channel were
    /// produced from (`FrameRef`), by digest, each kept once: what the
    /// messages in the history point to beside their transcript (issue
    /// 426). Kept as the prompt parts are, but held only until stored: the
    /// turn under way holds its own whole (`Work::context`).
    #[serde(skip)]
    pub(crate) frames: Kept<FrameRef>,
}

impl AgentChannelRecord {
    /// Keeps the text of a prompt part the agent was given once by digest
    /// (issue 47), and returns the reference to it: given in `role` at `at`,
    /// its text classified `classification`.
    pub fn keep_prompt(
        &mut self,
        role: MessageRole,
        text: String,
        at: PromptAt,
        classification: Option<Classification>,
    ) -> PromptRef {
        let digest = digest::prompt(&text);
        self.prompts.keep(digest, || text);
        PromptRef { text: digest, role, at, classification }
    }

    /// Keeps the tool sets the agent's model is offered once by digest
    /// (issues 137, 194), and returns the digest that names the offer:
    /// what a `FrameRef` records; `None` for no sets, an offer of nothing.
    pub fn keep_offer(&mut self, tool_sets: Vec<ToolSet>) -> Option<Digest> {
        (!tool_sets.is_empty()).then(|| {
            let digest = digest::tool_sets(&tool_sets);
            self.offered_tools.keep(digest, || tool_sets);
            digest
        })
    }

    /// Keeps the frame of a context a message was produced from once by
    /// digest (issue 426), and returns the digest that names it: what the
    /// message records beside the digest of its transcript.
    pub fn keep_frame(&mut self, frame: &FrameRef) -> Digest {
        let digest = digest::frame(frame);
        self.frames.keep(digest, || frame.clone());
        digest
    }

    /// The tool sets `work` was offered - its model, or the person whose call it carries out
    /// (issues 194, 645) -: kept by the digest its context names (`offered_tools`). None for work
    /// that offers no tools, an external agent's.
    pub fn tool_sets(&self, work: &Work) -> &[ToolSet] {
        let offered = work.context.frame.tools.and_then(|digest| self.offered_tools.get(&digest));
        offered.map(Vec::as_slice).unwrap_or_default()
    }

    /// Lets go of what it holds only for its store, once it is stored (issue 380), the contexts of
    /// the turns under way being `under_way`.
    ///
    /// Of the transcript, what no head reaches (`Transcript::keep_window`): every reader in memory
    /// reads the branch of a thread, and what lies elsewhere is read from the store
    /// (`TranscriptStore`). Of the prompt texts and the tool sets those the turns under way name
    /// (issue 383): their calls read them, and between turns nothing does; what an older message's
    /// context names is read from the store. Of the frames none (issue 426): a turn under way holds
    /// its own.
    pub(crate) fn keep_window<'c>(&mut self, under_way: impl IntoIterator<Item = &'c ContextRef>) {
        self.transcript.keep_window();
        let mut named = HashSet::new();
        let mut offered = HashSet::new();
        for context in under_way {
            named.extend(context.prompt_texts());
            offered.extend(context.tool_offer());
        }
        self.prompts.keep_only(|digest| named.contains(digest));
        self.offered_tools.keep_only(|digest| offered.contains(digest));
        self.frames.keep_only(|_| false);
    }

    /// Its share of the parts of the agent's state a store keeps apart (`State::parts`, issues
    /// 380, 383, 426, 657): its prompt texts, its tool sets and its frames, written before
    /// everything that names them, and its transcript. Loaded are the texts and the tool sets the
    /// contexts of the turns under way, `under_way`, name - a turn cut off by a crash is resumed
    /// with them -, and no frame: a turn under way holds its own whole.
    pub(crate) fn parts<'c>(
        &mut self,
        under_way: impl IntoIterator<Item = &'c ContextRef>,
    ) -> Vec<Part<'_>> {
        let mut texts = Vec::new();
        let mut offers = Vec::new();
        for context in under_way {
            texts.extend(context.prompt_texts());
            offers.extend(context.tool_offer());
        }
        vec![
            Part::kept(AgentChannelState::PROMPTS, &mut self.prompts, texts),
            Part::kept(AgentChannelState::OFFERED_TOOLS, &mut self.offered_tools, offers),
            Part::kept(AgentChannelState::FRAMES, &mut self.frames, Vec::new()),
            Part::chain(AgentChannelState::TRANSCRIPT, &mut self.transcript),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::EventContext;

    fn system(record: &mut AgentChannelRecord, text: &str) -> PromptRef {
        record.keep_prompt(MessageRole::System, text.to_string(), PromptAt::Start, None)
    }

    fn calc() -> Vec<ToolSet> {
        vec![ToolSet::new("calc", "calculates", Vec::new())]
    }

    /// Issues 137, 194, 426: an offer, a frame and a text are each kept once by their digest; an
    /// offer of nothing is none.
    #[test]
    fn what_it_keeps_by_digest_it_keeps_once() {
        let mut record = AgentChannelRecord::default();
        let offer = record.keep_offer(calc()).expect("an offer");
        assert_eq!(record.keep_offer(calc()), Some(offer), "the same offer, the same digest");
        assert_eq!(record.keep_offer(Vec::new()), None, "no sets, no offer");
        let frame = FrameRef { tools: Some(offer), ..FrameRef::default() };
        assert_eq!(record.keep_frame(&frame), record.keep_frame(&frame));
        let text = system(&mut record, "system");
        assert_eq!(system(&mut record, "system").text, text.text);
        let held = (record.prompts.len(), record.offered_tools.len(), record.frames.len());
        assert_eq!(held, (1, 1, 1), "each once");
    }

    /// Issue 194: the tool sets a work was offered are those its context's frame names; none
    /// without an offer.
    #[test]
    fn a_work_is_offered_the_tool_sets_its_frame_names() {
        let mut record = AgentChannelRecord::default();
        let offer = record.keep_offer(calc());
        let mut work =
            Work::new(EventContext::default(), None, Default::default(), Default::default());
        assert!(record.tool_sets(&work).is_empty(), "offered none");
        work.context.frame.tools = offer;
        assert_eq!(record.tool_sets(&work), calc().as_slice());
    }

    /// Issues 380, 383, 426: once stored, it lets go of the texts and the offers no context under
    /// way names and of every frame; before, of nothing.
    #[test]
    fn it_keeps_what_the_contexts_under_way_name() {
        let mut record = AgentChannelRecord::default();
        let earlier = system(&mut record, "earlier");
        let named = system(&mut record, "named");
        let offer = record.keep_offer(calc());
        let context = ContextRef {
            frame: FrameRef { prompts: vec![named.clone()], tools: offer, ..FrameRef::default() },
            ..ContextRef::default()
        };
        let frame = record.keep_frame(&context.frame);
        record.keep_window([&context]);
        let held = (record.prompts.len(), record.offered_tools.len(), record.frames.len());
        assert_eq!(held, (2, 1, 1), "nothing goes before it is stored");

        record.prompts.mark_stored();
        record.offered_tools.mark_stored();
        record.frames.mark_stored();
        record.keep_window([&context]);
        assert!(record.prompts.get(&earlier.text).is_none(), "what no context names goes");
        assert!(record.prompts.get(&named.text).is_some(), "what one names stays");
        assert!(offer.is_some_and(|offer| record.offered_tools.get(&offer).is_some()));
        assert!(record.frames.get(&frame).is_none(), "a frame goes at once (issue 426)");

        record.keep_window([]);
        assert!(record.prompts.is_empty() && record.offered_tools.is_empty(), "none, nothing");
    }
}
