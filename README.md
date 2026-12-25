# Caelumora

Caelumora is a flexible and extensible multi-agent system framework designed for building sophisticated agentic workflows. It leverages an actor-based communication model to manage interactions between human users and AI agents across various channels and sessions.

## Core Features

- **Multi-Agent Orchestration**: Coordinate multiple agents within shared communication channels.
- **Actor-Based Architecture**: Robust event-driven communication using a session/channel/actor model.
- **Pluggable Components**: Easily extend agent capabilities (perception, planning, execution) through a trait-based component system.
- **External Agents**: Seat agents that run elsewhere in a channel beside your own, reached over the Agent2Agent protocol (A2A 1.0), and limit what they are shown by roles.
- **Flexible Interfaces**: Support for REST API, TUI, and local client integrations.
- **Tiered Storage**: Clear separation between static templates and dynamic session state.

## Project Structure

The project is organized as a Rust workspace with the following crates:

- **`caelumora-factory`**: What makes a backend or a component of its configuration: their
  parameters, the backends of a service, and the kinds, registry, plan and graph of components.
- **`caelumora-commons`**: Small generic functions that know no subject of Caelumora, each used
  by several crates.
- **`caelumora-domain`**: Core domain entities and data structures.
- **`caelumora-security`**: Who may do what and what may flow where: the security context, the
  policies and the service `policies` that makes them.
- **`caelumora-secrets`**: The secrets of a process: its vaults, each over a backend, the
  `SecretManager`, which asks the access policy before it reads one, and the service `secrets`
  that makes them.
- **`caelumora-store`**: The stores of the entities, the states, the histories and the transcripts.
- **`caelumora-users`**: The users: the sources of their identities, the verification of their
  credentials, their controllers and the service `users` that makes their manager.
- **`caelumora-groups`**: The groups: the teams users make, the groups of the participants of
  sessions, channels and projects, and the service `groups` that makes their manager.
- **`caelumora-agents`**: The platform's agents as entities, with their personalities, and the
  service `agents` that makes their manager.
- **`caelumora-projects`**: The projects, which hold the results of sessions, as entities, a
  session's own project among them, and the service `projects` that makes their manager.
- **`caelumora-templates`**: The service `templates`, which makes the lifecycle of the session
  templates, what sessions are started of.
- **`caelumora-components`**: The service `components`, which makes the builder of the components
  of a configuration and the lifecycle of the component bundles a `ref` names.
- **`caelumora-workspaces`**: The workspaces, the places where files lie and processes run: their
  manager, controllers and storages, and the service `workspaces` that makes their manager.
- **`caelumora-content`**: Where binary content lies: the storages of content, their backend
  `local`, and the service `content` that makes the storages the configuration names.
- **`caelumora-entity`**: The machinery every kind of entity is built on: its lifecycle, the
  writing of its document and the controllers an instance shares.
- **`caelumora-microkernel`**: Makes the services of a program of each other, by type and by
  reach, and opens them.
- **`caelumora-events`**: The event bus: changes of entities, announced to whoever follows them and
  may read them.
- **`caelumora-locks`**: What keeps procedures apart: the executor that carries one out while it
  holds the objects it locks, and the leases of sessions against the other processes.
- **`caelumora-kernel`**: The execution engine: sessions, channels, event routing and the views.
- **`caelumora-procedures`**: The procedures across services: a session made of a template, moved
  into a project, given a workspace or rid of it.
- **`caelumora-api`**: The kernel's API: what a plugin of the agent side is given and declares.
- **`caelumora-agent-body`**: What every agent is in a channel: its body, its state there and
  its prompt parts.
- **`caelumora-agent-internal`**: An agent whose model runs here: its cognitive cycle and tools;
  the model it talks to is offered by the plugin `caelumora-model`.
- **`caelumora-agent-external`**: An agent that runs elsewhere, reached through a protocol such
  as A2A (`caelumora-a2a`).
- **`caelumora-rest-api`**: The request and response types of the REST interface.
- **`caelumora-rest-server`**: REST interface for interacting with the system, as a crate the
  program links.
- **`caelumora-app`**: The program: the REST interface under `/api` and the web UI.
- **`caelumora-tui`**: Terminal User Interface for Caelumora.
- **`caelumora-logging`**: The setup of the log, shared by `caelumora-app` and `caelumora-tui`.

Next to the workspace, **`caelumora-web-ui`** is the browser frontend (React, TypeScript) for the REST server.

## Documentation

- **[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)**: The design of the system, modules, and data flow, with the detailed documents in [docs/](docs/).
- **[docs/PATTERNS.md](docs/PATTERNS.md)**: The catalogue of the patterns the system is built by, and what each rules out.
- **[AGENTS.md](AGENTS.md)**: Guidelines for AI coding agents and contributors.
- **[licenses/](licenses/)**: The third-party dependencies with their licenses, [BACKEND.md](licenses/BACKEND.md) for the Rust crates and [FRONTEND.md](licenses/FRONTEND.md) for the web UI.
- **[issues/INDEX.md](issues/INDEX.md)**: Every issue, one line each, by area; [issues/OPEN.md](issues/OPEN.md) those still open. The reasoning is in `issues/<number>-<slug>.md`, how issues are kept in [issues/README.md](issues/README.md).

## Getting Started

### Prerequisites

- [Rust](https://www.rust-lang.org/) (latest stable version recommended)
- [Node.js](https://nodejs.org/) with npm, to build the web UI

### Building the Project

The program serves the web UI from its binary, so the UI is built first:

```bash
(cd caelumora-web-ui && npm ci && npm run build)
cargo build
```

`CAELUMORA_BUILD_UI=1 cargo build --release` builds the UI as part of the build. Without the UI,
`cargo build -p caelumora-app --no-default-features` builds a program that serves the API alone.

### Running Tests

```bash
cargo test
```

### Running the TUI

```bash
cargo run -p caelumora-tui
```

The TUI is a program of one person, called `caelumora`, in the directory it is started in (issue
554). Without a configuration it keeps what the person writes in `~/.config/caelumora` - skills,
personalities, bundles and templates, each a file by its name - and what it writes itself in
`~/.local/share/caelumora`, a directory per session; the directories of XDG move them. On the first
start it writes there a template `default`, the personality of its assistant and that of the
helpers the assistant hands a task to as sub-agents (`helper`). It never writes them again, so
files written before get neither the helper, nor the template's component `subagents`, nor the
assistant's operations on sub-agents (`session_operations`); an assistant written before issue 690
names the component `subagents` among its own, a component of a session now, which provides nothing
an agent asks for: the assistant is refused ("it provides CommandProvider, which nothing asks for
where it is configured") until it is changed. `caelumora-tui/defaults` holds the files, to be
compared by hand. The directory it was started in
is the workspace of its session, and its commands run there with the person's own environment;
every session of one directory lies in that directory's project. It acts for the user of the
system, or for the one `--user <name>` names, and starts a session from the template
`default`, or from the one `--template <name>` names. `--sessions` lists the sessions of the
directory, the one spoken in last first - one nobody spoke in by when it was started -; `--continue`
continues that one instead of starting a session, or starts one if there is none, and
`--resume <id>` the one whose id begins so. A session runs in one terminal at a time: one open in
another is not resumed. All three need the directory the program works in, which a configuration
given by `--config` may not name. `caelumora id <file>` prints the id a skill, a personality, a
bundle or a template is kept by, and whether its name derives it - a file renamed then loses it,
unless the id is written into it. As it starts, it tells which of these files it leaves out and
why, and which fields of them it does not read. What `~/.config/caelumora/config.yaml` says lies
over these defaults, key by key (see `docs/CONFIGURATION.md`); `--config <file>` replaces them, as
`--config examples/config.yaml --template sassy-session` does with the demo data of `examples/seed`.
The TUI writes its log to `~/.local/state/caelumora/tui.log`.

The TUI is drawn in one of two ways, chosen with `--screen` (issue 569). `full`, the default, takes
the whole window, as Claude Code does: what the channel shows above - scrolled with Page Up and
Page Down, Shift and the arrows, or the mouse wheel, and following its end again with Ctrl+End -,
the answers of agents as they stream at its end - reasoning that is an agent's owner's told by
`thinks (owner only)` (issue 630) -, a status line that tells who answers there and where they
stand, and the line typed below. Below that, set apart by a rule, a footer tells where
the user is (issue 615): the channels they take part in, and the line and the threads of the
channel talked in, a thread by the sub-agent it was delegated to, as many as fit, and the
session's name. Where the user is stands in bold, a cyan `●` marks where an agent is at work, a
yellow `!` where an approval or questions wait for the user. Shift+Tab goes to the next thread of
the channel talked in, Ctrl+Tab to the next channel - only where the terminal tells it from Tab,
as terminals that speak the kitty keyboard protocol do -, and a click on a place goes there; the
footer names the keys where they lead somewhere. A window lower than 10 rows leaves
the footer out, and so does one where what is asked needs the room. Each participant's name is
drawn in a colour of its own (issue 578) - the user's and the prompt in green, the others' in blue
and magenta, given in the order they appear and again where there are more -, wherever they say
something, call a tool or answer. A command stands out in light sky blue: the line typed and sent
where it is one, and the commands `/help` tells of; what commands answer is grey. Where
`NO_COLOR` is set and
not empty, `full` draws without colours, what is bold or dimmed kept so, as no colour is the only
mark. A tool call
stands with how it ended, headed by what its tool says it does and folded: a click on its head
unfolds it to its arguments and its result - for a command, what it printed - and folds it again,
Ctrl+O every call at once (issue 586). The line typed is edited with the keys of a shell's, as
Emacs binds them (issue 629): Ctrl or Alt with Left and Right, Alt+B and Alt+F move by word,
Alt+Backspace, Alt+D and Ctrl+Delete delete one, Ctrl+Y puts back what was deleted, Ctrl+_
undoes a change, and Alt+Enter breaks the line. Ctrl+Backspace deletes a word, and Shift+Enter
breaks the line, only where the terminal tells them from Backspace and Enter, as terminals that
speak the kitty keyboard protocol do. Up and Down move by the rows the line is drawn in, and from
its first or last row to the lines typed before, which Ctrl+P and Ctrl+N reach from any row; Home
and End, Ctrl+A, Ctrl+E, Ctrl+U and Ctrl+K act on the line between the line breaks, and Ctrl+K at
its end deletes the break. Dragging the mouse marks text, which is copied to the
clipboard and the primary selection as the button is released; with Shift held, the terminal marks
it instead. `line` writes line by line,
each line once, above the line being typed - for a screen reader, and wherever input or output is
no terminal. Both show what agents say, the tools they call and how the calls ended, and of a
channel the program opens, continues or switches to what was said in it so far - the messages
among its last 50 items. An approval pending in the channel talked in - of an agent whose calls
the user may approve -, and questions put to the user there, are asked as they come (issue 571): in `full` as a choice above the line typed - the
arrows and Enter, the number of a choice or a click on it; Esc puts it aside to type on, and takes
it up again -,
in `line` with the choices numbered, the number typed. An approval whose tool suggests the calls
alike - and which no rule of a place asks a person to decide - offers them from now on, in the
channel or in the session, as the web UI does. `/help` lists the commands of the channel
and those the terminal carries out itself: `/session list`, `/session new`, `/session resume` and
`/session delete` reach the sessions of the directory while the program runs, `/exit` ends it. A
line beginning with `!` runs the rest of it as a shell command in the directory (issue 587), as
`/workspace run` does: the command goes into the channel as the user's call as it starts, and its
output once it ended, for the agents to see; Ctrl-C ends it before, its call then answered as
interrupted, and `!!` begins a message with `!`. Ctrl-C
ends, press by press, the turns under way in the thread followed (as `/cancel` does), then the line
typed, and ends the program only at the press after a warning; in `full`, Esc ends the turns too,
where nothing is asked (issue 627).
Tab completes what is typed (issue 579): a command by its name or short form - the channel's, its
agents', the terminal's -, after an agent's command the agent, after a command its argument where
it names someone, a channel, a personality, a command, a session or a template, and a handle after
`@`. Where several remain, `full` shows them above the line typed - in a few rows, telling how many
more there are -, and in `line` a second Tab lists them all.

### Running the Program

```bash
cargo run -p caelumora-app -- --config examples/config.yaml
```

It serves the web UI at `http://127.0.0.1:3000/` and the REST API under `/api`. The server requires
a login. Users come from the backends in the config's
`users` section; without one, nobody can log in. `examples/config.yaml`
enables the `accept_any` backend for local development — it accepts any
username and password and must never be enabled on a server reachable from a
network. For real users, the `file` backend reads them, with hashed
passwords, from a YAML file (see `docs/SECURITY.md`); `examples/users.yaml`
is one to try it with, each user's password their name. Session tokens are signed with the secret `local/CAELUMORA_JWT_SECRET`
(at least 32 bytes, the key `CAELUMORA_JWT_SECRET` of `local/secrets.json` or of the environment); without it, every restart
logs everybody out.

Logging goes to stderr. Use `RUST_LOG` to select what is logged, e.g.
`RUST_LOG=info,caelumora_kernel=debug`; the `logging` section of the config
switches to JSON or to a file. At `debug`, every line concerning one message
carries the same `span_id`.

## License

Caelumora is licensed under either of

*   Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or
    <https://www.apache.org/licenses/LICENSE-2.0>)
*   MIT license ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option. The Caelumora Authors are the people named in the Git history of this repository.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
Caelumora by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without
any additional terms or conditions.

### Third-party licenses

The licenses of the third-party dependencies are listed in
[licenses/BACKEND.md](licenses/BACKEND.md) and [licenses/FRONTEND.md](licenses/FRONTEND.md). Both
are generated by `licenses/gen-licenses.py`; run it again whenever `Cargo.lock` or
`caelumora-web-ui/package-lock.json` changes. With
`--bundle`, it writes the license texts of everything that goes into the program to
`target/THIRD-PARTY-LICENSES.txt`, to be distributed with it (needs network access). With
`--sbom`, it writes a software bill of materials in CycloneDX JSON to `target/caelumora.cdx.json`.
Both need the installed packages of the web UI (`npm ci` in `caelumora-web-ui`).
