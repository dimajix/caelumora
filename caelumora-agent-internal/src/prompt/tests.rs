//! The prompt parts of an agent whose model runs here, as the kernel builds them: their positions,
//! and the variant of their texts.

use crate::components::planning::PLANNING_KIND;
use crate::prompt::request_reason::REQUEST_REASON_KIND;
use crate::prompt::tool_sets::TOOL_SETS_KIND;
use crate::testing::InternalAgents;
use crate::tool::sleep::SLEEP_KIND;
use crate::tool::{unrun_results, ToolProvider};
use caelumora_agent_body::prompt::current_time::CURRENT_TIME_KIND;
use caelumora_agent_body::prompt::{PromptPosition, PromptProvider};
use caelumora_agent_body::situation::Situation;
use caelumora_agent_body::testing::{agent_runtime, assert_positions, with_gemma, Gemma};
use caelumora_api::model::ModelProfileProvider;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::approval::{ApprovalDecision, ApprovalStatus};
use caelumora_domain::channel::testing::bare_channel;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::component::testing::make_components;
use caelumora_domain::config::AppConfig;
use caelumora_domain::course::ToolStep;
use caelumora_domain::message::MessageId;
use caelumora_domain::session::testing::bare_session;
use caelumora_domain::session::SessionId;
use caelumora_domain::tool::testing::make_waiting_call;
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::user::UserId;
use caelumora_domain::work::Work;
use caelumora_kernel::kernel::Acting;
use caelumora_kernel::kernel::Kernel;
use caelumora_kernel::session::testing::detached_participant_in;
use caelumora_kernel::testing::TestKernel;
use caelumora_security::{Policies, SecurityContext};
use caelumora_store::Persistence;
use chrono::Utc;
use std::fs;
use std::sync::Arc;

/// Every prompt kind only an agent whose model runs here may be given that takes nothing but
/// `position` takes it, the kind's own default where it names none, and refuses a position there is
/// not.
#[tokio::test]
async fn a_prompt_kind_takes_its_position_from_its_params() {
    use PromptPosition::{BeforeTurnInput, Start};
    let kernel = kernel_with_gemma(AppConfig::default());
    let kinds =
        [(REQUEST_REASON_KIND, BeforeTurnInput), (TOOL_SETS_KIND, Start), (PLANNING_KIND, Start)];
    assert_positions(&kernel, &kinds).await;
}

/// A kernel with the agents whose model runs here (`InternalAgents`) and a model of the kind
/// `gemma` (`with_gemma`), configured by `config`.
fn kernel_with_gemma(config: AppConfig) -> Arc<Kernel> {
    TestKernel {
        store: Persistence::in_memory(Policies::permitting_all()),
        config,
        components: Box::new(with_gemma),
        agent_side: vec![Arc::new(InternalAgents)],
        ..Default::default()
    }
    .build()
}

/// Issue 57: what writes for a model takes its texts in the variant the
/// model's profile names - a prompt part and a tool as they are built,
/// what the work words itself by the profile of the work -, and falls
/// back to the default for what the variant leaves out.
#[tokio::test]
async fn the_texts_are_given_in_the_variant_of_the_model() {
    let dir = tempfile::tempdir().unwrap();
    let body = "current_time: |\n  [Now]\n  {{ time }}\n";
    fs::write(dir.path().join("agent_body.yaml"), body).unwrap();
    let internal = "tools:\n  sleep:\n    sleep: Waits.\nresults:\n  denied: Declined.\n";
    fs::write(dir.path().join("agent_internal.yaml"), internal).unwrap();
    let config = AppConfig {
        prompts: [("gemma4".to_string(), dir.path().to_path_buf())].into(),
        ..AppConfig::default()
    };
    let kernel = kernel_with_gemma(config);

    let components =
        make_components(&[("model", "gemma"), ("time", CURRENT_TIME_KIND), ("sleep", SLEEP_KIND)]);
    let context = Acting::given(SecurityContext::system()).build_context(kernel.services().clone());
    let built = kernel
        .component_builder()
        .build(
            &components,
            &[TypeKey::of::<dyn PromptProvider>(), TypeKey::of::<dyn ToolProvider>()],
            &context,
        )
        .await
        .unwrap();
    let sleep = built.get_all::<dyn ToolProvider>().unwrap().remove(0);
    assert_eq!(
        sleep.tools()[0].description().told_a_model(),
        "Waits.",
        "the tool, in its model's variant"
    );
    assert_eq!(
        sleep.description(),
        "Wait for a while, for testing.",
        "what the variant leaves out, as the default"
    );

    let session = bare_session(SessionId::new());
    let channel = bare_channel(session.id);
    let actor_runtime = agent_runtime(detached_participant_in(
        Arc::clone(&kernel),
        session,
        channel,
        ActorId::Agent(AgentId::new()),
    ));
    let work = Work::default().given_as(Gemma.profile());
    let thread = ThreadId::line(actor_runtime.channel_id());
    let work_runtime = actor_runtime.work(&work);
    let situation = Situation::new(&work, &*work_runtime, thread, &[], &*actor_runtime);
    let time = built.get_all::<dyn PromptProvider>().unwrap().remove(0);
    assert!(
        time.get_prompt(&situation).await.unwrap().text.starts_with("[Now]\n"),
        "the prompt part, too"
    );
    let denied = |situation: &Situation<'_>| {
        let key = format!("{}.results.denied", crate::NAMESPACE);
        situation.texts().render(&key, ()).expect("a text of the agents")
    };
    assert!(
        denied(&situation).contains("Declined."),
        "and what the work words itself, by its profile"
    );
    let elsewhere = Work::default();
    let elsewhere_runtime = actor_runtime.work(&elsewhere);
    assert!(
        denied(&Situation::new(&elsewhere, &*elsewhere_runtime, thread, &[], &*actor_runtime))
            .contains("The user declined"),
        "work of another profile, as it"
    );

    // A call of its turn that does not run is answered so as well (`unrun_results`).
    let refused = |work: &Work| {
        let mut step = ToolStep::new(MessageId::new(), vec![make_waiting_call("asks")]);
        let approval = step.calls()[0].approval_id().expect("it waits");
        let unrun = unrun_results(actor_runtime.prompts(), work);
        let by = ActorId::User(UserId::new());
        let denied_by =
            ApprovalDecision { by, name: "alice".to_string(), by_rule: None, at: Utc::now() };
        step.decide(approval, ApprovalStatus::Denied, vec![denied_by], &unrun).expect("waited");
        step.calls()[0].result().map(|result| result.content.clone()).expect("answered")
    };
    assert!(refused(&work).contains("Declined."), "a call's result, by its turn's profile");
    assert!(refused(&elsewhere).contains("The user declined"), "and by another's");
}
