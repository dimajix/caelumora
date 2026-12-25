# Where each crate of the workspace lies, for the scripts and the pre-commit hook that check them,
# sourced, not run (docs/CRATES.md): in the microkernel, in a trust, on the platform or the agent
# side, by what it brings, in outside's wire, or among the libraries. The microkernel is
# `microkernel`. The platform's crates are drawn by what they bring: a crate whose plugin's service
# offers nothing but the factories of a backend (`BackendFactories`) brings backends
# (`platform_backends`), one whose service offers nothing but component kinds and texts
# (`ComponentFactories`, `NamespaceTexts`) components (`platform_components`), the REST server and
# the routes it serves (`PluginRoutes`) routes (`platform_routes`), and every other crate of the
# platform that registers something is a service (`platform_services`), whether a plugin of its own
# registers it or the kernel's (`caelumora-locks`). `platform` is all the platform's crates. The
# agent side's crates are `agent_side`, outside's wire is `outside`. A library is a crate that
# registers nothing, which others link; it lies where what it links places it: within a trust if it
# links a crate of that trust (`platform_libraries`), beside the trusts otherwise (`libraries`).
# `commons` is the one every crate may link, which no rule of what a crate may link counts and the
# graph leaves out. The programs are not listed: they are the crates with a binary. Every other
# crate of the workspace is in exactly one list (`gen-crate-graph.sh`).
microkernel='caelumora-microkernel'
platform_services='caelumora-agents caelumora-components caelumora-content caelumora-events
caelumora-groups caelumora-kernel caelumora-locks caelumora-model caelumora-procedures
caelumora-projects caelumora-secrets caelumora-security caelumora-store caelumora-templates
caelumora-users caelumora-workspaces caelumora-skills caelumora-artifacts caelumora-notes caelumora-memory'
platform_backends='caelumora-model-ollama caelumora-model-comfyui caelumora-model-systemone
caelumora-open-terminal caelumora-store-json caelumora-store-home caelumora-store-postgres'
platform_components='caelumora-decision caelumora-subagents'
platform_routes='caelumora-rest-server caelumora-skills-rest caelumora-artifacts-rest
caelumora-notes-rest'
platform_libraries='caelumora-entity'
platform="$platform_services $platform_backends $platform_components $platform_routes
$platform_libraries"
agent_side='caelumora-agent-body caelumora-agent-internal caelumora-agent-external caelumora-a2a
caelumora-compaction caelumora-tool-attachment caelumora-tool-image caelumora-tool-mcp
caelumora-tool-openapi caelumora-tool-web caelumora-tool-workspace caelumora-functions
caelumora-skills-agent caelumora-artifacts-agent caelumora-notes-agent caelumora-memory-agent'
outside='caelumora-rest-api'
libraries='caelumora-domain caelumora-factory caelumora-api caelumora-logging
caelumora-skills-domain caelumora-artifacts-domain caelumora-notes-domain caelumora-memory-domain'
commons='caelumora-commons'
