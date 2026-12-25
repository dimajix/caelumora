//! The terminal frontend: a user talks, line by line, in the channels of a session of the
//! directory the program was started in (issue 554) - one started from a template, or one of the
//! directory continued or resumed -, in one at a time (issue 561); or it is asked what a
//! definition's file is to its store (`id`).

mod activity;
mod asking;
mod channels;
mod commands;
mod followed;
mod here;
mod home;
mod id_prefix;
mod printed;
mod screen;
mod sessions;
mod talk;
mod typeable;
mod under_way;

use anyhow::Context;
use anyhow::Result;
use caelumora_a2a::library::A2aLibrary;
use caelumora_agent_body::library::AgentBodyLibrary;
use caelumora_agent_body::program::ProgramLibrary;
use caelumora_agent_external::library::ExternalAgentLibrary;
use caelumora_agent_internal::library::InternalAgentLibrary;
use caelumora_agents::plugin::AgentsPlugin;
use caelumora_api::component::Params;
use caelumora_artifacts::library::ArtifactsLibrary;
use caelumora_artifacts::plugin::ArtifactsPlugin;
use caelumora_compaction::library::CompactionLibrary;
use caelumora_components::plugin::ComponentsPlugin;
use caelumora_content::plugin::ContentPlugin;
use caelumora_decision::plugin::DecisionPlugin;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::Personality;
use caelumora_domain::component::ComponentBundle;
use caelumora_domain::config::sections::{SectionError, Sections};
use caelumora_domain::config::AppConfig;
use caelumora_domain::template::SessionTemplate;
use caelumora_events::bus::EventBus;
use caelumora_events::plugin::EventsPlugin;
use caelumora_functions::library::FunctionsLibrary;
use caelumora_groups::plugin::GroupsPlugin;
use caelumora_kernel::kernel::{Kernel, KernelPlugin};
use caelumora_kernel::session::procedure::follower::SessionFollower;
use caelumora_kernel::session::view::{Viewer, Views};
use caelumora_kernel::session::{procedure, SessionLoop};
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
use caelumora_secrets::plugin::SecretsPlugin;
use caelumora_security::plugin::PoliciesPlugin;
use caelumora_security::SecurityContext;
use caelumora_skills::library::SkillsLibrary;
use caelumora_skills::plugin::SkillsPlugin;
use caelumora_skills::skill::Skill;
use caelumora_store::plugin::StorePlugin;
use caelumora_store_home::plugin::HomeStorePlugin;
use caelumora_store_home::{HomeStore, HomeStoreConfig, HOME};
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
use caelumora_users::{Credential, UserController};
use caelumora_workspaces::plugin::WorkspacesPlugin;
use clap::{Parser, Subcommand, ValueEnum};
use futures::future::select_all;
use here::{place_of, HERE};
use home::Home;
use printed::{ErrorKind, Printed};
use screen::{FullScreen, LineScreen, Screen, Typed};
use serde_json::Value;
use sessions::{listing, Invocation, Opening, Sessions};
use std::env;
use std::future::{self, Future};
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use talk::{Handled, Stage, Talk};
use tokio::signal::unix::{signal, Signal, SignalKind};

#[derive(Parser, Debug)]
#[command(author, version, about = "An accessible Chat CLI")]
struct Args {
    /// Path to a specific config file
    #[arg(short, long)]
    config: Option<PathBuf>,

    /// The session template to start a session from, by name - one of `templates` in the
    /// configuration directory, or of the configuration's `seed`.
    #[arg(short, long, default_value = "default")]
    template: String,

    /// Whom the terminal acts for, by name: the user the configured user backends know under it,
    /// with their roles - without a password, as the terminal runs in the kernel's own process
    /// (`Credential::Trusted`). The user of the system unless named.
    #[arg(short, long)]
    user: Option<String>,

    /// Continues the session of this directory spoken in last, instead of starting one; starts
    /// one if there is none.
    #[arg(long = "continue", conflicts_with_all = ["resume", "sessions"])]
    continues: bool,

    /// Resumes the session of this directory whose id begins so, as `--sessions` shows it.
    #[arg(short, long, value_name = "ID", conflicts_with = "sessions")]
    resume: Option<String>,

    /// Lists the sessions of this directory, the one spoken in last first, and ends.
    #[arg(long)]
    sessions: bool,

    /// How the terminal is drawn: `full`, the whole window, what was said scrolled above the line
    /// typed; or `line`, line by line, for a screen reader. `line` wherever input or output is no
    /// terminal.
    #[arg(long = "screen", value_enum, default_value_t = Drawing::Full)]
    screen: Drawing,

    #[command(subcommand)]
    command: Option<Command>,
}

/// What the program does in place of a session.
#[derive(Debug, Subcommand)]
enum Command {
    /// Prints the id the program keeps a definition's file by - a skill, a personality, a bundle,
    /// a template -, and whether it is derived from its name or the file's own.
    Id {
        /// The file, in a directory of definitions of the configuration directory.
        file: PathBuf,
    },
}

/// Which way of drawing - which `Screen` - the terminal is drawn by, as `--screen` chooses it
/// (issue 569).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Drawing {
    /// The whole window: what was said scrolled above the line typed (`FullScreen`).
    Full,
    /// Line by line, each written once, for a screen reader (`LineScreen`).
    Line,
}

impl Drawing {
    /// The screen that draws the terminal so.
    ///
    /// # Errors
    /// If the terminal cannot be drawn on, or read from.
    fn screen(self) -> Result<Box<dyn Screen>> {
        Ok(match self {
            Drawing::Full => {
                Box::new(FullScreen::new().context("The terminal cannot be drawn on")?)
            }
            Drawing::Line => {
                Box::new(LineScreen::new().context("The terminal cannot be read from")?)
            }
        })
    }
}

impl Args {
    /// The way of drawing asked for - `line` wherever input or output is no terminal, which
    /// cannot be drawn on as a window.
    fn drawing(&self) -> Drawing {
        match io::stdin().is_terminal() && io::stdout().is_terminal() {
            true => self.screen,
            false => Drawing::Line,
        }
    }

    /// What the program is asked to do with the sessions of its directory - one thing at most, as
    /// the options exclude each other.
    fn invocation(&self) -> Invocation {
        match (&self.resume, self.continues, self.sessions) {
            (Some(prefix), _, _) => Invocation::Open(Opening::Resume(prefix.clone())),
            (None, true, _) => Invocation::Open(Opening::Continue),
            (None, false, true) => Invocation::List,
            (None, false, false) => Invocation::Open(Opening::Start { template: None }),
        }
    }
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
        Arc::new(HomeStorePlugin),
        Arc::new(JsonStorePlugin),
        Arc::new(PostgresStorePlugin),
    ])
}

/// The libraries the terminal builds its kernel with, of the agent side: first the essential ones,
/// the agents', the last telling the agents where `log` lies, if it is a file.
fn libraries(log: LogTarget) -> Vec<Arc<dyn microkernel::Plugin>> {
    let mut libraries: Vec<Arc<dyn microkernel::Plugin>> = vec![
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
    ];
    if let LogTarget::File(log) = log {
        libraries.push(Arc::new(ProgramLibrary::new(log)));
    }
    libraries
}

/// The kernel of the program, as `config` describes it, with its plugins and libraries, the agents
/// told where `log` lies (`libraries`): built, its stores opened and its seed loaded.
///
/// # Errors
/// If a plugin of the microkernel cannot read its section, or `config` has a section none claims;
/// as `MicrokernelBuilder::build` and `WiredMicrokernel::open`.
async fn kernel_of(config: &AppConfig, log: LogTarget) -> Result<Arc<Kernel>> {
    let policies = PoliciesPlugin::new(config);
    let secrets = SecretsPlugin::new(config.secrets.clone());
    let users = UsersPlugin::new(config.users.clone());
    let workspaces = WorkspacesPlugin::new(config.workspaces.clone());
    let content = ContentPlugin::new(config.content.clone());
    let stores = StorePlugin::new(config.persistence.clone());
    let mut sections = Sections::of(config);
    let platform = platform(&mut sections)?;
    let libraries = libraries(log);
    // Each plugin and library with a section claimed it as the program made it.
    sections.require_all_claimed()?;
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
    let terminal = FrontendDecl::new("terminal", |wiring| wiring.get::<Kernel>());
    Ok(wired.open().await?.frontend(terminal.uses::<Kernel>())?)
}

/// The sessions the terminal reaches in `kernel`, built from `config`, for the user named `user`,
/// in the directory `here`, started from `template` where none is named - and that user's
/// controller. The user is the one the backends know by that name, recorded with their roles as
/// a login records them (issue 306); the sessions are read in their context, their controller's
/// (issue 304), and lie in the project and workspace of `here`, if the program works there.
///
/// # Errors
/// If no user backends are configured, the user cannot be authenticated, or their controller,
/// project or workspace cannot be had.
async fn sessions_for(
    kernel: &Arc<Kernel>,
    config: &AppConfig,
    here: &Path,
    user: &str,
    template: String,
) -> Result<(Arc<UserController>, Sessions)> {
    let users = kernel.user_manager();
    if users.is_empty() {
        anyhow::bail!("No user backends are configured (`users` section), so the terminal can act for nobody. See examples/config.yaml.");
    }
    let owner = users
        .authenticate(user, &Credential::Trusted)
        .await
        .map_err(|e| anyhow::anyhow!("The terminal cannot act for '{user}': {e}"))?
        .id;
    // Read in their own name: their profile, which the controller holds, is theirs.
    let own = SecurityContext::new(ActorId::User(owner));
    let controller = kernel.user_manager().controller(&own, owner).await?;
    let security = controller.security_context();
    let place = match config.workspaces.storage.contains_key(HERE) {
        true => Some(place_of(kernel, &security, owner, here).await?),
        false => None,
    };
    let views = kernel.views(Viewer::new(security));
    let sessions = Sessions::new(Arc::clone(kernel), owner, views, place, template);
    Ok((controller, sessions))
}

#[expect(clippy::print_stdout, reason = "the TUI writes the conversation to the terminal")]
#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let here = env::current_dir()
        .and_then(|dir| dir.canonicalize())
        .context("the directory the program was started in cannot be told")?;
    let home = Home::of_user()?;
    let config = with_local_model(match &args.config {
        Some(given) => AppConfig::load(given)
            .with_context(|| format!("cannot read the configuration {}", given.display()))?,
        None => {
            home.first_start()?;
            home.config(&here)?
        }
    });

    if let Some(Command::Id { file }) = &args.command {
        return print_identity(&config, &here.join(file)).await;
    }

    // Into a file by default: log lines on the terminal would break the prompt.
    let log = init(&config.logging, LogTarget::File(home.log()), "info")?;

    let kernel = kernel_of(&config, log).await?;
    let user =
        args.user.clone().or_else(|| env::var("USER").ok()).unwrap_or_else(|| "user".to_string());
    let (controller, sessions) =
        sessions_for(&kernel, &config, &here, &user, args.template.clone()).await?;
    let views = sessions.views().clone();

    // Whether the agents of the running sessions exist, and the delegations let go in them,
    // followed as long as the terminal runs.
    let _followed = SessionFollower::spawn(&kernel);
    let opening = match args.invocation() {
        Invocation::List => {
            for line in listing(&sessions.list().await?, None) {
                println!("{line}");
            }
            return Ok(());
        }
        Invocation::Open(opening) => opening,
    };
    // Made before a session is opened, so that what fails here needs no shutdown.
    let mut screen = args.drawing().screen()?;
    // Told, not refused: what is wrong with a definition is the person's to mend.
    screen.print(match problems_of_definitions(&config).await {
        Ok(problems) => problems,
        Err(e) => {
            let message = format!("The definitions cannot be checked: {e:#}");
            vec![Printed::Error { kind: ErrorKind::Failed, message }]
        }
    });
    // Caught from before a session is opened, so that no signal ends the program without its
    // shutdown.
    let signalled = signalled();
    let (session_loop, told) = sessions.open(&opening).await?;
    screen.print(told.into_iter().collect());

    // However the talk ends - also where it cannot begin -, the session is shut down in order
    // (issue 297): its actors keep what they are in the middle of, and only what does not outlive
    // the process ends with it.
    let bus = Arc::clone(kernel.event_bus());
    let talked =
        talk(session_loop, views, sessions, controller, bus, screen.as_mut(), signalled).await;
    // The terminal given back first: the shutdown may take a while.
    drop(screen);
    procedure::shut_down(kernel.procedures()).await;
    talked
}

/// Has the user `views` are read by talk in the channels of `session_loop` they take part in,
/// line by line - in the channel talked in, or in none until they switch to one -, learning from
/// `bus` of those they join meanwhile, shown and read by `screen`: from what the terminal opens
/// with (`Channels::opening`) until they end it, or `signalled` completes - also before the talk
/// began. The `sessions` of the directory are what the commands on sessions reach, the user's
/// controller `user` what keeps the rules they give with an answer.
///
/// # Errors
/// If the user takes part in no channel of the session, or a message cannot be sent into a
/// channel (`Talk::take_line`).
async fn talk(
    session_loop: Arc<SessionLoop>,
    views: Views,
    sessions: Sessions,
    user: Arc<UserController>,
    bus: Arc<EventBus>,
    screen: &mut dyn Screen,
    signalled: impl Future<Output = ()>,
) -> Result<()> {
    let mut signalled = std::pin::pin!(signalled);
    // Every channel of the session the user takes part in, talking in the first.
    let begun = Talk::begin(session_loop, views, bus, sessions, user);
    let (mut talk, opening) = tokio::select! {
        () = &mut signalled => {
            screen.print(vec![Printed::Notice("Ending".to_string())]);
            return Ok(());
        }
        begun = begun => begun?,
    };
    screen.print(opening);
    let started =
        "Chat Session Started (Type '/exit' to stop, '/help' for the commands)".to_string();
    screen.print(vec![Printed::Notice(started)]);
    // What is under way and asked as the channels were followed, before anything happens in them.
    screen.show_activity(&talk.activity());
    screen.ask(talk.posed());
    screen.offer(talk.typeable());
    // The stage the last Ctrl-C reached, while no other input followed it (issue 627).
    let mut interrupted: Option<Stage> = None;
    loop {
        let printed = tokio::select! {
            // A signal ends the talk as `/exit` does, so that the session is shut down in order
            // (issue 297).
            () = &mut signalled => {
                screen.print(vec![Printed::Notice("Ending".to_string())]);
                break;
            }
            occurred = talk.next() => talk.take_in(occurred).await,
            typed = screen.next_input() => {
                // Any input ends a series of Ctrl-C; a Ctrl-C goes on after it (issue 627).
                let after = interrupted.take();
                match typed {
                    Typed::Line(line) => match talk.take_line(line.trim()).await? {
                        Handled::Printed(printed) => printed,
                        Handled::Exit => break,
                    },
                    Typed::Chosen(chosen) => talk.choose(&chosen).await,
                    Typed::Moved(place) => talk.go_to(place).await,
                    Typed::PutAside => {
                        talk.put_aside();
                        Vec::new()
                    }
                    Typed::TakenUp => {
                        talk.take_up();
                        Vec::new()
                    }
                    // Ctrl-C ends what is under way in stages (`Talk::interrupt`); the line typed
                    // is the screen's to clear.
                    Typed::Interrupted { typed, in_a_row } => {
                        let after = after.filter(|_| in_a_row);
                        let (stage, printed) = talk.interrupt(after, typed).await;
                        match stage {
                            Stage::Typed => screen.clear_input(),
                            Stage::Exit => break,
                            _ => {}
                        }
                        interrupted = Some(stage);
                        printed
                    }
                    Typed::Cancelled => talk.cancel_turns().await.unwrap_or_default(),
                    Typed::Failed(message) => {
                        screen.print(vec![Printed::Error { kind: ErrorKind::Failed, message }]);
                        break;
                    }
                    Typed::Ended => break,
                }
            }
        };
        screen.print(printed);
        // Another channel may be talked in now, something else asked, and other things typed.
        screen.show_activity(&talk.activity());
        screen.ask(talk.posed());
        screen.offer(talk.typeable());
    }
    Ok(())
}

/// The store `config` keeps its entities in, as files, `None` where it keeps them in another
/// than `home`: one of its own, beside the kernel's, to ask about the files themselves.
///
/// # Errors
/// If the parameters of the store are no `home`'s, or its directories cannot be made.
fn home_store(config: &AppConfig) -> Result<Option<HomeStore>> {
    let stores = &config.persistence.entity_store;
    if stores.kind != HOME {
        return Ok(None);
    }
    let params = HomeStoreConfig::read(&Value::Object(stores.params.clone()))
        .context("the parameters of the store of the entities")?;
    Ok(Some(HomeStore::new(&params)?))
}

/// What is wrong with the definitions the person wrote - the skills, personalities, bundles and
/// templates the store `home` keeps as files -, a notice a file: what every read leaves out, or
/// reads without fields it writes, is told nowhere else but in the log. None where `config` keeps
/// its entities in another store.
///
/// # Errors
/// As `home_store`; if a directory of definitions cannot be read.
async fn problems_of_definitions(config: &AppConfig) -> Result<Vec<Printed>> {
    let Some(store) = home_store(config)? else { return Ok(Vec::new()) };
    let mut problems = store.problems_of::<Skill>().await?;
    problems.extend(store.problems_of::<Personality>().await?);
    problems.extend(store.problems_of::<ComponentBundle>().await?);
    problems.extend(store.problems_of::<SessionTemplate>().await?);
    Ok(problems.iter().map(|problem| Printed::Notice(problem.to_string())).collect())
}

/// Prints the identity of the definition in `file`, as the stores of `config` read it: its kind,
/// its name and its id, and whether its name derives the id - which a file renamed loses.
///
/// # Errors
/// If the configuration keeps its entities in another store than `home`, or `file` is no
/// definition of it.
#[expect(clippy::print_stdout, reason = "the TUI writes to the terminal")]
async fn print_identity(config: &AppConfig, file: &Path) -> Result<()> {
    let Some(store) = home_store(config)? else {
        anyhow::bail!(
            "The configuration keeps its entities in the store `{}`, which keeps no definitions as \
             files; `id` asks the store `{HOME}`",
            config.persistence.entity_store.kind
        );
    };
    let identity = store
        .identity_of(file)
        .await
        .with_context(|| format!("{} is no definition", file.display()))?;
    let id = identity.id;
    let whence = match identity.derived {
        true => "derived from its name",
        false => "its own",
    };
    println!("{} {}: {id}  {whence}", identity.kind, identity.name);
    if identity.derived {
        println!("Write `id: {id}` into the file to keep it when the file is renamed.");
    }
    Ok(())
}

/// What completes on SIGINT, SIGTERM or SIGHUP - the terminal closed -, caught from this call
/// on, not only once it is awaited; never, should none of them be caught.
fn signalled() -> impl Future<Output = ()> {
    let caught = |kind: SignalKind| match signal(kind) {
        Ok(caught) => Some(caught),
        Err(e) => {
            tracing::warn!(
                "A signal cannot be caught, and ends the program without a shutdown: {e}"
            );
            None
        }
    };
    let kinds = [SignalKind::interrupt(), SignalKind::terminate(), SignalKind::hangup()];
    let mut signals: Vec<Signal> = kinds.into_iter().filter_map(caught).collect();
    async move {
        if signals.is_empty() {
            return future::pending().await;
        }
        select_all(signals.iter_mut().map(|caught| Box::pin(caught.recv()))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::testing::{in_directory, InDirectory};
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::user::UserId;
    use caelumora_security::SecurityContext;
    use clap::CommandFactory;

    /// A section of the configuration that none of the terminal's plugins and libraries claims
    /// keeps it from starting, naming it, before anything is built.
    #[tokio::test]
    async fn a_section_none_of_the_terminal_claims_is_refused() {
        for (key, claimant) in [("plugins", "plugin"), ("libraries", "library")] {
            let config = AppConfig::from_yaml(&format!("{key}:\n  modelz: {{}}\n")).unwrap();
            let refused = kernel_of(&config, LogTarget::Stderr).await.map(drop).unwrap_err();
            assert_eq!(
                refused.to_string(),
                format!("The configuration has a section '{key}.modelz' that no {claimant} claims"),
                "{refused:#}"
            );
        }
    }

    /// The options of the program fit together: no name taken twice, and one thing asked at most.
    #[test]
    fn the_options_fit_together() {
        Args::command().debug_assert();
        let resumed = Args::try_parse_from(["caelumora", "--resume", "0a1b"]).unwrap();
        let resumes =
            |asked| matches!(asked, Invocation::Open(Opening::Resume(prefix)) if prefix == "0a1b");
        assert!(resumes(resumed.invocation()));
        let started = Args::try_parse_from(["caelumora"]).unwrap().invocation();
        assert!(matches!(started, Invocation::Open(Opening::Start { template: None })));
        assert!(Args::try_parse_from(["caelumora", "--continue", "--sessions"]).is_err());
        assert!(Args::try_parse_from(["caelumora", "--resume", "0a1b", "--sessions"]).is_err());
        let id = Args::try_parse_from(["caelumora", "id", "personalities/a.yaml"]).unwrap();
        assert!(matches!(
            id.command,
            Some(Command::Id { file }) if file == Path::new("personalities/a.yaml")
        ));
    }

    /// Who takes part in no channel of the session cannot talk in it: the talk ends at once, with
    /// why, for its caller to shut the session down after.
    #[tokio::test]
    async fn who_takes_part_in_no_channel_cannot_talk() {
        let InDirectory { sessions, kernel, owner, directory: _directory } = in_directory().await;
        let start = Opening::Start { template: None };
        let (session_loop, _) = sessions.open(&start).await.expect("started");
        // Someone outside the session, whom `Channels` follows no channel for, as it follows none
        // for a participant of the session in none of its channels.
        let stranger = ActorId::User(UserId::new());
        let stranger = SecurityContext::new(stranger);
        let views = kernel.views(Viewer::new(stranger));
        let mut screen = LineScreen::new().expect("a screen");
        let bus = Arc::clone(kernel.event_bus());
        let signalled = future::pending();
        // The owner's controller: whose rules matter not, the talk never beginning.
        let ActorId::User(owner_id) = owner.caller_id else { unreachable!("a user") };
        let user = kernel.user_manager().controller(&owner, owner_id).await.expect("theirs");
        let talked = talk(session_loop, views, sessions, user, bus, &mut screen, signalled).await;
        let error = talked.expect_err("no channel to talk in");
        assert!(error.to_string().contains("takes part in no channel"), "{error}");
    }
}
