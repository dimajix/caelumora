# 728 — The subjects on both sides into a crate per boundary

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The skills, the notes, the artifacts and the memory each keep their service, their part of the agent side, their vocabulary and their routes in one crate, apart only by features (`api`, `kernel`, `library`, `server`), so that a file does not show which side it belongs to and the trust boundary between the sides is held by a build of each side alone, not by the compiler.

## The problem

`caelumora-skills`, `caelumora-notes`, `caelumora-artifacts` and `caelumora-memory` hold both
sides of their subject in one crate. The features `api`, `kernel`, `library` and `server` decide
what is built, the modules lie side by side in `src/`, and only the `#[cfg(feature = …)]` in
`lib.rs` tells which file belongs to which side.

Features unify in a build of the workspace. The TUI asks of the skills `kernel` and `library`
alone, and gets `server` with axum in `cargo build --workspace`, because the app enables it.
Within the crate a component of the agent side can name the manager of the platform and compiles
with the default features; only the pre-commit hook's build of `library` alone refuses it, and
`scripts/crates.sh` lists the files of the library side for `check-library-deps.sh`.

The feature names are also of before the microkernel: `kernel` is the platform's side, `library`
the agent side, while issue [725](725-the-words-of-the-cut.md) gives library the meaning of a crate
that registers nothing.

## Why it matters

A reader cannot see at a glance which file belongs to which side. The trust boundary between the
platform and the agent side is held by a script and a build of each side, not by the compiler.

## Considerations

The design decided it on 2026-12-18 (`work/2026-12-18-service-architecture.md`, section 5, question
14): a subject with a part in several trusts is cut into one crate per boundary, in a directory of
the subject that Cargo takes as members by a pattern, its features removed. For the skills:

- `caelumora-skills/service/`: crate `caelumora-skills`, the platform's service (`manager`,
  `controller`, `view`, `access`, `plugin`).
- `caelumora-skills/domain/`: crate `caelumora-skills-domain`, linked by every trust: the entity,
  the API into the agent side (`SkillReader`, `SkillWriter`, `SkillError`), the wire.
- `caelumora-skills/agent/`: crate `caelumora-skills-agent`, the agent side: the component, its
  plugin, its texts.
- `caelumora-skills/rest/`: crate `caelumora-skills-rest`, a frontend: the routes.

The memory has no routes and gets three crates.

Weighed on 2026-12-25 with the maintainer, and rejected:

- **Directories of modules per feature in one crate.** They show the side of a file, but the
  boundary stays held by a script, as features unify.
- **Two crates, without the domain crate.** Both sides name the API, the entity and the wire. In
  the service's crate the agent side would link the service; in the agent side's crate the platform
  would link its runtime.
- **The routes as a feature of the service.** Routes and service share a trust, so this boundary is
  the weakest. A feature would still unify, building axum into the TUI and keeping the builds of
  each side in the hook. With their own crate no feature is left, and the rule holds without an
  exception: a crate holds a boundary.
- **The vocabulary of a subject in `caelumora-api` or the domain.** The general domain knows
  nothing of a subject that extends it.

Steps:

- The skills come first, as the pattern. Its build time, its manifests and the paths that app and
  TUI import are looked at before the other three follow, one step each.
- The service's crate keeps the subject's name (`caelumora-skills`) in the directory `service/`, as
  the design names it; `caelumora-skills-service` would match its directory. Settled in the first
  step.
- What leaves with the features: the builds of each side in `.githooks/pre-commit`, the list of
  the library side's files in `scripts/crates.sh`, and the box "Plugin and library" of the crate
  graph.
- The words left of 725 for these crates (`…Library` for their plugins of the agent side) are
  settled as they move.

## Done when

- Each of the four subjects lies in its crates, one per boundary, in a directory of its own.
- No crate of the workspace has a feature that cuts it into sides.
- The hook and `scripts/crates.sh` know no side of a crate, and the crate graph draws the four
  subjects by their crates.

## History

- 2026-12-25 — Opened under [696](696-the-subjects-into-crates-of-their-own.md), after
  [727](727-the-kernels-plugins-into-plugins-of-the-microkernel.md), with the alternatives weighed
  with the maintainer in *Considerations*.
- 2026-12-25 — The public API of `caelumora-microkernel` is kept in a snapshot beside those of
  `caelumora-api` and `caelumora-factory` (`scripts/check-public-api.sh`), as the agent side links
  it since [727](727-the-kernels-plugins-into-plugins-of-the-microkernel.md). The domain crates of
  this issue are given to the agent side too: as they come, the script's list of crates is derived
  from the rule, every crate the agent side links that is not of it, from `scripts/crates.sh`, not
  written by hand.
- 2026-12-25 — Step 1, the skills as the pattern: `caelumora-skills/` holds `service/`
  (`caelumora-skills`, the name the design gives the service, kept), `domain/`
  (`caelumora-skills-domain`), `agent/` (`caelumora-skills-agent`) and `rest/`
  (`caelumora-skills-rest`), which the workspace takes by the pattern `caelumora-skills/*`; their
  features are gone. No behaviour changes.
  - **The words of [725](725-the-words-of-the-cut.md).** The agent crate's plugin keeps the name
    `SkillsAgentPlugin`, as the plugin of the agent side of a subject on both sides is named, in its
    module `plugin`; it and the service's `SkillsPlugin` keep the plugin name and the namespace of
    the texts `skills`, the subject's, not the crate's (`skills_agent`).
  - **The orphan rule.** What the split made foreign on both sides of an impl is held by a type or a
    function of the crate that needs it, as the notes and the memory already do. The reader and the
    writer of a work are `SkillsRead` and `SkillsWrite` (`view`), each made with the views of the
    work and the manager the plugin holds, as `NotesRead` is, where the domain's traits were
    implemented on the kernel's `Views`; the writer was named for writing, as its trait is. The
    routes are `SkillsRoutes`, where `PluginRoutes` was implemented on `SkillsPlugin`, and answer a
    `SkillError` by a function (`api_error`); the component's `From<SkillError>` for `ContextError`
    and `ToolError` became functions (`context_error`, `tool_error`). The rule of REST errors says
    so: the conversion lies beside the handlers, a `From` where their crate owns the error, else a
    function.
  - **The tests.** What runs the service alone lies in the service's `tests/skills.rs`: the seed,
    deleting and restoring with a session, and writing, describing, reclassifying and reaching a
    skill. What runs the agent side lies in the agent crate's, which links the service as a
    dev-dependency, as the crates of the agent side alone link the kernel's world with
    `test-support` (`check-library-deps.sh` counts normal links alone). The test of what the reader
    of a work loads moved into the service (`view`), as it reaches the reader the plugin binds. The
    skills' 27 tests are kept.
  - **Scripts.** `scripts/crates.sh` lists the service among the plugins of the platform and the
    agent crate among those of the agent side, and its unused list of the files of the agent side is
    gone; the module map names a crate by its directory (`caelumora-skills/service`); the snapshots
    of the public API take the domain of every subject cut so (`caelumora-*/domain`), and
    `check-library-deps.sh` refuses one that links more than the domain, `caelumora-rest-api` and
    the factory.
  - **The snapshots depart from the entry before**, for the maintainer to confirm: their list is
    not derived from the links of the agent side, which would add `caelumora-domain` (about 4,500
    lines), `caelumora-rest-api` and `caelumora-commons`, but names the domain of each subject by
    its directory.
  - **The build.** An incremental build of `caelumora-app` took 16 s before the split and 15 s
    after; the TUI links no axum.
- 2026-12-25 — Step 2, the notes as the skills: `caelumora-notes/` holds `service/`
  (`caelumora-notes`: `manager`, `controller`, `view`, `command`, `plugin`), `domain/`
  (`caelumora-notes-domain`: `note`, `extension`, `wire`, with `NOTES` and `NOTES_CHANGED`),
  `agent/` (`caelumora-notes-agent`: the components, `NotesAgentPlugin` in `plugin`, the texts) and
  `rest/` (`caelumora-notes-rest`: the routes, `NotesRoutes`, where `PluginRoutes` was implemented
  on `NotesPlugin`); their features are gone. The plugin name and the namespace stay `notes`. No
  behaviour changes.
  - **The domain links `caelumora-api`**, as the maintainer decided on 2026-12-25: what an agent's
    work reaches the notes by answers in its `ViewResult` and commits by its `Committing`, and the
    domains of the memory (`Committing`) and of the artifacts (`ByteStream`, `ContentError`,
    `StorageGone`) need the same. The API links the domain and the factory alone and decides
    nothing; `check-library-deps.sh` admits it in a subject's domain beside the domain,
    `caelumora-rest-api` and the factory. The direction left open: these types move into domains of
    their own, views being a general concept on the level of the controllers.
  - **The orphan rule** asked nothing of the notes: their reader and writer were types of their own
    (`NotesRead`, `NotesUse`), the extensions of the views (`AgentNotesBoard`, `SessionAgentNotes`)
    are traits of the service, the command and the dependents of agents and channels stay in the
    service, and the routes convert no error of the notes.
  - **The tests.** The ten that run the service alone (the board, what is read entry by entry,
    private notes, purging, `/channel notes`, what a commit of a turn checks and what a turn given
    up leaves) lie in the service's `tests/notes.rs`, the four in which an agent notes or is asked
    in the agent crate's. What both share (notes stored and noted, the board, a message said and a
    note released openly, a personality with components) is the service's `testing`, behind
    `test-support`; the skills' shared helpers (`platform`, `manager`, `store`, `with_an_agent`)
    moved into the skills' `testing` alike. With the unit tests the notes' 37 tests and the skills'
    27 are kept.
  - **Visibility.** What the agent crates use alone is no longer public: the notes' components,
    the names of their tools, `NOTE_LIST_PRESENTATION`, and `NAMESPACE` and `PROMPTS` of the notes
    and the skills.
- 2026-12-25 — Step 3, the artifacts as the skills: `caelumora-artifacts/` holds `service/`
  (`caelumora-artifacts`: `manager`, `controller`, `view`, `plugin`), `domain/`
  (`caelumora-artifacts-domain`: `artifact`, `extension`, `wire`, with `ARTIFACTS`), `agent/`
  (`caelumora-artifacts-agent`: the component, `ArtifactsAgentPlugin` in `plugin`, the texts) and
  `rest/` (`caelumora-artifacts-rest`: the routes, `ArtifactsRoutes`); their features are gone. The
  plugin name and the namespace stay `artifacts`. No behaviour changes.
  - **The orphan rule.** The publisher of a work is `ArtifactsPublish` (`view`), made with the
    views of the work and the manager the plugin holds, as `SkillsWrite` is, where
    `ArtifactPublisher` was implemented on the kernel's `Views`; the plugin binds it only where a
    storage of content is configured, as before. The content of artifacts, the dependent that
    removes it as an artifact goes, is `ArtifactContents` over the storages of content (`manager`),
    where `Dependent<Artifact>` was implemented on `NamedBackends<dyn ContentStorage>`. The routes
    answer an `ArtifactError` by `api_error`, the tool by `tool_error`.
  - **The tests.** The four of the component and the two in which an agent publishes or the plugin
    of the agent side is joined alone lie in the agent crate's `tests/artifacts.rs`; the routes'
    test in the routes crate's; the tests of the two conversions beside them, as unit tests; the
    store's refusal of a version that names an agent stays with the entity, the domain linking the
    store and the policies for its tests alone. The rest runs the service alone, its worlds without
    any agent side. What they share (`platform`, `manager`, `store`, `file`, `publish`) is the
    service's `testing`. The artifacts' 32 tests are kept.
  - **Visibility.** `ArtifactViews`, which gives the module `view` the manager, is the service's
    alone. `ArtifactError::NotJoined` stays: the service's nodes reach the manager through `Views`.
  - **The routes crate links the kernel** for the views it reads by, `EntityView` and
    `ProjectView`.
  - **Documented** in [PLUGINS.md](../docs/PLUGINS.md#what-a-plugin-of-the-agent-side-is), as the
    maintainer asked: the agent as an entity has its one writer, `AgentController`, held by the
    service `agents` and by the runtime of each of its actors. The code that runs a turn holds no
    controller, only the work's faces: readers, writers handed what the turn staged, and writers
    that decide at once. A controller's setters take the caller's `SecurityContext`, and no method
    of a face takes one, so no controller reaches the agent side.
- 2026-12-25 — Step 4, the memory as the notes: `caelumora-memory/` holds `service/`
  (`caelumora-memory`: `manager`, `controller`, `view`, `plugin`), `domain/`
  (`caelumora-memory-domain`: `memory`, `extension`, with `MEMORY`) and `agent/`
  (`caelumora-memory-agent`: the component, `MemoryAgentPlugin` in `plugin`, the texts); the memory
  has no routes. Its features are gone, and with them the last crate on both sides:
  `scripts/crates.sh` lists no `both_levels`, `scripts/check-library-deps.sh` checks no side built
  with `library` alone, the pre-commit hook builds no side, and the graph draws no box "Both sides".
  The plugin name and the namespace stay `memory`. No behaviour changes. Every point of "Done when"
  holds.
  - **The orphan rule** bites nowhere: the reader and the writer of a work, `RecalledMemory` and
    `MemoryUse`, were already types of the memory's own. Their `of_work` is public, as the notes'.
  - **The tests.** The three in which an agent's model remembers lie in the agent crate's
    `tests/memory.rs`, the component's and the tools' unit tests beside them. The two of the purge
    and of the reclassification run the service alone (`tests/memory.rs` of the service), the entry
    stored as the system, where the agent remembered it before. What both read, what an agent
    remembers as it is stored (`stored`), is the service's `testing`. The memory's 28 tests are
    kept.
  - **Visibility.** The component's type, its tool names and `register` are the crate's alone.
  - **The sides apart.** What the builds of each side held, that the platform's side of the memory
    did not reach its agent side, `scripts/check-library-deps.sh` now holds for every plugin of the
    platform (`plugins` of `scripts/crates.sh`): one that links a crate of the agent side
    (`libraries`) is refused, with both named. [CRATES.md](../docs/CRATES.md#what-the-graph-keeps)
    states the rule, which only review held before.
  - **Documents.** [CRATES.md](../docs/CRATES.md), [PLUGINS.md](../docs/PLUGINS.md),
    [MEMORY.md](../docs/MEMORY.md), [COMPONENTS.md](../docs/COMPONENTS.md) and ARCHITECTURE.md name
    the memory's crates and no crate on both sides. The configuration's key `libraries:` stays until
    [696](696-the-subjects-into-crates-of-their-own.md).
