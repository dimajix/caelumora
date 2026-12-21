//! Turning errors into messages that may be shown to users (issue 02).
//!
//! Errors travel as `anyhow::Error` through the kernel, with the domain errors of the layers below
//! somewhere in their chain. Some of those are written to be read by users - they name the
//! component, the endpoint or the entity that failed, and nothing that must not be disclosed.
//! Others, like a store backend failure, may carry file paths or other internals and belong in the
//! log only.

use crate::agent::AgentError;
use crate::project::ProjectError;
use crate::session::channel::ChannelError;
use crate::session::view::AgentContextError;
use crate::session::SessionError;
use caelumora_api::error::{component_message, store_message, user_message_with};
use caelumora_domain::security::Refused;
use caelumora_entity::scoped::ScopeNotEmpty;
use std::error::Error;

/// The message to show a user for `error`: the outermost error in its chain whose type is known to
/// be safe to disclose, or `None` if there is none - in which case the caller should show a generic
/// message and point to the log. Judged by the kernel's types and the API's
/// (`caelumora_api::error::user_message_with`); a crate that defines error types of its own for
/// others to answer in judges them itself (issue 370).
pub fn user_message(error: &anyhow::Error) -> Option<String> {
    user_message_with(error, judged)
}

/// What the kernel shows of `e`, if it is of a type of the kernel's own - not the API's
/// (`caelumora_api::error::user_message_with`) - that may be shown.
fn judged(e: &(dyn Error + 'static)) -> Option<String> {
    if let Some(e) = e.downcast_ref::<AgentContextError>() {
        Some(e.to_string())
    } else if let Some(e) = e.downcast_ref::<ChannelError>() {
        Some(e.to_string())
    } else if let Some(e) = e.downcast_ref::<SessionError>() {
        // As a component error, whose message it repeats.
        match e {
            SessionError::InvalidComponents(cause) => {
                component_message(cause).map(|_| e.to_string())
            }
            SessionError::ChannelUnavailable { cause, .. } => {
                cause.message().map(|_| e.to_string())
            }
            // As a workspace's; what anything else failed with is judged further along the chain.
            SessionError::Store(e) => store_message(e),
            SessionError::Failed(_) => None,
            _ => Some(e.to_string()),
        }
    } else if let Some(e) = e.downcast_ref::<ScopeNotEmpty>() {
        // How many of which kind are left, never which: whoever holds the scope raises it.
        Some(e.to_string())
    } else if let Some(e) = e.downcast_ref::<ProjectError>() {
        // As a workspace's; what a session of it reported is judged further along the chain.
        match e {
            ProjectError::Store(e) => store_message(e),
            ProjectError::Session(_) | ProjectError::Failed(_) => None,
            _ => Some(e.to_string()),
        }
    } else if let Some(e) = e.downcast_ref::<AgentError>() {
        // As a workspace's: its store errors are judged as store errors
        // are, the rest name the agent, its personality or its name.
        match e {
            AgentError::Store(e) => store_message(e),
            _ => Some(e.to_string()),
        }
    } else {
        None
    }
}

/// What the `AccessPolicy` refused, if `error` is a refusal - which a
/// caller answers with "not allowed", not with "something broke". Found
/// wherever in its chain it is (issue 323): every error that ends in a
/// refusal carries it as its source.
pub fn refusal(error: &anyhow::Error) -> Option<&Refused> {
    error.chain().find_map(|e| e.downcast_ref::<Refused>())
}

/// Whether `error` is a refusal by the `AccessPolicy`.
pub fn is_forbidden(error: &anyhow::Error) -> bool {
    refusal(error).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_api::component::ComponentError;
    use caelumora_api::error::AttachmentError;
    use caelumora_api::error::ContentError;
    use caelumora_api::error::StorageGone;
    use caelumora_api::reader::ViewError;
    use caelumora_api::workspace::WorkspaceError;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::Agent;
    use caelumora_domain::channel::{ChannelId, ThreadId};
    use caelumora_domain::content::ContentId;
    use caelumora_domain::lock::Key;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::StoreError;
    use caelumora_domain::store::Stored;
    use caelumora_locks::{ProcedureError, Uncovered};

    /// An error of a type of another crate's, holding one of the kernel's.
    #[derive(Debug, thiserror::Error)]
    #[error("the other crate's")]
    struct Others(#[source] ViewError);

    #[test]
    fn finds_the_disclosable_error_inside_a_context_chain() {
        let channel = ChannelError::NotAParticipant {
            participant: ActorId::System,
            channel: ChannelId::new(),
        };
        let shown = channel.to_string();
        let error = anyhow::Error::new(channel).context("removing a participant");
        assert_eq!(user_message(&error), Some(shown));
    }

    /// A crate that judges its own types is asked first, and the outermost
    /// error that may be shown is shown, whoever knows its type (issue 370).
    #[test]
    fn another_crate_judges_its_own_types_and_the_outermost_is_shown() {
        let inner = ViewError::NoChannelNamed("notes".to_string());
        let shown = inner.to_string();
        let error = anyhow::Error::new(Others(inner));

        assert_eq!(
            user_message(&error),
            Some(shown.clone()),
            "unknown to the kernel: what it holds"
        );
        let knows = |e: &(dyn Error + 'static)| e.downcast_ref::<Others>().map(ToString::to_string);
        assert_eq!(
            user_message_with(&error, knows).as_deref(),
            Some("the other crate's"),
            "the outermost"
        );
        assert_eq!(user_message_with(&error, |_| None), Some(shown), "the API's still");
    }

    #[test]
    fn component_errors_name_the_component() {
        let error = anyhow::Error::new(ComponentError::Build {
            component: "github-mcp".to_string(),
            kind: "mcp_server".to_string(),
            cause: Box::new(ComponentError::InvalidConfig(
                "invalid parameters: missing field `url`".to_string(),
            )),
        });

        let message = user_message(&error).unwrap();
        assert!(
            message.contains("'github-mcp'")
                && message.contains("mcp_server")
                && message.contains("missing field `url`"),
            "{message}"
        );
    }

    /// A bundle looked for in a store that failed is not shown, nor what
    /// wraps it; one that is gone is (issue 457).
    #[test]
    fn a_bundle_whose_store_failed_is_not_disclosed() {
        let built = |cause| ComponentError::Build {
            component: "tools".to_string(),
            kind: "ref".to_string(),
            cause: Box::new(ComponentError::Bundle { name: "tools".to_string(), cause }),
        };
        let failed = || {
            built(StoreError::Backend("/srv/data/component_bundle: permission denied".to_string()))
        };
        assert_eq!(user_message(&anyhow::Error::new(failed())), None);
        assert_eq!(
            user_message(&anyhow::Error::new(SessionError::InvalidComponents(failed()))),
            None,
            "nor by the session that repeats it"
        );
        let gone =
            built(StoreError::NotFound { entity: "component_bundle", id: "tools".to_string() });
        assert!(user_message(&anyhow::Error::new(gone))
            .is_some_and(|message| message.contains("'tools'")));
    }

    /// What a procedure of a session answers (issue 593) is shown as what it wraps: a store's
    /// error as a store's - its backend never -, anything else by what it failed with, further
    /// along the chain.
    #[test]
    fn a_session_shows_what_it_wraps_as_that_is_shown() {
        let backend = StoreError::Backend("/srv/data/session: permission denied".to_string());
        assert_eq!(user_message(&anyhow::Error::new(SessionError::Store(backend))), None);
        let gone = StoreError::NotFound { entity: "personality", id: "p1".to_string() };
        assert_eq!(
            user_message(&anyhow::Error::new(SessionError::Store(gone))),
            store_message(&StoreError::NotFound { entity: "personality", id: "p1".to_string() }),
            "as the store's error"
        );
        let channel = ChannelId::new();
        let channel = ChannelError::ThreadNotOpen { thread: ThreadId::line(channel), channel };
        let shown = channel.to_string();
        let failed = SessionError::Failed(anyhow::Error::new(channel));
        assert_eq!(
            user_message(&anyhow::Error::new(failed)),
            Some(shown),
            "as what it failed with"
        );
    }

    /// What is left in a scope is shown as its holder raises it, and alone: by kind and count.
    #[test]
    fn what_is_left_in_a_scope_is_shown_however_it_travels() {
        let session_id = SessionId::new();
        let left = || ScopeNotEmpty {
            holder: Scope::SessionScope { session_id },
            left: vec![(Agent::KIND, 1)],
        };
        let shown = left().to_string();
        assert!(shown.contains("1 agent"), "{shown}");
        assert_eq!(
            user_message(&anyhow::Error::new(SessionError::from(left()))).as_deref(),
            Some(shown.as_str()),
            "as the session raises it"
        );
        assert_eq!(
            user_message(&anyhow::Error::new(left())).as_deref(),
            Some(shown.as_str()),
            "and alone"
        );
    }

    #[test]
    fn a_storage_no_longer_configured_is_not_disclosed() {
        let gone = || AttachmentError::StorageGone(StorageGone("old".to_string()));
        assert_eq!(user_message(&anyhow::Error::new(gone())), None);
        assert_eq!(
            user_message(&anyhow::Error::new(ViewError::Attachment(gone()))),
            None,
            "nor read through a view, which repeats its text"
        );
        assert_eq!(
            user_message(&anyhow::Error::new(WorkspaceError::StorageGone(StorageGone(
                "old".to_string()
            )))),
            None,
            "nor a workspace's"
        );
        assert!(
            user_message(&anyhow::Error::new(WorkspaceError::UnknownStorage("nfs".to_string())))
                .is_some(),
            "where the caller named it"
        );
        let failed =
            AttachmentError::Content(ContentError::Unavailable("permission denied".to_string()));
        assert_eq!(
            user_message(&anyhow::Error::new(failed)).as_deref(),
            Some("the storage of content failed: permission denied"),
            "what happened, as a workspace's storage tells it"
        );
        let key = AttachmentError::Content(ContentError::NotFound("attachments/a/b".to_string()));
        assert_eq!(
            user_message(&anyhow::Error::new(ViewError::Attachment(key))),
            None,
            "a key is its owner's"
        );
        assert!(
            user_message(&anyhow::Error::new(ViewError::Attachment(AttachmentError::NotFound(
                ContentId::new()
            ))))
            .is_some(),
            "what it names is safe"
        );
    }

    #[test]
    fn store_backend_errors_are_not_disclosed() {
        let error = anyhow::Error::new(StoreError::Backend(
            "/home/someone/local/entity_store: permission denied".to_string(),
        ));
        assert_eq!(user_message(&error), None);
        assert_eq!(user_message(&anyhow::anyhow!("something internal")), None);
    }

    #[test]
    fn a_refusal_is_found_through_wrappers_whatever_their_type() {
        let refused = Refused { subject: "workspace", action: "UpdateWorkspace".to_string() };
        // Transparent around the store's error, which holds the refusal as its source - as a
        // plugin's error does, in the kernel's `anyhow`.
        let error = anyhow::Error::new(WorkspaceError::Store(StoreError::PermissionDenied(
            refused.clone(),
        )))
        .context("deleting what lies in the scope");
        assert_eq!(refusal(&error), Some(&refused));
        assert!(!is_forbidden(&anyhow::Error::new(StoreError::Backend("x".to_string()))));
    }

    /// A step handed a proof that does not cover what it changes is shown to nobody, a session's
    /// or a project's: it is a fault of the procedure, not of what the user asked.
    #[test]
    fn a_proof_that_does_not_cover_a_step_is_not_shown() {
        let uncovered = || Uncovered { key: Key::Session(SessionId::new()) };

        let session = anyhow::Error::new(SessionError::from(uncovered()));
        assert_eq!(user_message(&session), None, "a session's");
        let project = anyhow::Error::new(ProjectError::from(uncovered()));
        assert_eq!(user_message(&project), None, "a project's");
    }

    /// What the executor answered instead of carrying a procedure out is shown as the subject's
    /// error tells it where a user may learn it (a session held elsewhere, Caelumora ending), and
    /// a fault of the procedure not at all.
    #[test]
    fn what_the_executor_answered_is_shown_as_far_as_a_user_may_learn_it() {
        let id = SessionId::new();
        let shown = |error: anyhow::Error| user_message(&error);

        let elsewhere = SessionError::RunsElsewhere(id);
        let told = elsewhere.to_string();
        assert_eq!(shown(elsewhere.into()), Some(told), "a session held elsewhere");
        let ending = ProjectError::ShuttingDown;
        let told = ending.to_string();
        assert_eq!(shown(ending.into()), Some(told), "Caelumora ending");
        for ended in [false, true] {
            let fault = || match ended {
                true => ProcedureError::Ended,
                false => ProcedureError::Nested,
            };
            let session = SessionError::from(fault());
            assert_eq!(shown(session.into()), None, "a session's fault: {}", fault());
            let project = ProjectError::from(fault());
            assert_eq!(shown(project.into()), None, "a project's fault: {}", fault());
        }
    }
}
