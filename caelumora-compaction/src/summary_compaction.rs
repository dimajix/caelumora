//! The `summary_compaction` component: the older part of an agent's context summarised by its own
//! model, which stands in its place, with what of what was given there the agent still needs. The
//! default compaction strategy of an agent.
//!
//! Its model is given the part as the agent's model was, and asked last to summarise it for going
//! on from the summary alone, leaving out the text of what can be given again after it. Where
//! something can, it is asked next, after its summary, which of it the work still open needs
//! (issue 413): a skill of a task that is over is not given again. An answer that names nothing
//! of it and does not say "none" cannot be read, and everything is given again, as is where the
//! model cannot be asked.

use crate::NAMESPACE;
use crate::{CompactionError, CompactionStrategy, Replacement};
use async_trait::async_trait;
use caelumora_agent_body::prompt::{texts_of, writing_for_the_model};
use caelumora_agent_internal::turn::Turn;
use caelumora_api::component::{ComponentFacets, ComponentKind, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::model::LanguageModelClient;
use caelumora_domain::actor::ActorId;
use caelumora_domain::message::{CallMeasures, Message, MessageEvent, MessageRole};
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use futures::StreamExt;
use std::sync::Arc;

/// The kind of the strategy, the default one.
pub const SUMMARY_COMPACTION_KIND: &str = "summary_compaction";

/// What an answer says where the agent needs none of what it is asked about.
const NONE: &str = "none";

#[derive(Debug)]
pub struct SummaryCompaction {
    /// The agent's own model, which writes the summary.
    model_client: Arc<dyn LanguageModelClient>,
    /// What its model is asked, and how the summary is titled (issue 57).
    prompts: PromptTexts,
}

impl SummaryCompaction {
    /// What the model is asked to summarise for - going on from the summary alone -, and to leave
    /// out `given`, which can be given again.
    fn instruction(&self, given: &[String]) -> Result<String, PromptError> {
        self.prompts
            .render(&format!("{NAMESPACE}.instruction"), context! { given => given.to_vec() })
    }

    /// What the model is asked after its summary: which of `given` it still needs.
    fn question(&self, given: &[String]) -> Result<String, PromptError> {
        self.prompts.render(
            &format!("{NAMESPACE}.still_needed"),
            context! { given => given.to_vec(), none => NONE },
        )
    }

    /// The summary `text` as the transcript holds it, under its title; nothing if there is none.
    fn titled(&self, text: &str) -> Result<String, PromptError> {
        if text.is_empty() {
            return Ok(String::new());
        }
        self.prompts.render(&format!("{NAMESPACE}.summary"), context! { text })
    }

    /// What the agent's model answers to `context`: the texts of its messages, trimmed, between
    /// blank lines - empty if there are none -, and the measures of its call, which the message it
    /// answered with last carries.
    ///
    /// # Errors
    /// `ModelUnreachable` if it cannot be asked.
    async fn ask(
        &self,
        turn: &Turn<'_>,
        context: &[Message],
    ) -> Result<(String, Option<CallMeasures>), CompactionError> {
        let mut stream =
            self.model_client.chat_completion(turn.situation().initiator(), context, &[]).await;
        let mut answered: Vec<Message> = Vec::new();
        while let Some(event) = stream.next().await {
            match event {
                Ok(MessageEvent::Complete(message)) => answered.push(message),
                Ok(MessageEvent::Partial(_)) => {}
                Err(e) => {
                    tracing::warn!(
                        "Agent {}: a compaction could not ask its model: {}",
                        turn.situation().agent_id(),
                        e
                    );
                    return Err(CompactionError::ModelUnreachable);
                }
            }
        }
        let text = answered
            .iter()
            .filter_map(|m| m.content.as_deref())
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        Ok((text, answered.last().and_then(|last| last.measures)))
    }
}

#[async_trait]
impl CompactionStrategy for SummaryCompaction {
    /// The summary of `part`, written by the agent's model, under its title, and what of `given`
    /// it still needs, as it answers after its summary; the measures of its summary's call, and
    /// of the question after it as a further call.
    async fn replace(
        &self,
        turn: &Turn<'_>,
        mut part: Vec<Message>,
        given: &[String],
    ) -> Result<Replacement, CompactionError> {
        let classification = turn.situation().classification();
        let in_its_name = |role, text: String| Message {
            role,
            content: Some(text),
            sender_id: ActorId::Agent(turn.situation().agent_id()),
            sender_name: turn.agent_name().to_string(),
            ..Message::new(classification.clone())
        };
        part.push(in_its_name(MessageRole::User, self.instruction(given)?));
        let (summary, measures) = self.ask(turn, &part).await?;
        if summary.is_empty() {
            return Err(CompactionError::NoSummary);
        }
        let text = self.titled(&summary)?;
        if given.is_empty() {
            return Ok(Replacement {
                text,
                measures,
                further_calls: Vec::new(),
                still_needed: Vec::new(),
            });
        }

        part.push(in_its_name(MessageRole::Assistant, summary));
        part.push(in_its_name(MessageRole::User, self.question(given)?));
        // Its summary is written: an answer that cannot be had fails nothing.
        let (named, further_calls) = match self.ask(turn, &part).await {
            Ok((answer, then)) => (named_in(&answer, given), then.into_iter().collect()),
            Err(_) => (None, Vec::new()),
        };
        let still_needed = named.unwrap_or_else(|| {
            tracing::warn!(
                "Agent {}: what it still needs after a compaction cannot be read from its \
                model's answer; all of it is given again",
                turn.situation().agent_id()
            );
            given.to_vec()
        });
        Ok(Replacement { text, measures, further_calls, still_needed })
    }
}

/// Of `given`, what `answer` names, a line a name, as written but for case - a list's mark, quotes
/// and a full stop around it aside. `None` if it names none of them and does not say `NONE`: it
/// cannot be read.
fn named_in(answer: &str, given: &[String]) -> Option<Vec<String>> {
    let lines: Vec<&str> = answer
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(['-', '*', '•'])
                .trim()
                .trim_matches(['`', '"', '\'', '.'])
                .trim()
        })
        .collect();
    let named: Vec<String> = given
        .iter()
        .filter(|name| lines.iter().any(|line| line.eq_ignore_ascii_case(name)))
        .cloned()
        .collect();
    let none = lines.iter().any(|line| line.eq_ignore_ascii_case(NONE));
    (!named.is_empty() || none).then_some(named)
}

/// Registers the kind `summary_compaction` with `registry`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub fn register(registry: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
    registry.register_async(
        writing_for_the_model(
            ComponentKind::new(SUMMARY_COMPACTION_KIND)
                .provides::<dyn CompactionStrategy>()
                .needs::<dyn LanguageModelClient>(),
        ),
        |_descriptor, context| async move {
            let prompts = texts_of(&context).await?;
            // The agent's own model writes the summary.
            let model_client = context.one::<dyn LanguageModelClient>().await?.facet;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn CompactionStrategy>(Arc::new(SummaryCompaction {
                model_client,
                prompts,
            }));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{heard, prompts};
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_agent_internal::testing::workspace_turn;
    use caelumora_api::model::{unlabelled_message, ModelError, ModelResult};
    use caelumora_domain::operation::OperationDescription;
    use caelumora_kernel::workspace::testing::session_with_workspace;
    use futures::stream;
    use futures::stream::BoxStream;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    /// A model that gives its answers one a call - `None` as a model that cannot be reached -,
    /// each call measured as 10 tokens of prompt a message it was given and 8 of answer, in a
    /// second (`measured`), keeping what it was given.
    #[derive(Debug)]
    struct Summariser {
        answers: Mutex<VecDeque<Option<&'static str>>>,
        asked: Mutex<Vec<Vec<Message>>>,
    }

    impl Summariser {
        fn answering(answers: impl IntoIterator<Item = Option<&'static str>>) -> Arc<Self> {
            let answers = Mutex::new(answers.into_iter().collect());
            Arc::new(Self { answers, asked: Mutex::new(Vec::new()) })
        }

        /// The texts of what it was given in its call `call`.
        fn asked_in(&self, call: usize) -> Vec<String> {
            self.asked.lock().unwrap()[call].iter().filter_map(|m| m.content.clone()).collect()
        }

        fn times_asked(&self) -> usize {
            self.asked.lock().unwrap().len()
        }
    }

    #[async_trait]
    impl LanguageModelClient for Summariser {
        async fn chat_completion(
            &self,
            _: ActorId,
            context: &[Message],
            _: &[OperationDescription],
        ) -> BoxStream<'static, ModelResult<MessageEvent>> {
            self.asked.lock().unwrap().push(context.to_vec());
            let answer = self.answers.lock().unwrap().pop_front().expect("an answer left");
            let prompt = 10 * u64::try_from(context.len()).unwrap();
            let event = match answer {
                Some(text) => Ok(MessageEvent::Complete(Message {
                    role: MessageRole::Assistant,
                    content: Some(text.to_string()),
                    measures: Some(measured(prompt)),
                    ..unlabelled_message()
                })),
                None => Err(ModelError::Connection {
                    endpoint: "http://model".to_string(),
                    reason: "gone".to_string(),
                }),
            };
            stream::iter(vec![event]).boxed()
        }
    }

    /// The measures `Summariser` reports of a call given `prompt` tokens.
    fn measured(prompt: u64) -> CallMeasures {
        CallMeasures {
            prompt_tokens: Some(prompt),
            completion_tokens: Some(8),
            total_duration: Some(1_000_000_000),
            ..CallMeasures::default()
        }
    }

    fn strategy(model: &Arc<Summariser>) -> SummaryCompaction {
        SummaryCompaction { model_client: Arc::<Summariser>::clone(model), prompts: prompts() }
    }

    /// What can be given again in the tests: two skills.
    fn given() -> Vec<String> {
        vec!["skill release-notes".to_string(), "skill quiz-round".to_string()]
    }

    /// What `model`, as the strategy's, answers to `part` with `given` that can be given again.
    async fn replaced(
        model: &Arc<Summariser>,
        given: &[String],
    ) -> Result<Replacement, CompactionError> {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let turn = workspace_turn(&world, &mut agent_channel);
        strategy(model).replace(&turn.view(), vec![heard("u1")], given).await
    }

    #[tokio::test]
    async fn its_model_summarises_the_part_leaving_out_what_can_be_given_again() {
        let model = Summariser::answering([Some("They want release notes."), Some("none")]);
        let given = given();

        let replacement = replaced(&model, &given).await.expect("summarised");

        assert_eq!(
            replacement.text, "[Summary of the conversation so far]\nThey want release notes.\n",
            "under its title"
        );
        let instruction = strategy(&model).instruction(&given).unwrap();
        assert_eq!(
            model.asked_in(0),
            ["u1".to_string(), instruction.clone()],
            "the part, then the instruction"
        );
        assert!(
            instruction.ends_with(
                "Leave out the text of skill release-notes, skill quiz-round: what you still need \
                of it is given to you again."
            ),
            "and to leave out what can be given again: {instruction}"
        );
        assert!(
            !strategy(&model).instruction(&[]).unwrap().contains("Leave out"),
            "nothing to leave out where nothing can be given again"
        );
    }

    /// Issue 413: asked after its summary, the model names what the work still open needs; what it
    /// does not name is not still needed.
    #[tokio::test]
    async fn its_model_is_asked_after_its_summary_what_it_still_needs() {
        let model = Summariser::answering([
            Some("They want release notes."),
            Some("I still need:\n- `skill Release-Notes`."),
        ]);
        let given = given();

        let replacement = replaced(&model, &given).await.expect("summarised");

        assert_eq!(replacement.still_needed, ["skill release-notes"], "what it named, alone");
        let question = strategy(&model).question(&given).unwrap();
        assert_eq!(
            model.asked_in(1)[1..],
            [
                strategy(&model).instruction(&given).unwrap(),
                "They want release notes.".to_string(),
                question.clone()
            ],
            "after its summary, in the same conversation"
        );
        assert!(
            question.contains("\n- skill release-notes\n- skill quiz-round\n"),
            "a line a name: {question}"
        );
        assert_eq!(
            replacement.measures,
            Some(measured(20)),
            "the summary's call whole, durations included: its part and the instruction"
        );
        assert_eq!(
            replacement.further_calls,
            [measured(40)],
            "the question after it, a further call (issue 514)"
        );
    }

    #[tokio::test]
    async fn none_is_still_needed_where_its_model_says_none() {
        let model = Summariser::answering([Some("They met."), Some("None.")]);
        let replacement = replaced(&model, &given()).await.expect("summarised");
        assert!(replacement.still_needed.is_empty(), "{:?}", replacement.still_needed);
    }

    /// Where its answer cannot be read, or the model cannot be asked after its summary, all of
    /// it is still needed: given again, as before issue 413.
    #[tokio::test]
    async fn all_is_still_needed_where_its_answer_cannot_be_had() {
        for answer in [Some("I am not sure."), Some(" "), None] {
            let model = Summariser::answering([Some("They met."), answer]);
            let replacement = replaced(&model, &given()).await.expect("summarised all the same");
            assert_eq!(replacement.still_needed, given(), "{answer:?}");
            let answered = usize::from(answer.is_some());
            assert_eq!(replacement.further_calls.len(), answered, "the calls that answered");
        }
    }

    #[tokio::test]
    async fn it_asks_nothing_more_where_nothing_can_be_given_again() {
        let model = Summariser::answering([Some("They met.")]);
        let replacement = replaced(&model, &[]).await.expect("summarised");
        assert!(replacement.still_needed.is_empty());
        assert_eq!(model.times_asked(), 1, "the summary alone");
    }

    #[tokio::test]
    async fn an_empty_answer_is_no_summary() {
        let failed = replaced(&Summariser::answering([Some("  ")]), &given()).await;
        assert!(matches!(failed, Err(CompactionError::NoSummary)), "{failed:?}");
    }

    #[tokio::test]
    async fn a_model_that_cannot_be_asked_for_the_summary_fails_the_compaction() {
        let failed = replaced(&Summariser::answering([None]), &given()).await;
        assert!(matches!(failed, Err(CompactionError::ModelUnreachable)), "{failed:?}");
    }
}
