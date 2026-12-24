//! The tool of `web_fetch` (issues 544, 584): `fetch_page`, which fetches a page of the web by its
//! URL and gives it as text, a page at a time (`page_of`, issue 282), public as anything anyone can
//! fetch. A rule derived from a call is about the pages of its host, not the one page
//! (`Tool::matcher`). A page above the component's threshold is kept whole beside
//! a preview of it (issue 547); of an HTML page asked for whole, its body as it came is kept beside
//! its result too, wherever the turn can keep it (issue 553).

use super::client::Client;
use super::client::{FetchError, Refusal};
use super::WEB_FETCH_KIND;
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agent_internal::tool::{
    page_of, page_parameters, Invocation, KeepWholeAbove, TextPosition, Tool, ToolError,
    ToolOutput, ToolResult,
};
use caelumora_agent_internal::turn::Turn;
use caelumora_api::operation::{arguments, described, Operation};
use caelumora_domain::approval::{ArgumentMatcher, ToolMatcher};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::operation::{CallPresentation, OperationDescription, Parameter, Parameters};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::remote::redact_endpoint;
use caelumora_domain::tool::ToolContent;
use caelumora_domain::value::operation_name::OperationName;
use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// The one tool of the component.
const FETCH_PAGE: &str = "fetch_page";

/// A page fetched: its `url`, and of its result the `url` it was found at and its `title`, the
/// `content` as text with the lines it covers - `start_line`, `start_offset`, `end_line`,
/// `total_lines` - and where to read on (`next`).
const WEB_PAGE_PRESENTATION: CallPresentation = CallPresentation::new("web_page");

/// How many bytes of a page `fetch_page` gives at once, as `read_file` gives 64 KiB unless
/// configured.
const MAX_PAGE_BYTES: usize = 64 * 1024;

/// The arguments of a call of `fetch_page`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fetch {
    url: String,
    #[serde(default)]
    start_line: Option<usize>,
    #[serde(default)]
    start_offset: Option<usize>,
    #[serde(default)]
    line_count: Option<usize>,
}

/// The tool `fetch_page`.
#[derive(Debug)]
pub(super) struct FetchPageTool {
    description: OperationDescription,
    client: Client,
    /// The texts its results give.
    prompts: PromptTexts,
    /// From how many bytes of its text on a page is kept whole, if any is.
    keep_whole_above: Option<KeepWholeAbove>,
}

impl FetchPageTool {
    /// The tool, fetching with `client`, which asks for approval if `requires_approval` and keeps
    /// a page whole above `keep_whole_above`, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(
        prompts: PromptTexts,
        requires_approval: bool,
        client: Client,
        keep_whole_above: Option<KeepWholeAbove>,
    ) -> Result<Self, PromptError> {
        let tool = OperationDescription {
            summary: Some("Fetches a page of the web by its URL.".to_string()),
            parameters: Parameters::new(
                [Parameter::required("url")].into_iter().chain(page_parameters()),
            ),
            requires_approval,
            presentation: WEB_PAGE_PRESENTATION,
            ..OperationDescription::new(OperationName::of_tool_name(FETCH_PAGE))
        };
        let description = described(&prompts, NAMESPACE, WEB_FETCH_KIND, tool, ())?;
        Ok(Self { description, client, prompts, keep_whole_above })
    }
}

/// What the model is told of a page not fetched: a URL that is none, or that the rules do not
/// follow, is its to correct; what the server or the way to it did is the call's failure.
impl From<FetchError> for ToolError {
    fn from(error: FetchError) -> Self {
        match error {
            FetchError::InvalidUrl { .. }
            | FetchError::Refused(
                Refusal::Scheme(_) | Refusal::InsideNetwork(_) | Refusal::Proxy(_),
            ) => ToolError::InvalidParameter(error.to_string()),
            _ => ToolError::ExecutionFailed(error.to_string()),
        }
    }
}

/// The matcher of the calls that fetch a page of the host of `url`, by any scheme of the web, on
/// any port, in any case: what a rule derived from a call of `fetch_page` is about. None for what
/// is no URL, or has no host. A host written in Unicode is matched in the form `Url` gives it,
/// punycode, so that the rule does not match the call it was derived from, and a person is asked
/// again.
fn same_host(url: &str) -> Option<ToolMatcher> {
    let url = Url::parse(url).ok()?;
    let host = regex::escape(url.host_str()?);
    // What follows the host begins a port, a path, a query or a fragment - never credentials,
    // behind which another host would stand (`https://docs.rs:x@elsewhere`).
    let pattern = format!("(?i)https?://{host}(:[0-9]+)?([/?#].*)?");
    Some(ToolMatcher {
        tool: FETCH_PAGE.to_string(),
        arguments: BTreeMap::from([("url".to_string(), ArgumentMatcher::Pattern(pattern))]),
    })
}

impl Operation for FetchPageTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for FetchPageTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let Fetch { url, start_line, start_offset, line_count } =
            arguments(self.description(), invocation.arguments)?;
        let page = self.client.fetch(&url).await?;
        // What a page is classified, and so what is kept of it, as the executor keeps it.
        let classification = Classification::PUBLIC;
        let whole_asked = start_line.is_none() && start_offset.is_none() && line_count.is_none();
        let kept = whole_asked && self.keep_whole_above.is_some_and(|a| a.keeps(&page.text));
        let host = page.url.host_str().unwrap_or("page");
        let mut files = Vec::new();
        if kept {
            let name = format!("{host}.txt");
            files.push(ToolContent { name, bytes: page.text.clone().into() });
        }
        // Kept without anyone asking, so only where it would be, with what else is kept (issue
        // 553); a part is asked for only once the page was fetched whole.
        if let Some(original) = page.original.filter(|_| whole_asked) {
            files.push(ToolContent { name: format!("{host}.html"), bytes: original.into() });
            if !turn.can_keep_content(&classification, &files) {
                files.pop();
            }
        }
        let mut output = if kept {
            ToolOutput::kept(Some(&page.text), files, &self.prompts)
        } else {
            let shown = format!("'{}'", redact_endpoint(page.url.as_str()));
            let start = TextPosition::asked(start_line, start_offset);
            let output = page_of(&page.text, &shown, start, line_count, MAX_PAGE_BYTES)?;
            ToolOutput { files, ..output.value(&self.prompts).into() }
        };
        output.value["url"] = json!(page.url.as_str());
        if let Some(title) = page.title {
            output.value["title"] = json!(title);
        }
        Ok(ToolOutput { classification: Some(classification), ..output })
    }

    /// The calls that fetch a page of the same host; as the parameters tell for any other.
    fn matcher(&self, arguments: &Value) -> ToolMatcher {
        let url = arguments.get("url").and_then(Value::as_str);
        match url.and_then(same_host) {
            Some(matcher) => matcher,
            None => ToolMatcher::proposed(&self.description, arguments),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{tools, WebFetchParams};
    use super::*;
    use crate::testing::prompts;
    use axum::routing::get;
    use axum::Router;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_agent_internal::testing::detached_actor_runtime;
    use caelumora_agent_internal::testing::InternalAgents;
    use caelumora_agent_internal::testing::{
        calling, register_scripted, saying, turn, world as agents_world, ONCE_MODEL_KIND,
    };
    use caelumora_agent_internal::tool::{ApprovalMode, ToolProvider};
    use caelumora_agent_internal::turn::TurnUnderWay;
    use caelumora_api::component::{ComponentFacets, ComponentKind};
    use caelumora_domain::actor::ActorEvent;
    use caelumora_domain::agent::{AgentId, Personality};
    use caelumora_domain::approval::Coverage;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::component::testing::make_components;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCall, ToolResultStatus};
    use caelumora_domain::work::Work;
    use caelumora_kernel::testing::World;
    use caelumora_tool_attachment::library::AttachmentToolLibrary;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio::time;

    /// The tool, fetching from the host itself too, keeping no page.
    fn fetch_page() -> FetchPageTool {
        built(None)
    }

    /// The tool, keeping a page whole above a part: `/long` is, `/page` is not.
    fn keeping() -> FetchPageTool {
        built(Some(KeepWholeAbove::try_from(MAX_PAGE_BYTES).unwrap()))
    }

    fn built(keep_whole_above_bytes: Option<KeepWholeAbove>) -> FetchPageTool {
        FetchPageTool::new(prompts(), false, Client::reaching_the_host(), keep_whole_above_bytes)
            .unwrap()
    }

    /// What `tool` gives for a call of `fetch_page` with `params`, in a turn that reaches no
    /// channel.
    async fn fetched(tool: &FetchPageTool, params: Value) -> ToolResult<ToolOutput> {
        let mut agent_channel = AgentChannel::default();
        agent_channel.record_turn_begun(
            ThreadId::default(),
            Work::new(Default::default(), None, Default::default(), Default::default()),
        );
        let turn = TurnUnderWay::of(
            &mut agent_channel,
            ThreadId::default(),
            detached_actor_runtime(AgentId::new()),
        )
        .unwrap();
        tool.execute(&Invocation::by_model(&params), &turn.view()).await
    }

    /// What `tool` gives for each call of `fetch_page` with one of `calls`, each fetched, in a
    /// turn of an agent in a running session, which can keep what a tool gives.
    async fn fetched_keeping(tool: &FetchPageTool, calls: &[Value]) -> Vec<ToolOutput> {
        fetched_in(agents_world().await, tool, calls).await
    }

    /// What `tool` gives for each call of `fetch_page` with one of `calls`, each fetched, in a
    /// turn of an agent in a running session of `world`.
    async fn fetched_in(world: World, tool: &FetchPageTool, calls: &[Value]) -> Vec<ToolOutput> {
        let personality = world.personality("plain", None, &[]).await;
        let helper = world.agent("helper", world.alice, &personality).await;
        let session = world.shared_session(&[helper], &[]).await;
        let mut outputs = Vec::new();
        for params in calls {
            let mut agent_channel = AgentChannel::default();
            let turn = turn(&session, helper, world.alice, &mut agent_channel);
            let output = tool.execute(&Invocation::by_model(params), &turn.view()).await;
            outputs.push(output.expect("fetched"));
        }
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
        outputs
    }

    /// The page of three paragraphs the server of the test gives at `/page`.
    const PAGE: &str = "<title>Three</title><p>one</p><p>two</p><p>three</p>";

    /// A server of the test on the host itself, with a page of three paragraphs (`PAGE`), a text of
    /// one line longer than a part, such a text that begins with a control character, and a page of
    /// HTML whose text is longer than a part; its port.
    async fn server() -> u16 {
        let long = "x".repeat(MAX_PAGE_BYTES + 1);
        let controls = format!("\u{1}{}", "x".repeat(MAX_PAGE_BYTES));
        let long_html = format!("<p>{long}</p>");
        let router = Router::new()
            .route("/page", get(move || async move { ([("content-type", "text/html")], PAGE) }))
            .route("/long", get(move || async move { ([("content-type", "text/plain")], long) }))
            .route(
                "/long.html",
                get(move || async move { ([("content-type", "text/html")], long_html) }),
            )
            .route(
                "/controls",
                get(move || async move { ([("content-type", "text/plain")], controls) }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        port
    }

    #[tokio::test]
    async fn a_page_is_given_a_part_at_a_time_with_where_it_was_found_and_public() {
        let port = server().await;
        let url = format!("http://localhost:{port}/page");
        let tool = fetch_page();
        assert_eq!(tool.description().presentation, WEB_PAGE_PRESENTATION, "shown as a page");
        let whole = fetched(&tool, json!({ "url": url })).await.unwrap();
        assert_eq!(whole.classification, Some(Classification::PUBLIC));
        assert_eq!(whole.value["url"], json!(url));
        assert_eq!(whole.value["title"], json!("Three"));
        assert_eq!(whole.value["content"], json!("one\n\ntwo\n\nthree"));
        let part = fetched(&tool, json!({ "url": url, "start_line": 3, "line_count": 1 })).await;
        let part = part.unwrap();
        assert_eq!(part.value["content"], json!("two\n"));
        assert_eq!(part.value["total_lines"], json!(5), "says how much there is: {}", part.value);
    }

    #[tokio::test]
    async fn a_line_longer_than_a_part_is_given_in_parts_of_it() {
        let port = server().await;
        let url = format!("http://localhost:{port}/long");
        let tool = fetch_page();
        let first = fetched(&tool, json!({ "url": url })).await.unwrap().value;
        assert_eq!(first["content"].as_str().map(str::len), Some(MAX_PAGE_BYTES));
        assert!(first["next"].as_str().unwrap().contains("start_offset 65536"), "{first}");
        let rest = json!({ "url": url, "start_line": 1, "start_offset": MAX_PAGE_BYTES });
        let last = fetched(&tool, rest).await.unwrap().value;
        assert_eq!(last["content"], json!("x"));
        assert_eq!(last["start_offset"], json!(MAX_PAGE_BYTES));
        assert!(last.get("next").is_none(), "{last}");
    }

    #[tokio::test]
    async fn a_page_above_the_threshold_is_kept_whole_beside_a_preview() {
        let port = server().await;
        let url = format!("http://localhost:{port}/long");
        let tool = keeping();
        let output = fetched(&tool, json!({ "url": url })).await.unwrap();
        let [kept] = output.files.as_slice() else { panic!("one file: {:?}", output.files) };
        assert_eq!(kept.name, "localhost.txt");
        assert_eq!(kept.bytes.len(), MAX_PAGE_BYTES + 1, "the whole page");
        let preview = output.value["content"].as_str().unwrap();
        assert!(preview.len() < MAX_PAGE_BYTES, "{}", preview.len());
        let next = output.value["next"].as_str().unwrap();
        assert!(next.contains("attachment") && !next.contains("start_"), "{next}");
        assert_eq!(output.value["url"], json!(url));
        assert_eq!(output.classification, Some(Classification::PUBLIC));
    }

    #[tokio::test]
    async fn a_page_is_kept_only_where_it_is_asked_whole_and_above_a_threshold() {
        let port = server().await;
        let long = format!("http://localhost:{port}/long");
        let none = fetched(&fetch_page(), json!({ "url": long })).await.unwrap();
        assert!(none.files.is_empty(), "no threshold, nothing kept");
        let keeping = keeping();
        let page = format!("http://localhost:{port}/page");
        let short = fetched(&keeping, json!({ "url": page })).await.unwrap();
        assert!(short.files.is_empty(), "at most the threshold");
        let asked = [("start_line", 1), ("start_offset", 0), ("line_count", 1)];
        for (parameter, value) in asked {
            let params = json!({ "url": long, parameter: value });
            let part = fetched(&keeping, params.clone()).await.unwrap();
            assert_eq!(part.value["content"].as_str().map(str::len), Some(MAX_PAGE_BYTES));
            assert!(part.files.is_empty(), "a part asked for: {params}");
        }
        let controls = format!("http://localhost:{port}/controls");
        let output = fetched(&keeping, json!({ "url": controls })).await.unwrap();
        let [kept] = output.files.as_slice() else { panic!("one file: {:?}", output.files) };
        assert_eq!(kept.bytes[0], 1, "a control character is kept as any other");
    }

    /// Issue 553: of a page of HTML asked for whole, its body as it came is kept beside its result
    /// where the turn can keep it - beside its text kept whole too, above the threshold -, and
    /// nothing of a part asked for, of a text, or where nothing can be kept.
    #[tokio::test]
    async fn the_original_of_an_html_page_asked_whole_is_kept_where_it_can_be() {
        let port = server().await;
        let page = json!({ "url": format!("http://localhost:{port}/page") });
        let part = json!({ "url": format!("http://localhost:{port}/page"), "start_line": 1 });
        let text = json!({ "url": format!("http://localhost:{port}/long") });
        let outputs = fetched_keeping(&fetch_page(), &[page.clone(), part, text]).await;
        let [whole, part, text] = outputs.as_slice() else { panic!("three: {outputs:?}") };
        let [original] = whole.files.as_slice() else { panic!("one file: {:?}", whole.files) };
        assert_eq!(original.name, "localhost.html");
        assert_eq!(original.bytes, PAGE.as_bytes(), "byte for byte");
        assert_eq!(whole.value["content"], json!("one\n\ntwo\n\nthree"), "given as before");
        assert!(part.files.is_empty(), "a part asked for: {:?}", part.files);
        assert!(text.files.is_empty(), "a text is its own original: {:?}", text.files);

        let nowhere = fetched(&fetch_page(), page).await.unwrap();
        assert!(nowhere.files.is_empty(), "where nothing can be kept: {:?}", nowhere.files);
        assert_eq!(
            nowhere.value["content"],
            json!("one\n\ntwo\n\nthree"),
            "and fetched all the same"
        );

        let long = json!({ "url": format!("http://localhost:{port}/long.html") });
        let outputs = fetched_keeping(&keeping(), &[long]).await;
        let [kept] = outputs.as_slice() else { panic!("one: {outputs:?}") };
        let names: Vec<&str> = kept.files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["localhost.txt", "localhost.html"], "its text and its original");
        assert!(kept.value["next"].as_str().unwrap().contains("attachments"), "{}", kept.value);
    }

    /// Issue 553: where the original would not be kept with the text kept whole - a message carries
    /// only one attachment -, the original is left out, not the call failed.
    #[tokio::test]
    async fn the_original_is_left_out_where_it_would_not_be_kept_with_the_text() {
        let port = server().await;
        let world = World::configured(
            |_| Vec::new(),
            Vec::new(),
            vec![Arc::new(InternalAgents)],
            |_| Ok(()),
            |config| {
                config.attachments.max_per_message = 1;
            },
        )
        .await;
        let long = json!({ "url": format!("http://localhost:{port}/long.html") });
        let outputs = fetched_in(world, &keeping(), &[long]).await;
        let [kept] = outputs.as_slice() else { panic!("one: {outputs:?}") };
        let names: Vec<&str> = kept.files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["localhost.txt"], "the text alone");
    }

    /// What `read_attachment` called with `read` gives in the next step of the very turn that
    /// fetched the page at `path` of `server` with the tool `keeping`, though the transcript
    /// numbered no attachment as the turn began: its status and its content.
    async fn read_after_fetching(path: &str, read: Value) -> (ToolResultStatus, String) {
        let port = server().await;
        let url = format!("http://localhost:{port}{path}");
        let answers = vec![
            calling("fetch_page", json!({ "url": url })),
            calling("read_attachment", read),
            saying("read"),
        ];
        let world = World::with(
            Vec::new(),
            vec![Arc::new(InternalAgents), Arc::new(AttachmentToolLibrary)],
            |registry| {
                register_scripted(registry, ONCE_MODEL_KIND, answers)?;
                registry.register(
                    ComponentKind::new("fetching").provides::<dyn ToolProvider>(),
                    |_, _| {
                        let mut facets = ComponentFacets::empty();
                        let params = WebFetchParams {
                            requires_approval: ApprovalMode::never(),
                            description: None,
                            keep_whole_above_bytes: Some(
                                KeepWholeAbove::try_from(MAX_PAGE_BYTES).unwrap(),
                            ),
                        };
                        let fetching =
                            tools(params, Client::reaching_the_host(), prompts()).unwrap();
                        facets.insert::<dyn ToolProvider>(Arc::new(fetching));
                        Ok(facets)
                    },
                )?;
                Ok(())
            },
        )
        .await;
        let mut working = Personality {
            components: make_components(&[
                ("model", ONCE_MODEL_KIND),
                ("fetching", "fetching"),
                ("attachments", "attachments"),
            ]),
            ..world.personality("working", None, &[]).await
        };
        let personalities = &world.kernel.entity_stores().personalities;
        personalities.update(&World::system(), &mut working).await.unwrap();
        let helper = world.agent("helper", world.alice, &working).await;
        let session = world.shared_session(&[helper], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let alice = World::as_user(world.alice);
        main.reclassify_by_procedure(&alice, Classification::PUBLIC)
            .await
            .expect("where the tool is offered");
        let mut watch = main.user_actor(world.alice).expect("she takes part").watch();
        main.user_actor(world.alice)
            .unwrap()
            .send_message(None, Some("@helper read it".to_string()), None, Vec::new())
            .await
            .expect("sent");

        let read = time::timeout(Duration::from_secs(5), async {
            loop {
                if let ActorEvent::CompleteMessageGenerated(message) =
                    watch.recv().await.expect("the channel runs").event
                {
                    if let Some(result) =
                        message.tool_results.iter().find(|r| r.tool_name == "read_attachment")
                    {
                        break (result.status, result.content.clone());
                    }
                }
            }
        })
        .await
        .expect("the attachment is read");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
        read
    }

    #[tokio::test]
    async fn a_page_kept_is_read_in_the_next_step_of_the_turn_that_fetched_it() {
        let read = json!({ "ref": "a1", "start_offset": MAX_PAGE_BYTES });
        let (status, content) = read_after_fetching("/long", read).await;
        assert_eq!(status, ToolResultStatus::Ok, "{content}");
        assert!(content.contains(r#""content":"x""#), "the end of the page kept: {content}");
    }

    /// Issue 553: the original of an HTML page is kept through the executor, and read as it came.
    #[tokio::test]
    async fn the_original_of_a_page_is_read_in_the_next_step_of_the_turn_that_fetched_it() {
        let (status, content) = read_after_fetching("/page", json!({ "ref": "a1" })).await;
        assert_eq!(status, ToolResultStatus::Ok, "{content}");
        assert!(
            content.contains("<title>Three</title><p>one</p>"),
            "the HTML as it came: {content}"
        );
    }

    #[tokio::test]
    async fn what_cannot_be_fetched_is_told_as_the_models_to_correct_or_as_failed() {
        let tool = fetch_page();
        let invalid = fetched(&tool, json!({ "url": "ftp://example.org/" })).await;
        assert!(matches!(invalid, Err(ToolError::InvalidParameter(_))), "{invalid:?}");
        let inside = fetched(&tool, json!({ "url": "http://10.0.0.1/" })).await;
        assert!(
            matches!(
                &inside,
                Err(ToolError::InvalidParameter(m)) if m.contains("inside the network")
            ),
            "{inside:?}"
        );
        let unreachable = fetched(&tool, json!({ "url": "http://127.0.0.1:1/" })).await;
        assert!(matches!(unreachable, Err(ToolError::ExecutionFailed(_))), "{unreachable:?}");
    }

    /// A rule derived from a call is about the pages of its host, by http or https, on any port -
    /// and about no other host, also behind credentials.
    #[test]
    fn a_rule_derived_from_a_call_is_about_the_pages_of_its_host() {
        let tool = fetch_page();
        let matcher = tool.matcher(&json!({ "url": "https://docs.rs/tokio" }));
        let call = |url: &str| ToolCall {
            id: None,
            arguments: json!({ "url": url }),
            ..make_tool_call(FETCH_PAGE)
        };
        for url in ["https://docs.rs/serde", "http://docs.rs:8080/?q=1", "https://docs.rs"] {
            assert_eq!(matcher.matches(&call(url)).unwrap(), Coverage::Whole, "{url}");
        }
        for url in
            ["https://docs.rs.evil.org/", "https://docs.rs:x@evil.org/", "https://evil.org/docs.rs"]
        {
            let coverage = matcher.matches(&call(url)).unwrap();
            assert_eq!(coverage, Coverage::Nothing, "{url}");
        }
        let written = "HTTPS://Docs.RS/tokio";
        let matcher = tool.matcher(&json!({ "url": written }));
        assert_eq!(matcher.matches(&call(written)).unwrap(), Coverage::Whole, "in any case");
        assert_eq!(
            tool.matcher(&json!({ "url": "no url" })),
            ToolMatcher::proposed(tool.description(), &json!({ "url": "no url" })),
            "as the parameters tell where there is no host"
        );
    }
}
