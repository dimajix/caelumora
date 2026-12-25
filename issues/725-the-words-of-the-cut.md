# 725 — The words of the cut: trust, role, plugin and library

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The glossary, the architecture and the crate graph still say plugin for what registers with the kernel and library for the agent side, and know no trust, so that the words mix how far code is trusted, what role it has and how a crate is bound in, and the graph shows no boundary of trust.

## The problem

The design of the service architecture (`work/2026-12-18-service-architecture.md`, section 4)
decided on 2026-12-18 how far code is trusted, what a client is and how a crate is bound in, as
three axes. The documents and parts of the code still speak the words from before the microkernel:

- [GLOSSARY.md](../docs/GLOSSARY.md) says a plugin is "registered with the kernel as it is built",
  a library "a crate of the agent side". The design says a plugin is listed in one trust and
  registers what it brings there, and a library registers nothing.
- [CRATES.md](../docs/CRATES.md) draws the crates in the boxes "Plugins", "Libraries" and "Plugin
  and library" (`scripts/crates.sh`): it shows how a crate is bound in, not which trust it lies in,
  and none of the boundaries the compiler is to hold.
- The design names the trust "circle", which the glossary already gives a thread (`Circle`); the
  code names it `Trust` (`caelumora_microkernel::Trust`).
- Two words name two concepts each: `wiring` is the glossary's for components handed to each other
  by type and the microkernel's `Wiring`; `Plugin` is the kernel's trait and the microkernel's.
  `Library` and `LibraryBuilder` name what is a plugin of the agent side. The factory's `Origin`
  (who registered something, issue [724](724-the-components-into-a-service-of-their-own.md)) has
  the variants `Kernel`, `Plugin` and `Library`, and shares its name with the domain's
  `value::origin::Origin`.

This is point 8 of epic 692, "The words of the cut".

## Why it matters

A reader learns the architecture from the glossary and the crate graph. As they stand, they teach
the two levels of before the microkernel, and a boundary of trust that is held by crates is drawn
nowhere. A new crate is placed by the words it is described in.

## Considerations

Decided with the maintainer on 2026-12-24:

- **Trust**, not circle, names how far code is trusted: the word the code has, free of the
  thread's `Circle`.
- **Library** names a crate of no particular role or trust, which others link and call and which
  registers nothing: the domain, the entity machinery, the factory.

The words, as proposed (to be settled in the work, each with its glossary entry):

| Word | What it is | Today |
|---|---|---|
| Trust | how far code is trusted - what it may link, build and name: microkernel, platform, agent side, outside; held by the compiler, by crates | design: circle; code: `Trust` |
| Role | what a client is within its trust: service, procedure, frontend, component; held by the wiring | the code has `Service` and `Frontend` |
| Reach | the clients, each a trust and a role, an interface may be handed to | holds |
| Microkernel | gives all code its trust and role, wires by type, knows no subject | holds |
| Service | one subject with a private implementation and interfaces; decides in the caller's name | holds |
| Interface | what a service offers one kind of client, with its reach | missing |
| Plugin | a crate the program lists in one trust, which registers there what it brings: services, component kinds, or both | glossary: registered with the kernel; two traits `Plugin` |
| Library | a crate of no particular role or trust, which registers nothing | glossary: a crate of the agent side; `Library` is a plugin of the agent side |
| Component | a client built per owner, offering facets, of the trust of its plugin | holds mostly |
| Frontend | what carries the program to its users, built only by the running microkernel | holds |
| Backend | one of a choice of implementations of a service, chosen by the configuration | holds |
| Program | the composition root, which lists the plugins by trust; of no trust itself | missing |
| Kernel | the service `kernel` left until issue 696 is done | glossary: where everything runs |

- **The crate graph by trust.** CRATES.md draws a box for each trust - microkernel, platform, agent
  side, outside with `caelumora-rest-api` as its wire -, within it the roles (services, frontends,
  backends, components), beside them the libraries; the programs stay in their table. The crates on
  both sides (`caelumora-skills`, `-artifacts`, `-memory`, `-notes`) stand between them until each
  is cut into a plugin of each side, as the design says. Which trust and role a crate has is data
  of the workspace, read by the graph and by the check of the dependencies alike: the table
  `[workspace.metadata.reach]` of epic 692's point 6, or `scripts/crates.sh` until then.
- **Collisions.** The glossary's `wiring` of components gets a word of its own; the factory's
  `Origin` becomes `Registrar`, its variants in the new words; the kernel's `Plugin` and `Library`
  traits and `LibraryBuilder` are renamed where the plugins become plugins of the microkernel.
- The renames in the code are steps of their own; the words and the graph come first.
- **Who registered, derived once.** The `Registrar` stays in the factory, its variants `Kernel`,
  `Platform(name)`, `AgentSide(name)` and `Test`. With its step the microkernel links the factory
  for the first time, as issue [724](724-the-components-into-a-service-of-their-own.md) decided,
  and derives the `Registrar` of what it hands a collector from the trust of its provider:
  `Wiring::collected` hands `(Registrar, Arc<I>)`. The microkernel's `Contribution`, the kernel's
  `with_origins` and `brought`, and the four lines at each of the seven collectors of backends
  (`Backends::collect`) go with it, and so does their fixed `Origin::Plugin`, true only while such
  a collector takes from the platform alone. The factory does not link the microkernel.

## Done when

- GLOSSARY.md and ARCHITECTURE.md say each word of the table once, as decided, and no document says
  plugin or library in the old sense.
- CRATES.md draws the crates by trust and role, from data the check of the dependencies reads too.
- No word names two concepts: `wiring`, `Plugin`, `Library`, `Origin`.

## History

- 2026-12-24 — Opened as point 8 of epic 692, with the decisions of *Considerations*: trust in
  place of circle, and library as a crate of no particular role or trust.
- 2026-12-24 — With step 1 of [727](727-the-kernels-plugins-into-plugins-of-the-microkernel.md),
  `LibraryComponents` is handed to the plugins of the platform too, for the kinds they bring
  (`ComponentFactories`): it is renamed with the words, beside the kernel's `Plugin` and `Library`
  traits and `LibraryBuilder` of *Collisions*.
- 2026-12-25 — Decided with the maintainer, from a finding of
  [727](727-the-kernels-plugins-into-plugins-of-the-microkernel.md): the derivation of the
  `Registrar` by the microkernel, which links the factory and not the other way round
  (*Considerations*, "Who registered, derived once").
- 2026-12-25 — The plan of the first part approved by the maintainer, in three steps: the
  `Registrar`, the names of the agent side, the words in the documents; the crate graph by trust
  follows after issue [728](728-the-subjects-on-both-sides-into-a-crate-per-boundary.md). Decided
  with it: a type of a crate of the agent side alone is named `…Plugin`, its module `plugin.rs`
  (`WebToolPlugin`, `ProgramPlugin`); in the four crates on both sides `…AgentPlugin`, its module
  `agent_plugin.rs`, its services `<subject>_agent`. `LibraryComponents` becomes
  `ComponentRegistration`. A message names a plugin of the agent side "the plugin X of the agent
  side". The features `kernel` and `library` keep their names until 728 removes them, and the key
  `libraries` of the configuration until issue [696](696-the-kernel-dissolved-into-services.md).
- 2026-12-25 — Step 1: the factory's `Origin` is the `Registrar` (`Kernel`, `Platform`,
  `AgentSide`, `Test`; `is_agent_side` for `is_library`, `Registrations::registrar_of` for
  `origin_of`), and what registers a backend names its registrar so too. The microkernel links the
  factory and hands what a service collects as `(Registrar, Arc<I>)`; `Contribution`, the kernel's
  `with_origins` and its module `backend` (`brought`) are gone, and each collector of backends hands
  `wiring.collected()` to `Backends::collect` as it is. `scripts/check-library-deps.sh` lets the
  microkernel link the factory, its checks of what a crate may link made one (`links_only`).
  Messages that named "the library X" name "the plugin X of the agent side".
- 2026-12-25 — Step 1b, a refactoring after the pattern of `ComponentRegistry`: `Backends` keeps who
  registers now, its owner as it is made (`Backends::new(owner)`), each plugin as `collect`
  registers what it brings, and keeps its factories in `Registrations`, which says once that the
  first is kept; `RegisteredTwice::new` takes the two `Registrar`s. `BackendFactories::register` and
  the helpers that register a service's own backends take no registrar. A service's own backends
  register as its plugin, so that five messages change: "registered by the content", "by the
  secrets", "by the stores", "by the users" and "by the workspaces" read "by the plugin content",
  "secrets", "stores", "users" and "workspaces"; each plugin's name is the constant of its service
  (`STORES`, `SECRETS`, `USERS`).
- 2026-12-25 — Step 2: the plugins of the agent side are named so in the Rust code. In the crates of
  the agent side alone `…Library` is `…Plugin` in a module `plugin` (`WebToolPlugin`, `A2aPlugin`,
  `ProgramPlugin`); in the four crates on both sides `…AgentPlugin` in a module `agent_plugin`,
  their services `skills_agent`, `notes_agent`, `memory_agent` and `artifacts_agent`, which a
  message naming one names so. `LibraryComponents` is `ComponentRegistration`, handed by
  `ComponentRegistry::registration`, and a parameter of that type is named `kinds`; `LIBRARY_FACETS`
  is `AGENT_SIDE_FACETS`, and `TestKernel::libraries` and the programs' lists `agent_side`. The two
  checks that keep the agent side apart, the registry's `keeps_libraries_to_their_side` and the
  kernel builder's `libraries_keep_to_their_side`, are both
  `require_agent_side_apart_from_the_kernel`, stating the rule and why it holds; the tests that
  named a library name the plugin of the agent side
  (`the_plugin_of_the_agent_side_needs_the_platforms`,
  `the_platforms_sections_are_named_before_the_agent_sides`). The comments say "plugin of the agent
  side" where they said "library". The key `libraries` of the configuration and the feature
  `library` keep their names, as decided.
- 2026-12-25 — Step 3: the words of the cut in the documents. GLOSSARY.md has an entry for each word
  of the table, `trust`, `role`, `interface` and `program` new: a `plugin` is a crate the program
  lists in one trust, which registers its services there; a `library` a crate of no trust itself,
  which registers nothing; the `agent side` the trust of what runs an agent. ARCHITECTURE.md says
  each word once, in its sections on the microkernel and the plugins. Two words are settled as the
  code has them, not as the table had them: a `role` is a service or a frontend (`Role`), not a
  procedure or a component; a `trust` is the platform or the agent side (`Trust`), the microkernel
  trusting itself and what is outside reaching only the wire, held by what the crates of each may
  link, not by the compiler. The components' `wiring` is their `graph` (`Graph`, `ComponentGraph`),
  its section in COMPONENTS.md renamed and "wired" said of them nowhere; PLUGINS.md's section on
  libraries is "What a plugin of the agent side is", "What a plugin is" opens with the new
  definition and puts the platform's part under a heading of its own, and the pattern "Kernel and
  library" is "Enforced or trusted". "Plugin of the microkernel" meaning one of the platform says
  "of the platform", in the documents and the Rust comments. No document says library in the old
  sense; the script `check-library-deps.sh`, the key `libraries` and the feature `library` keep
  their names, as decided, and the comments of the scripts say "plugin of the agent side". The pass
  over PLUGINS.md for "plugin" meaning one of the platform waits for issue 728, which cuts the
  crates on both sides. The boxes of the crate graph are titled by trust; the graph by trust and
  role stays for part 2.
- 2026-12-25 — Part 2: the crate graph by where each crate lies. `scripts/crates.sh` lists every
  crate but the programs where it lies: in the microkernel, in a trust, the platform or the agent
  side, in outside's wire (`caelumora-rest-api`), or among the libraries; `commons` stays apart. The
  microkernel and outside are no trusts. Within the platform a crate lies in a box by what it
  brings. A crate whose plugin's service offers nothing but `BackendFactories` brings backends. One
  whose service offers nothing but component kinds and texts brings components: `caelumora-decision`
  and `caelumora-subagents`. The REST server and the `-rest` crates bring routes, what the program's
  frontend is built of; the role `Frontend` only the program declares. Every other crate of the
  platform that registers something is a service, `caelumora-locks` too, which the kernel's plugin
  registers. A library is a crate that registers nothing. It lies where what it links places it:
  within a trust if it links a crate of that trust, beside the trusts otherwise. So
  `caelumora-entity`, which links the store and the policies, lies among the platform's libraries,
  and the domain, the API, the factory, the logging and each subject's domain beside the trusts.
  The glossary's entry `library` and CRATES.md say this rule. `gen-crate-graph.sh` draws a box for
  each, the platform's five within its own. It draws an arrow from the platform's box where all its
  crates have it. It refuses a crate in no list, in two, or not of the graph, and
  `scripts/tests/gen-crate-graph.sh` tests this with lists and metadata of its own. The check of
  the dependencies is `check-crate-links.sh`. It refuses a link to the agent side from every crate
  of the platform, `caelumora-entity` included. It used to refuse one only from the plugins, which
  only the programs link. PLUGINS.md says "of the platform" where a plugin means one of the
  platform alone. Where any plugin claims its section, it says that a plugin of either trust claims
  the section of its name under its trust's key. A personality lists or includes its components;
  no document or comment says it wires them. No document or comment says library in the old sense.
  The key `libraries` and `AppConfig::libraries` keep their names until issue 696.
- 2026-12-25 — Three rules that reviewers of this work found broken more than once are checked by
  tools, as the maintainer approved. `scripts/check-wrapping.sh` reads the comments of shell and awk
  scripts, TOML and the hooks too; which files the rules of prose cover and how a file's lines are
  read is decided by `scripts/prose.awk` alone. `scripts/check-module-docs.sh` refuses a first
  sentence of module docs over two lines where a change edits the first paragraph, by a mechanical
  change too; 298 of 762 modules break the rule today. `scripts/check-asides.sh` refuses a dash set
  off by spaces, an em or an en dash that a change brings into prose, but for the issues, whose form
  sets an entry of History apart by a dash. A dash's key is the dash with up to two words on each
  side. A dash whose key is in the lines the change removes was there before, so that breaking a
  paragraph anew, moving a line or renaming a word away from the dash brings none. Checked against
  the empty tree, 8,723 lines of prose outside the issues hold a dash today, and 9,492 lines of the
  issues. The rulebook's budget is 26,100 tokens, so that the table of tools needs no rule cut
  short.
- 2026-12-25 — The types by which a service offers the faces of a work are named by the face they
  implement and the work they are bound to, as the maintainer asked: `WorkSkillReader`,
  `WorkSkillWriter`, `WorkNotesReader`, `WorkNotesWriter`, `WorkMemoryReader`, `WorkMemoryWriter`,
  `WorkArtifactPublisher`, where their names were verbs (`SkillsRead`, `NotesUse`, ...).
