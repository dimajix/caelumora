//! The `open_terminal_shared` storage (issue 251, part A): one Open Terminal instance, started
//! outside Caelumora, that has the storage at `mount`; a workspace is the directory `<mount>/<id>`
//! there. Every workspace of the storage lies in the one instance, so a process in one reaches
//! every other: fit for a trusted team, one classification per storage.

use crate::client::{Client, Key};
use crate::terminal::{OpenFiles, OpenPlace, OpenProcesses};
use crate::wire::PathRequest;
use async_trait::async_trait;
use caelumora_api::component::service_of;
use caelumora_api::component::{ComponentError, FactoryError, FactoryResult, Params};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::workspace::files::{WorkspaceFiles, WorkspacePath};
use caelumora_api::workspace::shell::Shell;
use caelumora_api::workspace::{StorageError, StorageResult};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::remote::RemoteEndpoint;
use caelumora_domain::workspace::WorkspaceId;
use caelumora_kernel::backend::Backends;
use caelumora_kernel::workspace::storage::{
    check_max_file_bytes, check_max_run_secs, default_max_file_bytes, default_max_run_secs,
    ProcessKey, WorkspaceStorage,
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
    /// What may be put into this storage; `public` unless given - a process may send anything
    /// anywhere.
    #[serde(default)]
    destination: Option<Classification>,
    /// How long a process may run (issue 254), bounded by the instance itself: one an earlier run
    /// of Caelumora left ends then too.
    #[serde(default = "default_max_run_secs")]
    max_run_secs: u64,
    /// The largest file a person may put into a workspace of it.
    #[serde(default = "default_max_file_bytes")]
    max_file_bytes: u64,
}

impl Params for SharedStorageConfig {
    /// # Errors
    /// `InvalidParams` if `mount` is not absolute or does not stay where it says, or if
    /// `max_run_secs` is no time a process may run, or `max_file_bytes` no size a file may have.
    fn check(&self) -> FactoryResult<()> {
        let mount = &self.mount;
        if !mount.starts_with('/')
            || mount.contains('\0')
            || mount.split('/').any(|part| part == "..")
        {
            return Err(FactoryError::InvalidParams(format!(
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
    backends.register::<dyn WorkspaceStorage, _, _>(
        "open_terminal_shared",
        |_, config: SharedStorageConfig, services| {
            let secrets = Arc::clone(service_of::<SecretManager>(services)?);
            let storage = SharedStorage::new(
                config.endpoint.clone(),
                &config.mount,
                Duration::from_secs(config.max_run_secs),
                config.max_file_bytes,
                config.destination.clone(),
                secrets,
            )
            .map_err(|e| ComponentError::InvalidConfig(e.to_string()))?;
            Ok(Arc::new(storage))
        },
    )
}

#[derive(Debug)]
pub(crate) struct SharedStorage {
    client: Arc<Client>,
    /// Absolute in the instance, without a trailing `/`.
    mount: String,
    /// The processes its workspaces were given, which run for `max_run` at most.
    processes: Arc<OpenProcesses>,
    max_run: Duration,
    /// The largest file a workspace of it takes.
    max_file_bytes: u64,
    destination: Classification,
}

impl SharedStorage {
    /// The storage at `mount` in the instance at `endpoint`, whose key is resolved through
    /// `secrets`, whose processes run for `max_run` at most and whose files are of `max_file_bytes`
    /// at most; what may be put into it at most `destination`, `public` unless given - a process
    /// may send anything anywhere. `endpoint` and `mount` are as its parameters checked them
    /// (`SharedStorageConfig`).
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
    ) -> StorageResult<Self> {
        let mount = mount.trim_end_matches('/').to_string();
        let client = Arc::new(Client::new(endpoint, Key::Endpoint(secrets), false)?);
        Ok(Self {
            client,
            mount,
            processes: Arc::default(),
            max_run,
            max_file_bytes,
            destination: destination.unwrap_or(Classification::PUBLIC),
        })
    }

    fn base_of(&self, id: WorkspaceId) -> String {
        format!("{}/{id}", self.mount)
    }

    /// The place of workspace `id`, if it is there; a place gone is logged.
    async fn found(&self, id: WorkspaceId) -> StorageResult<OpenPlace> {
        let place = self.place_of(id);
        match place.listing(&WorkspacePath::root()).await? {
            Some(_) => Ok(place),
            None => {
                warn!(workspace = %id, "The place of a workspace is gone from its Open Terminal");
                Err(StorageError::Unavailable("its place is gone".to_string()))
            }
        }
    }

    fn place_of(&self, id: WorkspaceId) -> OpenPlace {
        OpenPlace {
            client: Arc::clone(&self.client),
            base: self.base_of(id),
            workspace: id,
            processes: Arc::clone(&self.processes),
            max_run: self.max_run,
        }
    }
}

#[async_trait]
impl WorkspaceStorage for SharedStorage {
    async fn create(&self, id: WorkspaceId) -> StorageResult<()> {
        let place = self.base_of(id);
        let answer = self
            .client
            .send(Method::POST, &["files", "mkdir"], &[], None, Duration::ZERO, |r| {
                r.json(&PathRequest { path: &place })
            })
            .await?;
        self.client.success(answer).map(|_| ())
    }

    async fn remove(&self, id: WorkspaceId) -> StorageResult<()> {
        // Nothing of it goes on writing into what is being removed.
        self.end_processes_of(id).await?;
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

    async fn files_for(&self, id: WorkspaceId) -> StorageResult<Arc<dyn WorkspaceFiles>> {
        let place = self.found(id).await?;
        Ok(Arc::new(OpenFiles { place, max_file_bytes: self.max_file_bytes }))
    }

    async fn shell_for(
        &self,
        id: WorkspaceId,
        scope: &str,
    ) -> StorageResult<Option<Arc<dyn Shell>>> {
        Ok(Some(self.found(id).await?.shell(scope)))
    }

    fn has_shell(&self) -> bool {
        true
    }

    fn processes(&self) -> Vec<ProcessKey> {
        self.processes.running()
    }

    async fn end_process(&self, (workspace, scope, id): &ProcessKey) -> StorageResult<()> {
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
    use caelumora_api::workspace::files::WorkspaceFilesReader;
    use caelumora_domain::remote::RemoteAuthConfig;
    use caelumora_domain::secret::SecretResult;
    use caelumora_domain::value::secret_ref::SecretRef;
    use caelumora_domain::workspace::ProcessStatus;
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

    async fn workspace() -> (StandIn, SharedStorage, Arc<dyn WorkspaceFiles>, WorkspaceId) {
        bounded(MAX_RUN).await
    }

    /// A workspace whose processes run for `max_run` at most.
    async fn bounded(
        max_run: Duration,
    ) -> (StandIn, SharedStorage, Arc<dyn WorkspaceFiles>, WorkspaceId) {
        let stand_in = stand_in::start().await;
        let storage =
            SharedStorage::new(endpoint(&stand_in.url), MOUNT, max_run, 100, None, secrets(KEY))
                .unwrap();
        let id = WorkspaceId::new();
        storage.create(id).await.unwrap();
        let files = storage.files_for(id).await.unwrap();
        (stand_in, storage, files, id)
    }

    fn path(text: &str) -> WorkspacePath {
        WorkspacePath::parse(text).unwrap()
    }

    fn content(text: &'static str) -> ByteStream {
        Box::pin(stream::iter([Ok(Bytes::from_static(text.as_bytes()))]))
    }

    async fn text(files: &dyn WorkspaceFilesReader, at: &str) -> String {
        let (size, stream) = files.read(&path(at)).await.expect(at);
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
        let (stand_in, _, files, id) = workspace().await;
        assert!(
            stand_in.root.path().join(id.to_string()).is_dir(),
            "its place made under the mount"
        );
        assert_eq!(
            files.write(&path("docs/a.md"), content("hello")).await.unwrap(),
            5,
            "and its directory made"
        );
        assert_eq!(text(files.as_ref(), "docs/a.md").await, "hello");
        files.write(&path("docs/a.md"), content("again")).await.expect("replaced");
        assert_eq!(text(files.as_ref(), "docs/a.md").await, "again");

        let listed = files.list(&WorkspacePath::root()).await.unwrap();
        assert_eq!(
            listed.iter().map(|e| (e.name.as_str(), e.is_dir, e.size)).collect::<Vec<_>>(),
            [("docs", true, 0)]
        );
        assert!(listed[0].modified.is_some());
        assert_eq!(files.stat(&path("docs/a.md")).await.unwrap().size, 5);
        assert!(matches!(
            files.list(&path("docs/a.md")).await,
            Err(StorageError::NotADirectory(p)) if p == "docs/a.md"
        ));
        assert!(matches!(
            files.list(&path("nowhere")).await,
            Err(StorageError::NotFound(p)) if p == "nowhere"
        ));
        assert!(matches!(files.read(&path("docs")).await, Err(StorageError::IsADirectory(_))));
        assert!(matches!(
            files.write(&path("docs"), content("x")).await,
            Err(StorageError::IsADirectory(_))
        ));
        assert!(matches!(
            files.write(&path("docs/a.md/x"), content("x")).await,
            Err(StorageError::NotADirectory(p)) if p == "docs/a.md"
        ));

        files
            .move_entry(&path("docs/a.md"), &path("archive/2026/a.md"))
            .await
            .expect("its directory made");
        assert!(matches!(
            files.stat(&path("docs/a.md")).await,
            Err(StorageError::NotFound(p)) if p == "docs/a.md"
        ));
        files.write(&path("docs/b.md"), content("b")).await.unwrap();
        assert!(
            matches!(
                files.move_entry(&path("docs/b.md"), &path("archive/2026/a.md")).await,
                Err(StorageError::Exists(_))
            ),
            "nothing is moved over"
        );
        assert!(matches!(
            files.move_entry(&path("gone"), &path("x")).await,
            Err(StorageError::NotFound(p)) if p == "gone"
        ));

        assert!(
            matches!(files.delete(&path("docs")).await, Err(StorageError::NotEmpty(_))),
            "not removed with what is in it"
        );
        assert!(stand_in.root.path().join(id.to_string()).join("docs/b.md").is_file());
        files.delete(&path("docs/b.md")).await.unwrap();
        files.delete(&path("docs")).await.expect("empty now");
        assert!(matches!(files.delete(&path("docs")).await, Err(StorageError::NotFound(_))));
        assert!(
            matches!(files.delete(&WorkspacePath::root()).await, Err(StorageError::InvalidPath(_))),
            "not the workspace itself"
        );
        files.mkdir(&path("x/y")).await.unwrap();
        files.mkdir(&path("x/y")).await.expect("there already is no error");
        assert!(matches!(
            files.mkdir(&path("archive/2026/a.md")).await,
            Err(StorageError::Exists(_))
        ));
    }

    #[tokio::test]
    async fn a_write_beyond_the_limit_sends_nothing() {
        let stand_in = stand_in::start().await;
        let storage =
            SharedStorage::new(endpoint(&stand_in.url), MOUNT, MAX_RUN, 4, None, secrets(KEY))
                .unwrap();
        let id = WorkspaceId::new();
        storage.create(id).await.unwrap();
        let files = storage.files_for(id).await.unwrap();
        files.write(&path("a.txt"), content("old")).await.unwrap();
        assert!(matches!(
            files.write(&path("a.txt"), content("far too long")).await,
            Err(StorageError::TooLarge { limit: 4 })
        ));
        assert_eq!(text(files.as_ref(), "a.txt").await, "old");
    }

    #[tokio::test]
    async fn a_place_is_made_and_removed_with_everything_in_it() {
        let (stand_in, storage, files, id) = workspace().await;
        files.write(&path("a/b/c.txt"), content("c")).await.unwrap();
        storage.remove(id).await.unwrap();
        assert!(!stand_in.root.path().join(id.to_string()).exists());
        storage.remove(id).await.expect("nothing there is no error");
        assert!(matches!(storage.files_for(id).await, Err(StorageError::Unavailable(_))));
    }

    #[tokio::test]
    async fn a_command_runs_in_the_workspace_with_the_instance_s_key_blanked() {
        let (stand_in, storage, _, id) = workspace().await;
        let shell =
            storage.shell_for(id, "channel-a").await.unwrap().expect("an instance has a shell");
        let started = shell.start("echo made > made.txt; printf 'line\\n'; echo \"key=$OPEN_TERMINAL_API_KEY\"; exit 3").await.unwrap();
        let state = shell.output(&started, 0, Duration::from_secs(5)).await.unwrap();
        assert_eq!((state.status, state.exit_code), (ProcessStatus::Completed, Some(3)));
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
                storage
                    .shell_for(id, "channel-b")
                    .await
                    .unwrap()
                    .unwrap()
                    .output(&started, 0, Duration::ZERO)
                    .await,
                Err(StorageError::UnknownProcess(c)) if c == started
            ),
            "not seen from another channel"
        );
    }

    #[tokio::test]
    async fn a_long_process_is_followed_and_killed_with_what_it_started() {
        let (_stand_in, storage, _, place) = workspace().await;
        let shell = storage.shell_for(place, "c").await.unwrap().unwrap();
        let id = shell.start("echo begun; sleep 30 & sleep 30").await.unwrap();
        let state = shell.output(&id, 0, Duration::from_millis(300)).await.unwrap();
        assert_eq!((state.status, state.output.as_str()), (ProcessStatus::Running, "begun\n"));
        let killed = shell.kill(&id, state.next_offset).await.unwrap();
        assert_eq!(killed.status, ProcessStatus::Killed);
        assert!(matches!(shell.kill("nonesuch", 0).await, Err(StorageError::UnknownProcess(_))));
    }

    #[tokio::test]
    async fn the_processes_it_started_are_listed_and_ended_when_told() {
        let (_stand_in, storage, _, id) = workspace().await;
        let shell = storage.shell_for(id, "c").await.unwrap().unwrap();
        let long = shell.start("sleep 30").await.unwrap();
        let short = shell.start("true").await.unwrap();
        shell.output(&short, 0, Duration::from_secs(5)).await.unwrap();

        let key = (id, "c".to_string(), long.clone());
        assert_eq!(storage.processes(), slice::from_ref(&key), "what may still run");
        storage.end_process(&key).await.unwrap();
        assert_eq!(
            shell.output(&long, 0, Duration::ZERO).await.unwrap().status,
            ProcessStatus::Killed
        );
        assert!(storage.processes().is_empty());
        storage.end_process(&key).await.expect("one that ended is no error");
        storage
            .end_process(&(id, "c".to_string(), "nonesuch".to_string()))
            .await
            .expect("nor one not known");
    }

    #[tokio::test]
    async fn what_runs_in_a_place_is_ended_before_it_is_removed() {
        let (_stand_in, storage, _, id) = workspace().await;
        let shell = storage.shell_for(id, "c").await.unwrap().unwrap();
        let long = shell.start("sleep 30").await.unwrap();
        storage.remove(id).await.unwrap();
        assert_eq!(
            shell.output(&long, 0, Duration::ZERO).await.unwrap().status,
            ProcessStatus::Killed
        );
        assert!(storage.processes().is_empty());
    }

    #[tokio::test]
    async fn the_instance_kills_a_process_that_runs_as_long_as_it_may() {
        let (_stand_in, storage, _, place) = bounded(Duration::from_millis(500)).await;
        let shell = storage.shell_for(place, "c").await.unwrap().unwrap();
        let id = shell.start("echo \"begun 'quoted'\"; sleep 37 & sleep 37").await.unwrap();
        let ended = shell.output(&id, 0, Duration::from_secs(10)).await.unwrap();
        assert_eq!(
            (ended.status, ended.output.as_str()),
            (ProcessStatus::Killed, "begun 'quoted'\n"),
            "the command as written, killed"
        );
        assert!(storage.processes().is_empty(), "no longer listed");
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
        let refused = SharedStorage::new(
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
                StorageError::Unavailable(why) if why.contains("refused the storage's key")
            ),
            "{error}"
        );
        let away = SharedStorage::new(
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
            SharedStorage::new(endpoint("no url"), MOUNT, MAX_RUN, 100, None, secrets(KEY))
                .unwrap();
        assert!(matches!(
            nowhere.create(WorkspaceId::new()).await,
            Err(StorageError::Unavailable(why)) if why.contains("no URL")
        ));
        assert_eq!(refused.destination(), Some(&Classification::PUBLIC), "public unless given");
    }

    #[tokio::test]
    async fn an_error_of_the_instance_names_nothing_inside_it() {
        let (_stand_in, _, files, _) = workspace().await;
        files.write(&path("f"), content("x")).await.unwrap();
        let error = files.mkdir(&path("f/g")).await.unwrap_err().to_string();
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
        let storage = SharedStorage::new(
            endpoint(&url),
            "/tmp/caelumora-workspaces",
            MAX_RUN,
            100,
            None,
            secrets,
        )
        .unwrap();
        let id = WorkspaceId::new();
        storage.create(id).await.unwrap();
        let files = storage.files_for(id).await.unwrap();

        files.write(&path("docs/a.md"), content("hello")).await.unwrap();
        assert_eq!(text(files.as_ref(), "docs/a.md").await, "hello");
        assert_eq!(
            files
                .list(&path("docs"))
                .await
                .unwrap()
                .iter()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>(),
            ["a.md"]
        );
        assert!(matches!(
            files.list(&path("docs/a.md")).await,
            Err(StorageError::NotADirectory(_))
        ));
        assert!(matches!(files.read(&path("docs")).await, Err(StorageError::IsADirectory(_))));
        assert!(matches!(files.delete(&path("docs")).await, Err(StorageError::NotEmpty(_))));
        files.move_entry(&path("docs/a.md"), &path("b/a.md")).await.unwrap();

        let scope = Uuid::new_v4().to_string();
        let shell = storage.shell_for(id, &scope).await.unwrap().unwrap();
        let started = shell
            .start("cat b/a.md; echo; echo \"key=[$OPEN_TERMINAL_API_KEY]\"; pwd; exit 3")
            .await
            .unwrap();
        let state = shell.output(&started, 0, Duration::from_secs(10)).await.unwrap();
        assert_eq!(
            (state.status, state.exit_code),
            (ProcessStatus::Completed, Some(3)),
            "{state:?}"
        );
        assert_eq!(state.output, format!("hello\nkey=[]\n/tmp/caelumora-workspaces/{id}\n"));
        assert!(matches!(
            storage
                .shell_for(id, "elsewhere")
                .await
                .unwrap()
                .unwrap()
                .output(&started, 0, Duration::ZERO)
                .await,
            Err(StorageError::UnknownProcess(_))
        ));

        let long = shell.start("echo begun; sleep 60 & sleep 60").await.unwrap();
        let running = shell.output(&long, 0, Duration::from_millis(500)).await.unwrap();
        assert_eq!((running.status, running.output.as_str()), (ProcessStatus::Running, "begun\n"));
        let killed = shell.kill(&long, running.next_offset).await.unwrap();
        assert_eq!(killed.status, ProcessStatus::Killed);
        let left = shell.start("pgrep -c -f '[s]leep 60' || true").await.unwrap();
        let left = shell.output(&left, 0, Duration::from_secs(10)).await.unwrap();
        assert_eq!(left.output.trim(), "0", "what it started went with it");

        storage.remove(id).await.unwrap();
        assert!(matches!(storage.files_for(id).await, Err(StorageError::Unavailable(_))));
    }

    #[test]
    fn its_parameters_name_the_instance_and_where_it_has_the_storage() {
        let params = |mount: &str| {
            json!({
                "endpoint": {
                    "url": "http://open-terminal:8000",
                    "auth": { "type": "bearer", "secret": "test/OPEN_TERMINAL_API_KEY" },
                },
                "mount": mount,
            })
        };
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
