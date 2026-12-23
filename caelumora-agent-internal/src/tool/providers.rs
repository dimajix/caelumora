//! `ToolProviders`: the tools of every `ToolProvider` of an agent, found by
//! their names (issues 100, 280, 584). It only finds a tool: the
//! `ToolExecutor` that holds it asks the tool found only what the policy
//! permits, and makes what the model is told of the result.

use crate::tool::{Tool, ToolProvider};
use caelumora_agent_body::situation::Situation;
use caelumora_api::component::{ComponentError, ComponentImpl, ComponentResult};
use caelumora_domain::operation::{told_apart, Invoker, OperationDescription, ToldApart};
use caelumora_domain::tool::ToolSet;
use caelumora_domain::value::operation_name::OperationName;
use std::sync::Arc;
use tracing::warn;

/// The tool providers of an agent's components. It keeps the providers,
/// not their tools: those are asked for each time, since a provider's tools
/// may change while the agent runs (issue 100). Each provider's tools are a
/// tool set named after its component (issue 194).
#[derive(Debug)]
pub(super) struct ToolProviders {
    providers: Vec<ComponentImpl<dyn ToolProvider>>,
}

impl ToolProviders {
    /// The tools `providers` contribute.
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` if two of them provide a tool of the
    /// same name: that is a mistake in the configuration, and resolving it
    /// by order would make one of them silently unreachable (issue 37) - the
    /// same rule as for user commands.
    pub(super) fn new(providers: Vec<ComponentImpl<dyn ToolProvider>>) -> ComponentResult<Self> {
        let mut seen: Vec<(String, String)> = Vec::new();
        for provider in &providers {
            for tool in provider.tools() {
                let name = tool.description().tool_name();
                if let Some((_, component)) = seen.iter().find(|(seen, _)| *seen == name) {
                    return Err(ComponentError::InvalidConfig(format!(
                        "tool '{}' is provided by both component '{}' and component '{}'",
                        name, component, provider.id
                    )));
                }
                seen.push((name, provider.id.clone()));
            }
        }
        Ok(Self { providers })
    }

    /// The tool `name` (`OperationDescription::tool_name`) of the provider whose set is `set` -
    /// named after its component -, as its tools are now: `None` if it has none of that name, or
    /// another provider has the name now (`owners`). A call reaches the tool of the set it was
    /// offered in (`tool_sets`), never one of another provider that has a tool of the name too
    /// (issue 645).
    pub(super) fn find(&self, set: &str, name: &str) -> Option<Arc<dyn Tool>> {
        let provider = self.providers.iter().find(|provider| provider.id == set)?;
        let tool = provider.tools().into_iter().find(|t| t.description().is_tool_named(name))?;
        let owners = self.owners();
        (Self::owner(&owners, tool.description()) == Some(provider.id.as_str())).then_some(tool)
    }

    /// The operations a person may invoke of the providers' tools as they are now (issue 645), in
    /// the order of the configuration - what a person's line names, as the agent's commands are
    /// named (`OperationDescription::strip_from`): of each provider the tools whose names it has
    /// (`owners`); of two a line could not tell apart the first alone (`told_apart`), the other
    /// left out - a remote side names its tools as it will, and one it names so is still the
    /// model's to call.
    pub(super) fn for_persons(&self) -> ToldApart<OperationDescription> {
        let owners = self.owners();
        let mut persons: Vec<OperationDescription> = Vec::new();
        for provider in &self.providers {
            for tool in provider.tools() {
                let operation = tool.description();
                let owns = Self::owner(&owners, operation) == Some(provider.id.as_str());
                if owns && operation.invokers.admits_persons() {
                    persons.push(operation.clone());
                }
            }
        }
        told_apart(&[], persons, |operation| operation)
    }

    /// Which provider has which name of an operation as its providers' tools are now (issue 645):
    /// of the tools of one name, that of the provider configured first - a provider's tools may
    /// change after `new` checked them (issue 126), and a name stands for one tool, whoever
    /// invokes it and wherever it is offered. The one rule by which the tool of a name is offered
    /// (`tool_sets`), listed (`for_persons`) and found (`find`).
    fn owners(&self) -> Vec<(OperationName, &str)> {
        let mut owners: Vec<(OperationName, &str)> = Vec::new();
        for provider in &self.providers {
            for tool in provider.tools() {
                let name = &tool.description().name;
                if !owners.iter().any(|(owned, _)| owned == name) {
                    owners.push((name.clone(), &provider.id));
                }
            }
        }
        owners
    }

    /// The id of the provider that has the name of `operation`, as `owners` says.
    fn owner<'a>(
        owners: &[(OperationName, &'a str)],
        operation: &OperationDescription,
    ) -> Option<&'a str> {
        owners.iter().find(|(name, _)| *name == operation.name).map(|(_, owner)| *owner)
    }

    /// The tools offered to `invoker` in `situation`, in the sets of the providers they come from
    /// (issue 194), in the order of the configuration: each as its provider offers them there
    /// (`ToolProvider::offered`, issue 290) - of them those `invoker` may invoke (`Invokers`, issue
    /// 645) -, or unavailable without tools, saying why. Who has which name is asked once every
    /// provider was asked what it offers - a remote side's tools are discovered as it is -, and a
    /// tool whose name another provider has (`owners`) is withheld, with a warning naming both,
    /// also where that provider does not offer its own.
    pub(super) async fn tool_sets(
        &self,
        situation: &Situation<'_>,
        invoker: &Invoker,
    ) -> Vec<ToolSet> {
        let mut offers = Vec::with_capacity(self.providers.len());
        for provider in &self.providers {
            offers.push(provider.offered(situation).await);
        }
        let owners = self.owners();
        let mut sets: Vec<ToolSet> = Vec::with_capacity(self.providers.len());
        for (provider, offer) in self.providers.iter().zip(offers) {
            let (offered, unavailable) = match offer {
                Ok(tools) => (tools, None),
                Err(why) => (Vec::new(), Some(why)),
            };
            let mut tools: Vec<OperationDescription> = Vec::new();
            for tool in offered.iter().map(|tool| tool.description()) {
                match Self::owner(&owners, tool) {
                    Some(owner) if owner == provider.id => {}
                    Some(owner) => {
                        let name = tool.tool_name();
                        warn!("Tool '{name}' of component '{}' is not offered: component '{owner}' has a tool of that name", provider.id);
                        continue;
                    }
                    // Gone from its provider's tools since it was offered: offered by none.
                    None => continue,
                }
                if tool.invokers.admits(invoker) {
                    tools.push(tool.clone());
                }
            }
            // A provider that offers tools, and none of them to this invoker, offers it no set.
            if tools.is_empty() && !offered.is_empty() {
                continue;
            }
            sets.push(ToolSet {
                unavailable,
                destination: provider.destination(),
                ..ToolSet::new(provider.id.clone(), provider.description(), tools)
            });
        }
        sets
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::{FixedTools, Invocation, ToolOutput, ToolResult};
    use crate::turn::{Turn, TurnUnderWay};
    use async_trait::async_trait;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_api::operation::Operation;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::operation::Invokers;
    use caelumora_domain::question::{Addressee, GivenAnswers, Question, Questions};
    use caelumora_domain::tool::testing::make_tool_description;
    use caelumora_domain::turn::TurnState;
    use caelumora_domain::user::UserId;
    use caelumora_domain::work::Work;
    use serde_json::{json, Value};
    use std::sync::Mutex;

    /// The description of a tool named `name`, without parameters.
    fn described(name: &str) -> OperationDescription {
        OperationDescription {
            instructions: Some("desc".to_string()),
            ..make_tool_description(name)
        }
    }

    /// A tool that answers "ok".
    #[derive(Debug)]
    struct Answering(OperationDescription);

    impl Operation for Answering {
        fn description(&self) -> &OperationDescription {
            &self.0
        }
    }

    #[async_trait]
    impl Tool for Answering {
        async fn execute(
            &self,
            _invocation: &Invocation<'_>,
            _turn: &Turn<'_>,
        ) -> ToolResult<ToolOutput> {
            Ok(json!({"result": "ok"}).into())
        }
    }

    /// The tool `name`, which answers "ok".
    fn answering(name: &str) -> Arc<dyn Tool> {
        Arc::new(Answering(described(name)))
    }

    /// The component `id`, whose tool is `test_tool`.
    fn component(id: &str) -> ComponentImpl<dyn ToolProvider> {
        ComponentImpl {
            id: id.to_string(),
            fail_policy: Default::default(),
            facet: Arc::new(FixedTools::new(
                "mock tools".to_string(),
                vec![answering("test_tool")],
            )),
        }
    }

    /// The component `id`, whose tools are `tools`.
    fn provider(id: &str, tools: Vec<Arc<dyn Tool>>) -> ComponentImpl<dyn ToolProvider> {
        ComponentImpl {
            id: id.to_string(),
            fail_policy: Default::default(),
            facet: Arc::new(FixedTools::new(id.to_string(), tools)),
        }
    }

    fn agent_state() -> AgentChannel {
        let mut agent_channel = AgentChannel::default();
        agent_channel.thread_mut(ThreadId::default()).turn =
            Some(TurnState { work: Work::default(), ..Default::default() });
        agent_channel
    }

    #[tokio::test]
    async fn a_call_finds_the_tool_of_its_name_and_none_of_another() {
        let providers = ToolProviders::new(vec![component("tools")]).unwrap();
        let mut agent_channel = agent_state();
        let context = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel);

        let tool = providers.find("tools", "test_tool").expect("found");
        let output =
            tool.execute(&Invocation::by_model(&json!({})), &context.view()).await.unwrap();
        assert_eq!(output.value, json!({"result": "ok"}));
        assert!(providers.find("tools", "does_not_exist").is_none());
    }

    /// A tool that asks a question and says what it was answered.
    #[derive(Debug)]
    struct Asking(OperationDescription);

    impl Operation for Asking {
        fn description(&self) -> &OperationDescription {
            &self.0
        }
    }

    #[async_trait]
    impl Tool for Asking {
        async fn execute(
            &self,
            invocation: &Invocation<'_>,
            _turn: &Turn<'_>,
        ) -> ToolResult<ToolOutput> {
            Ok(json!({"answered_by": invocation.answers.map(|a| a.answered_by_name.clone())})
                .into())
        }
        fn questions(&self, _arguments: &Value) -> ToolResult<Option<Questions>> {
            Ok(Some(Questions {
                questions: vec![Question {
                    header: "Name".to_string(),
                    question: "Who?".to_string(),
                    choices: Vec::new(),
                    multi_select: false,
                }],
                ask: vec![Addressee::Owner],
                sensitive: false,
            }))
        }
    }

    #[tokio::test]
    async fn the_questions_of_a_call_are_its_tool_s_and_the_answers_go_to_it() {
        let asking = ComponentImpl {
            id: "asking".to_string(),
            fail_policy: Default::default(),
            facet: Arc::new(FixedTools::new(
                "asking tools".to_string(),
                vec![Arc::new(Asking(described("asking_tool")))],
            )) as Arc<dyn ToolProvider>,
        };
        let providers = ToolProviders::new(vec![component("tools"), asking]).unwrap();
        let test_tool = providers.find("tools", "test_tool").unwrap();
        assert!(
            test_tool.questions(&json!({})).unwrap().is_none(),
            "a tool asks nothing by default"
        );
        let asking_tool = providers.find("asking", "asking_tool").unwrap();
        let questions = asking_tool.questions(&json!({})).unwrap().expect("it asks");
        assert_eq!(questions.questions.len(), 1);

        let mut agent_channel = agent_state();
        let context = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel);
        let answers = GivenAnswers::declined(questions, ActorId::None, "alice".to_string());
        let output = asking_tool
            .execute(
                &Invocation { answers: Some(&answers), ..Invocation::by_model(&json!({})) },
                &context.view(),
            )
            .await
            .unwrap();
        assert_eq!(output.value, json!({"answered_by": "alice"}));
    }

    /// A provider whose source cannot be reached now: it has a tool, and
    /// offers none.
    #[derive(Debug)]
    struct Unreachable;

    #[async_trait]
    impl ToolProvider for Unreachable {
        fn description(&self) -> String {
            "remote tools".to_string()
        }
        fn tools(&self) -> Vec<Arc<dyn Tool>> {
            vec![answering("remote_tool")]
        }
        async fn offered(&self, _situation: &Situation<'_>) -> Result<Vec<Arc<dyn Tool>>, String> {
            Err("its server cannot be reached".to_string())
        }
    }

    #[tokio::test]
    async fn each_provider_s_tools_are_a_set_named_after_its_component_as_it_offers_them() {
        let remote = ComponentImpl {
            id: "remote".to_string(),
            fail_policy: Default::default(),
            facet: Arc::new(Unreachable) as Arc<dyn ToolProvider>,
        };
        let providers = ToolProviders::new(vec![component("local"), remote]).unwrap();
        let mut agent_channel = agent_state();
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel);
        let sets: Vec<_> = providers
            .tool_sets(&turn.situation(), &Invoker::Model)
            .await
            .into_iter()
            .map(|set| {
                (
                    set.name,
                    set.description,
                    set.tools.into_iter().map(|t| t.tool_name()).collect::<Vec<_>>(),
                    set.unavailable,
                )
            })
            .collect();
        assert_eq!(
            sets,
            [
                (
                    "local".to_string(),
                    "mock tools".to_string(),
                    vec!["test_tool".to_string()],
                    None,
                ),
                (
                    "remote".to_string(),
                    "remote tools".to_string(),
                    Vec::new(),
                    Some("its server cannot be reached".to_string()),
                ),
            ],
            "in the order of the configuration, an unavailable one included, without the tools it has"
        );
    }

    /// A model is offered only what it may invoke (issue 645): a tool of a person's is not offered,
    /// one of the model's or of anyone's is; a provider whose every tool is a person's offers the
    /// model no set at all - not an empty one -, and a person its set.
    #[tokio::test]
    async fn a_model_is_offered_only_what_it_may_invoke() {
        let invoked_by = |name: &str, invokers| -> Arc<dyn Tool> {
            Arc::new(Answering(OperationDescription { invokers, ..described(name) }))
        };
        let tools = vec![
            invoked_by("anyones", Invokers::Anyone),
            invoked_by("models", Invokers::Model),
            invoked_by("persons", Invokers::Person),
        ];
        let compacting = vec![invoked_by("compact", Invokers::Person)];
        let providers =
            ToolProviders::new(vec![provider("tools", tools), provider("persons", compacting)])
                .unwrap();
        let mut agent_channel = agent_state();
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel);

        let sets = providers.tool_sets(&turn.situation(), &Invoker::Model).await;
        let named: Vec<&str> = sets.iter().map(|set| set.name.as_str()).collect();
        assert_eq!(named, ["tools"], "no set of a person's tools alone");
        let offered: Vec<String> =
            sets.into_iter().flat_map(|set| set.tools).map(|tool| tool.tool_name()).collect();
        assert_eq!(offered, ["anyones", "models"]);
        let persons = providers.tool_sets(&turn.situation(), &Invoker::Person(UserId::new())).await;
        let named: Vec<&str> = persons.iter().map(|set| set.name.as_str()).collect();
        assert_eq!(named, ["tools", "persons"], "a person is offered both");
        assert!(
            providers.find("tools", "persons").is_some(),
            "found all the same: offering is not permitting"
        );
    }

    /// Issue 645: of the agent's operations a person may invoke, one a line could not tell from
    /// one before it - of its own provider or of another - is left out, and reported beside the
    /// one that hides it, for the agent to warn of once as it is built; one only the model may
    /// invoke is neither kept nor left out.
    #[test]
    fn an_operation_a_line_cannot_tell_from_one_before_it_is_left_out_and_reported() {
        let invoked_by = |name: &str, invokers| -> Arc<dyn Tool> {
            Arc::new(Answering(OperationDescription { invokers, ..described(name) }))
        };
        let skills = vec![
            invoked_by("list", Invokers::Anyone),
            invoked_by("list_skills", Invokers::Person),
            invoked_by("list_files", Invokers::Model),
        ];
        let notes = vec![invoked_by("list_notes", Invokers::Anyone)];
        let providers =
            ToolProviders::new(vec![provider("skills", skills), provider("notes", notes)]).unwrap();

        let told = providers.for_persons();
        let kept: Vec<&str> = told.kept.iter().map(|operation| operation.name.as_str()).collect();
        assert_eq!(kept, ["list"]);
        let left_out: Vec<(&str, &str)> =
            told.left_out.iter().map(|l| (l.name.as_str(), l.hidden_by.as_str())).collect();
        assert_eq!(left_out, [("list skills", "list"), ("list notes", "list")]);
    }

    /// A provider whose tools are named as it is told, and may change.
    #[derive(Debug)]
    struct Changing(Mutex<Vec<&'static str>>);

    impl ToolProvider for Changing {
        fn description(&self) -> String {
            "changing tools".to_string()
        }
        fn tools(&self) -> Vec<Arc<dyn Tool>> {
            let described = |name| OperationDescription {
                instructions: Some("changing".to_string()),
                ..described(name)
            };
            self.0
                .lock()
                .unwrap()
                .iter()
                .map(|name| Arc::new(Answering(described(name))) as _)
                .collect()
        }
    }

    /// A tool discovered after the providers were checked - a remote side's, named by its component
    /// and its remote name as a built-in tool is (issue 645: a component `test` offering `tool`) -
    /// is neither offered nor found in its set: the provider configured first keeps the name.
    #[tokio::test]
    async fn a_tool_whose_name_another_provider_took_since_is_neither_offered_nor_found() {
        let changing = Arc::new(Changing(Mutex::new(vec!["other_tool"])));
        let providers = ToolProviders::new(vec![
            component("local"),
            ComponentImpl {
                id: "changing".to_string(),
                fail_policy: Default::default(),
                facet: Arc::clone(&changing) as Arc<dyn ToolProvider>,
            },
        ])
        .unwrap();
        *changing.0.lock().unwrap() = vec!["test_tool", "other_tool"];

        let mut agent_channel = agent_state();
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel);
        let offered: Vec<_> = providers
            .tool_sets(&turn.situation(), &Invoker::Model)
            .await
            .into_iter()
            .map(|set| (set.name, set.tools.into_iter().map(|t| t.tool_name()).collect::<Vec<_>>()))
            .collect();
        assert_eq!(
            offered,
            [
                ("local".to_string(), vec!["test_tool".to_string()]),
                ("changing".to_string(), vec!["other_tool".to_string()]),
            ],
            "the first keeps the name, as a call of it reaches the first"
        );
        let found = providers.find("local", "test_tool").unwrap();
        assert_eq!(found.description().told_a_model(), "desc", "the first's");
        assert!(providers.find("changing", "test_tool").is_none(), "not the second's");
    }

    /// A provider that has its tools and offers none of them.
    #[derive(Debug)]
    struct Withholding(Vec<Arc<dyn Tool>>);

    #[async_trait]
    impl ToolProvider for Withholding {
        fn description(&self) -> String {
            "withholding tools".to_string()
        }
        fn tools(&self) -> Vec<Arc<dyn Tool>> {
            self.0.clone()
        }
        async fn offered(&self, _situation: &Situation<'_>) -> Result<Vec<Arc<dyn Tool>>, String> {
            Ok(Vec::new())
        }
    }

    /// Which provider has a name does not depend on what is offered where (issue 645): a tool of
    /// the name of one its provider has and does not offer - as a workspace offers no tool that
    /// writes where it may only be read - is withheld all the same, else a name would stand for
    /// one tool where the first is offered and for another where it is not.
    #[tokio::test]
    async fn a_name_is_its_first_provider_s_also_where_that_one_does_not_offer_it() {
        let changing = Arc::new(Changing(Mutex::new(Vec::new())));
        let providers = ToolProviders::new(vec![
            ComponentImpl {
                id: "local".to_string(),
                fail_policy: Default::default(),
                facet: Arc::new(Withholding(vec![answering("test_tool")])),
            },
            ComponentImpl {
                id: "changing".to_string(),
                fail_policy: Default::default(),
                facet: Arc::clone(&changing) as Arc<dyn ToolProvider>,
            },
        ])
        .unwrap();
        *changing.0.lock().unwrap() = vec!["test_tool"];

        let mut agent_channel = agent_state();
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel);
        let person = Invoker::Person(UserId::new());
        for invoker in [Invoker::Model, person] {
            let sets = providers.tool_sets(&turn.situation(), &invoker).await;
            let named: Vec<&str> = sets.iter().map(|set| set.name.as_str()).collect();
            // The second offers its one tool and loses it: it offers no set, not an empty one.
            assert_eq!(named, ["local"], "{invoker:?}");
            assert!(sets.iter().all(|set| set.tools.is_empty()), "{invoker:?}: {sets:?}");
        }
        assert!(providers.find("changing", "test_tool").is_none());
        let persons: Vec<String> =
            providers.for_persons().kept.iter().map(|operation| operation.tool_name()).collect();
        assert_eq!(persons, ["test_tool"], "listed as the first's");
    }

    /// A name stands for one tool, whoever invokes it (issue 645): a tool discovered after the
    /// providers were checked, of the name of one only the model or only a person may invoke, is
    /// not offered to the other either - else a call of the name would be checked as the one and
    /// reach the other.
    #[tokio::test]
    async fn a_tool_whose_name_another_provider_took_is_withheld_from_every_invoker() {
        let person = Invoker::Person(UserId::new());
        for (invokers, other) in [(Invokers::Model, person), (Invokers::Person, Invoker::Model)] {
            let owned =
                Arc::new(Answering(OperationDescription { invokers, ..described("test_tool") }))
                    as Arc<dyn Tool>;
            let changing = Arc::new(Changing(Mutex::new(Vec::new())));
            let providers = ToolProviders::new(vec![
                ComponentImpl {
                    id: "local".to_string(),
                    fail_policy: Default::default(),
                    facet: Arc::new(FixedTools::new("owned".to_string(), vec![owned])),
                },
                ComponentImpl {
                    id: "changing".to_string(),
                    fail_policy: Default::default(),
                    facet: Arc::clone(&changing) as Arc<dyn ToolProvider>,
                },
            ])
            .unwrap();
            *changing.0.lock().unwrap() = vec!["test_tool"];

            let mut agent_channel = agent_state();
            let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel);
            let offered: Vec<String> = providers
                .tool_sets(&turn.situation(), &other)
                .await
                .into_iter()
                .flat_map(|set| set.tools)
                .map(|tool| tool.tool_name())
                .collect();
            assert!(offered.is_empty(), "{invokers:?}, offered to {other:?}: {offered:?}");
            if invokers == Invokers::Model {
                let persons = providers.for_persons().kept;
                assert!(persons.is_empty(), "nor named by a person's line: {persons:?}");
            }
        }
    }

    /// A provider that has no tools until it is asked what it offers, as a remote side's tools
    /// are discovered as they are first offered (`DiscoveredTools`).
    #[derive(Debug, Default)]
    struct Discovering(Mutex<bool>);

    #[async_trait]
    impl ToolProvider for Discovering {
        fn description(&self) -> String {
            "discovered tools".to_string()
        }
        fn tools(&self) -> Vec<Arc<dyn Tool>> {
            let discovered = *self.0.lock().unwrap();
            if discovered {
                vec![answering("remote_tool")]
            } else {
                Vec::new()
            }
        }
        async fn offered(&self, _situation: &Situation<'_>) -> Result<Vec<Arc<dyn Tool>>, String> {
            *self.0.lock().unwrap() = true;
            Ok(self.tools())
        }
    }

    /// Who has a name is asked once every provider said what it offers (issue 645): a remote
    /// side's tools, discovered as they are first offered, are offered on the first turn, and a
    /// call of them finds them.
    #[tokio::test]
    async fn tools_discovered_as_they_are_offered_are_offered_at_once() {
        let providers = ToolProviders::new(vec![
            component("local"),
            ComponentImpl {
                id: "remote".to_string(),
                fail_policy: Default::default(),
                facet: Arc::new(Discovering::default()) as Arc<dyn ToolProvider>,
            },
        ])
        .unwrap();
        let mut agent_channel = agent_state();
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel);
        let offered: Vec<_> = providers
            .tool_sets(&turn.situation(), &Invoker::Model)
            .await
            .into_iter()
            .map(|set| (set.name, set.tools.into_iter().map(|t| t.tool_name()).collect::<Vec<_>>()))
            .collect();
        assert_eq!(
            offered,
            [
                ("local".to_string(), vec!["test_tool".to_string()]),
                ("remote".to_string(), vec!["remote_tool".to_string()]),
            ]
        );
        assert!(providers.find("remote", "remote_tool").is_some());
    }

    /// A remote side configured first has the names of the tools it discovers from the first
    /// turn on (issue 645): a fixed tool of such a name is withheld on that turn already, and a
    /// call of the name does not find it.
    #[tokio::test]
    async fn a_discovered_tool_has_its_name_from_the_turn_it_is_discovered_in() {
        let providers = ToolProviders::new(vec![
            ComponentImpl {
                id: "remote".to_string(),
                fail_policy: Default::default(),
                facet: Arc::new(Discovering::default()) as Arc<dyn ToolProvider>,
            },
            ComponentImpl {
                id: "fixed".to_string(),
                fail_policy: Default::default(),
                facet: Arc::new(FixedTools::new(
                    "fixed".to_string(),
                    vec![answering("remote_tool")],
                )),
            },
        ])
        .unwrap();
        let mut agent_channel = agent_state();
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel);
        let offered: Vec<_> = providers
            .tool_sets(&turn.situation(), &Invoker::Model)
            .await
            .into_iter()
            .map(|set| (set.name, set.tools.into_iter().map(|t| t.tool_name()).collect::<Vec<_>>()))
            .collect();
        assert_eq!(offered, [("remote".to_string(), vec!["remote_tool".to_string()])]);
        assert!(providers.find("fixed", "remote_tool").is_none());
        assert!(providers.find("remote", "remote_tool").is_some());
    }

    #[test]
    fn two_components_with_a_tool_of_the_same_name_are_a_configuration_error() {
        let error = ToolProviders::new(vec![component("local"), component("remote")])
            .expect_err("the second test_tool would be unreachable");
        let message = error.to_string();
        assert!(
            message.contains("'test_tool'")
                && message.contains("'local'")
                && message.contains("'remote'"),
            "{message}"
        );

        ToolProviders::new(vec![component("local")]).expect("one provider is fine");
    }
}
