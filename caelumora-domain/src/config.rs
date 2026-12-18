//! What a person writes for the program, and how it is read: the configuration (`AppConfig`) and
//! its sections, YAML as the program reads it (`parse_yaml`), and the fields of what was written
//! that the value read from it does not keep (`unread_fields`).

use crate::approval::ApprovalRule;
use crate::command::default_commands;
use crate::component::ComponentConfig;
use crate::confidentiality::Compartments;
use crate::role::Roles;
use crate::security::AclEntry;
use crate::value::identifier::Identifier;
use crate::value::origin::Origin;
use crate::value::secret_ref::SecretRef;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use serde_saphyr::Options;
use std::collections::BTreeMap;
use std::fs;
use std::io::Error;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("failed to read config file: {0}")]
    Io(#[from] Error),
    #[error("failed to parse config: {0}")]
    Parse(#[from] serde_saphyr::Error),
    /// Sections that do not fit together - a role naming a compartment that
    /// is not configured, say.
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

pub type ConfigResult<T> = Result<T, ConfigError>;

/// Where the stores keep their data (issue 446): the backend of the entities and the components,
/// and that of the states, each a backend (`dyn PersistenceBackend`) - the kernel's `memory` and
/// `json`, or a plugin's.
#[derive(Debug, Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct PersistenceConfig {
    pub entity_store: BackendConfig,
    pub state_store: BackendConfig,
}

/// Without a `persistence` section, or a store of it, a store is kept in
/// memory, gone when the process ends.
impl Default for PersistenceConfig {
    fn default() -> Self {
        Self {
            entity_store: BackendConfig::new("memory", Value::Null),
            state_store: BackendConfig::new("memory", Value::Null),
        }
    }
}

/// A backend of a service (issue 324): its `type`, by which the kernel finds the factory registered
/// for it - the kernel's or a plugin's -, and its parameters, written beside the type and read by
/// that factory. A type no factory is registered for, or parameters it cannot read, are refused
/// when the kernel is built.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct BackendConfig {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(flatten)]
    pub params: Map<String, Value>,
}

impl BackendConfig {
    /// The backend of the type `kind` with `params`, an object or nothing.
    pub fn new(kind: &str, params: Value) -> Self {
        let params = match params {
            Value::Object(params) => params,
            _ => Map::new(),
        };
        Self { kind: kind.to_string(), params }
    }
}

/// The vaults of secrets (issue 310), by the names a reference names them by (`SecretRef`).
#[derive(Debug, Deserialize, Clone, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct SecretsConfig {
    pub vaults: BTreeMap<Identifier, VaultConfig>,
}

/// Without a `secrets` section, there are two vaults: `local`, the file `local/secrets.json`,
/// which falls back to `env`, the environment.
impl Default for SecretsConfig {
    fn default() -> Self {
        let local = BackendConfig::new("file", serde_json::json!({ "path": "local/secrets.json" }));
        let local =
            VaultConfig { fallback: Some(Identifier::fixed("env")), ..VaultConfig::new(local) };
        let env = VaultConfig::new(BackendConfig::new("env", Value::Null));
        let vaults = [("local", local), ("env", env)];
        Self {
            vaults: vaults
                .into_iter()
                .map(|(name, vault)| (Identifier::fixed(name), vault))
                .collect(),
        }
    }
}

/// One vault of secrets (issue 310): its backend (`dyn SecretBackend`), written beside what the
/// core reads of it, which the backend knows nothing of.
#[derive(Debug, Deserialize, Clone, PartialEq)]
pub struct VaultConfig {
    #[serde(flatten)]
    pub backend: BackendConfig,
    /// Whom the system grants the use of its secrets, by `read`; left out, nobody but the system.
    #[serde(default)]
    pub acl: Vec<AclEntry>,
    /// Where its secrets may be sent: the origins of the URLs they go to - none, only to what the
    /// server uses itself and sends nowhere -; left out, anywhere.
    #[serde(default)]
    pub origins: Option<Vec<Origin>>,
    /// The vault asked for a key this one does not have; none if left out.
    #[serde(default)]
    pub fallback: Option<Identifier>,
}

impl VaultConfig {
    /// The vault of `backend`, the system's alone, its secrets sent anywhere, without a fallback.
    pub fn new(backend: BackendConfig) -> Self {
        Self { backend, acl: Vec::new(), origins: None, fallback: None }
    }
}

/// Which policy decides what may be done to what (issue 11).
#[derive(Debug, Deserialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SecurityConfig {
    /// Owners do everything with their entities, whom an access list grants
    /// it read and use them, what belongs to the system everybody uses
    /// (`OwnershipPolicy`). The default: nothing is open unless a
    /// deployment says so.
    #[default]
    Ownership,
    /// Everything is allowed to everybody (`AllowAllPolicy`) - for
    /// tests and single-user development setups only.
    AllowAll,
}

/// The chain of user backends (`dyn UserBackend`). Without a `users` section the chain is empty and
/// nobody can authenticate: there is no default backend, because the only one that needs no setup
/// accepts everybody.
#[derive(Debug, Deserialize, Default, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct UsersConfig {
    pub backends: Vec<BackendConfig>,
}

/// How the REST server keeps a browser logged in: a signed JWT in an
/// `HttpOnly` cookie, renewed while in use (issue 10).
#[derive(Debug, Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct AuthConfig {
    /// The secret holding the JWT signing key, resolved in the system's name. Also used as the
    /// token's `kid`, so rotating the key means pointing this at a new secret. If the secret does
    /// not exist, the server generates a random key at startup - which logs everybody out on every
    /// restart.
    pub jwt_secret: SecretRef,
    /// Lifetime of a token in seconds. A token is renewed once it is past half
    /// its lifetime; a session without requests for this long ends.
    pub token_lifetime_secs: u64,
    /// Absolute limit of a login in seconds, however active the user is.
    pub max_session_secs: u64,
    /// Whether the session cookie carries `Secure`. Browsers accept `Secure`
    /// cookies on `http://localhost`, so this only needs turning off for plain
    /// HTTP on another host - which should not happen outside a test setup.
    pub secure_cookie: bool,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            jwt_secret: SecretRef::fixed("local", "CAELUMORA_JWT_SECRET"),
            token_lifetime_secs: 15 * 60,
            max_session_secs: 12 * 60 * 60,
            secure_cookie: true,
        }
    }
}

/// Where the REST server listens (issue 106).
#[derive(Debug, Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    /// Address and port, `127.0.0.1:3000` unless configured: reachable from
    /// this machine only, as long as `accept_any` may be enabled.
    pub address: SocketAddr,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self { address: SocketAddr::from(([127, 0, 0, 1], 3000)) }
    }
}

/// Format of log output.
#[derive(Debug, Deserialize, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LogFormat {
    /// Human-readable lines.
    #[default]
    Text,
    /// One JSON object per line, for log collectors.
    Json,
}

/// Where and how a binary writes its log (issue 01). Which records are
/// written is controlled by `RUST_LOG`, not here.
#[derive(Debug, Deserialize, Default, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingConfig {
    pub format: LogFormat,
    /// Log file to append to. Without one, each binary uses its own default:
    /// the REST server writes to stderr, the TUI to `tui.log` of its state
    /// directory, so the log does not interfere with its prompt.
    pub file: Option<PathBuf>,
}

/// The configuration of a binary. Every section may be left out and then takes its default. The
/// sections of the plugins lie under `plugins`, those of the libraries under `libraries` (issues
/// 323, 516); one that none claims is an error when the kernel is built, rather than ignored, so
/// that a misspelt section doesn't silently fall back to its default. A key it does not know is an
/// error when it is read, at the top as within a section.
#[derive(Debug, Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub persistence: PersistenceConfig,
    pub secrets: SecretsConfig,
    pub users: UsersConfig,
    pub auth: AuthConfig,
    pub logging: LoggingConfig,
    /// The user commands every session has (issue 28), as the components that contribute them
    /// (`ChannelCommand`, issue 583); a session template can add its own. Defaults to
    /// `default_commands`: `/help` and the command groups `participant`, `agent` and `channel`
    /// (issue 560); an empty list switches them off.
    pub commands: ComponentConfig,
    /// Components that replace the built-in default of a facet of which an
    /// agent has exactly one (issue 99) - the model it talks to (issue 130)
    /// or how it assembles the model's context, say - for every personality
    /// that does not configure its own.
    /// Empty unless configured: the built-in defaults apply.
    pub component_defaults: ComponentConfig,
    /// The access policy; `ownership` unless configured otherwise.
    pub security: SecurityConfig,
    /// The compartments of the classification (issue 133) and which may
    /// read which. Checked when the configuration is read. None unless
    /// configured: every classification is general.
    pub compartments: Compartments,
    /// The roles and the clearances each grants (issues 133, 142). Checked
    /// when the configuration is read. `None` unless configured: then
    /// clearances are not checked at all.
    pub roles: Option<Roles>,
    /// Files of demo data - personalities and session templates - put into the entity store at
    /// startup (issue 105, see `examples/seed`); a directory names the `.yaml` files in it and its
    /// subdirectories. None unless configured.
    pub seed: Vec<PathBuf>,
    /// Where the REST server listens.
    pub server: ServerConfig,
    /// What the system restricts of tool calls everywhere (issue 13).
    /// Checked when the configuration is read. None unless configured.
    pub approvals: ApprovalsConfig,
    /// Where the files of workspaces lie (issue 253). No storage unless
    /// configured: then no workspace can be made.
    pub workspaces: WorkspacesConfig,
    /// Where binary content lies - the versions of artifacts, the attachments
    /// of messages (issue 282). No storage unless configured: then nothing
    /// such can be kept.
    pub content: ContentConfig,
    /// What a message may carry besides its text (issue 282).
    pub attachments: AttachmentsConfig,
    /// The variants of the texts given to models (issue 57), each by its name and the directory of
    /// its files, one per namespace - `default` overriding the defaults for every model. Read and
    /// checked when the kernel is built (`PromptCatalogue::add_variant`). None unless configured:
    /// the texts compiled in.
    pub prompts: BTreeMap<String, PathBuf>,
    /// The sections of the plugins, by name, as they were written: each
    /// read by the plugin that claims it (issue 323).
    pub plugins: BTreeMap<String, Value>,
    /// The sections of the libraries, by name, as they were written: each
    /// read by the library that claims it (issue 516).
    pub libraries: BTreeMap<String, Value>,
}

/// The storages workspaces are made in (issue 253), each by the name a workspace refers to it with
/// and a backend (`dyn WorkspaceStorage`), which makes and reaches the place of each (issue 251,
/// part A) - how large a file a person may put into one is each storage's parameter
/// (`max_file_bytes`, issue 516).
#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default, deny_unknown_fields)]
pub struct WorkspacesConfig {
    pub storage: BTreeMap<String, BackendConfig>,
}

/// The largest file a person may put into a workspace of a storage that names none
/// (`max_file_bytes`), and into an artifact unless configured otherwise: 50 MiB.
pub const DEFAULT_MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// The storages binary content is kept in (issue 282), each by the name
/// what is kept there refers to it with and a backend (`dyn
/// ContentStorage`). Whose content goes where, and how large it may be, is
/// its owner's to configure - `plugins.artifacts.keep_in`, say.
#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ContentConfig {
    pub storage: BTreeMap<String, BackendConfig>,
}

/// What a message may carry besides its text (issue 282): how large one attachment may be, how many
/// a message carries at most, which storage of content they are kept in - needed where there are
/// several, the one there is where there is one -, how long an upload no message named yet is
/// kept, and how many bytes of them the process holds in memory for the models given them along.
#[derive(Debug, Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct AttachmentsConfig {
    pub max_bytes: u64,
    pub max_per_message: usize,
    pub keep_in: Option<String>,
    pub unclaimed_expire_secs: u64,
    pub cache_bytes: u64,
}

impl Default for AttachmentsConfig {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_FILE_BYTES,
            max_per_message: 10,
            keep_in: None,
            unclaimed_expire_secs: 3600,
            cache_bytes: 256 * 1024 * 1024,
        }
    }
}

/// The system's rules on tool calls (issue 13): each asks or denies - the
/// system is a place, and a place only restricts.
#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ApprovalsConfig {
    pub rules: Vec<ApprovalRule>,
}

// Not derived: the commands default to the built-in ones, not to none.
impl Default for AppConfig {
    fn default() -> Self {
        Self {
            persistence: PersistenceConfig::default(),
            secrets: SecretsConfig::default(),
            users: UsersConfig::default(),
            auth: AuthConfig::default(),
            logging: LoggingConfig::default(),
            commands: default_commands(),
            component_defaults: ComponentConfig::default(),
            security: SecurityConfig::default(),
            compartments: Compartments::default(),
            roles: None,
            seed: Vec::new(),
            server: ServerConfig::default(),
            approvals: ApprovalsConfig::default(),
            workspaces: WorkspacesConfig::default(),
            content: ContentConfig::default(),
            attachments: AttachmentsConfig::default(),
            prompts: BTreeMap::new(),
            plugins: BTreeMap::new(),
            libraries: BTreeMap::new(),
        }
    }
}

/// Parses a document the way the configuration is parsed, for files a
/// configuration names (e.g. `seed`). Only `true` and `false` are booleans:
/// `yes`, `no`, `on`, `off` and `y` are text, also where nothing says which
/// it should be - the parameters of a backend or the section of a plugin,
/// kept as they were written until they are read.
///
/// # Errors
/// `ConfigError::Parse` if `yaml` is not a `T`; the error names the line and
/// column, but quotes nothing of the input.
pub fn parse_yaml<T: DeserializeOwned>(yaml: &str) -> ConfigResult<T> {
    // By default the parser quotes the offending lines of the input in its
    // error, and a configuration may hold credentials. The location alone
    // is enough to find the mistake.
    let mut options = Options::default();
    options.with_snippet = false;
    options.strict_booleans = true;
    Ok(serde_saphyr::from_str_with_options(yaml, options)?)
}

/// The fields of `written`, by their paths (`components[2].fail_polcy`), that `read` - the value
/// read from it - does not keep: written for nothing, mistyped most likely. It compares `written`
/// with `read` as it is written again, field by field, into mappings both have and into lists of
/// one length; a field written empty (`null`, `false`, `0`, `""`, `[]`, `{}`) counts as kept,
/// since a value at its default may be left out when written. A field written at a default that is
/// not empty and is left out when written - `reach: everywhere` of an approval rule - is told as
/// well: what is written cannot tell it from a field nothing reads. A field of a type that reads
/// what is written otherwise than it writes it - a shorthand, another shape - is not compared, nor
/// is anything of a `read` that cannot be written.
pub fn unread_fields<T: Serialize>(written: &Value, read: &T) -> Vec<String> {
    let mut unread = Vec::new();
    if let Ok(kept) = serde_json::to_value(read) {
        collect_unread(written, &kept, "", &mut unread);
    }
    unread
}

/// Adds to `unread` the paths of the fields of `written`, found at `path`, that `kept` does not
/// have, as `unread_fields` tells them.
fn collect_unread(written: &Value, kept: &Value, path: &str, unread: &mut Vec<String>) {
    match (written, kept) {
        (Value::Object(written), Value::Object(kept)) => {
            for (key, value) in written {
                let inner = match path {
                    "" => key.clone(),
                    _ => format!("{path}.{key}"),
                };
                match kept.get(key) {
                    Some(kept) => collect_unread(value, kept, &inner, unread),
                    None if is_empty(value) => {}
                    None => unread.push(inner),
                }
            }
        }
        (Value::Array(written), Value::Array(kept)) if written.len() == kept.len() => {
            for (index, (written, kept)) in written.iter().zip(kept).enumerate() {
                collect_unread(written, kept, &format!("{path}[{index}]"), unread);
            }
        }
        _ => {}
    }
}

/// Whether `value` is written empty, as a value at its default may be.
fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(set) => !set,
        Value::Number(number) => number.as_f64() == Some(0.0),
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
    }
}

impl AppConfig {
    /// Reads and parses the configuration file at `path`.
    ///
    /// # Errors
    /// `ConfigError::Io` if the file cannot be read, `ConfigError::Parse` if
    /// it is not a valid configuration.
    pub fn load(path: impl AsRef<Path>) -> ConfigResult<Self> {
        let content = fs::read_to_string(path)?;
        Self::from_yaml(&content)
    }

    /// Parses a configuration from YAML text.
    ///
    /// # Errors
    /// `ConfigError::Parse` if `yaml` is not a valid configuration; the error
    /// names the line and column.
    pub fn from_yaml(yaml: &str) -> ConfigResult<Self> {
        let config: Self = parse_yaml(yaml)?;
        config.check()?;
        Ok(config)
    }

    /// Nothing if the sections fit together: the roles grant only
    /// configured compartments. What a backend is given is checked by the
    /// backend, when it is made (issue 324).
    fn check(&self) -> ConfigResult<()> {
        if let Some(roles) = &self.roles {
            roles.check(&self.compartments).map_err(|e| ConfigError::Invalid(e.to_string()))?;
        }
        for rule in &self.approvals.rules {
            rule.check_restricting().map_err(|e| {
                ConfigError::Invalid(format!("an approval rule for `{}`: {e}", rule.matcher.tool))
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Personality;
    use crate::role::RoleId;
    use crate::security::{Grant, Subject};
    use serde_json::json;

    /// What a person mistyped is told by its path, at the top and within a component; what is
    /// written empty, a field of a free shape and what is kept are not.
    #[test]
    fn the_fields_a_value_does_not_keep_are_told_by_their_paths() {
        let written = json!({
            "id": "6f1c1b5e-58a5-4e8e-9d55-0a4d3c6c2b11",
            "name": "helper",
            "hears_during_turnz": { "from": "users" },
            "purging": false,
            "components": [
                { "id": "prompt", "kind": "system_prompt", "params": { "anything": 1 } },
                { "id": "end", "kind": "turn_end", "fail_polcy": "FailOpen" },
            ],
        });
        let read: Personality = serde_json::from_value(written.clone()).unwrap();

        let unread = unread_fields(&written, &read);

        assert_eq!(unread, ["components[1].fail_polcy", "hears_during_turnz"]);
    }

    /// A field written at a default that is not empty, which is left out when written, cannot be
    /// told from one nothing reads, and is told as well.
    #[test]
    fn a_field_written_at_a_default_that_is_not_empty_is_told_as_well() {
        #[derive(Serialize, Deserialize)]
        struct Reaching {
            #[serde(default = "everywhere", skip_serializing_if = "is_everywhere")]
            reach: String,
        }
        fn everywhere() -> String {
            "everywhere".to_string()
        }
        fn is_everywhere(reach: &str) -> bool {
            reach == "everywhere"
        }
        let written = json!({ "reach": "everywhere" });
        let read: Reaching = serde_json::from_value(written.clone()).unwrap();

        assert_eq!(unread_fields(&written, &read), ["reach"]);
    }

    #[test]
    fn a_store_backend_is_named_by_its_type() {
        let yaml = r#"
persistence:
  entity_store:
    type: json
    path: "local/entity_store"
  state_store:
    type: memory
"#;
        let config = AppConfig::from_yaml(yaml).unwrap();
        assert_eq!(
            config.persistence.entity_store,
            BackendConfig::new("json", serde_json::json!({ "path": "local/entity_store" }))
        );
        assert_eq!(config.persistence.state_store, BackendConfig::new("memory", Value::Null));
    }

    #[test]
    fn a_missing_section_takes_its_default() {
        for config in [
            AppConfig::default(),
            AppConfig::from_yaml("{}").unwrap(),
            AppConfig::from_yaml("persistence: {}").unwrap(),
        ] {
            assert_eq!(config.persistence.entity_store, BackendConfig::new("memory", Value::Null));
            assert_eq!(config.persistence.state_store, BackendConfig::new("memory", Value::Null));
            assert_eq!(config.secrets, SecretsConfig::default());
            assert_eq!(
                config.auth.jwt_secret,
                SecretRef::new("local/CAELUMORA_JWT_SECRET").unwrap()
            );
            assert!(config.users.backends.is_empty(), "no user backend unless configured");
        }
    }

    #[test]
    fn a_backend_is_named_by_its_type_and_keeps_its_parameters_for_its_factory() {
        let config = AppConfig::from_yaml("workspaces:\n  storage:\n    dev:\n      type: local\n      root: x\n      shell: true\n      destination: { level: internal }\n      max_file_bytes: 1024\n").expect("a local storage");
        let expected = BackendConfig::new(
            "local",
            serde_json::json!({
                "root": "x",
                "shell": true,
                "destination": { "level": "internal" },
                "max_file_bytes": 1024,
            }),
        );
        assert_eq!(config.workspaces.storage.get("dev"), Some(&expected));
        // What the parameters are is the factory's to say, when the kernel is built: a type nobody
        // registers is no error here.
        let unknown = AppConfig::from_yaml(
            "workspaces:\n  storage:\n    main:\n      type: nfs\n      rot: z\n",
        )
        .expect("read as it is written");
        assert_eq!(
            unknown.workspaces.storage.get("main"),
            Some(&BackendConfig::new("nfs", serde_json::json!({ "rot": "z" })))
        );
        assert!(
            AppConfig::from_yaml("workspaces:\n  storage:\n    main:\n      root: x\n").is_err(),
            "a type is needed"
        );
        let none = AppConfig::from_yaml("{}\n").expect("nothing configured");
        assert!(none.workspaces.storage.is_empty(), "no storage unless configured");
        assert!(
            AppConfig::from_yaml("workspaces:\n  max_file_bytes: 1024\n").is_err(),
            "the largest file is a storage's to say"
        );
    }

    #[test]
    fn an_unknown_key_is_an_error_naming_it() {
        for yaml in
            ["persistence:\n  entity_stor:\n    type: memory\n", "auth:\n  token_lifetime: 60\n"]
        {
            let message = AppConfig::from_yaml(yaml).expect_err(yaml).to_string();
            assert!(message.contains("unknown field"), "{yaml:?} gave: {message}");
        }
        let message = AppConfig::from_yaml("secret:\n  providers: []\n").expect_err("no section");
        assert!(message.to_string().contains("unknown field"), "at the top too: {message}");
        // A section of a plugin or a library is theirs, refused by the kernel if none claims it.
        let config =
            AppConfig::from_yaml("plugins:\n  secret: {}\nlibraries:\n  vault: {}\n").unwrap();
        assert_eq!(config.plugins.get("secret"), Some(&serde_json::json!({})));
        assert_eq!(config.libraries.get("vault"), Some(&serde_json::json!({})));
    }

    #[test]
    fn the_example_config_loads() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/config.yaml");
        let config = AppConfig::load(path).expect("examples/config.yaml is a valid configuration");
        assert_eq!(config.persistence.entity_store.kind, "json");
        assert_eq!(
            config.seed,
            [PathBuf::from("examples/seed")],
            "the example seeds the demo data"
        );
    }

    #[test]
    fn the_default_vaults_are_local_falling_back_to_env() {
        let vaults = SecretsConfig::default().vaults;
        let names: Vec<_> = vaults.keys().map(|name| Identifier::new(name).unwrap()).collect();
        assert_eq!(names, [Identifier::new("env").unwrap(), Identifier::new("local").unwrap()]);
        assert_eq!(vaults["local"].fallback, Some(Identifier::new("env").unwrap()));
        assert_eq!(vaults["env"].fallback, None);
    }

    #[test]
    fn test_load_config_secrets() {
        let yaml = r#"
secrets:
  vaults:
    team:
      type: file
      path: "local/team.json"
      acl: [{ subject: everyone, grant: read }]
      origins: ["https://api.tavily.com"]
      fallback: env
    env:
      type: env
"#;
        let config = AppConfig::from_yaml(yaml).unwrap();
        let team = &config.secrets.vaults["team"];
        let file = BackendConfig::new("file", serde_json::json!({ "path": "local/team.json" }));
        assert_eq!(team.backend, file, "the fallback is no parameter of the backend");
        assert_eq!(team.fallback.as_ref().map(Identifier::as_str), Some("env"));
        let granted = [AclEntry { subject: Subject::Everyone, grant: Grant::Read }];
        assert_eq!(team.acl, granted, "granted as an entity is");
        let tavily = Origin::new("https://api.tavily.com").unwrap();
        assert_eq!(team.origins, Some(vec![tavily]));
        assert_eq!(config.secrets.vaults["env"].origins, None, "anywhere");
        let with_url = "secrets:\n  vaults:\n    team:\n      type: env\n      origins: [\"https://api.tavily.com/search\"]\n";
        assert!(AppConfig::from_yaml(with_url).is_err(), "an origin, not a URL");
        assert_eq!(
            config.secrets.vaults["env"],
            VaultConfig::new(BackendConfig::new("env", Value::Null))
        );
        assert!(
            AppConfig::from_yaml("secrets:\n  vaults:\n    Team:\n      type: env\n").is_err(),
            "a vault is named by an identifier"
        );
    }

    #[test]
    fn test_load_config_users() {
        let yaml = r#"
users:
  backends:
    - type: accept_any
"#;
        let config = AppConfig::from_yaml(yaml).unwrap();
        assert_eq!(config.users.backends, [BackendConfig::new("accept_any", Value::Null)]);
    }

    #[test]
    fn test_load_config_logging() {
        let config = AppConfig::from_yaml("persistence: {}").unwrap();
        assert_eq!(config.logging.format, LogFormat::Text);
        assert!(config.logging.file.is_none());

        let yaml = r#"
logging:
  format: json
  file: "local/server.log"
"#;
        let config = AppConfig::from_yaml(yaml).unwrap();
        assert_eq!(config.logging.format, LogFormat::Json);
        assert_eq!(config.logging.file, Some(PathBuf::from("local/server.log")));
    }

    #[test]
    fn test_load_config_auth_defaults_and_overrides() {
        let config = AppConfig::from_yaml("persistence: {}").unwrap();
        assert_eq!(config.auth.token_lifetime_secs, 900);
        assert!(config.auth.secure_cookie);

        let yaml = r#"
auth:
  jwt_secret: "local/OTHER_KEY"
  token_lifetime_secs: 60
"#;
        let config = AppConfig::from_yaml(yaml).unwrap();
        assert_eq!(config.auth.jwt_secret.as_str(), "local/OTHER_KEY");
        assert_eq!(config.auth.token_lifetime_secs, 60);
        assert_eq!(config.auth.max_session_secs, 12 * 60 * 60, "unset fields keep their defaults");
    }

    #[test]
    fn only_true_and_false_are_booleans() {
        let config = AppConfig::from_yaml("workspaces:\n  storage:\n    main:\n      type: local\n      root: no\n      image: y\n      shell: true\n").unwrap();
        let params = &config.workspaces.storage["main"].params;
        assert_eq!(
            (params["root"].as_str(), params["image"].as_str(), params["shell"].as_bool()),
            (Some("no"), Some("y"), Some(true)),
            "kept as text, read as written"
        );
        assert!(
            AppConfig::from_yaml("auth:\n  secure_cookie: off\n").is_err(),
            "no boolean where one is needed"
        );
        assert!(
            !AppConfig::from_yaml("auth:\n  secure_cookie: false\n").unwrap().auth.secure_cookie
        );
    }

    #[test]
    fn a_malformed_config_names_the_location_but_not_the_content() {
        // The marker is a value: keys are named in errors about unknown
        // fields, but what a key holds may be a credential.
        let yaml = "auth:\n  jwt_secret: [secret_value_xyz, unclosed\n";
        let err = AppConfig::from_yaml(yaml).expect_err("unclosed flow sequence must not parse");
        let message = err.to_string();
        assert!(message.contains("line"), "error should name the line: {message}");
        assert!(!message.contains("secret_value_xyz"), "error must not quote the input: {message}");
    }

    #[test]
    fn the_commands_default_to_the_builtin_ones_and_can_be_switched_off() {
        let expected = default_commands().component_nodes.len();
        assert_eq!(AppConfig::default().commands.component_nodes.len(), expected);
        assert_eq!(
            AppConfig::from_yaml("persistence: {}").unwrap().commands.component_nodes.len(),
            expected
        );

        let config = AppConfig::from_yaml("commands: []\n").unwrap();
        assert!(
            config.commands.component_nodes.is_empty(),
            "an explicit empty list means no global commands"
        );
    }

    #[test]
    fn the_server_listens_on_this_machine_unless_configured() {
        assert_eq!(AppConfig::default().server.address.to_string(), "127.0.0.1:3000");
        let config = AppConfig::from_yaml("server:\n  address: \"0.0.0.0:8080\"\n").unwrap();
        assert_eq!(config.server.address.to_string(), "0.0.0.0:8080");
        assert!(
            AppConfig::from_yaml("server:\n  address: nowhere\n").is_err(),
            "an address that is none"
        );
    }

    #[test]
    fn compartments_are_checked_when_the_configuration_is_read() {
        use crate::confidentiality::Compartment;
        let config = AppConfig::from_yaml(
            "compartments:\n  - name: hr\n    reads: [finance]\n  - name: finance\n",
        )
        .unwrap();
        assert!(config
            .compartments
            .may_read(&Compartment::new("hr"), &Compartment::new("finance")));
        assert_eq!(AppConfig::default().compartments.names().count(), 0, "none unless configured");
        assert!(
            AppConfig::from_yaml("compartments:\n  - name: hr\n    reads: [payroll]\n").is_err(),
            "reads what is not configured"
        );
        assert!(
            AppConfig::from_yaml("compartments:\n  - name: hr\n    read: [finance]\n").is_err(),
            "a misspelt key"
        );
    }

    #[test]
    fn approval_rules_are_checked_when_the_configuration_is_read() {
        let config = AppConfig::from_yaml("approvals:\n  rules:\n    - matcher: { tool: shell, arguments: { command: 'rm .*' } }\n      decision: deny\n    - matcher: { tool: '*' }\n      decision: ask\n").unwrap();
        assert_eq!(config.approvals.rules.len(), 2);
        assert!(AppConfig::default().approvals.rules.is_empty(), "none unless configured");
        assert!(
            matches!(
                AppConfig::from_yaml(
                    "approvals:\n  rules:\n    - matcher: { tool: shell }\n      decision: allow\n"
                ),
                Err(ConfigError::Invalid(_))
            ),
            "the system does not allow"
        );
        assert!(matches!(AppConfig::from_yaml("approvals:\n  rules:\n    - matcher: { tool: shell, arguments: { command: '(' } }\n      decision: deny\n"), Err(ConfigError::Invalid(_))), "a pattern that cannot be matched");
        assert!(AppConfig::from_yaml("approvals:\n  rule: []\n").is_err(), "a misspelt key");
    }

    #[test]
    fn roles_are_checked_against_the_compartments() {
        let compartments = "compartments:\n  - name: hr\n";
        let hr = RoleId::new();
        let roles = format!("roles:\n  - id: {hr}\n    name: hr\n    clearances:\n      - {{ level: confidential, compartment: hr }}\n");
        let config = AppConfig::from_yaml(&format!("{compartments}{roles}")).unwrap();
        assert_eq!(
            config.roles.as_ref().map(|r| r.id_of("hr")),
            Some(Ok(hr)),
            "named, kept by its id"
        );
        assert!(
            AppConfig::default().roles.is_none(),
            "none unless configured: clearances are not checked"
        );

        let typo = format!("roles:\n  - id: {hr}\n    name: hr\n    clearances:\n      - {{ level: confidential, compartment: hrr }}\n");
        assert!(
            matches!(
                AppConfig::from_yaml(&format!("{compartments}{typo}")),
                Err(ConfigError::Invalid(_))
            ),
            "a compartment not configured"
        );
        assert!(
            AppConfig::from_yaml(&format!("{compartments}roles:\n  - name: hr\n")).is_err(),
            "a role without an id"
        );
    }

    #[test]
    fn the_security_policy_defaults_to_ownership() {
        assert_eq!(AppConfig::default().security, SecurityConfig::Ownership);
        assert_eq!(
            AppConfig::from_yaml("persistence: {}").unwrap().security,
            SecurityConfig::Ownership
        );
        assert_eq!(
            AppConfig::from_yaml("security:\n  type: allow_all\n").unwrap().security,
            SecurityConfig::AllowAll
        );
    }
}
