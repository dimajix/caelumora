# How the crates depend on each other

What each crate holds is in [ARCHITECTURE.md](ARCHITECTURE.md#crates); this document draws how they
depend on each other, as `Cargo.toml` declares it - the normal dependencies, those a crate is built
with. The dev-dependencies, which only its tests are built with, are left out: most plugins of the
agent side link `caelumora-kernel` there, with its feature `test-support`, to build the kernel's
world they are tested in.

## The graph

Each crate is drawn where it lies: in the microkernel, in a trust, the platform or the agent side,
in outside's wire (`caelumora-rest-api`), or among the libraries. Within the platform a crate lies
in a box by what it brings. A crate whose plugin's service offers nothing but the factories of a
backend (`BackendFactories`) brings backends; one whose service offers nothing but component kinds
and texts (`ComponentFactories`, `NamespaceTexts`) components; the REST server and the routes it
serves (`PluginRoutes`) bring routes, what the program's frontend is built of. Every other crate of
the platform that registers something is a service, whether a plugin of its own registers it or the
kernel's (`caelumora-locks`). A library is a crate that registers nothing, which others link; it
lies where what it links places it: within a trust if it links a crate of that trust, as
`caelumora-entity` links the store and the policies, beside the trusts otherwise. An arrow points
from a crate to one it depends on. A dashed arrow is a dependency that is optional, named by the
feature that brings it. `caelumora-commons`, which every crate may link, is left out. An arrow from
a box stands for an arrow from each crate in it, drawn so where every one of them has it, and from
the platform's box where every crate of the platform has it.

<!-- gen-crate-graph.sh: graph -->
```mermaid
flowchart TD
    subgraph the_microkernel["The microkernel"]
        microkernel["caelumora-microkernel"]
    end

    subgraph platform["The platform"]
        subgraph services["Services"]
            agents["caelumora-agents"]
            components["caelumora-components"]
            content["caelumora-content"]
            events["caelumora-events"]
            groups["caelumora-groups"]
            kernel["caelumora-kernel"]
            locks["caelumora-locks"]
            model["caelumora-model"]
            procedures["caelumora-procedures"]
            projects["caelumora-projects"]
            secrets["caelumora-secrets"]
            security["caelumora-security"]
            store["caelumora-store"]
            templates["caelumora-templates"]
            users["caelumora-users"]
            workspaces["caelumora-workspaces"]
            skills["caelumora-skills"]
            artifacts["caelumora-artifacts"]
            notes["caelumora-notes"]
            memory["caelumora-memory"]
        end
        subgraph backends["Backends"]
            model_ollama["caelumora-model-ollama"]
            model_comfyui["caelumora-model-comfyui"]
            model_systemone["caelumora-model-systemone"]
            open_terminal["caelumora-open-terminal"]
            store_json["caelumora-store-json"]
            store_home["caelumora-store-home"]
            store_postgres["caelumora-store-postgres"]
        end
        subgraph components["Components"]
            decision["caelumora-decision"]
            subagents["caelumora-subagents"]
        end
        subgraph routes["Routes"]
            rest_server["caelumora-rest-server"]
            skills_rest["caelumora-skills-rest"]
            artifacts_rest["caelumora-artifacts-rest"]
            notes_rest["caelumora-notes-rest"]
        end
        subgraph platform_libraries["Libraries"]
            entity["caelumora-entity"]
        end
    end

    subgraph agent_side["The agent side"]
        agent_body["caelumora-agent-body"]
        agent_internal["caelumora-agent-internal"]
        agent_external["caelumora-agent-external"]
        a2a["caelumora-a2a"]
        compaction["caelumora-compaction"]
        tool_attachment["caelumora-tool-attachment"]
        tool_image["caelumora-tool-image"]
        tool_mcp["caelumora-tool-mcp"]
        tool_openapi["caelumora-tool-openapi"]
        tool_web["caelumora-tool-web"]
        tool_workspace["caelumora-tool-workspace"]
        functions["caelumora-functions"]
        skills_agent["caelumora-skills-agent"]
        artifacts_agent["caelumora-artifacts-agent"]
        notes_agent["caelumora-notes-agent"]
        memory_agent["caelumora-memory-agent"]
    end

    subgraph outside["Outside"]
        rest_api["caelumora-rest-api"]
    end

    subgraph libraries["Libraries"]
        domain["caelumora-domain"]
        factory["caelumora-factory"]
        api["caelumora-api"]
        logging["caelumora-logging"]
        skills_domain["caelumora-skills-domain"]
        artifacts_domain["caelumora-artifacts-domain"]
        notes_domain["caelumora-notes-domain"]
        memory_domain["caelumora-memory-domain"]
    end

    the_microkernel --> factory
    platform --> domain
    kernel & procedures & rest_server & subagents --> agents
    artifacts & artifacts_domain & content & kernel & memory & memory_domain & model & notes & notes_domain & procedures & rest_server & skills & workspaces --> api
    artifacts & artifacts_agent & artifacts_rest --> artifacts_domain
    kernel --> components
    artifacts & kernel & store_home --> content
    agents & artifacts & components & groups & kernel & locks & memory & notes & procedures & projects & skills & subagents & templates & users & workspaces --> entity
    agents & artifacts & groups & kernel & memory & notes & projects & rest_server & skills & users & workspaces --> events
    agents & artifacts & kernel & projects & rest_server & skills & workspaces --> groups
    artifacts & artifacts_rest & memory & model & notes & procedures & rest_server & skills --> kernel
    kernel & procedures & projects & store_home & subagents --> locks
    memory & memory_agent --> memory_domain
    agents & artifacts & components & content & events & groups & kernel & memory & model & notes & procedures & projects & secrets & security & skills & store & templates & users & workspaces --> microkernel
    notes & notes_agent & notes_rest --> notes_domain
    kernel & procedures & rest_server --> projects
    components & content & kernel & model & model_systemone & open_terminal & rest_server & store & store_postgres & users & workspaces --> secrets
    agents & artifacts & components & content & events & groups & kernel & memory & model & model_systemone & notes & open_terminal & procedures & projects & rest_server & secrets & skills & store & store_json & store_postgres & templates & users & workspaces --> security
    skills & skills_agent & skills_rest --> skills_domain
    agents & artifacts & components & groups & kernel & memory & notes & procedures & projects & rest_server & skills & store_home & store_json & store_postgres & templates & users & workspaces --> store
    kernel -. "test-support" .-> templates
    agents & groups & kernel & projects & rest_server --> users
    kernel & open_terminal & procedures & rest_server --> workspaces
    backends --> api
    backends --> factory
    backends --> microkernel
    store_home --> store_json
    components --> api
    components --> kernel
    components --> microkernel
    decision & model_comfyui & model_ollama & model_systemone --> model
    components --> security
    artifacts_rest --> artifacts
    notes_rest --> notes
    rest_server --> procedures
    routes --> rest_api
    artifacts_rest & notes_rest & skills_rest --> rest_server
    skills_rest --> skills
    platform_libraries --> microkernel
    platform_libraries --> security
    platform_libraries --> store
    agent_external & agent_internal & artifacts_agent & compaction & memory_agent & notes_agent & skills_agent & tool_attachment & tool_image & tool_mcp & tool_openapi & tool_web & tool_workspace --> agent_body
    a2a --> agent_external
    artifacts_agent & compaction & memory_agent & notes_agent & skills_agent & tool_attachment & tool_image & tool_mcp & tool_openapi & tool_web & tool_workspace --> agent_internal
    agent_side --> api
    skills_agent & tool_workspace --> compaction
    agent_side --> domain
    agent_body & agent_external & agent_internal -. "test-support" .-> kernel
    agent_side --> microkernel
    agent_internal -. "test-support" .-> procedures
    agent_internal -. "test-support" .-> workspaces
    outside --> domain
    api & artifacts_domain & logging & memory_domain & notes_domain & skills_domain --> domain
    api & artifacts & components & content & domain & kernel & model & secrets & store & users & workspaces --> factory
    artifacts_domain & skills_domain --> rest_api
```
<!-- gen-crate-graph.sh: end -->

## The programs

The programs - the crates with a binary - are the composition roots: each links the plugins it runs
with, by trust, and the crates beneath them. Drawn into the graph, their arrows would reach every
crate, so they are listed here instead, each with the crates it depends on directly, and with those
it takes with other features than their default ones.

<!-- gen-crate-graph.sh: programs -->
| Program | Depends on |
|---|---|
| `caelumora-app` | every crate of the graph but `caelumora-artifacts-domain`, `caelumora-entity`, `caelumora-factory`, `caelumora-locks`, `caelumora-memory-domain`, `caelumora-notes-domain`, `caelumora-rest-api`, `caelumora-skills-domain` and `caelumora-store-home` |
| `caelumora-tui` | every crate of the graph but `caelumora-artifacts-domain`, `caelumora-artifacts-rest`, `caelumora-entity`, `caelumora-factory`, `caelumora-locks`, `caelumora-memory-domain`, `caelumora-notes-domain`, `caelumora-notes-rest`, `caelumora-rest-api`, `caelumora-rest-server` and `caelumora-skills-rest` |
<!-- gen-crate-graph.sh: end -->

Until issue [522](../issues/522-two-crates-named-model.md), `caelumora-domain` was named
`caelumora-model`, `caelumora-model` `caelumora-models` and `caelumora-model-ollama`
`caelumora-ollama`; the issues before it name them so. Until issue
[525](../issues/525-image-models-are-a-tool-s-own.md), the backend of ComfyUI and the tool that
generates images were one crate, `caelumora-comfyui`. Until issue
[531](../issues/531-workspace-tools-named-apart-from-the-tools.md), `caelumora-tool-workspace` was
named `caelumora-workspace-tools` and `caelumora-tool-mcp` `caelumora-mcp`.

`caelumora-web-ui` is no crate, but the browser frontend served by `caelumora-app`.

## What the graph keeps

The graph is not only what has grown, but holds rules of the design:

*   `caelumora-domain` depends on `caelumora-factory` alone, `caelumora-api` on the domain and the
    factory, `caelumora-rest-api` on the domain alone: the API is what the agent side is given of
    the kernel, the wire of the REST API is read without the server. The domain and the API
    re-export what of the factory they offer (`BackendConfig`, `type_map`, `Params`, `FactoryError`,
    `RegisteredTwice`), and the kernel what a plugin names of it (`ComponentRegistry`), so that the
    plugins name it by them.
*   A crate of the agent side links the API, the domain, the microkernel, a subject's `-domain`,
    `caelumora-rest-api`, which that links, and others of its side, never the kernel,
    `caelumora-security` or `caelumora-store`, nor `caelumora-entity`, which links them (issues 516,
    517): it reaches the kernel through the API alone, and nothing that decides is there for it to
    name. `scripts/check-crate-links.sh` checks it, from the pre-commit hook. The agents' crates
    (`caelumora-agent-body`, `-internal`, `-external`) link the kernel only with `test-support`, the
    feature their tests and those of the other crates of the agent side build the kernel's world
    with, and `caelumora-agent-internal` the workspaces and the procedures too.
*   No crate of the platform links one of the agent side, not even that of its own subject: the two
    sides meet in the subject's domain and in the program. `scripts/check-crate-links.sh` checks it.
*   `caelumora-microkernel` links `caelumora-factory` alone, and the factory and `caelumora-commons`
    link no crate of the workspace: the first wires services by type and hands what a service
    collects with who registered it (`Registrar`), the second makes a backend or a component of its
    configuration, the third holds small generic functions, and none knows a subject.
    `scripts/check-crate-links.sh` checks it.
*   A subject with a part in several trusts is cut into a crate per boundary, in a directory of the
    subject whose crates the workspace takes by a pattern (`caelumora-skills/*`), and no feature
    cuts it (issue 728): `service/` is the crate of the subject's name, the service of the platform;
    `domain/` is `-domain`, what every trust names of it (the entity, the API into the agent side,
    the wire), which links the domain, the API and the wire of the REST API alone; `agent/` is
    `-agent`, its plugin of the agent side; and `rest/` is `-rest`, its routes. The domain's public
    API is kept in a snapshot as the API's is (`scripts/check-public-api.sh`), and what it links is
    checked (`scripts/check-crate-links.sh`). The skills, the artifacts, the notes and the memory
    are cut so, the memory without routes.
*   Every crate may link `caelumora-commons`: no rule of this list counts a link to it, and
    `scripts/check-crate-links.sh` leaves it out. A function goes into it only once two crates use
    it, each module holding one concept.
*   A plugin of the platform that brings to an extension point the kernel collects links the kernel,
    which names it (`WorkExtensions`, `SeedSection`; see [PLUGINS.md](PLUGINS.md)). A plugin of a
    service of the platform, as `caelumora-events`, `caelumora-security` (`PoliciesPlugin`),
    `caelumora-secrets` (`SecretsPlugin`), `caelumora-store` (`StorePlugin`), `caelumora-users`
    (`UsersPlugin`), `caelumora-groups` (`GroupsPlugin`), `caelumora-agents` (`AgentsPlugin`),
    `caelumora-projects` (`ProjectsPlugin`), `caelumora-templates` (`TemplatesPlugin`),
    `caelumora-components` (`ComponentsPlugin`), `caelumora-workspaces` (`WorkspacesPlugin`),
    `caelumora-content` (`ContentPlugin`) or one that brings backends alone, links what its services
    use and the microkernel, not the kernel: one that brings backends links the factory, whose
    `BackendFactories` it provides, and the crate of the service it serves, as
    `caelumora-open-terminal` links `caelumora-workspaces`. A crate of a service that the
    `KernelPlugin` registers, as `caelumora-locks`, links what the service uses and neither: it lies
    beneath the kernel. The procedures across services (`caelumora-procedures`) lie above it: they
    take the kernel's steps of the sessions, and their crate links the kernel beside the services
    they act by.
*   Nothing but the programs depends on a plugin of the platform, but for a crate whose code names
    the interface of a service of the microkernel, which links the plugin of that service until it
    is handed the interface by the wiring (`caelumora-security`, linked by every crate that asks the
    policies; `caelumora-events`, linked by the kernel, the users, the groups, the agents, the
    projects, the workspaces, the skills, the artifacts, the notes, the memory and the REST server;
    `caelumora-store`, linked by the kernel, the procedures, `caelumora-entity`, the users, the
    groups, the agents, the projects, the templates, the components, the workspaces, the REST server
    and the backends of the stores; `caelumora-secrets`, linked by the kernel, the stores, the
    users, the content, the components, the workspaces, the models, the REST server and the backends
    that read a secret; `caelumora-users`, linked by the kernel, the groups, the agents, the
    projects and the REST server; `caelumora-groups`, linked by the kernel, the agents, the
    projects, the workspaces, the artifacts, the skills and the REST server; `caelumora-agents`,
    linked by the kernel, the procedures, the REST server and the sub-agents; `caelumora-projects`,
    linked by the kernel, the procedures and the REST server; `caelumora-procedures`, linked by the
    REST server; `caelumora-components`, linked by the kernel; `caelumora-workspaces`, linked by the
    kernel, the procedures, the REST server and the backends of workspaces; `caelumora-content`,
    linked by the kernel, the artifacts and the backends of content), a plugin that brings a backend
    of another plugin's service, as `caelumora-model-ollama`, `caelumora-model-comfyui` and
    `caelumora-model-systemone` bring ones of the models of `caelumora-model` (issues 520, 525,
    551), or asks that service, as `caelumora-decision` asks it for a decision model's client, or
    builds a backend on the one of another plugin -, the kernel with `test-support`, whose world
    (`testing`) is wired with `TemplatesPlugin`, the procedures with `test-support`, whose world
    carries them out for the tests of other crates, the service of a subject cut by its boundaries,
    linked by its routes (`caelumora-skills` by `caelumora-skills-rest`, `caelumora-artifacts` by
    `caelumora-artifacts-rest`, `caelumora-notes` by `caelumora-notes-rest`), and only the routes of
    a subject (`caelumora-skills-rest`, `caelumora-artifacts-rest`, `caelumora-notes-rest`) on
    `caelumora-rest-server`.
## How a crate is named

A crate is named after its subject - `caelumora-skills`, `caelumora-compaction`,
`caelumora-decision`, `caelumora-a2a`. Two kinds of crate are named by what they are first, then by
their subject (issue 531): a backend of a service by the service - `caelumora-model-ollama` and
`caelumora-model-comfyui` and `caelumora-model-systemone` of the models, the last after the contract
it reaches, not after a provider, `caelumora-store-json` and `caelumora-store-postgres` of the
stores -, and a plugin of the agent side that brings an agent tools on a subject that is another's
by `tool` - `caelumora-tool-image` on the image models, `caelumora-tool-workspace` on the
workspaces, `caelumora-tool-attachment` on the attachments of a channel, `caelumora-tool-mcp` on MCP
servers, `caelumora-tool-openapi` on servers described by OpenAPI, `caelumora-tool-web` on the web.
A subject cut by its boundaries keeps the name for its service, its other crates named by the
boundary after it (`caelumora-skills`, `caelumora-skills-domain`, `-agent`, `-rest`). The plugin of
the operations that need no host is named after what it holds, `caelumora-functions`: its functions
are no agent's tools alone (issue 645). The name of a crate's plugin, and the namespace of its
texts, is the crate's subject: its name without `caelumora-` and without the boundary, with `_` for
`-` (`tool_image`; `skills` for `caelumora-skills` and `caelumora-skills-agent`); its type names the
subject before the kind, then `Plugin`, or `AgentPlugin` for the plugin of the agent side of a
subject of both trusts, as the crate of the subject's agent side is named (`ImageToolPlugin`,
`OllamaModelPlugin`, `SkillsAgentPlugin` of `caelumora-skills-agent`).

## How the graph is written

The graph and the table of the programs are written by `scripts/gen-crate-graph.sh`, from what
`cargo metadata` reports of the manifests, between the marks `<!-- gen-crate-graph.sh: … -->`; they
are never edited by hand, the prose around them is. A change to a manifest, to the binary of a crate
or to `scripts/crates.sh` runs the script, and the pre-commit hook refuses a commit whose document,
as it is staged, does not match the manifests (`gen-crate-graph.sh --check`). Which box a crate is
drawn in comes from `scripts/crates.sh`, which lists every crate but the programs where it lies, and
which `scripts/check-crate-links.sh` reads too: a new crate is entered there, and
`gen-crate-graph.sh` refuses one left out or listed twice.

## Keeping the dependencies up to date

The dependencies of the workspace are brought up to date once a month (issue 620), as work of its
own on a branch of its own, and so are the web UI's ([WEB-UI.md](WEB-UI.md#its-dependencies)).
`scripts/list-outdated.sh` says what is behind: a dry run of `cargo update` and `npm outdated`. What
lies within the ranges of the manifests is one step - `cargo update` -, each new major version a
step of its own, with what it changes in the code; what has to wait is recorded with its reason in
the issue the work is done under. `licenses/gen-licenses.py` runs again once `Cargo.lock` changed
(see the [README](../README.md#third-party-licenses)). A crate declares no dependency it does not
use: the lint `unused_dependencies` refuses one
([CODING-GUIDELINES.md](CODING-GUIDELINES.md#crates-and-interfaces)).
