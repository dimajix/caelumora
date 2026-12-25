# The kinds of crates (issue 516), for the scripts and the pre-commit hook that check them -
# sourced, not run: the crates that are libraries of the agent side whole (`libraries`), the crates
# that stand on both levels (`both_levels`), and of those the files that are their library side
# (`library_side`): their faces, their components and their plugins of the agent side; and the
# crates that are plugins whole (`plugins`). `commons` is the crate every crate may link: no rule of
# what a crate may link counts a link to it, and the graph leaves it out. The programs are not
# listed: they are the crates with a binary.
libraries='caelumora-agent-body caelumora-agent-internal caelumora-agent-external caelumora-a2a
caelumora-compaction caelumora-tool-attachment caelumora-tool-image caelumora-tool-mcp
caelumora-tool-openapi caelumora-tool-web caelumora-tool-workspace caelumora-functions'
both_levels='caelumora-skills caelumora-artifacts caelumora-memory caelumora-notes'
library_side='extension.rs component.rs agent_plugin.rs'
plugins='caelumora-decision caelumora-events caelumora-model caelumora-model-ollama
caelumora-model-comfyui caelumora-model-systemone caelumora-subagents
caelumora-open-terminal caelumora-store-json caelumora-store-home caelumora-store-postgres'
commons='caelumora-commons'
