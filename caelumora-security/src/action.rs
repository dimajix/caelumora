//! What the `AccessPolicy` is asked about (issue 323): the actions, among
//! them the verbs on stored entities.

use caelumora_domain::actor::ActorId;
use caelumora_domain::command::CommandDescription;
use caelumora_domain::security::{Grant, Refused, SecurityAttributes};
use caelumora_domain::store::EntityKind;
use caelumora_domain::tool::ToolCall;
use std::fmt::Debug;

/// Everything the `AccessPolicy` is asked about.
///
/// What is done with a stored entity is asked alike for every kind (issue 323): `Entity`, by the
/// kind, a `Verb` and the entity's `SecurityAttributes`, so that a policy can decide by its owner
/// and its access list (issues 11, 23) without being handed the entity itself, and a new kind
/// brings no new action. `Get`, `Update` and `Delete` carry the attributes as stored - never those
/// of a new value, which the caller controls - and `Create` those of the entity to be created.
/// `List` asks whether the caller may search at all; the result is then filtered with `Get` for
/// every entity in it. An act of the kernel on one entity is a verb of its kind too (`CANCEL`,
/// `STOP`, `APPROVE`, …, issue 642). The other variants are what no `Entitlement` expresses: acts
/// about more than one entity, or about what someone wrote, the commands and tool calls, and
/// leaving, which nobody is refused.
#[derive(Debug, Clone, Copy)]
pub enum ActionType<'a> {
    /// Doing `verb` with an entity of `kind` that has `attributes`. What
    /// reading covers differs by kind:
    ///
    /// - a workspace (issue 253): the document and its files - listing,
    ///   downloading, the tools that only read (what its access list grants
    ///   `Read`); an agent using it through a channel is bounded by the
    ///   channel besides. Its files are changed by `WRITE`.
    /// - a skill (issue 22, the plugin `caelumora-skills`): its name,
    ///   description and body; loading it into a turn is its verb `USE`,
    ///   apart from reading it.
    /// - an artifact (issue 271, the plugin `caelumora-artifacts`): the
    ///   artifact - its name, description and which versions it has -, or a
    ///   version's content, asked with the version's own list besides the
    ///   artifact's: reading a version needs both (issue 316), as a file in
    ///   HDFS needs its directory. Adding a version is `WRITE`.
    /// - a group (issue 286): who belongs to it, granted to its owner and, by its own access list,
    ///   to its participants. The participants of a session or channel, and the members of a
    ///   project, are changed only by the kernel.
    /// - a project (issue 467): what it is - its name, description, members
    ///   and where it lies -, which its members, whom its list names and the
    ///   participants of the sessions in it read; who reads it publishes into
    ///   it. Changing it is its owner's alone.
    /// - a user: receiving the events about them; a stored user belongs to
    ///   the system (issue 94). A profile belongs to its user (issue 176).
    Entity {
        kind: EntityKind,
        verb: Verb,
        attributes: &'a SecurityAttributes,
    },
    /// Listing the entities of a kind.
    List(EntityKind),
    /// Reading which tools an agent has now in a channel, in their tool
    /// sets (issue 194): what it can do, not what it did. Carries the
    /// agent's attributes and those of the channel, where its tools are
    /// built.
    ReadAgentTools {
        agent: &'a SecurityAttributes,
        channel: &'a SecurityAttributes,
    },
    /// Taking oneself, or one's own agent, out of a channel by one's own act (issue 562), carrying
    /// the channel's attributes - asked in the context of the one who leaves, an agent by its
    /// owner, once the kernel found them the caller's own, as joining is asked. Whoever may change
    /// the channel removes anyone without it.
    LeaveChannel(&'a SecurityAttributes),
    /// Taking oneself, or one's own agent, out of a session by one's own act (issue 590), carrying
    /// the session's attributes - asked as `LeaveChannel` is. Whoever may change the session lets
    /// anyone go without it.
    LeaveSession(&'a SecurityAttributes),
    /// Modifying a message of `author` in the channel with `channel`
    /// attributes (issue 234): what it says from now on. Asked of the one
    /// who sends the modification, before it is sent and as the channel
    /// admits it; the channel's attributes are there for a policy that lets
    /// someone moderate.
    ModifyMessage {
        author: ActorId,
        channel: &'a SecurityAttributes,
    },
    /// Taking a message of `author` back in the channel with `channel`
    /// attributes (issue 234), asked as `ModifyMessage`.
    RevokeMessage {
        author: ActorId,
        channel: &'a SecurityAttributes,
    },
    /// Changing the classification of `target` (issue 133): whether the
    /// actor may - its owner, its author. Whether the new classification may
    /// be given there is the `ConfidentialityPolicy`'s, asked beside it
    /// (issue 304).
    Reclassify(Reclassified<'a>),
    /// Seeing that the session's command `command` exists in the channel
    /// with `channel` attributes - in `/help` and in completion (issue 28).
    /// Shaped as a command of an agent is, so that both are decided alike
    /// (issue 304).
    ShowCommand {
        command: &'a CommandDescription,
        channel: &'a SecurityAttributes,
    },
    /// Running the session's command `command` in the channel, alike. Whom
    /// the command is for is the command's own word (`CommandDescription::owners_only`).
    ExecuteCommand {
        command: &'a CommandDescription,
        channel: &'a SecurityAttributes,
    },
    /// Seeing that an agent carries out `command` (issue 269) - in `/help`,
    /// in completion, in the participant's snapshot. Carries the agent's
    /// attributes and those of the channel it is asked in.
    ShowAgentCommand {
        command: &'a CommandDescription,
        agent: &'a SecurityAttributes,
        channel: &'a SecurityAttributes,
    },
    /// Asking the agent to carry out `command` (issue 269), alike. Whom the
    /// command is for is the command's own word (`CommandDescription::owners_only`).
    ExecuteAgentCommand {
        command: &'a CommandDescription,
        agent: &'a SecurityAttributes,
        channel: &'a SecurityAttributes,
    },
    CallTool(&'a ToolCall),
}

impl<'a> ActionType<'a> {
    /// Doing `verb` with an entity of `kind` that has `attributes`.
    pub const fn entity(kind: EntityKind, verb: Verb, attributes: &'a SecurityAttributes) -> Self {
        ActionType::Entity { kind, verb, attributes }
    }

    /// Reading an entity of `kind` that has `attributes`.
    pub const fn get(kind: EntityKind, attributes: &'a SecurityAttributes) -> Self {
        Self::entity(kind, Verb::Get, attributes)
    }

    /// Creating an entity of `kind` that is to have `attributes`.
    pub const fn create(kind: EntityKind, attributes: &'a SecurityAttributes) -> Self {
        Self::entity(kind, Verb::Create, attributes)
    }

    /// Changing an entity of `kind` that has `attributes` as stored.
    pub const fn update(kind: EntityKind, attributes: &'a SecurityAttributes) -> Self {
        Self::entity(kind, Verb::Update, attributes)
    }

    /// Deleting an entity of `kind` that has `attributes` as stored.
    pub const fn delete(kind: EntityKind, attributes: &'a SecurityAttributes) -> Self {
        Self::entity(kind, Verb::Delete, attributes)
    }

    /// Being told that an entity of `kind` with `attributes` was deleted.
    pub const fn hear_deleted(kind: EntityKind, attributes: &'a SecurityAttributes) -> Self {
        Self::entity(kind, Verb::HearDeleted, attributes)
    }

    /// Restoring a deleted entity of `kind` that has `attributes`.
    pub const fn restore(kind: EntityKind, attributes: &'a SecurityAttributes) -> Self {
        Self::entity(kind, Verb::Restore, attributes)
    }

    /// Purging an entity of `kind` that has `attributes`.
    pub const fn purge(kind: EntityKind, attributes: &'a SecurityAttributes) -> Self {
        Self::entity(kind, Verb::Purge, attributes)
    }

    /// Doing a kind's own `verb` with an entity of `kind` that has
    /// `attributes`, such as using a skill (its verb `USE`).
    pub const fn custom(
        kind: EntityKind,
        verb: &'static CustomVerb,
        attributes: &'a SecurityAttributes,
    ) -> Self {
        Self::entity(kind, Verb::Custom(verb), attributes)
    }

    /// The action for the log: its kind and what identifies what it is
    /// about, never content - an act on an entity by its verb and kind
    /// (`GetSession`, `UseSkill`), a tool call by its function, not its
    /// arguments.
    pub fn describe(&self) -> String {
        match self {
            ActionType::Entity { kind, verb, .. } => format!("{}{}", verb.name(), kind.title()),
            ActionType::List(kind) => format!("List({kind})"),
            ActionType::ReadAgentTools { .. } => "ReadAgentTools".into(),
            ActionType::LeaveChannel(_) => "LeaveChannel".into(),
            ActionType::LeaveSession(_) => "LeaveSession".into(),
            ActionType::ModifyMessage { author, .. } => format!("ModifyMessage(of {author})"),
            ActionType::RevokeMessage { author, .. } => format!("RevokeMessage(of {author})"),
            ActionType::Reclassify(target) => format!("Reclassify({target:?})"),
            ActionType::ShowCommand { command, .. } => format!("ShowCommand(/{})", command.name),
            ActionType::ExecuteCommand { command, .. } => {
                format!("ExecuteCommand(/{})", command.name)
            }
            ActionType::ShowAgentCommand { command, .. } => {
                format!("ShowAgentCommand(/{})", command.name)
            }
            ActionType::ExecuteAgentCommand { command, .. } => {
                format!("ExecuteAgentCommand(/{})", command.name)
            }
            ActionType::CallTool(call) => format!("CallTool({})", call.function_name),
        }
    }

    /// This action as refused (issue 323): named by what it is about - the kind of an entity, or
    /// what one of the kernel's own actions concerns - and described as the log describes it.
    pub fn refused(&self) -> Refused {
        let subject = match self {
            ActionType::Entity { kind, .. } | ActionType::List(kind) => kind.name(),
            ActionType::ReadAgentTools { .. } => "agent",
            ActionType::LeaveSession(_) => "session",
            ActionType::LeaveChannel(_) => "channel",
            ActionType::ModifyMessage { .. } | ActionType::RevokeMessage { .. } => "message",
            ActionType::Reclassify(_) => "classification",
            ActionType::ShowCommand { .. }
            | ActionType::ExecuteCommand { .. }
            | ActionType::ShowAgentCommand { .. }
            | ActionType::ExecuteAgentCommand { .. } => "command",
            ActionType::CallTool(_) => "tool",
        };
        Refused { subject, action: self.describe() }
    }
}

/// What is done with a stored entity (`ActionType::Entity`, issue 323):
/// the verbs every kind has, and those a kind brings of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Get,
    Create,
    Update,
    Delete,
    /// Reading what was deleted - marked, not purged (issue 164): one
    /// entity, or each of a listing.
    ReadDeleted,
    /// Being told that an entity was deleted (issue 332): allowed to whom
    /// reading it was until then, by the groups it was read by as well,
    /// though they went with it. An event's, not a store's.
    HearDeleted,
    /// Taking the mark of a deletion away (issue 164).
    Restore,
    /// Removing an entity for good, marked or not, with what belongs to it
    /// (issue 164) - an administrator's act, or a retention policy's (issue
    /// 07).
    Purge,
    /// A verb of one kind or a few, decided by what it requires.
    Custom(&'static CustomVerb),
}

impl Verb {
    /// Its name, as `describe` gives it.
    pub fn name(self) -> &'static str {
        match self {
            Verb::Get => "Get",
            Verb::Create => "Create",
            Verb::Update => "Update",
            Verb::Delete => "Delete",
            Verb::ReadDeleted => "ReadDeleted",
            Verb::HearDeleted => "HearDeleted",
            Verb::Restore => "Restore",
            Verb::Purge => "Purge",
            Verb::Custom(custom) => custom.name,
        }
    }
}

/// A verb a kind brings beside those every kind has (issue 323), such as using a skill or writing a
/// workspace's files. A policy decides it by what it `requires`, its `Entitlement`: a right the
/// policy knows, so that a verb can be mapped onto a right, never invent one. A policy that decides
/// one verb of one kind otherwise tells it by its kind and `name`.
#[derive(Debug, PartialEq, Eq)]
pub struct CustomVerb {
    /// Its name, unique among the verbs of a kind.
    pub name: &'static str,
    pub requires: Entitlement,
}

/// What entitles one to do a `CustomVerb` (issue 642): a right every policy knows, which the verb
/// is mapped onto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entitlement {
    /// What an access list grants - `Read`, `Write`, `Join` -, to whom `to` names: by an entry of
    /// the access list, by owning the entity, and by whatever else a policy grants it for - the
    /// ownership policy, for `PrincipalOrCaller`, what the system owns to everyone.
    Granted { grant: Grant, to: Grantee },
    /// Owning the entity.
    Ownership,
}

/// Whose right counts for a granted verb (issue 642): what a participant may do in the place it
/// takes part in, it may do as itself; what someone does as the one who answers for an agent or a
/// resource needs the principal's own right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grantee {
    /// The principal's right, or the caller's itself - an agent's in what it takes part in
    /// (issue 264).
    PrincipalOrCaller,
    /// The principal's own right, granted by an entry or by owning the entity - never implied, by
    /// the system owning it or otherwise: for what someone does as the one who answers for an
    /// agent - approving its calls (issue 14) - or for what the system keeps to itself unless it
    /// grants it, a secret of the configuration (issue 310).
    Principal,
}

/// Taking oneself into a session or a channel (issue 221) - what an access
/// list grants `Join`; whoever may change it takes in anyone without it.
/// Asked in the context of the one who joins.
pub const JOIN: CustomVerb = CustomVerb {
    name: "Join",
    requires: Entitlement::Granted { grant: Grant::Join, to: Grantee::PrincipalOrCaller },
};

/// Changing the content of what is stored, beside reading it (issue 23) - what an access list
/// grants `Write`. A verb any kind may use, the kernel's or a plugin's (issue 328), for what is
/// written to rather than changed as a whole: a workspace's files, say.
pub const WRITE: CustomVerb = CustomVerb {
    name: "Write",
    requires: Entitlement::Granted { grant: Grant::Write, to: Grantee::PrincipalOrCaller },
};

/// Ending the turns under way in a channel, or in one of its threads (issues 235, 243, 557): an act
/// in the conversation, which whoever reads the channel does - a participant as itself.
pub const CANCEL: CustomVerb = CustomVerb {
    name: "Cancel",
    requires: Entitlement::Granted { grant: Grant::Read, to: Grantee::PrincipalOrCaller },
};

/// Waking a channel's sleeping agents deliberately, as opposed to waking them by sending them
/// something - an act in the conversation, as cancelling is.
pub const WAKE: CustomVerb = CustomVerb {
    name: "Wake",
    requires: Entitlement::Granted { grant: Grant::Read, to: Grantee::PrincipalOrCaller },
};

/// Opening a thread of a channel (issue 557): a conversation of its own within it, with whom it is
/// founded with - whom the opener acts for, or agents of their own -, taken in by it; an act in the
/// conversation, as cancelling is.
pub const OPEN_THREAD: CustomVerb = CustomVerb {
    name: "OpenThread",
    requires: Entitlement::Granted { grant: Grant::Read, to: Grantee::PrincipalOrCaller },
};

/// Asking an agent of a channel to answer again instead of one of its messages, or of its answer
/// under way (issues 234, 235): an act in the conversation, as cancelling is, not on the agent.
pub const RETRY: CustomVerb = CustomVerb {
    name: "Retry",
    requires: Entitlement::Granted { grant: Grant::Read, to: Grantee::PrincipalOrCaller },
};

/// Answering - or declining to answer - the questions an agent's tool call asks in a channel
/// (issue 165): an act in the conversation, as asking for another answer is. Whether the one
/// answering was asked is the agent's to check, not the policy's.
pub const ANSWER: CustomVerb = CustomVerb {
    name: "Answer",
    requires: Entitlement::Granted { grant: Grant::Read, to: Grantee::PrincipalOrCaller },
};

/// Answering whether a tool call of an agent may run (issue 14): an answer that counts for the
/// approval it was asked for, by whoever answers for the agent - who reads it, by their own right.
pub const APPROVE: CustomVerb = CustomVerb {
    name: "Approve",
    requires: Entitlement::Granted { grant: Grant::Read, to: Grantee::Principal },
};

/// Reading what an agent's model saw when it produced a message - its system prompt, internal
/// messages and tool results included (issue 06): its owner's alone.
pub const READ_CONTEXT: CustomVerb =
    CustomVerb { name: "ReadContext", requires: Entitlement::Ownership };

/// Reading which components an agent was built from in a channel, the bundles it includes resolved
/// (issue 270): its configuration, with what was shared with its owner - its owner's alone.
pub const READ_COMPONENTS: CustomVerb =
    CustomVerb { name: "ReadComponents", requires: Entitlement::Ownership };

/// Stopping a running session - all its channels and actors - without deleting it: it stops for
/// everybody in it, so it is its owner's alone.
pub const STOP: CustomVerb = CustomVerb { name: "Stop", requires: Entitlement::Ownership };

/// Changing the classification of what is stored as a whole (issue 133) - a channel, say -, its
/// owner's: a verb any kind may use, the kernel's or a plugin's. Whether the new classification may
/// be given there is the `ConfidentialityPolicy`'s, asked beside it (issue 304).
pub const RECLASSIFY: CustomVerb =
    CustomVerb { name: "Reclassify", requires: Entitlement::Ownership };

/// What is reclassified (`ActionType::Reclassify`, issue 133), with who it
/// belongs to; a channel itself is reclassified by its verb (`RECLASSIFY`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reclassified<'a> {
    /// A message of the channel, written by `author`; with the channel's
    /// attributes, since its owner owns what is in it.
    Message { author: ActorId, attributes: &'a SecurityAttributes },
    /// A note, public or private, of the agent `author` in the channel;
    /// with the channel's attributes, as a message, for a policy that
    /// decides by them (issue 312) - the ownership policy decides by
    /// authorship alone.
    Note { author: ActorId, attributes: &'a SecurityAttributes },
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::session::Session;
    use caelumora_domain::store::Stored;
    use caelumora_domain::tool::testing::make_tool_call;

    #[test]
    fn an_action_is_described_without_its_content() {
        let call = ToolCall {
            id: None,
            arguments: serde_json::json!({ "query": "secret plans" }),
            ..make_tool_call("web_search")
        };
        let described = ActionType::CallTool(&call).describe();
        assert_eq!(described, "CallTool(web_search)");
        assert!(!described.contains("secret plans"), "no arguments in the log");
        assert_eq!(
            ActionType::get(Session::KIND, &SecurityAttributes::systems()).describe(),
            "GetSession"
        );
    }
}
