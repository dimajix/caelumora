//! Compaction (issues 16, 464): an agent's context replaced by a shorter one when it grows too long
//! for its model, as a plugin of the agent side (`plugin::CompactionPlugin`).
//!
//! When a context is compacted and how are kept apart. The [`component`] - `compaction` - compacts
//! the agent's context on its own, as an activity (`caelumora_agent_internal::activity`, issue
//! 284), once it fills a share of its model's size, and offers the operation `compact`, which a
//! person invokes by `/compact @agent` (issue 645); an agent whose personality does not list it
//! does not compact. What stands in the place of the older part of the context is left to the
//! agent's [`CompactionStrategy`] in either case - by default the [`summary_compaction`], which has
//! the agent's model summarise it. Of strategies an agent has exactly one.
//!
//! Whatever the strategy, the rules of a compaction are the same, and the component's (issue
//! 413): where the transcript is cut, whose the replacement is and how it is classified, what is
//! given again; the context is replaced, not rewritten: the transcript begins anew on a branch of
//! its own (`Transcript::compact`), and what the agent saw before stays recorded and resolvable
//! (`AgentChannel::compact`).
//!
//! What the agent knew of a component's - a skill loaded, a file read (issue 538) - is given
//! again after a compaction by that component, a [`KnowledgeRestorer`] (issue 323): the
//! compaction asks the restorers of the agent's components, and knows no kind of knowledge itself.

mod compactor;
pub mod component;
mod cut;
pub mod plugin;
pub mod summary_compaction;
#[cfg(test)]
mod testing;

use async_trait::async_trait;
use caelumora_agent_body::situation::Situation;
use caelumora_agent_internal::turn::Turn;
use caelumora_domain::context::{KnowledgeRef, KnowledgeSource};
use caelumora_domain::message::{CallMeasures, Message};
use caelumora_domain::prompt_catalogue::PromptError;
use caelumora_domain::store::EntityKind;
use std::fmt::Debug;

/// The namespace of the texts of compaction in the prompt catalogue (issue 57).
pub const NAMESPACE: &str = "compaction";

/// Their texts, added to the catalogue under `NAMESPACE` by the plugin of the agent side.
pub const PROMPTS: &str = include_str!("prompts.yaml");

/// What stands in the place of the older part of an agent's context when it is compacted. An agent
/// has exactly one; where the part ends, what the agent knew in it, and how the context is replaced
/// is its `compaction` component's, as is when it compacts.
#[async_trait]
pub trait CompactionStrategy: Send + Sync + Debug {
    /// What replaces `part` - the older part of `turn`'s context, as its model is given it, without
    /// the prompt parts given into the transcript, which stand after the replacement again - for
    /// the agent to go on from. `given` names, by kind and name, what the agent knew in the part -
    /// was given, or read with its tools - and can be given again after the replacement, as far as
    /// it fits into what a compaction gives again (issue 542); what the agent still needs of it is
    /// given again (issue 413).
    ///
    /// # Errors
    /// `ModelUnreachable` if a model it asks cannot be asked, `NoSummary` if it answers nothing,
    /// `Prompt` if a text it asks with cannot be had.
    async fn replace(
        &self,
        turn: &Turn<'_>,
        part: Vec<Message>,
        given: &[String],
    ) -> Result<Replacement, CompactionError>;
}

/// What a strategy puts in the place of the part of the context it replaces.
#[derive(Debug)]
pub struct Replacement {
    /// The text that stands for the part, as the agent is given it.
    pub text: String,
    /// The measures of the call that wrote `text`, which the message standing for the part
    /// carries.
    pub measures: Option<CallMeasures>,
    /// The measures of the strategy's further calls, whose answers stand in no message (issue
    /// 514): counted with what the agent used, as its other calls are.
    pub further_calls: Vec<CallMeasures>,
    /// Of what the agent knew in the part, what it still needs for the work under way, by kind and
    /// name; the rest is not given again.
    pub still_needed: Vec<String>,
}

/// What the agent knew of a component's and the component gives again after a compaction
/// (issue 323), as it is now: knowledge of entities of one kind read whole
/// (`KnowledgeSource::Entity`), each by its place within the entity where it has one (issue 538) -
/// given to the agent, in a `TranscriptEntry::Given`, or read or written by a tool of its, on its
/// result - in the part of the transcript a compaction replaces. A facet of the component whose it
/// is, as a skill is given again by the `skills` component, a file by the `workspace` component.
#[async_trait]
pub trait KnowledgeRestorer: Send + Sync + Debug {
    /// The kind of what it gives again.
    fn kind(&self) -> EntityKind;

    /// What of `given` - knowledge of entities of its kind, each as the agent first knew it, in
    /// the order it last knew them: an entity by its id, a place within it by its place too (issue
    /// 538) - it gives the agent of `situation` again, as each is now; one it can no longer give
    /// there is left out.
    ///
    /// # Errors
    /// `KnowledgeUnreadable` if what it gives cannot be read, `NoSession`
    /// if the agent is in none.
    async fn give_again(
        &self,
        situation: &Situation<'_>,
        given: &[KnowledgeSource],
    ) -> Result<Vec<GivenAgain>, CompactionError>;
}

/// What a `KnowledgeRestorer` gives again: its name, as the agent's owners
/// are told it, the text the agent is given, as the message that follows
/// the summary - classified as `knowledge` says -, and the knowledge that
/// message records: of what is given again - an entity, or a place within
/// it -, by which the compaction tells it from the rest and who first gave
/// it.
#[derive(Debug, Clone, PartialEq)]
pub struct GivenAgain {
    pub name: String,
    pub text: String,
    pub knowledge: KnowledgeRef,
}

/// What a compaction did.
#[derive(Debug, Clone, PartialEq)]
pub struct Compaction {
    /// How many messages were replaced.
    pub replaced: usize,
    /// How many messages were kept as they were.
    pub kept: usize,
    /// What was given again, as it is now, each by its kind and name -
    /// `skill release-notes`.
    pub given_again: Vec<String>,
    /// What could have been given again and was not, since the agent no
    /// longer needs it, each by its kind and name (issue 413).
    pub not_needed: Vec<String>,
    /// What could have been given again and did not fit into what a compaction gives again, each
    /// by its kind and name (issue 542).
    pub no_room: Vec<String>,
    /// How much of what the agent knew before can no longer be given and
    /// was not given again.
    pub lost: usize,
}

impl Compaction {
    /// What it did, in words for the users of the agent `agent_name`'s
    /// channel: as `/compact` answers, and as the activity of compacting
    /// ends (issue 284).
    pub fn describe(&self, agent_name: &str) -> String {
        let mut text = format!(
            "{} compacted its context: {} messages replaced, {} kept as they were.",
            agent_name, self.replaced, self.kept
        );
        if !self.given_again.is_empty() {
            text.push_str(&format!(" Given again: {}.", self.given_again.join(", ")));
        }
        if !self.not_needed.is_empty() {
            text.push_str(&format!(
                " No longer needed, not given again: {}.",
                self.not_needed.join(", ")
            ));
        }
        if !self.no_room.is_empty() {
            text.push_str(&format!(" No room to give again: {}.", self.no_room.join(", ")));
        }
        if self.lost > 0 {
            text.push_str(&format!(
                " {} of what it knew can no longer be given here and was not given again.",
                self.lost
            ));
        }
        text
    }
}

/// Why a compaction failed. Its text says so to the agent's owners.
#[derive(Debug, thiserror::Error)]
pub enum CompactionError {
    #[error("the transcript could not be read")]
    TranscriptUnreadable,
    #[error("its model could not be asked")]
    ModelUnreachable,
    #[error("its model wrote no summary")]
    NoSummary,
    #[error("what it knew could not be read again")]
    KnowledgeUnreadable,
    #[error("the agent is in no session")]
    NoSession,
    /// A text it is given, or asks its model with, cannot be had (issue 57).
    #[error("{0}")]
    Prompt(#[from] PromptError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compaction_tells_what_it_did() {
        let compaction = Compaction {
            replaced: 3,
            kept: 1,
            given_again: vec!["skill release-notes".to_string()],
            not_needed: vec!["skill quiz-round".to_string()],
            no_room: vec!["workspace docs/plan.md".to_string()],
            lost: 1,
        };
        assert_eq!(
            compaction.describe("Jonathan"),
            "Jonathan compacted its context: 3 messages replaced, 1 kept as they were. Given again: skill release-notes. \
            No longer needed, not given again: skill quiz-round. \
            No room to give again: workspace docs/plan.md. \
            1 of what it knew can no longer be given here and was not given again."
        );
    }
}
