//! The facet `PromptProvider` of `workspace` (issue 251, part C7): the part that tells the agent
//! which workspace it works on in its channel - its name, how it is classified, what it holds as
//! its owner describes it, and whether it can run commands there - or that it has none here, so
//! that it does not try. Read afresh at the start of every turn through the kernel's reader of it:
//! the workspace the channel may use now (`WorkspaceReader`, issue 516). In the system prompt by
//! default (parameter `position`): it changes rarely. The part is classified as the workspace,
//! which flows into the channel where it may be used there.
//!
//! It names the files at the workspace's root that say how to work on it (issue 279) - those of the
//! parameter `instruction_files` that are there, by default `AGENTS.md` and `CLAUDE.md` - and asks
//! the agent to read them with `read_file`; their content does not go into the prompt, so that the
//! part changes only when one appears or goes. That a directory may have its own is said in one
//! sentence, without looking for them. A storage that cannot be reached leaves the files out, not
//! the turn.

use super::tool::READ_FILE;
use super::WorkspaceComponent;
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agent_body::prompt::{ContextError, Prompt, PromptPosition, PromptProvider};
use caelumora_agent_body::situation::Situation;
use caelumora_api::workspace::files::WorkspacePath;
use caelumora_api::workspace::{StorageError, WorkspaceReader};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use futures::future;
use std::sync::Arc;
use tracing::warn;

impl WorkspaceComponent {
    /// Those of the instruction files that lie at the root of `workspace`, the one the work may use
    /// in its channel; none if its storage cannot be reached, which must not cost the turn.
    async fn instruction_files_in(&self, workspace: &dyn WorkspaceReader) -> Vec<&WorkspacePath> {
        if self.instruction_files.is_empty() {
            return Vec::new();
        }
        let files = match workspace.files().await {
            Ok((_, files)) => files,
            Err(error) => {
                warn!(
                    workspace = %workspace.id(),
                    "Looking for the instruction files of a workspace failed: {error}"
                );
                return Vec::new();
            }
        };
        let found = future::join_all(self.instruction_files.iter().map(|file| {
            let files = Arc::clone(&files);
            async move { (file, files.stat(file).await) }
        }))
        .await;
        found
            .into_iter()
            .filter_map(|(file, entry)| match entry {
                Ok(entry) => (!entry.is_dir).then_some(file),
                Err(StorageError::NotFound(_)) => None,
                Err(error) => {
                    warn!(
                        workspace = %workspace.id(),
                        "Looking for an instruction file of a workspace failed: {error}"
                    );
                    None
                }
            })
            .collect()
    }
}

/// What the agent is told of `workspace`, at whose root lie `found` of the
/// instruction files `names`, and which it may change if `writable` (issue
/// 23), worded by `prompts`.
fn told(
    prompts: &PromptTexts,
    workspace: &dyn WorkspaceReader,
    writable: bool,
    names: &[WorkspacePath],
    found: &[&WorkspacePath],
) -> Result<String, PromptError> {
    let listed = |paths: &mut dyn Iterator<Item = &WorkspacePath>| {
        paths.map(|path| path.to_string()).collect::<Vec<_>>()
    };
    prompts.render(
        &format!("{NAMESPACE}.workspace"),
        context! {
            name => workspace.name().as_str(),
            classification => workspace.classification().to_string(),
            description => workspace.description().map(|description| description.to_string()),
            writable,
            shell => workspace.has_shell(),
            found => listed(&mut found.iter().copied()),
            names => listed(&mut names.iter()),
            read_file => READ_FILE,
        },
    )
}

#[async_trait]
impl PromptProvider for WorkspaceComponent {
    fn position(&self) -> PromptPosition {
        self.params.position
    }

    async fn get_prompt(&self, situation: &Situation<'_>) -> Result<Prompt, ContextError> {
        Ok(match situation.reader::<dyn WorkspaceReader>().await {
            Some(workspace) => {
                let found = self.instruction_files_in(workspace.as_ref()).await;
                let writable = workspace.may_write().await;
                Prompt::classified(
                    told(
                        &self.prompts,
                        workspace.as_ref(),
                        writable,
                        &self.instruction_files,
                        &found,
                    )?,
                    workspace.classification().clone(),
                )
            }
            None => Prompt::classified(
                self.prompts.render(&format!("{NAMESPACE}.no_workspace"), ())?,
                Classification::PUBLIC,
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::component::testing::component;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_agent_body::prompt::PromptProvider;
    use caelumora_agent_internal::testing::workspace_turn;
    use caelumora_kernel::workspace::testing::session_with_workspace;
    use caelumora_security::SecurityContext;
    use serde_json::json;
    use std::fs;

    #[tokio::test]
    async fn the_agent_is_told_of_the_workspace_it_may_use_here_or_that_it_has_none() {
        let world = session_with_workspace().await;
        let provider = component(json!({}));
        let mut agent_channel = AgentChannel::default();
        let prompt = provider
            .get_prompt(&workspace_turn(&world, &mut agent_channel).situation())
            .await
            .unwrap();
        assert!(
            prompt.text.starts_with("[Your workspace]")
                && prompt.text.contains("\"docs\"")
                && prompt.text.contains("Drafts")
                && prompt.text.contains("You can run shell commands"),
            "{}",
            prompt.text
        );
        assert_eq!(prompt.classification.as_ref(), Some(&world.workspace.classification));

        world.session.channels()[0]
            .controller()
            .set_uses_workspace(&SecurityContext::system(), false)
            .await
            .unwrap();
        let mut agent_channel = AgentChannel::default();
        let prompt = provider
            .get_prompt(&workspace_turn(&world, &mut agent_channel).situation())
            .await
            .unwrap();
        assert!(
            prompt.text.contains("There is no workspace you can use in this channel"),
            "{}",
            prompt.text
        );
        assert!(!prompt.text.contains("docs"), "nor which there is: {}", prompt.text);
    }

    #[tokio::test]
    async fn the_agent_is_asked_to_read_the_instruction_files_at_the_root_and_only_those_there() {
        let world = session_with_workspace().await;
        let provider = component(json!({}));
        let mut agent_channel = AgentChannel::default();
        let prompt = provider
            .get_prompt(&workspace_turn(&world, &mut agent_channel).situation())
            .await
            .unwrap();
        assert!(
            !prompt.text.contains("At its top"),
            "none is there, none is named: {}",
            prompt.text
        );
        assert!(
            prompt.text.contains("may hold a file of its own named `AGENTS.md` or `CLAUDE.md`")
                && prompt.text.contains("takes precedence"),
            "{}",
            prompt.text
        );

        fs::write(world.dir().join("AGENTS.md"), "Run the tests.").unwrap();
        fs::create_dir(world.dir().join("CLAUDE.md")).unwrap();
        let mut agent_channel = AgentChannel::default();
        let prompt = provider
            .get_prompt(&workspace_turn(&world, &mut agent_channel).situation())
            .await
            .unwrap();
        assert!(
            prompt.text.contains("At its top lies `AGENTS.md`,")
                && prompt.text.contains("Read it with `read_file`"),
            "{}",
            prompt.text
        );
        assert!(!prompt.text.contains("Run the tests"), "not its content: {}", prompt.text);

        fs::remove_dir(world.dir().join("CLAUDE.md")).unwrap();
        fs::write(world.dir().join("CLAUDE.md"), "See AGENTS.md").unwrap();
        let mut agent_channel = AgentChannel::default();
        let prompt = provider
            .get_prompt(&workspace_turn(&world, &mut agent_channel).situation())
            .await
            .unwrap();
        assert!(
            prompt.text.contains("At its top lie `AGENTS.md` and `CLAUDE.md`,")
                && prompt.text.contains("Read them"),
            "every one found: {}",
            prompt.text
        );
    }

    #[tokio::test]
    async fn the_instruction_files_are_as_configured() {
        let world = session_with_workspace().await;
        fs::write(world.dir().join("AGENTS.md"), "").unwrap();
        fs::write(world.dir().join("GUIDE.md"), "").unwrap();
        let provider = component(json!({ "instruction_files": ["GUIDE.md"] }));
        let mut agent_channel = AgentChannel::default();
        let prompt = provider
            .get_prompt(&workspace_turn(&world, &mut agent_channel).situation())
            .await
            .unwrap();
        assert!(
            prompt.text.contains("At its top lies `GUIDE.md`,")
                && !prompt.text.contains("AGENTS.md"),
            "{}",
            prompt.text
        );

        let none = component(json!({ "instruction_files": [] }));
        let mut agent_channel = AgentChannel::default();
        let prompt =
            none.get_prompt(&workspace_turn(&world, &mut agent_channel).situation()).await.unwrap();
        assert!(
            !prompt.text.contains("At its top") && !prompt.text.contains("of its own"),
            "{}",
            prompt.text
        );
    }

    #[tokio::test]
    async fn a_storage_that_cannot_be_reached_leaves_the_files_out_not_the_turn() {
        let world = session_with_workspace().await;
        fs::write(world.dir().join("AGENTS.md"), "").unwrap();
        fs::remove_dir_all(world.dir()).unwrap();
        let mut agent_channel = AgentChannel::default();
        let prompt = component(json!({}))
            .get_prompt(&workspace_turn(&world, &mut agent_channel).situation())
            .await
            .unwrap();
        assert!(
            prompt.text.contains("\"docs\"") && !prompt.text.contains("At its top"),
            "{}",
            prompt.text
        );
    }
}
