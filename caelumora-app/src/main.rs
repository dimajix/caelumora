//! Caelumora as one program (issue 323): the composition root that lists the plugins and the
//! libraries (issue 516), builds the kernel with them, serves the REST API with the plugins' routes
//! under `/api` and - with the feature `web-ui` - the web UI at `/`, from the binary.

#[cfg(feature = "web-ui")]
mod web_ui;

use anyhow::Result;
use axum::http::Request;
use axum::middleware;
use axum::routing;
use axum::Router;
use caelumora_a2a::library::A2aLibrary;
use caelumora_agent_body::library::AgentBodyLibrary;
use caelumora_agent_external::library::ExternalAgentLibrary;
use caelumora_agent_internal::library::InternalAgentLibrary;
use caelumora_agents::plugin::AgentsPlugin;
use caelumora_artifacts::library::ArtifactsLibrary;
use caelumora_artifacts::plugin::ArtifactsPlugin;
use caelumora_artifacts::routes::ArtifactRoutes;
use caelumora_compaction::library::CompactionLibrary;
use caelumora_components::plugin::ComponentsPlugin;
use caelumora_content::plugin::ContentPlugin;
use caelumora_decision::plugin::DecisionPlugin;
use caelumora_domain::config::sections::{SectionError, Sections};
use caelumora_domain::config::AppConfig;
use caelumora_events::plugin::EventsPlugin;
use caelumora_functions::library::FunctionsLibrary;
use caelumora_groups::plugin::GroupsPlugin;
use caelumora_kernel::kernel::{Kernel, KernelPlugin};
use caelumora_kernel::lock::KernelExecutor;
use caelumora_kernel::session::procedure;
use caelumora_kernel::session::procedure::follower::SessionFollower;
use caelumora_logging::{init, LogTarget};
use caelumora_memory::library::MemoryLibrary;
use caelumora_memory::plugin::MemoryPlugin;
use caelumora_microkernel::{self as microkernel, FrontendDecl, MicrokernelBuilder};
use caelumora_model::plugin::ModelPlugin;
use caelumora_model_comfyui::plugin::ComfyUiModelPlugin;
use caelumora_model_ollama::plugin::{with_local_model, OllamaModelPlugin};
use caelumora_model_systemone::plugin::SystemOneModelPlugin;
use caelumora_notes::library::NotesLibrary;
use caelumora_notes::plugin::NotesPlugin;
use caelumora_open_terminal::plugin::OpenTerminalPlugin;
use caelumora_projects::plugin::ProjectsPlugin;
use caelumora_rest_server::auth::{Auth, TokenService};
use caelumora_rest_server::error::{self, ApiError};
use caelumora_rest_server::plugin::PluginRoutes;
use caelumora_rest_server::routes;
use caelumora_rest_server::state::AppState;
use caelumora_secrets::plugin::SecretsPlugin;
use caelumora_security::plugin::PoliciesPlugin;
use caelumora_skills::library::SkillsLibrary;
use caelumora_skills::plugin::SkillsPlugin;
use caelumora_store::plugin::StorePlugin;
use caelumora_store_json::plugin::JsonStorePlugin;
use caelumora_store_postgres::plugin::PostgresStorePlugin;
use caelumora_subagents::plugin::SubAgentsPlugin;
use caelumora_templates::plugin::TemplatesPlugin;
use caelumora_tool_attachment::library::AttachmentToolLibrary;
use caelumora_tool_image::library::ImageToolLibrary;
use caelumora_tool_mcp::library::McpToolLibrary;
use caelumora_tool_openapi::library::OpenApiToolLibrary;
use caelumora_tool_web::library::WebToolLibrary;
use caelumora_tool_workspace::library::WorkspaceToolLibrary;
use caelumora_users::plugin::UsersPlugin;
use caelumora_workspaces::plugin::WorkspacesPlugin;
use clap::Parser;
use std::future;
use std::future::IntoFuture;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::signal::ctrl_c;
use tokio::signal::unix::{signal, SignalKind};
use tokio::time;
use tokio_util::sync::CancellationToken;
use tower_http::trace::TraceLayer;
use tracing::field::Empty;

/// Where the REST API is served: the web UI speaks to it there.
const API_PATH: &str = "/api";

#[derive(Parser, Debug)]
#[command(author, version, about = "Caelumora")]
struct Args {
    /// Path to a specific config file
    #[arg(short, long)]
    config: Option<PathBuf>,
}

/// The kernel of the program, as `config` describes it, with the program's libraries, under the
/// policies of `policies`, over the stores of `stores`: built, its stores opened and its seed
/// loaded.
///
/// # Errors
/// If a plugin of the microkernel cannot read its section, or `config` has a section none claims;
/// as `MicrokernelBuilder::build` and `WiredMicrokernel::open`.
async fn kernel_of(
    config: &AppConfig,
    policies: PoliciesPlugin,
    stores: StorePlugin,
) -> Result<Arc<Kernel>> {
    let mut sections = Sections::of(config);
    let platform = platform(&mut sections)?;
    let libraries = libraries();
    // Each plugin and library with a section claimed it as the program made it.
    sections.require_all_claimed()?;
    let secrets = SecretsPlugin::new(config.secrets.clone());
    let users = UsersPlugin::new(config.users.clone());
    let workspaces = WorkspacesPlugin::new(config.workspaces.clone());
    let content = ContentPlugin::new(config.content.clone());
    let plugin = KernelPlugin::new(config.clone());
    let events: Arc<dyn microkernel::Plugin> = Arc::new(EventsPlugin);
    let kernel: Vec<Arc<dyn microkernel::Plugin>> = vec![
        Arc::new(policies),
        Arc::new(secrets),
        Arc::new(users),
        Arc::new(GroupsPlugin),
        Arc::new(AgentsPlugin),
        Arc::new(ProjectsPlugin),
        Arc::new(TemplatesPlugin),
        Arc::new(ComponentsPlugin),
        Arc::new(workspaces),
        Arc::new(content),
        Arc::new(stores),
        Arc::new(plugin),
    ];
    let microkernel = MicrokernelBuilder::new().with_platform([events]).with_platform(platform);
    let microkernel = microkernel.with_platform(kernel).with_agent_side(libraries);
    let wired = microkernel.build()?;
    let server = FrontendDecl::new("rest server", |wiring| wiring.get::<Kernel>());
    Ok(wired.open().await?.frontend(server.uses::<Kernel>())?)
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    let config = with_local_model(if let Some(config_path) = args.config {
        AppConfig::load(config_path)?
    } else {
        AppConfig::default()
    });

    init(&config.logging, LogTarget::Stderr, "info,tower_http=debug,axum::rejection=trace")?;

    let plugin_routes = plugin_routes();
    let policies = PoliciesPlugin::new(&config);
    let stores = StorePlugin::new(config.persistence.clone());
    let kernel = kernel_of(&config, policies, stores).await?;
    // Whether the agents of the running sessions exist, and the delegations let go in them,
    // followed as long as the server runs.
    let _followed = SessionFollower::spawn(&kernel);
    let user_manager = Arc::clone(kernel.user_manager());
    if user_manager.is_empty() {
        tracing::warn!(
            "No user backends configured (`users` section): nobody can log in. \
            See examples/config.yaml."
        );
    }
    let auth = Arc::new(Auth {
        tokens: TokenService::from_secret(kernel.secret_manager(), &config.auth).await?,
        users: user_manager,
    });

    // What was under way when the process last ended goes on (issue 388),
    // beside the requests rather than before them.
    tokio::spawn({
        let kernel = Arc::clone(&kernel);
        async move { procedure::resume_interrupted(&kernel).await }
    });

    let shutdown = CancellationToken::new();
    let state = Arc::new(AppState {
        auth,
        kernel,
        compartments: Arc::new(config.compartments.clone()),
        shutdown: shutdown.clone(),
    });

    // One span per request. `request_id` is filled in by `error::request_id`,
    // `user_id` by `auth::require_auth`,
    // `span_id` by handlers that start an envelope chain in a channel.
    let trace_layer = TraceLayer::new_for_http().make_span_with(|request: &Request<_>| {
        tracing::info_span!(
            "request",
            method = %request.method(),
            uri = %request.uri(),
            request_id = Empty,
            user_id = Empty,
            span_id = Empty,
        )
    });
    // The request id is set inside the request span, which is the outer layer.
    let procedures = Arc::clone(state.kernel.procedures());
    let app = app(routes::api(state, &plugin_routes))
        .layer(middleware::from_fn(error::request_id))
        .layer(trace_layer);

    let listener = TcpListener::bind(config.server.address).await?;
    tracing::info!("Caelumora listening on {}", listener.local_addr()?);
    let serving = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_on_signal(procedures, shutdown.clone()));
    tokio::select! {
        served = serving.into_future() => served?,
        () = async { shutdown.cancelled().await; time::sleep(CONNECTIONS_CLOSE).await } => {
            tracing::warn!("Requests were still under way {:?} after the shutdown; they end with the process", CONNECTIONS_CLOSE);
        }
    }
    tracing::info!("Caelumora has ended");
    Ok(())
}

/// How long the requests under way are waited for once the sessions are
/// shut down and the streams ended (issue 297).
const CONNECTIONS_CLOSE: Duration = Duration::from_secs(1);

/// Waits for SIGINT or SIGTERM, then shuts down in order (issue 297): the sessions are stopped,
/// their actors keeping what they are in the middle of, and the `local` shell's processes ended,
/// within `SHUTDOWN_BOUND` - meanwhile requests are still answered, but one that reaches a session,
/// a procedure, refused; then `shutdown` ends every stream, and the server takes no new request.
async fn shutdown_on_signal(procedures: Arc<KernelExecutor>, shutdown: CancellationToken) {
    signalled().await;
    tracing::info!("Caelumora is shutting down");
    procedure::shut_down(&procedures).await;
    shutdown.cancel();
}

/// Completes on SIGINT or SIGTERM - or never, should neither be caught.
async fn signalled() {
    let terminated = async {
        match signal(SignalKind::terminate()) {
            Ok(mut terminated) => {
                terminated.recv().await;
            }
            Err(e) => {
                tracing::warn!(
                    "SIGTERM cannot be caught, and ends Caelumora without a shutdown: {e}"
                );
                future::pending::<()>().await;
            }
        }
    };
    let interrupted = async {
        if let Err(e) = ctrl_c().await {
            tracing::warn!("SIGINT cannot be caught, and ends Caelumora without a shutdown: {e}");
            future::pending::<()>().await;
        }
    };
    tokio::select! {
        () = terminated => {}
        () = interrupted => {}
    }
}

/// The routes of the plugins of the program, which it builds its API with.
fn plugin_routes() -> Vec<Arc<dyn PluginRoutes>> {
    vec![Arc::new(SkillsPlugin), Arc::new(ArtifactRoutes), Arc::new(NotesPlugin)]
}

/// The plugins of the microkernel beside the services of the platform: those that bring backends of
/// the kernel's services and of the models', component kinds and texts, and the services of the
/// models, the artifacts, the skills, the notes and the memory. Those with a section claim it of
/// `sections`.
///
/// # Errors
/// As `Sections::claim`.
fn platform(sections: &mut Sections) -> Result<Vec<Arc<dyn microkernel::Plugin>>, SectionError> {
    Ok(vec![
        Arc::new(DecisionPlugin),
        Arc::new(SubAgentsPlugin::configured(sections)?),
        Arc::new(ModelPlugin::configured(sections)?),
        Arc::new(ArtifactsPlugin::configured(sections)?),
        Arc::new(SkillsPlugin),
        Arc::new(NotesPlugin),
        Arc::new(MemoryPlugin),
        Arc::new(OpenTerminalPlugin),
        Arc::new(OllamaModelPlugin),
        Arc::new(ComfyUiModelPlugin),
        Arc::new(SystemOneModelPlugin),
        Arc::new(JsonStorePlugin),
        Arc::new(PostgresStorePlugin),
    ])
}

/// The libraries of the program, of the agent side (issues 252, 325, 326, 329, 428, 464, 516, 518,
/// 525, 533, 544, 607, 645) - first the essential ones, the agents'.
fn libraries() -> Vec<Arc<dyn microkernel::Plugin>> {
    vec![
        Arc::new(AgentBodyLibrary),
        Arc::new(InternalAgentLibrary),
        Arc::new(ExternalAgentLibrary),
        Arc::new(FunctionsLibrary),
        Arc::new(CompactionLibrary),
        Arc::new(McpToolLibrary),
        Arc::new(OpenApiToolLibrary),
        Arc::new(A2aLibrary),
        Arc::new(WorkspaceToolLibrary),
        Arc::new(ImageToolLibrary),
        Arc::new(AttachmentToolLibrary),
        Arc::new(WebToolLibrary),
        Arc::new(SkillsLibrary),
        Arc::new(ArtifactsLibrary),
        Arc::new(MemoryLibrary),
        Arc::new(NotesLibrary),
    ]
}

/// What the program serves: `api` under `/api`, where a path no route
/// takes is answered as a problem like every other error of the API, and
/// the web UI everywhere else if it is built in.
fn app(api: Router) -> Router {
    let api = api.fallback(|| async {
        ApiError::not_found("not_found", "There is nothing at this path of the API")
    });
    let app = Router::new().nest(API_PATH, api);
    #[cfg(feature = "web-ui")]
    let app = app.fallback_service(routing::get(web_ui::serve));
    app
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use caelumora_agent_internal::testing::offered_anywhere;
    use caelumora_agent_internal::tool::ToolProvider;
    use caelumora_api::component::Services;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
    use caelumora_domain::config::{BackendConfig, WorkspacesConfig};
    use caelumora_domain::query::Query;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::template::ParticipantTemplate;
    use caelumora_domain::type_map::TypeKey;
    use caelumora_domain::value::text::Description;
    use caelumora_kernel::kernel::Acting;
    use caelumora_kernel::seed::{self, Seed};
    use caelumora_kernel::session::channel::ChannelLoop;
    use caelumora_microkernel::Binding;
    use caelumora_model::plugin::{IMAGE, LANGUAGE, MODEL};
    use caelumora_model_ollama::client::OLLAMA_BACKEND;
    use caelumora_security::confidentiality::ConfidentialityRules;
    use caelumora_security::{AllowAllPolicy, Policies, SecurityContext};
    use caelumora_skills::skill::Skill;
    use caelumora_store::Persistence;
    use caelumora_tool_mcp::component::MCP_SERVER_KIND;
    use serde_json::{json, Value};
    use std::collections::BTreeMap;
    use std::path::Path;
    use tower::ServiceExt;

    /// The file of the examples `name`.
    fn example(name: &str) -> PathBuf {
        root().join("examples").join(name)
    }

    /// Where the program runs, the root of the sources: what the configuration's paths are
    /// relative to.
    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    /// What the example configuration seeds.
    fn seed_paths() -> Vec<PathBuf> {
        let config = AppConfig::load(example("config.yaml")).unwrap();
        config.seed.iter().map(|path| root().join(path)).collect()
    }

    /// The documents of every file the example configuration seeds, as one seed: each section's
    /// documents in the order of the files.
    fn example_seed() -> Seed {
        let mut seed = Seed::default();
        for file in seed::files(&seed_paths()).unwrap() {
            let read = Seed::read(&file).unwrap_or_else(|e| panic!("{e:#}"));
            seed.component_bundles.extend(read.component_bundles);
            seed.personalities.extend(read.personalities);
            seed.session_templates.extend(read.session_templates);
            for (name, section) in read.plugins {
                let Value::Array(documents) = section else {
                    panic!("the section '{name}' of {} is no list", file.display())
                };
                let merged = seed.plugins.entry(name).or_insert_with(|| Value::Array(Vec::new()));
                merged.as_array_mut().unwrap().extend(documents);
            }
        }
        seed
    }

    /// The kernel of the program, with its plugins and libraries, over `store`, with the policy of
    /// the example configuration, which knows the roles the example seed names, its models and its
    /// component defaults, on which the example seed's models build (issue 445), its variants of
    /// the texts, which they are given (issue 57), the workflows its image models run (issues
    /// 512, 525) - read from where the program runs, the root of the sources -, and its vaults of
    /// secrets, which the seed's components name (issue 310).
    async fn kernel() -> (Arc<Kernel>, Persistence) {
        let config = AppConfig::load(example("config.yaml")).unwrap();
        let root = root();
        let prompts =
            config.prompts.iter().map(|(variant, dir)| (variant.clone(), root.join(dir))).collect();
        let mut models = config.plugins[MODEL].clone();
        for model in
            models[IMAGE].as_object_mut().into_iter().flat_map(|models| models.values_mut())
        {
            let workflow = root.join(model["workflow"].as_str().unwrap());
            model["workflow"] = json!(workflow);
        }
        let models = [(MODEL.to_string(), models)].into();
        let AppConfig { compartments, roles, component_defaults, secrets, .. } = config;
        kernel_over(&AppConfig {
            compartments,
            roles,
            component_defaults,
            prompts,
            plugins: models,
            secrets,
            ..AppConfig::default()
        })
        .await
    }

    /// The kernel of the program, with its plugins and its libraries, as `config` configures it,
    /// allowing every action, and its stores in memory.
    async fn kernel_over(config: &AppConfig) -> (Arc<Kernel>, Persistence) {
        let config = with_local_model(config.clone());
        let confidentiality = Arc::new(ConfidentialityRules::configured(&config));
        let policies = Policies::new(Arc::new(AllowAllPolicy::new()), confidentiality);
        let store = Persistence::in_memory(policies.clone());
        let stores = StorePlugin::over(store.clone());
        let policies = PoliciesPlugin::over(policies, Binding::default());
        (kernel_of(&config, policies, stores).await.unwrap(), store)
    }

    /// Every component kind of the program refuses a parameter it does not
    /// take (issue 515), before anything is built: one whose struct of
    /// parameters lacks `deny_unknown_fields` would ignore it without a word.
    #[tokio::test]
    async fn every_component_kind_refuses_a_parameter_it_does_not_take() {
        let (kernel, _) = kernel().await;
        let builder = kernel.component_builder();
        for kind in kernel.component_registry().registered_kinds() {
            let config = ComponentConfig {
                component_nodes: vec![ComponentDescriptor {
                    params: json!({ "no_kind_takes_this": true }),
                    ..ComponentDescriptor::new("probed", kind)
                }],
            };
            let context =
                Acting::given(SecurityContext::default()).build_context(Services::empty());
            let refused = builder
                .build(&config, &[], &context)
                .await
                .map(|_| ())
                .expect_err(kind)
                .to_string();
            assert!(
                refused.contains("invalid parameter 'no_kind_takes_this'"),
                "{kind}: {refused}"
            );
        }
    }

    /// Every component kind of the program is named after what it gives, never after a facet it
    /// serves (issue 532).
    #[tokio::test]
    async fn no_component_kind_is_named_after_a_facet() {
        let (kernel, _) = kernel().await;
        let facets = ["_tool", "_prompt_provider", "_context_provider", "_command"];
        for kind in kernel.component_registry().registered_kinds() {
            assert!(
                !facets.iter().any(|facet| kind.ends_with(facet)),
                "the kind '{kind}' is named after a facet"
            );
        }
    }

    /// A configuration that names no model is given one served by a local Ollama, as before the
    /// models became a plugin's (issues 329, 520).
    #[tokio::test]
    async fn without_a_model_configured_the_program_offers_one_served_by_ollama() {
        let config = with_local_model(AppConfig::default());
        let models: BTreeMap<String, BackendConfig> =
            serde_json::from_value(config.plugins[MODEL][LANGUAGE].clone()).unwrap();
        let backends: Vec<&str> = models.values().map(|model| model.kind.as_str()).collect();
        assert_eq!(backends, [OLLAMA_BACKEND]);
        kernel_over(&config).await;
    }

    #[tokio::test]
    async fn the_example_seed_is_complete_and_seeding_twice_changes_nothing() {
        let seed = example_seed();
        assert!(!seed.personalities.is_empty() && !seed.session_templates.is_empty());
        let (kernel, store) = kernel().await;
        let stores = kernel.entity_stores();
        let system = SecurityContext::system();

        kernel.seed(&seed_paths()).await.unwrap();
        // Every personality a template names is part of the seed.
        for template in &seed.session_templates {
            for participant in &template.participants {
                if let ParticipantTemplate::Agent { personality, .. } = participant {
                    stores.personalities.find_by_name(&system, personality).await.unwrap_or_else(
                        |_| panic!("template {} names a personality the seed has", template.name),
                    );
                }
            }
        }

        // A document changed in the store stays as it is.
        let mut changed =
            stores.personalities.get(&system, seed.personalities[0].personality.id).await.unwrap();
        changed.description = Some(Description::new("changed").unwrap());
        stores.personalities.update(&system, &mut changed).await.unwrap();
        kernel.seed(&seed_paths()).await.expect("seeding again is no conflict");
        assert_eq!(
            stores
                .personalities
                .list(&system, &Query::all())
                .await
                .map(|page| page.items)
                .unwrap()
                .len(),
            seed.personalities.len(),
            "nothing twice"
        );
        assert_eq!(
            stores
                .session_templates
                .list(&system, &Query::all())
                .await
                .map(|page| page.items)
                .unwrap()
                .len(),
            seed.session_templates.len()
        );
        assert_eq!(
            stores.personalities.get(&system, changed.id).await.unwrap().description,
            changed.description
        );
        let skills = store
            .entity_store::<Skill>()
            .unwrap()
            .list(&system, &Query::all())
            .await
            .map(|page| page.items)
            .unwrap();
        let seeded =
            seed.plugins.get("skills").and_then(|section| section.as_array()).map_or(0, Vec::len);
        assert!(
            !skills.is_empty() && skills.len() == seeded,
            "the skills, once, by their plugin (issues 22, 323)"
        );
        assert!(
            skills.iter().all(|s| s.security_attributes.owner_id == ActorId::System),
            "the system's"
        );
        let bundles = stores
            .component_bundles
            .list(&system, &Query::all())
            .await
            .map(|page| page.items)
            .unwrap();
        assert!(
            !bundles.is_empty() && bundles.len() == seed.component_bundles.len(),
            "the component bundles, once (issues 270, 455)"
        );
        let personalities = stores.personalities.list(&system, &Query::all()).await.unwrap().items;
        let templates = stores.session_templates.list(&system, &Query::all()).await.unwrap().items;
        let mut owners = (bundles.iter().map(|b| &b.security_attributes))
            .chain(personalities.iter().map(|p| &p.security_attributes))
            .chain(templates.iter().map(|t| &t.security_attributes))
            .map(|attributes| attributes.owner_id);
        assert!(
            owners.all(|owner| owner == ActorId::System),
            "what the seed leaves without attributes is the system's (issue 491)"
        );
    }

    /// A seeded document that was deleted stays deleted, of every kind the
    /// seed and the plugins' sections write, and the next start does not
    /// fail on its taken id - until it is purged, which frees its id
    /// (issue 457).
    #[tokio::test]
    async fn a_seeded_document_that_was_deleted_stays_so_and_seeding_again_succeeds() {
        let seed = example_seed();
        let (kernel, store) = kernel().await;
        let stores = kernel.entity_stores();
        let skills = store.entity_store::<Skill>().unwrap();
        let system = SecurityContext::system();
        kernel.seed(&seed_paths()).await.unwrap();
        let bundle = seed.component_bundles[0].id;
        let personality = seed.personalities[0].personality.id;
        let template = seed.session_templates[0].id;
        let skill = skills.list(&system, &Query::all()).await.unwrap().items[0].id;
        assert!(stores
            .component_bundles
            .delete(&system, bundle, &Removal::now(system.caller_id))
            .await
            .unwrap());
        assert!(stores
            .personalities
            .delete(&system, personality, &Removal::now(system.caller_id))
            .await
            .unwrap());
        assert!(stores
            .session_templates
            .delete(&system, template, &Removal::now(system.caller_id))
            .await
            .unwrap());
        assert!(skills.delete(&system, skill, &Removal::now(system.caller_id)).await.unwrap());

        kernel.seed(&seed_paths()).await.expect("a taken id is no failure");
        assert!(
            stores.component_bundles.get(&system, bundle).await.is_err()
                && stores.component_bundles.get_deleted(&system, bundle).await.is_ok(),
            "the bundle stays deleted"
        );
        assert!(
            stores.personalities.get(&system, personality).await.is_err()
                && stores.personalities.get_deleted(&system, personality).await.is_ok(),
            "the personality stays deleted"
        );
        assert!(
            stores.session_templates.get(&system, template).await.is_err()
                && stores.session_templates.get_deleted(&system, template).await.is_ok(),
            "the template stays deleted"
        );
        assert!(
            skills.get(&system, skill).await.is_err()
                && skills.get_deleted(&system, skill).await.is_ok(),
            "the skill stays deleted"
        );

        assert!(stores.personalities.purge(&system, personality).await.unwrap());
        kernel.seed(&seed_paths()).await.unwrap();
        assert!(
            stores.personalities.get(&system, personality).await.is_ok(),
            "purged, it is seeded again"
        );
    }

    /// Every personality of the example seed can be built with what the
    /// seed and the program's plugins bring: the components it includes
    /// are there, and none of them is written twice (issue 270).
    #[tokio::test]
    async fn every_personality_of_the_example_seed_can_be_built() {
        let seed = example_seed();
        let (kernel, _store) = kernel().await;
        kernel.seed(&seed_paths()).await.unwrap();
        // The services a kernel gives them (issue 296).
        let context =
            Acting::given(SecurityContext::system()).build_context(kernel.services().clone());
        for personality in seed.personalities.iter().map(|seeded| &seeded.personality) {
            // As the kernel builds them for its actor.
            kernel
                .agent_builder()
                .build_components(personality.kind, &personality.components, &context)
                .await
                .expect("a kind of agent the program runs")
                .unwrap_or_else(|e| {
                    panic!("personality {} cannot be built: {e}", personality.name)
                });
        }
    }

    /// Every channel of the example seed's templates can be built with
    /// what the program's plugins bring: its moderator and the policy in its
    /// slot, `decision_policy` among them (issue 403).
    #[tokio::test]
    async fn every_channel_of_the_example_seed_can_be_built() {
        let seed = example_seed();
        let (kernel, _store) = kernel().await;
        kernel.seed(&seed_paths()).await.unwrap();
        let context =
            Acting::given(SecurityContext::system()).build_context(kernel.services().clone());
        for (template, channel) in seed
            .session_templates
            .iter()
            .flat_map(|template| template.channels.iter().map(move |channel| (template, channel)))
        {
            kernel
                .component_builder()
                .build(&channel.components, ChannelLoop::COMPONENT_FACETS, &context)
                .await
                .unwrap_or_else(|e| {
                    panic!(
                        "channel {} of template {} cannot be built: {e}",
                        channel.name, template.name
                    )
                });
        }
    }

    /// A personality that names `mcp_server` is built as before the kind
    /// moved into its plugin (issue 325): its tool set, unavailable while
    /// nobody answers at the endpoint.
    #[tokio::test]
    async fn the_tools_of_an_mcp_server_are_a_component_of_the_program() {
        let (kernel, _) = kernel().await;
        let context =
            Acting::given(SecurityContext::system()).build_context(kernel.services().clone());
        let config = ComponentConfig {
            component_nodes: vec![ComponentDescriptor {
                params: json!({ "endpoint": { "url": "http://127.0.0.1:1/mcp" } }),
                ..ComponentDescriptor::new("tracker", MCP_SERVER_KIND)
            }],
        };
        let container = kernel
            .component_builder()
            .build(&config, &[TypeKey::of::<dyn ToolProvider>()], &context)
            .await
            .expect("the kind is known");
        let tools = container.get_all::<dyn ToolProvider>().unwrap();
        assert_eq!(tools.len(), 1);
        assert!(offered_anywhere(tools[0].facet.as_ref()).await.is_err());
    }

    /// The storages of workspaces the example configuration names are made with the program's
    /// plugins, `open_terminal_shared` among them; `open_terminal_docker` is known too, checked
    /// without a Docker daemon by parameters it refuses.
    #[tokio::test]
    async fn the_storages_of_workspaces_are_made_with_the_program_s_plugins() {
        let kernel_with = |workspaces: WorkspacesConfig| async {
            let config = AppConfig { workspaces, ..AppConfig::default() };
            let policies = Policies::new(
                Arc::new(AllowAllPolicy::new()),
                Arc::new(ConfidentialityRules::configured(&config)),
            );
            let stores = StorePlugin::over(Persistence::in_memory(policies.clone()));
            let policies = PoliciesPlugin::over(policies, Binding::default());
            kernel_of(&config, policies, stores).await
        };
        let example = AppConfig::load(example("config.yaml")).unwrap();
        let kernel = kernel_with(example.workspaces).await.expect("every type is known");
        let storages: Vec<_> =
            kernel.workspace_manager().storages().map(|(name, _)| name).collect();
        assert!(storages.contains(&"sandbox"), "the shared Open Terminal of the example");
        let docker =
            BackendConfig::new("open_terminal_docker", json!({ "image": "x", "max_run_secs": 0 }));
        let isolated = WorkspacesConfig { storage: [("isolated".to_string(), docker)].into() };
        let refused = kernel_with(isolated).await.map(drop).unwrap_err();
        let refused = format!("{refused:#}");
        assert!(
            refused.contains("max_run_secs") && !refused.contains("no backend of this type"),
            "{refused}"
        );
    }

    /// A section of the configuration that none of the program's plugins and libraries claims keeps
    /// the program from starting, naming it, before anything is built.
    #[tokio::test]
    async fn a_section_none_of_the_program_claims_is_refused() {
        for (key, claimant) in [("plugins", "plugin"), ("libraries", "library")] {
            let yaml = format!("{key}:\n  modelz: {{}}\n");
            let config = with_local_model(AppConfig::from_yaml(&yaml).unwrap());
            let policies = Policies::new(
                Arc::new(AllowAllPolicy::new()),
                Arc::new(ConfidentialityRules::configured(&config)),
            );
            let stores = StorePlugin::over(Persistence::in_memory(policies.clone()));
            let policies = PoliciesPlugin::over(policies, Binding::default());
            let refused = kernel_of(&config, policies, stores).await.map(drop).unwrap_err();
            assert_eq!(
                refused.to_string(),
                format!("The configuration has a section '{key}.modelz' that no {claimant} claims"),
                "{refused:#}"
            );
        }
    }

    async fn status_of(app: &Router, uri: &str) -> (StatusCode, Option<String>) {
        let response =
            app.clone().oneshot(Request::get(uri).body(Body::empty()).unwrap()).await.unwrap();
        let content_type =
            response.headers().get("content-type").map(|v| v.to_str().unwrap().to_string());
        (response.status(), content_type)
    }

    #[tokio::test]
    async fn the_api_is_served_under_its_path_and_answers_a_wrong_path_as_a_problem() {
        let app = app(Router::new().route("/sessions", get(|| async { "listed" })));
        assert_eq!(status_of(&app, "/api/sessions").await.0, StatusCode::OK);
        assert_eq!(
            status_of(&app, "/api/nothing").await,
            (StatusCode::NOT_FOUND, Some("application/problem+json".to_string())),
            "not the web UI"
        );
    }
}
