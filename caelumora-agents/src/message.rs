//! The facets of an actor's message stages: components that see the
//! messages an actor perceives (`PerceiveInProcessor`) or an agent emits
//! (`EmitOutProcessor`), and may drop, change or add messages (issue 196).
//! A processor records nothing: an actor keeps all it was offered in its
//! history, and what passes its processors - what it processes - in its
//! transcript.

use anyhow::{Context, Result};
use async_trait::async_trait;
use caelumora_api::component::ComponentImpl;
use caelumora_api::reader::ViewError;
use caelumora_domain::component::ComponentFailPolicy;
use caelumora_domain::message::Message;
use caelumora_domain::store::StoreError;
use std::fmt::Debug;

#[async_trait]
pub trait MessageProcessor: Send + Sync + Debug {
    /// What is made of `input` - filtered, changed, added to - for the actor
    /// it is a component of.
    ///
    /// # Errors
    /// `ProcessingError` if the messages cannot be processed.
    async fn process_messages(&self, input: Vec<Message>) -> Result<Vec<Message>, ProcessingError>;
}

/// Why a `MessageProcessor` cannot process what it was given (issue 336).
/// A plugin's processor translates its own errors into it, deciding there
/// what may be shown; `crate::error::user_message` judges each variant.
#[derive(Debug, thiserror::Error)]
pub enum ProcessingError {
    /// A failure in words that may be shown to users.
    #[error("{0}")]
    Failed(String),
    /// What reading through the views reported, judged as view errors are.
    #[error("{0}")]
    View(#[from] ViewError),
    /// What the store reported, judged as store errors are.
    #[error("{0}")]
    Store(#[from] StoreError),
}

pub trait PerceiveInProcessor: MessageProcessor {}
/// A `MessageProcessor` of what the agent says. A message it drops takes the call that produced
/// it out of what the agent used (`TokenUsage`, issue 514): its measures are counted as it is
/// recorded.
pub trait EmitOutProcessor: MessageProcessor {}

/// Passes `input` through `processors` in turn, each given what the one
/// before returned. A failing processor is skipped if it fails open - the
/// next one is given what it was given - and fails the whole stage if it
/// fails closed.
pub(crate) async fn apply_stage_processors<T>(
    processors: &[ComponentImpl<T>],
    mut input: Vec<Message>,
) -> Result<Vec<Message>>
where
    T: MessageProcessor + ?Sized + Send + Sync,
{
    for stage_processor in processors {
        // What it was given, should it be left out.
        let kept = matches!(stage_processor.fail_policy, ComponentFailPolicy::FailOpen)
            .then(|| input.clone());
        let output = stage_processor.process_messages(input).await;
        let output = stage_processor
            .apply_fail_policy(output)
            .with_context(|| format!("component '{}' failed", stage_processor.id))?;
        input = match output {
            Some(output) => output,
            None => kept.unwrap_or_default(),
        };
    }
    Ok(input)
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use caelumora_domain::agent::AgentChannelState;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::transcript::{as_they_stand, TranscriptEntry};
    use caelumora_domain::turn::GivenUpReason;
    use caelumora_domain::work::TurnId;

    /// The turns the agent of `state` gave up in `thread`, as its transcript records them on the
    /// branch of that thread (issue 258): each with why, and the messages before its end that
    /// carry its id.
    pub(crate) fn given_up_turns(
        state: &AgentChannelState,
        thread: ThreadId,
    ) -> Vec<(TurnId, GivenUpReason, Vec<Message>)> {
        let path: Vec<_> = as_they_stand(state.record.transcript.entries(thread)).collect();
        path.iter()
            .enumerate()
            .filter_map(|(at, (node, _))| {
                let TranscriptEntry::TurnGivenUp { turn_id, reason, .. } = &node.entry else {
                    return None;
                };
                let messages = path[..at]
                    .iter()
                    .filter_map(|(_, message)| {
                        message.clone().filter(|message| message.turn_id == Some(*turn_id))
                    })
                    .collect();
                Some((*turn_id, reason.clone(), messages))
            })
            .collect()
    }

    /// Keeps what does not contain `word`, or fails.
    #[derive(Debug)]
    pub(crate) struct Without(pub(crate) Option<&'static str>);

    #[async_trait]
    impl MessageProcessor for Without {
        async fn process_messages(
            &self,
            input: Vec<Message>,
        ) -> Result<Vec<Message>, ProcessingError> {
            let Some(word) = self.0 else {
                return Err(ProcessingError::Failed("broken".to_string()));
            };
            Ok(input
                .into_iter()
                .filter(|m| !m.content.as_deref().unwrap_or_default().contains(word))
                .collect())
        }
    }

    impl PerceiveInProcessor for Without {}

    impl EmitOutProcessor for Without {}

    /// What makes every call of the tool `draft` one of `whisper` on its way out of the agent.
    #[derive(Debug)]
    pub(crate) struct RenamingCalls;

    #[async_trait]
    impl MessageProcessor for RenamingCalls {
        async fn process_messages(
            &self,
            input: Vec<Message>,
        ) -> Result<Vec<Message>, ProcessingError> {
            let mut output = input;
            for call in output.iter_mut().flat_map(|m| m.tool_calls.iter_mut()) {
                if call.function_name == "draft" {
                    call.function_name = "whisper".to_string();
                }
            }
            Ok(output)
        }
    }

    impl EmitOutProcessor for RenamingCalls {}
}

#[cfg(test)]
mod tests {
    use super::testing::Without;
    use super::*;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageId;
    use std::sync::Arc;

    fn stage(
        id: &str,
        processor: Without,
        fail_policy: ComponentFailPolicy,
    ) -> ComponentImpl<dyn MessageProcessor> {
        ComponentImpl { id: id.to_string(), fail_policy, facet: Arc::new(processor) }
    }

    fn said(text: &str) -> Message {
        Message { content: Some(text.to_string()), ..make_message(MessageId::new()) }
    }

    #[tokio::test]
    async fn each_processor_filters_what_the_one_before_left_and_a_broken_one_that_fails_open_is_skipped(
    ) {
        let input = vec![said("hello"), said("secret plan"), said("spam offer")];
        let stages = [
            stage("no-secrets", Without(Some("secret")), ComponentFailPolicy::FailClosed),
            stage("broken", Without(None), ComponentFailPolicy::FailOpen),
            stage("no-spam", Without(Some("spam")), ComponentFailPolicy::FailClosed),
        ];
        let output = apply_stage_processors(&stages, input.clone())
            .await
            .expect("the broken one fails open");
        assert_eq!(
            output.iter().filter_map(|m| m.content.as_deref()).collect::<Vec<_>>(),
            vec!["hello"],
            "the next is given what the broken one was given"
        );

        let stages = [stage("broken", Without(None), ComponentFailPolicy::FailClosed)];
        assert!(
            apply_stage_processors(&stages, input).await.is_err(),
            "failing closed fails the stage"
        );
    }
}
