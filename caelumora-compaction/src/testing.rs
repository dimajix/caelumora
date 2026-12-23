//! What the tests of the crate share: the texts, a strategy that answers as it is told, and a turn
//! whose context can be compacted.

use crate::{CompactionError, CompactionStrategy, Replacement, NAMESPACE, PROMPTS};
use async_trait::async_trait;
use caelumora_agent_internal::testing;
use caelumora_agent_internal::turn::{Turn, TurnUnderWay};
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::message::testing::make_message;
use caelumora_domain::message::{CallMeasures, Message, MessageId, MessageRole};
use caelumora_domain::prompt_catalogue::PromptTexts;
use std::sync::Mutex;

/// The texts of the kernel, of the agents and of compaction, as the kernel and the plugins add
/// them, as a model of the default variant is given them - for what a test makes itself.
pub(super) fn prompts() -> PromptTexts {
    testing::prompts_with(NAMESPACE, PROMPTS)
}

/// A message heard, saying `text`.
pub(super) fn heard(text: &str) -> Message {
    Message {
        content: Some(text.to_string()),
        classification: Classification::PUBLIC,
        ..make_message(MessageId::new())
    }
}

/// The text the strategy puts in the place of a part, unless it fails.
pub(super) const SUMMARY: &str = "They want release notes.";

/// What a `Scripted` strategy answers.
#[derive(Debug, Default, Clone, Copy)]
enum Answer {
    /// `SUMMARY`, all that can be given again still needed.
    #[default]
    NeedingAll,
    /// `SUMMARY`, nothing still needed.
    NeedingNothing,
    /// What the function returns.
    Failing(fn() -> CompactionError),
}

/// A strategy that replaces every part by `SUMMARY`, its call measured as 40 tokens of prompt and 8
/// of answer, as its `Answer` says, keeping what it was asked: the part, and what can be given
/// again. Where something can, it makes a further call, as `summary_compaction` asks after its
/// summary, measured as 20 tokens of prompt and 2 of answer.
#[derive(Debug, Default)]
pub(super) struct Scripted {
    answer: Answer,
    pub(super) asked: Mutex<Vec<(Vec<Message>, Vec<String>)>>,
}

impl Scripted {
    /// A strategy that fails with what `fails` returns.
    pub(super) fn failing(fails: fn() -> CompactionError) -> Self {
        Self { answer: Answer::Failing(fails), ..Self::default() }
    }

    /// A strategy for whose agent nothing that can be given again is still needed.
    pub(super) fn needing_nothing() -> Self {
        Self { answer: Answer::NeedingNothing, ..Self::default() }
    }

    /// How often it was asked.
    pub(super) fn times_asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

#[async_trait]
impl CompactionStrategy for Scripted {
    async fn replace(
        &self,
        _: &Turn<'_>,
        part: Vec<Message>,
        given: &[String],
    ) -> Result<Replacement, CompactionError> {
        self.asked.lock().unwrap().push((part, given.to_vec()));
        let still_needed = match self.answer {
            Answer::NeedingAll => given.to_vec(),
            Answer::NeedingNothing => Vec::new(),
            Answer::Failing(fails) => return Err(fails()),
        };
        let measures = CallMeasures {
            prompt_tokens: Some(40),
            completion_tokens: Some(8),
            ..CallMeasures::default()
        };
        let asked = CallMeasures {
            prompt_tokens: Some(20),
            completion_tokens: Some(2),
            ..CallMeasures::default()
        };
        let further_calls = if given.is_empty() { Vec::new() } else { vec![asked] };
        Ok(Replacement {
            text: SUMMARY.to_string(),
            measures: Some(measures),
            further_calls,
            still_needed,
        })
    }
}

/// Records in `turn` two calls of `agent`'s model, each with its result, long enough that a
/// compaction keeping a tenth of the context replaces the first.
pub(super) fn two_calls(turn: &mut TurnUnderWay<'_>, agent: AgentId) {
    for (content, role) in [
        ("a", MessageRole::Assistant),
        ("r", MessageRole::Tool),
        ("b", MessageRole::Assistant),
        ("s", MessageRole::Tool),
    ] {
        turn.record_said(Message {
            sender_id: ActorId::Agent(agent),
            role,
            content: Some(content.repeat(40)),
            classification: Classification::PUBLIC,
            ..make_message(MessageId::new())
        });
    }
}
