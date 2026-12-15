//! What an agent knows on the branch of a thread (issues 538, 541): the knowledge it was given and
//! the knowledge it holds whole, read from its transcript once, for what a step of a turn asks of
//! it without the transcript (issue 667).

use caelumora_domain::chain::Node;
use caelumora_domain::context::KnowledgeSource;
use caelumora_domain::course::AfterStep;
use caelumora_domain::digest::Digest;
use caelumora_domain::message::Message;
use caelumora_domain::store;
use caelumora_domain::tool::ToolCallState;
use caelumora_domain::transcript::{as_seen_whole, knowledge_of, TranscriptEntry};
use caelumora_domain::turn::TurnState;

/// What an agent knows on the branch of a thread, as its model sees it whole (`as_seen_whole`):
/// each knowledge it was given, with the message that gave it (`TranscriptEntry::Given`), and every
/// knowledge it holds (`knowledge_of`), in the order of the branch. The turn under way there adds
/// what its step brought, which `given_already` and `last_known` are given.
#[derive(Debug, Clone)]
pub(crate) struct Known {
    given: Vec<(KnowledgeSource, Message)>,
    seen: Vec<KnowledgeSource>,
}

impl Known {
    /// What is known on the branch `path`, from its root up to its head, read in one pass.
    pub(super) fn of<'a, P>(path: P) -> Self
    where
        P: IntoIterator<Item = &'a Node<TranscriptEntry>>,
        P::IntoIter: Clone,
    {
        let mut given = Vec::new();
        let mut seen = Vec::new();
        for (node, message) in as_seen_whole(path) {
            seen.extend(knowledge_of(node, &message).cloned());
            let gives = node
                .entry
                .knowledge()
                .filter(|_| matches!(node.entry, TranscriptEntry::Given { .. }));
            if let Some(knowledge) = gives {
                given.push((knowledge.clone(), message));
            }
        }
        Self { given, seen }
    }

    /// Whether `message`, giving the knowledge `source`, is given already: the same knowledge
    /// with the same text and classification (`alike`), on the branch as the model is given it,
    /// or put aside by `turn`, the turn under way there, to be given after its step.
    pub(crate) fn given_already(
        &self,
        turn: Option<&TurnState>,
        message: &Message,
        source: &KnowledgeSource,
    ) -> bool {
        let on_path = self.given.iter().any(|(k, given)| k == source && alike(given, message));
        let after_step = turn.and_then(TurnState::tool_step).map(|step| step.after_step());
        let put_aside = after_step.into_iter().flatten().any(|put| {
            matches!(
                put,
                AfterStep::Given { message: given, knowledge: Some(k) }
                    if k.source == *source && alike(given, message)
            )
        });
        on_path || put_aside
    }

    /// The digest of `place` within the entity of kind `T` with `id` as the agent last knew it
    /// (issue 538): of its last knowledge of that place that holds one - what a tool read or wrote
    /// of it, what it was given to read -, on the branch as the model sees it, then among the
    /// results of the step of `turn`, the turn under way there, and what it put aside to be given
    /// after it, as `given_already` reads what is given. `None` if it never knew the content of the
    /// place: a listing or a search holds none.
    pub(crate) fn last_known<T: store::Stored>(
        &self,
        turn: Option<&TurnState>,
        id: T::Id,
        place: &str,
    ) -> Option<Digest> {
        let mut known: Vec<&KnowledgeSource> = self.seen.iter().collect();
        if let Some(step) = turn.and_then(TurnState::tool_step) {
            let results = step.calls().iter().filter_map(ToolCallState::result);
            known.extend(results.flat_map(|r| &r.knowledge).map(|k| &k.source));
            let put_aside = step.after_step().iter().filter_map(|put| match put {
                AfterStep::Given { knowledge, .. } => knowledge.as_ref(),
                AfterStep::Brief { .. } | AfterStep::Noted { .. } => None,
            });
            known.extend(put_aside.map(|k| &k.source));
        }
        let of_place = |k: &&KnowledgeSource| {
            k.place() == Some(place) && k.about::<T>().is_some_and(|(of, _)| of == id)
        };
        known.into_iter().filter(of_place).filter_map(KnowledgeSource::read_whole).next_back()
    }
}

/// Whether `a` and `b`, given to read, give the model the same: the same text, classified alike - a
/// prompt part or knowledge that stands given where its message is alike
/// (`AgentChannel::give_parts`, `given_already`).
pub(super) fn alike(a: &Message, b: &Message) -> bool {
    a.content == b.content && a.classification == b.classification
}
