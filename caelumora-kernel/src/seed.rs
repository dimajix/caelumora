//! Demo data a binary puts into its stores at startup (issue 105): the files `AppConfig::seed`
//! names - a directory naming the files in it -, each holding component bundles, personalities and
//! session templates as the stores keep them (`examples/seed`), and the sections of the plugins,
//! the skills among them (issue 323). One definition for the REST server and the TUI alike
//! (`Kernel::seed`).

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::agent::Personality;
use caelumora_domain::component::ComponentBundle;
use caelumora_domain::config::{parse_yaml, unread_fields};
use caelumora_domain::store::{StoreResult, StoreResultExt, Stored};
use caelumora_domain::template::SessionTemplate;
use caelumora_domain::value::name::ScopedName;
use caelumora_factory::{Origin, Registrations};
use caelumora_security::confidentiality::ConfidentialityPolicy;
use caelumora_security::SecurityContext;
use caelumora_store::{EntityStore, EntityStores};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing::{info, warn};

/// The sections of the seed files the plugins bring, by their names, of those `collected` with the
/// plugin that brings each.
///
/// # Errors
/// `RegisteredTwice` if two plugins bring a section of one name, naming both: which of them seeded
/// it would depend on the order the plugins are listed in.
pub fn sections(
    collected: Vec<(&'static str, Arc<dyn SeedSection>)>,
) -> Result<BTreeMap<String, Arc<dyn SeedSection>>, RegisteredTwice> {
    let mut sections =
        Registrations::new(|name: &String| format!("The section '{name}' of the seed"));
    for (plugin, section) in collected {
        sections.insert(section.name().to_string(), section, Origin::Plugin(plugin))?;
    }
    Ok(sections.into_iter().collect())
}

/// The documents of one seed file. A key it does not know is a section of
/// a plugin's; one that no plugin brings is an error when it is seeded.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Seed {
    /// Component bundles (issues 270, 455), which the personalities
    /// include by `kind: ref` - what every agent of a kind shares.
    pub component_bundles: Vec<ComponentBundle>,
    pub personalities: Vec<SeedPersonality>,
    pub session_templates: Vec<SessionTemplate>,
    /// The sections of the plugins, by name, as they were written: each
    /// seeded by the plugin that brings it (`SeedSection`).
    #[serde(flatten)]
    pub plugins: BTreeMap<String, Value>,
}

/// A section of the seed files a plugin of the platform brings, which the kernel collects: what it
/// seeds of its kinds.
#[async_trait]
pub trait SeedSection: Debug + Send + Sync {
    /// Its name, the key it is written under in the seed files.
    fn name(&self) -> &str;

    /// Puts what `section` holds into the plugin's stores as the system,
    /// each document whose id they do not have yet (`create_unless_taken`) -
    /// so that seeding again changes nothing, and a document changed or
    /// deleted in the store stays as it is.
    ///
    /// # Errors
    /// If `section` is not what the plugin seeds; whatever the stores
    /// report. What was stored before stays.
    async fn seed(&self, section: Value) -> Result<()>;
}

/// A personality as a seed writes it: as the store keeps it, but with the
/// roles its agents are limited to named by their names - written by hand
/// (issue 23) -, resolved to their ids when it is applied.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeedPersonality {
    #[serde(default)]
    roles: Option<Vec<String>>,
    #[serde(flatten)]
    pub personality: Personality,
}

impl SeedPersonality {
    /// The personality, its roles resolved by the roles `confidentiality`
    /// is configured with.
    ///
    /// # Errors
    /// If a role it names is not configured.
    fn resolved(&self, confidentiality: &dyn ConfidentialityPolicy) -> Result<Personality> {
        let roles = self
            .roles
            .as_ref()
            .map(|names| {
                names
                    .iter()
                    .map(|name| {
                        confidentiality
                            .roles()
                            .and_then(|roles| roles.id_of(name).ok())
                            .with_context(|| {
                                format!(
                        "personality {} names the role '{name}', which is not configured",
                        self.personality.name
                    )
                            })
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?;
        Ok(Personality { roles, ..self.personality.clone() })
    }
}

impl Seed {
    /// Reads the seed file at `path`, and logs the fields its documents write that they do not
    /// keep (`unread`) - mistyped most likely, since a field nothing reads changes nothing.
    ///
    /// # Errors
    /// If the file cannot be read or is no seed; the error names the file
    /// and, for a malformed one, the line.
    pub fn read(path: &Path) -> Result<Self> {
        let content = fs::read_to_string(path)
            .with_context(|| format!("Cannot read the seed file {}", path.display()))?;
        let parsed = || format!("Cannot parse the seed file {}", path.display());
        let seed: Self = parse_yaml(&content).with_context(parsed)?;
        let written: Value = parse_yaml(&content).with_context(parsed)?;
        for unread in seed.unread(&written) {
            warn!("The seed file {} writes fields not read, of {unread}", path.display());
        }
        Ok(seed)
    }

    /// The documents of `written`, the seed as it was written, with fields that the documents
    /// read from it do not keep, as `unread_in` tells them; the sections of the plugins are their
    /// plugins'.
    fn unread(&self, written: &Value) -> Vec<String> {
        let section = |name: &str| written.get(name);
        let bundles = &self.component_bundles;
        let mut told =
            unread_in("component bundle", section("component_bundles"), bundles, |b| &b.name);
        let templates = &self.session_templates;
        told.extend(unread_in("session template", section("session_templates"), templates, |t| {
            &t.name
        }));
        told.extend(unread_in("personality", section("personalities"), &self.personalities, |p| {
            &p.personality.name
        }));
        told
    }

    /// Puts every document into `stores` whose id they do not have yet (`create_unless_taken`) - so
    /// that seeding again changes nothing, and a document changed or deleted in the store stays as
    /// it is. Stored as the system: the seed belongs to it, every user may use it and only the
    /// system may change it. The roles it names are resolved by the roles `confidentiality` is
    /// configured with (issue 23). The sections of the plugins are seeded last, each by the
    /// `SeedSection` of `sections` that brings it.
    ///
    /// # Errors
    /// A section no plugin brings, before anything is stored; a role that
    /// is not configured; whatever the stores report. What was stored
    /// before stays.
    pub async fn apply(
        &self,
        stores: &EntityStores,
        confidentiality: &dyn ConfidentialityPolicy,
        sections: &BTreeMap<String, Arc<dyn SeedSection>>,
    ) -> Result<()> {
        if let Some(name) = self.plugins.keys().find(|name| !sections.contains_key(*name)) {
            bail!("The seed has a section '{name}' that no plugin brings");
        }
        for bundle in &self.component_bundles {
            let mut bundle = bundle.clone();
            if create_unless_taken(stores.component_bundles.as_ref(), &mut bundle).await? {
                info!("Seeded component bundle {} ({})", bundle.name, bundle.id);
            }
        }
        for seeded in &self.personalities {
            let mut personality = seeded.resolved(confidentiality)?;
            if create_unless_taken(stores.personalities.as_ref(), &mut personality).await? {
                info!("Seeded personality {} ({})", personality.name, personality.id);
            }
        }
        for template in &self.session_templates {
            let mut template = template.clone();
            if create_unless_taken(stores.session_templates.as_ref(), &mut template).await? {
                info!("Seeded session template {} ({})", template.name, template.id);
            }
        }
        for (name, section) in &self.plugins {
            if let Some(seeder) = sections.get(name) {
                seeder
                    .seed(section.clone())
                    .await
                    .with_context(|| format!("Cannot seed the section '{name}'"))?;
            }
        }
        Ok(())
    }
}

/// The documents of a section of the seed, `written` as it was written, whose fields the documents
/// read from it, `read` in its order, do not keep (`unread_fields`) - mistyped most likely, since a
/// field nothing reads changes nothing -, each told as the `kind`, its name and those fields: for
/// a `SeedSection` to log, as `Seed::read` logs those of its own sections.
pub fn unread_in<T: Serialize>(
    kind: &str,
    written: Option<&Value>,
    read: &[T],
    name: impl Fn(&T) -> &ScopedName,
) -> Vec<String> {
    let written = written.and_then(Value::as_array).into_iter().flatten();
    let unread =
        written.zip(read).map(|(written, read)| (name(read), unread_fields(written, read)));
    unread
        .filter(|(_, fields)| !fields.is_empty())
        .map(|(name, fields)| format!("the {kind} {name}: {}", fields.join(", ")))
        .collect()
}

/// Creates `value` in `store` as the system unless its id is taken - also by one marked deleted,
/// which was deleted on purpose and stays so (issue 457); a purge frees the id, and the next seed
/// brings it back. Whether it was created. The store's `create` alone is asked, so that two that
/// seed at once do not both create it - as far as the store's `create` is atomic, as the memory
/// store's and Postgres' are.
///
/// # Errors
/// Whatever the store reports but a taken id - also a name another has (`StoreError::NameTaken`).
pub async fn create_unless_taken<T: Stored>(
    store: &dyn EntityStore<T>,
    value: &mut T,
) -> StoreResult<bool> {
    store.create(&SecurityContext::system(), value).await.created().map(|created| created.is_some())
}

/// Reads and applies the seed files `paths` name (`files`), in order, to `stores` and through the
/// plugins' `sections`, the roles they name resolved by `confidentiality`.
///
/// # Errors
/// As `files`, `Seed::read` and `Seed::apply`.
pub async fn load(
    stores: &EntityStores,
    confidentiality: &dyn ConfidentialityPolicy,
    sections: &BTreeMap<String, Arc<dyn SeedSection>>,
    paths: &[PathBuf],
) -> Result<()> {
    for path in files(paths)? {
        Seed::read(&path)?
            .apply(stores, confidentiality, sections)
            .await
            .with_context(|| format!("Cannot seed the stores from {}", path.display()))?;
    }
    Ok(())
}

/// The seed files `paths` name, in their order: a file as it is, a directory as the `.yaml` files
/// in it and in its subdirectories, ordered by their paths - what else lies there, a README say, is
/// no seed. Unlike a variant of the prompts, whose files are named after their namespaces, a seed
/// directory is searched in depth: its documents are sorted into directories of their own, one per
/// section. A link to a directory is not followed, so that one to a directory above it cannot make
/// the search endless.
///
/// # Errors
/// If a directory cannot be read.
pub fn files(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            let mut found = Vec::new();
            collect_yaml(path, &mut found)?;
            found.sort();
            files.extend(found);
        } else {
            files.push(path.clone());
        }
    }
    Ok(files)
}

/// Adds the `.yaml` files in the directory `dir` and its subdirectories to `found`.
fn collect_yaml(dir: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
    let unreadable = || format!("Cannot read the seed directory {}", dir.display());
    for entry in fs::read_dir(dir).with_context(unreadable)? {
        let entry = entry.with_context(unreadable)?;
        let path = entry.path();
        if entry.file_type().with_context(unreadable)?.is_dir() {
            collect_yaml(&path, found)?;
        } else if path.extension().is_some_and(|extension| extension == "yaml") {
            found.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::query::Query;
    use caelumora_security::confidentiality::ConfidentialityRules;
    use caelumora_security::Policies;
    use caelumora_store::Persistence;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use std::sync::Mutex;

    /// The policy of the example configuration, which knows the roles the
    /// example seed names.
    fn policy() -> Arc<dyn ConfidentialityPolicy> {
        let config =
            AppConfig::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/config.yaml"))
                .unwrap();
        Arc::new(ConfidentialityRules::configured(&config))
    }

    #[tokio::test]
    async fn a_seed_names_roles_which_are_stored_by_their_ids() {
        let seed: Seed = parse_yaml("personalities:\n- id: ff9a5e56-e5ea-43f9-9114-2098a6f417a9\n  name: limited\n  roles: [staff]\n").unwrap();
        let store = Persistence::in_memory(Policies::permitting_all());
        let stores = EntityStores::open(&store).unwrap();
        let policy = policy();
        seed.apply(&stores, policy.as_ref(), &BTreeMap::new()).await.unwrap();
        let stored = stores
            .personalities
            .list(&SecurityContext::system(), &Query::all())
            .await
            .map(|page| page.items)
            .unwrap();
        assert_eq!(
            stored[0].roles,
            Some(vec![policy.roles().unwrap().id_of("staff").unwrap()]),
            "by the id the configuration gives it"
        );
        let unknown: Seed = parse_yaml("personalities:\n- id: 1f9a5e56-e5ea-43f9-9114-2098a6f417a9\n  name: typo\n  roles: [staf]\n").unwrap();
        let error = unknown
            .apply(&stores, policy.as_ref(), &BTreeMap::new())
            .await
            .expect_err("a role not configured");
        assert!(error.to_string().contains("staf"), "{error}");
    }

    /// What a plugin was given of its section.
    #[derive(Debug, Default)]
    struct Given(Mutex<Vec<Value>>);

    #[async_trait]
    impl SeedSection for Given {
        fn name(&self) -> &str {
            "notes"
        }

        async fn seed(&self, section: Value) -> Result<()> {
            self.0.lock().unwrap().push(section);
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_plugins_section_is_seeded_by_it_and_one_nobody_brings_is_refused_before_anything_is_stored(
    ) {
        let store = Persistence::in_memory(Policies::permitting_all());
        let stores = EntityStores::open(&store).unwrap();
        let policy = policy();
        let given = Arc::new(Given::default());
        let sections: BTreeMap<String, Arc<dyn SeedSection>> =
            [("notes".to_string(), Arc::<Given>::clone(&given) as Arc<dyn SeedSection>)].into();
        let seed: Seed = parse_yaml("notes:\n- text: remember\n").unwrap();
        seed.apply(&stores, policy.as_ref(), &sections).await.unwrap();
        assert_eq!(*given.0.lock().unwrap(), [serde_json::json!([{"text": "remember"}])]);

        let typo: Seed = parse_yaml("personalites: []\npersonalities:\n- id: 2f9a5e56-e5ea-43f9-9114-2098a6f417a9\n  name: kept-out\n").unwrap();
        let error = typo.apply(&stores, policy.as_ref(), &sections).await.expect_err("a typo");
        assert!(error.to_string().contains("'personalites'"), "{error}");
        let stored = stores
            .personalities
            .list(&SecurityContext::system(), &Query::all())
            .await
            .map(|page| page.items)
            .unwrap();
        assert!(stored.is_empty(), "nothing stored");
    }

    /// A field a document of the seed writes and does not keep is told with the document; the
    /// roles a personality names by their names are the seed's own, and kept.
    #[test]
    fn the_fields_a_seeded_document_does_not_read_are_told() {
        let yaml = "personalities:\n\
            - id: ff9a5e56-e5ea-43f9-9114-2098a6f417a9\n  name: limited\n  roles: [staff]\n\
            \x20 descripton: A typo\n\
            component_bundles:\n\
            - id: 0b6c7f0e-3d55-4a77-b0a3-5f2a1f3c9e10\n  name: shared\n  components: []\n\
            \x20 scpoe: global\n";
        let seed: Seed = parse_yaml(yaml).unwrap();
        let written: Value = parse_yaml(yaml).unwrap();

        let unread = seed.unread(&written);

        assert_eq!(
            unread,
            ["the component bundle shared: scpoe", "the personality limited: descripton"]
        );
    }

    /// A directory names the `.yaml` files in it and its subdirectories, by their paths; a file is
    /// named as it is, in its place among them.
    #[test]
    fn a_directory_names_the_yaml_files_in_it_ordered_by_their_paths() {
        let dir = tempfile::tempdir().unwrap();
        let seed = dir.path().join("seed");
        fs::create_dir_all(seed.join("personalities")).unwrap();
        for file in ["templates.yaml", "personalities/b.yaml", "personalities/a.yaml", "README.md"]
        {
            fs::write(seed.join(file), "").unwrap();
        }
        let single = dir.path().join("more.yaml");
        assert_eq!(
            files(&[single.clone(), seed.clone()]).unwrap(),
            [
                single,
                seed.join("personalities/a.yaml"),
                seed.join("personalities/b.yaml"),
                seed.join("templates.yaml"),
            ]
        );
        assert!(files(&[]).unwrap().is_empty());
    }

    /// A link to a directory is not followed: one to a directory above it would search without end.
    #[cfg(unix)]
    #[test]
    fn a_link_to_a_directory_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.yaml"), "").unwrap();
        symlink(dir.path(), dir.path().join("up")).unwrap();
        assert_eq!(files(&[dir.path().to_path_buf()]).unwrap(), [dir.path().join("a.yaml")]);
    }
}
