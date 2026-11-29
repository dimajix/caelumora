//! The `open_terminal_shared` provider (issue 251, part A): one Open
//! Terminal instance, started outside Caelumora, that has the storage at
//! `mount`; a workspace is the directory `<mount>/<id>` there. Every
//! workspace of the storage lies in the one instance, so a command in one
//! reaches every other: fit for a trusted team, one classification per
//! storage.

use crate::client::{Client, Key};
use crate::terminal::{OpenCommands, OpenFiles, OpenPlace};
use crate::wire::PathRequest;
use async_trait::async_trait;
use caelumora_api::component::service_of;
use caelumora_api::component::{ComponentError, ComponentResult, Params};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::workspace::files::{Terminal, WorkspacePath};
use caelumora_api::workspace::shell::Shell;
use caelumora_api::workspace::{TerminalError, TerminalResult};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::remote::RemoteEndpoint;
use caelumora_domain::workspace::WorkspaceId;
use caelumora_kernel::backend::Backends;
use caelumora_kernel::workspace::storage::{
    check_max_file_bytes, check_max_run_secs, default_max_file_bytes, default_max_run_secs,
    CommandKey, TerminalProvider,
};
use caelumora_security::secret::SecretManager;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use tracing::warn;

/// The parameters of `open_terminal_shared`: the instance at `endpoint`,
/// and where it has the storage.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedStorageConfig {
    endpoint: RemoteEndpoint,
    /// Where the instance has the storage: absolute, in the instance.
    mount: String,
    /// What may be put into this storage; `public` unless given - a
    /// command may send anything anywhere.
    #[serde(default)]
    destination: Option<Classification>,
    /// How long a command may run (issue 254), bounded by the instance
    /// itself: one an earlier run of Caelumora left ends then too.
    #[serde(default = "default_max_run_secs")]
    max_run_secs: u64,
    /// The largest file a person may put into a workspace of it.
    #[serde(default = "default_max_file_bytes")]
    max_file_bytes: u64,
}

impl Params for SharedStorageConfig {
    /// # Errors
    /// `InvalidConfig` if `mount` is not absolute or does not stay where it says, or if
    /// `max_run_secs` is no time a command may run, or `max_file_bytes` no size a file may have.
    fn check(&self) -> ComponentResult<()> {
        let mount = &self.mount;
        if !mount.starts_with('/')
            || mount.contains('\0')
            || mount.split('/').any(|part| part == "..")
        {
            return Err(ComponentError::InvalidConfig(format!(
                "the mount '{mount}' is not an absolute path that stays where it says"
            )));
        }
        check_max_run_secs(self.max_run_secs)?;
        check_max_file_bytes(self.max_file_bytes)
    }
}

/// Registers the storage `open_terminal_shared` with `backends`: its key is resolved through the
/// `SecretManager`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub(crate) fn register_backend(backends: &mut Backends) -> Result<(), RegisteredTwice> {
    backends.register::<dyn TerminalProvider, _, _>(
        "open_terminal_shared",
        |_, config: SharedStorageConfig, services| {
            let secrets = Arc::clone(service_of::<SecretManager>(services)?);
            let provider = SharedProvider::new(
                config.endpoint.clone(),
                &config.mount,
                Duration::from_secs(config.max_run_secs),
                config.max_file_bytes,
                config.destination.clone(),
                secrets,
            )
            .map_err(|e| ComponentError::InvalidConfig(e.to_string()))?;
            Ok(Arc::new(provider))
        },
    )
}

#[derive(Debug)]
pub(crate) struct SharedProvider {
    client: Arc<Client>,
    /// Absolute in the instance, without a trailing `/`.
    mount: String,
    /// The commands its workspaces were given, which run for `max_run` at
    /// most.
    commands: Arc<OpenCommands>,
    max_run: Duration,
    /// The largest file a workspace of it takes.
    max_file_bytes: u64,
    destination: Classification,
}

impl SharedProvider {
    /// The provider of a storage at `mount` in the instance at `endpoint`, whose key is resolved
    /// through `secrets`, whose commands run for `max_run` at most and whose files are of
    /// `max_file_bytes` at most; what may be put into it at most
    /// `destination`, `public` unless given - a command may send anything anywhere. `endpoint` and
    /// `mount` are as its parameters checked them (`SharedStorageConfig`).
    ///
    /// # Errors
    /// `Unavailable` for a client that cannot be made.
    pub(crate) fn new(
        endpoint: RemoteEndpoint,
        mount: &str,
        max_run: Duration,
        max_file_bytes: u64,
        destination: Option<Classification>,
        secrets: Arc<SecretManager>,
    ) -> TerminalResult<Self> {
        let mount = mount.trim_end_matches('/').to_string();
        let client = Arc::new(Client::new(endpoint, Key::Endpoint(secrets), false)?);
        Ok(Self {
            client,
            mount,
            commands: Arc::default(),
            max_run,
            max_file_bytes,
            destination: destination.unwrap_or(Classification::PUBLIC),
        })
    }

    fn base_of(&self, id: WorkspaceId) -> String {
        format!("{}/{id}", self.mount)
    }

    /// The place of workspace `id`, if it is there; a place gone is logged.
    async fn found(&self, id: WorkspaceId) -> TerminalResult<OpenPlace> {
        let place = self.place_of(id);
        match place.listing(&WorkspacePath::root()).await? {
            Some(_) => Ok(place),
            None => {
                warn!(workspace = %id, "The place of a workspace is gone from its Open Terminal");
                Err(TerminalError::Unavailable("its place is gone".to_string()))
            }
        }
    }

    fn place_of(&self, id: WorkspaceId) -> OpenPlace {
        OpenPlace {
            client: Arc::clone(&self.client),
            base: self.base_of(id),
            workspace: id,
            commands: Arc::clone(&self.commands),
            max_run: self.max_run,
        }
    }
}

#[async_trait]
impl TerminalProvider for SharedProvider {
    async fn create(&self, id: WorkspaceId) -> TerminalResult<()> {
        let place = self.base_of(id);
        let answer = self
            .client
            .send(Method::POST, &["files", "mkdir"], &[], None, Duration::ZERO, |r| {
                r.json(&PathRequest { path: &place })
            })
            .await?;
        self.client.success(answer).map(|_| ())
    }

    async fn remove(&self, id: WorkspaceId) -> TerminalResult<()> {
        // Nothing of it goes on writing into what is being removed.
        self.end_commands_of(id).await?;
        let answer = self
            .client
            .send(
                Method::DELETE,
                &["files", "delete"],
                &[("path", self.base_of(id))],
                None,
                Duration::ZERO,
                |r| r,
            )
            .await?;
        match answer.status() {
            StatusCode::NOT_FOUND => Ok(()),
            _ => self.client.success(answer).map(|_| ()),
        }
    }

    async fn terminal_for(&self, id: WorkspaceId) -> TerminalResult<Arc<dyn Terminal>> {
        let place = self.found(id).await?;
        Ok(Arc::new(OpenFiles { place, max_file_bytes: self.max_file_bytes }))
    }

    async fn shell_for(
        &self,
        id: WorkspaceId,
        scope: &str,
    ) -> TerminalResult<Option<Arc<dyn Shell>>> {
        Ok(Some(self.found(id).await?.shell(scope)))
    }

    fn has_shell(&self) -> bool {
        true
    }

    fn commands(&self) -> Vec<CommandKey> {
        self.commands.running()
    }

    async fn end_command(&self, (workspace, scope, id): &CommandKey) -> TerminalResult<()> {
        self.place_of(*workspace).shell(scope).end(id).await
    }

    fn destination(&self) -> Option<&Classification> {
        Some(&self.destination)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stand_in::{self, StandIn, KEY, MOUNT};
    use bytes::Bytes;
    use caelumora_api::content::ByteStream;
    use caelumora_api::workspace::files::TerminalReader;
    use caelumora_domain::remote::RemoteAuthConfig;
    use caelumora_domain::secret::SecretResult;
    use caelumora_domain::value::secret_ref::SecretRef;
    use caelumora_domain::workspace::CommandStatus;
    use caelumora_kernel::secret::file::FileSecretBackend;
    use caelumora_kernel::workspace::storage::DEFAULT_MAX_RUN_SECS;
    use caelumora_security::secret::SecretBackend;
    use caelumora_security::AllowAllPolicy;
    use futures::stream;
    use futures::StreamExt;
    use serde_json::json;
    use std::env;
    use std::slice;
    use uuid::Uuid;

    /// Secrets that hold the stand-in's key, and one other.
    fn secrets(key: &str) -> Arc<SecretManager> {
        #[derive(Debug)]
        struct Fixed(String);
        #[async_trait]
        impl SecretBackend for Fixed {
            async fn get_secret(&self, key: &str) -> SecretResult<Option<String>> {
                Ok((key == "OPEN_TERMINAL_API_KEY").then(|| self.0.clone()))
            }
        }
        Arc::new(SecretManager::of_test_vault(
            Arc::new(Fixed(key.to_string())),
            Arc::new(AllowAllPolicy::new()),
        ))
    }

    fn endpoint(url: &str) -> RemoteEndpoint {
        RemoteEndpoint {
            auth: Some(RemoteAuthConfig::Bearer {
                secret: SecretRef::new("test/OPEN_TERMINAL_API_KEY").unwrap(),
            }),
            ..RemoteEndpoint::new(url)
        }
    }

    const MAX_RUN: Duration = Duration::from_secs(3600);

    async fn workspace() -> (StandIn, SharedProvider, Arc<dyn Terminal>, WorkspaceId) {
        bounded(MAX_RUN).await
    }

    /// A workspace whose commands run for `max_run` at most.
    async fn bounded(
        max_run: Duration,
    ) -> (StandIn, SharedProvider, Arc<dyn Terminal>, WorkspaceId) {
        let stand_in = stand_in::start().await;
        let provider =
            SharedProvider::new(endpoint(&stand_in.url), MOUNT, max_run, 100, None, secrets(KEY))
                .unwrap();
        let id = WorkspaceId::new();
        provider.create(id).await.unwrap();
        let terminal = provider.terminal_for(id).await.unwrap();
        (stand_in, provider, terminal, id)
    }

    fn path(text: &str) -> WorkspacePath {
        WorkspacePath::parse(text).unwrap()
    }

    fn content(text: &'static str) -> ByteStream {
        Box::pin(stream::iter([Ok(Bytes::from_static(text.as_bytes()))]))
    }

    async fn text(terminal: &dyn TerminalReader, at: &str) -> String {
        let (size, stream) = terminal.read(&path(at)).await.expect(at);
        let bytes: Vec<u8> = stream
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .flat_map(|c| c.unwrap().to_vec())
            .collect();
        assert_eq!(size, bytes.len() as u64, "its size told");
        String::from_utf8(bytes).unwrap()
    }

    #[tokio::test]
    async fn files_are_written_read_listed_moved_and_deleted_as_locally() {
        let (stand_in, _, terminal, id) = workspace().await;
        assert!(
            stand_in.root.path().join(id.to_string()).is_dir(),
            "its place made under the mount"
        );
        assert_eq!(
            terminal.write(&path("docs/a.md"), content("hello")).await.unwrap(),
            5,
            "and its directory made"
        );
        assert_eq!(text(terminal.as_ref(), "docs/a.md").await, "hello");
        terminal.write(&path("docs/a.md"), content("again")).await.expect("replaced");
        assert_eq!(text(terminal.as_ref(), "docs/a.md").await, "again");

        let listed = terminal.list(&WorkspacePath::root()).await.unwrap();
        assert_eq!(
            listed.iter().map(|e| (e.name.as_str(), e.is_dir, e.size)).collect::<Vec<_>>(),
            [("docs", true, 0)]
        );
        assert!(listed[0].modified.is_some());
        assert_eq!(terminal.stat(&path("docs/a.md")).await.unwrap().size, 5);
        assert!(matches!(
            terminal.list(&path("docs/a.md")).await,
            Err(TerminalError::NotADirectory(p)) if p == "docs/a.md"
        ));
        assert!(matches!(
            terminal.list(&path("nowhere")).await,
            Err(TerminalError::NotFound(p)) if p == "nowhere"
        ));
        assert!(matches!(terminal.read(&path("docs")).await, Err(TerminalError::IsADirectory(_))));
        assert!(matches!(
            terminal.write(&path("docs"), content("x")).await,
            Err(TerminalError::IsADirectory(_))
        ));
        assert!(matches!(
            terminal.write(&path("docs/a.md/x"), content("x")).await,
            Err(TerminalError::NotADirectory(p)) if p == "docs/a.md"
        ));

        terminal
            .move_entry(&path("docs/a.md"), &path("archive/2026/a.md"))
            .await
            .expect("its directory made");
        assert!(matches!(
            terminal.stat(&path("docs/a.md")).await,
            Err(TerminalError::NotFound(p)) if p == "docs/a.md"
        ));
        terminal.write(&path("docs/b.md"), content("b")).await.unwrap();
        assert!(
            matches!(
                terminal.move_entry(&path("docs/b.md"), &path("archive/2026/a.md")).await,
                Err(TerminalError::Exists(_))
            ),
            "nothing is moved over"
        );
        assert!(matches!(
            terminal.move_entry(&path("gone"), &path("x")).await,
            Err(TerminalError::NotFound(p)) if p == "gone"
        ));

        assert!(
            matches!(terminal.delete(&path("docs")).await, Err(TerminalError::NotEmpty(_))),
            "not removed with what is in it"
        );
        assert!(stand_in.root.path().join(id.to_string()).join("docs/b.md").is_file());
        terminal.delete(&path("docs/b.md")).await.unwrap();
        terminal.delete(&path("docs")).await.expect("empty now");
        assert!(matches!(terminal.delete(&path("docs")).await, Err(TerminalError::NotFound(_))));
        assert!(
            matches!(
                terminal.delete(&WorkspacePath::root()).await,
                Err(TerminalError::InvalidPath(_))
            ),
            "not the workspace itself"
        );
        terminal.mkdir(&path("x/y")).await.unwrap();
        terminal.mkdir(&path("x/y")).await.expect("there already is no error");
        assert!(matches!(
            terminal.mkdir(&path("archive/2026/a.md")).await,
            Err(TerminalError::Exists(_))
        ));
    }

    #[tokio::test]
    async fn a_write_beyond_the_limit_sends_nothing() {
        let stand_in = stand_in::start().await;
        let provider =
            SharedProvider::new(endpoint(&stand_in.url), MOUNT, MAX_RUN, 4, None, secrets(KEY))
                .unwrap();
        let id = WorkspaceId::new();
        provider.create(id).await.unwrap();
        let terminal = provider.terminal_for(id).await.unwrap();
        terminal.write(&path("a.txt"), content("old")).await.unwrap();
        assert!(matches!(
            terminal.write(&path("a.txt"), content("far too long")).await,
            Err(TerminalError::TooLarge { limit: 4 })
        ));
        assert_eq!(text(terminal.as_ref(), "a.txt").await, "old");
    }

    #[tokio::test]
    async fn a_place_is_made_and_removed_with_everything_in_it() {
        let (stand_in, provider, terminal, id) = workspace().await;
        terminal.write(&path("a/b/c.txt"), content("c")).await.unwrap();
        provider.remove(id).await.unwrap();
        assert!(!stand_in.root.path().join(id.to_string()).exists());
        provider.remove(id).await.expect("nothing there is no error");
        assert!(matches!(provider.terminal_for(id).await, Err(TerminalError::Unavailable(_))));
    }

    #[tokio::test]
    async fn a_command_runs_in_the_workspace_with_the_instance_s_key_blanked() {
        let (stand_in, provider, _, id) = workspace().await;
        let shell =
            provider.shell_for(id, "channel-a").await.unwrap().expect("an instance has a shell");
        let started = shell.start("echo made > made.txt; printf 'line\\n'; echo \"key=$OPEN_TERMINAL_API_KEY\"; exit 3").await.unwrap();
        let state = shell.output(&started, 0, Duration::from_secs(5)).await.unwrap();
        assert_eq!((state.status, state.exit_code), (CommandStatus::Completed, Some(3)));
        assert_eq!(state.output, "line\nkey=\n", "carriage returns dropped, the key not given");
        assert!(
            stand_in.root.path().join(id.to_string()).join("made.txt").is_file(),
            "run in the workspace"
        );
        {
            let seen = stand_in.seen.lock().unwrap();
            let (cwd, env) = seen.cwd.values().next().zip(seen.env.values().next()).unwrap();
            assert_eq!(cwd, &format!("{MOUNT}/{id}"));
            assert_eq!(
                (env["TERM"].as_str(), env["CAELUMORA_WORKSPACE"].as_str()),
                ("dumb", id.to_string().as_str())
            );
        }

        let again = shell.output(&started, state.next_offset, Duration::ZERO).await.unwrap();
        assert_eq!(again.output, "", "nothing new after the offset");
        assert!(
            matches!(
                provider
                    .shell_for(id, "channel-b")
                    .await
                    .unwrap()
                    .unwrap()
                    .output(&started, 0, Duration::ZERO)
                    .await,
                Err(TerminalError::UnknownCommand(c)) if c == started
            ),
            "not seen from another channel"
        );
    }

    #[tokio::test]
    async fn a_long_command_is_followed_and_killed_with_what_it_started() {
        let (_stand_in, provider, _, place) = workspace().await;
        let shell = provider.shell_for(place, "c").await.unwrap().unwrap();
        let id = shell.start("echo begun; sleep 30 & sleep 30").await.unwrap();
        let state = shell.output(&id, 0, Duration::from_millis(300)).await.unwrap();
        assert_eq!((state.status, state.output.as_str()), (CommandStatus::Running, "begun\n"));
        let killed = shell.kill(&id, state.next_offset).await.unwrap();
        assert_eq!(killed.status, CommandStatus::Killed);
        assert!(matches!(shell.kill("nonesuch", 0).await, Err(TerminalError::UnknownCommand(_))));
    }

    #[tokio::test]
    async fn the_commands_it_started_are_listed_and_ended_when_told() {
        let (_stand_in, provider, _, id) = workspace().await;
        let shell = provider.shell_for(id, "c").await.unwrap().unwrap();
        let long = shell.start("sleep 30").await.unwrap();
        let short = shell.start("true").await.unwrap();
        shell.output(&short, 0, Duration::from_secs(5)).await.unwrap();

        let key = (id, "c".to_string(), long.clone());
        assert_eq!(provider.commands(), slice::from_ref(&key), "what may still run");
        provider.end_command(&key).await.unwrap();
        assert_eq!(
            shell.output(&long, 0, Duration::ZERO).await.unwrap().status,
            CommandStatus::Killed
        );
        assert!(provider.commands().is_empty());
        provider.end_command(&key).await.expect("one that ended is no error");
        provider
            .end_command(&(id, "c".to_string(), "nonesuch".to_string()))
            .await
            .expect("nor one not known");
    }

    #[tokio::test]
    async fn what_runs_in_a_place_is_ended_before_it_is_removed() {
        let (_stand_in, provider, _, id) = workspace().await;
        let shell = provider.shell_for(id, "c").await.unwrap().unwrap();
        let long = shell.start("sleep 30").await.unwrap();
        provider.remove(id).await.unwrap();
        assert_eq!(
            shell.output(&long, 0, Duration::ZERO).await.unwrap().status,
            CommandStatus::Killed
        );
        assert!(provider.commands().is_empty());
    }

    #[tokio::test]
    async fn the_instance_kills_a_command_that_runs_as_long_as_it_may() {
        let (_stand_in, provider, _, place) = bounded(Duration::from_millis(500)).await;
        let shell = provider.shell_for(place, "c").await.unwrap().unwrap();
        let id = shell.start("echo \"begun 'quoted'\"; sleep 37 & sleep 37").await.unwrap();
        let ended = shell.output(&id, 0, Duration::from_secs(10)).await.unwrap();
        assert_eq!(
            (ended.status, ended.output.as_str()),
            (CommandStatus::Killed, "begun 'quoted'\n"),
            "the command as written, killed"
        );
        assert!(provider.commands().is_empty(), "no longer listed");
        let left = shell.start("pgrep -c -f '[s]leep 37' || true").await.unwrap();
        assert_eq!(
            shell.output(&left, 0, Duration::from_secs(5)).await.unwrap().output.trim(),
            "0",
            "what it started went with it"
        );
    }

    #[tokio::test]
    async fn a_refused_key_and_an_instance_out_of_reach_are_told_without_the_endpoint() {
        let stand_in = stand_in::start().await;
        let refused = SharedProvider::new(
            endpoint(&stand_in.url),
            MOUNT,
            MAX_RUN,
            100,
            None,
            secrets("wrong"),
        )
        .unwrap();
        let error = refused.create(WorkspaceId::new()).await.unwrap_err();
        assert!(
            matches!(
                &error,
                TerminalError::Unavailable(why) if why.contains("refused the storage's key")
            ),
            "{error}"
        );
        let away = SharedProvider::new(
            endpoint("http://user:secret@127.0.0.1:9"),
            MOUNT,
            MAX_RUN,
            100,
            None,
            secrets(KEY),
        )
        .unwrap();
        let error = away.create(WorkspaceId::new()).await.unwrap_err().to_string();
        assert!(
            error.contains("not reached")
                && !error.contains("secret")
                && !error.contains("127.0.0.1"),
            "{error}"
        );
        let nowhere =
            SharedProvider::new(endpoint("no url"), MOUNT, MAX_RUN, 100, None, secrets(KEY))
                .unwrap();
        assert!(matches!(
            nowhere.create(WorkspaceId::new()).await,
            Err(TerminalError::Unavailable(why)) if why.contains("no URL")
        ));
        assert_eq!(refused.destination(), Some(&Classification::PUBLIC), "public unless given");
    }

    #[tokio::test]
    async fn an_error_of_the_instance_names_nothing_inside_it() {
        let (_stand_in, _, terminal, _) = workspace().await;
        terminal.write(&path("f"), content("x")).await.unwrap();
        let error = terminal.mkdir(&path("f/g")).await.unwrap_err().to_string();
        assert!(!error.contains(MOUNT) && !error.contains("/tmp"), "{error}");
    }

    /// The chain against a real instance, by hand: `CAELUMORA_OPEN_TERMINAL_URL`
    /// names it, its key is `OPEN_TERMINAL_API_KEY` in `local/secrets.json`,
    /// and the storage lies at `/tmp/caelumora-workspaces` in it - gone with
    /// the container.
    #[tokio::test]
    #[ignore = "needs a running Open Terminal"]
    async fn against_a_real_instance() {
        let url = env::var("CAELUMORA_OPEN_TERMINAL_URL").expect("CAELUMORA_OPEN_TERMINAL_URL");
        let file =
            FileSecretBackend::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../local/secrets.json"));
        let secrets =
            Arc::new(SecretManager::of_test_vault(Arc::new(file), Arc::new(AllowAllPolicy::new())));
        let provider = SharedProvider::new(
            endpoint(&url),
            "/tmp/caelumora-workspaces",
            MAX_RUN,
            100,
            None,
            secrets,
        )
        .unwrap();
        let id = WorkspaceId::new();
        provider.create(id).await.unwrap();
        let terminal = provider.terminal_for(id).await.unwrap();

        terminal.write(&path("docs/a.md"), content("hello")).await.unwrap();
        assert_eq!(text(terminal.as_ref(), "docs/a.md").await, "hello");
        assert_eq!(
            terminal
                .list(&path("docs"))
                .await
                .unwrap()
                .iter()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>(),
            ["a.md"]
        );
        assert!(matches!(
            terminal.list(&path("docs/a.md")).await,
            Err(TerminalError::NotADirectory(_))
        ));
        assert!(matches!(terminal.read(&path("docs")).await, Err(TerminalError::IsADirectory(_))));
        assert!(matches!(terminal.delete(&path("docs")).await, Err(TerminalError::NotEmpty(_))));
        terminal.move_entry(&path("docs/a.md"), &path("b/a.md")).await.unwrap();

        let scope = Uuid::new_v4().to_string();
        let shell = provider.shell_for(id, &scope).await.unwrap().unwrap();
        let started = shell
            .start("cat b/a.md; echo; echo \"key=[$OPEN_TERMINAL_API_KEY]\"; pwd; exit 3")
            .await
            .unwrap();
        let state = shell.output(&started, 0, Duration::from_secs(10)).await.unwrap();
        assert_eq!(
            (state.status, state.exit_code),
            (CommandStatus::Completed, Some(3)),
            "{state:?}"
        );
        assert_eq!(state.output, format!("hello\nkey=[]\n/tmp/caelumora-workspaces/{id}\n"));
        assert!(matches!(
            provider
                .shell_for(id, "elsewhere")
                .await
                .unwrap()
                .unwrap()
                .output(&started, 0, Duration::ZERO)
                .await,
            Err(TerminalError::UnknownCommand(_))
        ));

        let long = shell.start("echo begun; sleep 60 & sleep 60").await.unwrap();
        let running = shell.output(&long, 0, Duration::from_millis(500)).await.unwrap();
        assert_eq!((running.status, running.output.as_str()), (CommandStatus::Running, "begun\n"));
        let killed = shell.kill(&long, running.next_offset).await.unwrap();
        assert_eq!(killed.status, CommandStatus::Killed);
        let left = shell.start("pgrep -c -f '[s]leep 60' || true").await.unwrap();
        let left = shell.output(&left, 0, Duration::from_secs(10)).await.unwrap();
        assert_eq!(left.output.trim(), "0", "what it started went with it");

        provider.remove(id).await.unwrap();
        assert!(matches!(provider.terminal_for(id).await, Err(TerminalError::Unavailable(_))));
    }

    #[test]
    fn its_parameters_name_the_instance_and_where_it_has_the_storage() {
        let params = |mount: &str| json!({ "endpoint": { "url": "http://open-terminal:8000", "auth": { "type": "bearer", "secret": "test/OPEN_TERMINAL_API_KEY" } }, "mount": mount });
        let config =
            SharedStorageConfig::read(&params("/workspaces")).expect("a shared Open Terminal");
        assert_eq!(
            (
                config.endpoint.url.as_str(),
                config.mount.as_str(),
                &config.destination,
                config.max_run_secs
            ),
            ("http://open-terminal:8000", "/workspaces", &None, DEFAULT_MAX_RUN_SECS)
        );
        for mount in ["workspaces", "/a/../b"] {
            let refused = SharedStorageConfig::read(&params(mount)).unwrap_err().to_string();
            assert!(refused.contains("mount"), "{refused}");
        }
        let mut never = params("/workspaces");
        never["max_run_secs"] = json!(0);
        let refused = SharedStorageConfig::read(&never).unwrap_err().to_string();
        assert!(refused.contains("max_run_secs"), "{refused}");
        let mut nowhere = params("/workspaces");
        nowhere["endpoint"]["url"] = json!("open-terminal?key=secret");
        let refused = SharedStorageConfig::read(&nowhere).unwrap_err().to_string();
        assert!(
            refused.contains("'endpoint.url'") && !refused.contains("secret"),
            "named, without what it says: {refused}"
        );
        let without = json!({ "endpoint": { "url": "http://open-terminal:8000" } });
        assert!(SharedStorageConfig::read(&without).is_err(), "a mount is needed");
    }
}
