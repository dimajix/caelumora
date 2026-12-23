//! What a person is told of an error of the agents' logic: the errors of the facets every agent
//! has, judged here, and the message an answer that failed ends with (`failure_message_with`).
//!
//! Those facets are a context's (`ContextError`) and a message stage's (`ProcessingError`), which
//! the plugins that serve them answer in (PLUGINS.md). A kind of agent judges the errors of its
//! own facets first. Everything else, a model's error among it, is judged as the kernel judges it
//! (`caelumora_api::error::user_message_with`).

use crate::message::ProcessingError;
use crate::prompt::ContextError;
use caelumora_api::error::{store_message, user_message_with, view_message};
use std::error::Error;

/// The message to show a user for `error`: the outermost error in its chain whose type, of a facet
/// every agent has or the kernel's, is known to be safe to disclose, or `None` if there is none.
pub fn user_message(error: &anyhow::Error) -> Option<String> {
    user_message_with(error, judged)
}

/// What the channel's users are told of `error`, which ended an answer: its message where it is
/// one for them, `judge` asked first of every error in its chain (`user_message_with`), else that
/// the details are in the server log, which has them, and nothing else about the server.
pub(crate) fn failure_message_with(
    error: &anyhow::Error,
    judge: impl Fn(&(dyn Error + 'static)) -> Option<String>,
) -> String {
    user_message_with(error, |e| judge(e).or_else(|| judged(e)))
        .unwrap_or_else(|| "internal error - the details are in the server log".to_string())
}

/// What is shown of `e`, if it is of a type of the facets every agent has that may be shown.
fn judged(e: &(dyn Error + 'static)) -> Option<String> {
    if let Some(e) = e.downcast_ref::<ContextError>() {
        context_message(e)
    } else if let Some(e) = e.downcast_ref::<ProcessingError>() {
        match e {
            ProcessingError::Failed(_) => Some(e.to_string()),
            ProcessingError::View(e) => view_message(e),
            ProcessingError::Store(e) => store_message(e),
        }
    } else {
        None
    }
}

/// What building a context failed with, each variant judged by what it
/// holds - a plugin's provider has decided there what may be shown (issue
/// 336); the component that failed named before its cause.
fn context_message(error: &ContextError) -> Option<String> {
    match error {
        ContextError::Failed(_) | ContextError::Prompt(_) => Some(error.to_string()),
        ContextError::View(e) => view_message(e),
        ContextError::Store(e) => store_message(e),
        ContextError::Component { cause, .. } => {
            context_message(cause).map(|cause| format!("{error}: {cause}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Error;
    use caelumora_api::component::ComponentError;
    use caelumora_domain::store::StoreError;

    #[test]
    fn a_prompt_part_that_failed_names_its_component_before_what_it_says() {
        let failed = |cause| {
            Error::new(ContextError::Component {
                component: "skills".to_string(),
                cause: Box::new(cause),
            })
            .context("component 'context' could not assemble the context")
        };

        let error = failed(ContextError::Failed("skills are not offered here".to_string()));
        assert_eq!(
            user_message(&error).as_deref(),
            Some("component 'skills' failed: skills are not offered here")
        );
        // What the store reported is judged as store errors are.
        let error = failed(ContextError::Store(StoreError::Backend(
            "/home/someone/local/entity_store: permission denied".to_string(),
        )));
        assert_eq!(user_message(&error), None);
    }

    /// The kernel's types are judged as the kernel judges them.
    #[test]
    fn the_kernel_s_errors_are_judged_as_the_kernel_judges_them() {
        let component = ComponentError::InvalidConfig("missing field `url`".to_string());
        let shown = component.to_string();
        assert_eq!(user_message(&Error::new(component).context("building the agent")), Some(shown));
        let backend = Error::new(StoreError::Backend(
            "/home/someone/local/entity_store: permission denied".to_string(),
        ));
        assert_eq!(user_message(&backend), None, "not what the kernel does not show");
        assert_eq!(
            failure_message_with(&anyhow::anyhow!("something internal"), |_| None),
            "internal error - the details are in the server log"
        );
    }
}
