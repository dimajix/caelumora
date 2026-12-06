//! What a skill is asked about beside what every kind is (issues 22, 640): the skill's own verb,
//! which `AccessQuestions::may` asks like the verbs every kind has.

use caelumora_domain::security::Grant;
use caelumora_security::{CustomVerb, Entitlement, Grantee};

/// Loading a skill into a turn (issue 22): what the agent then follows,
/// asked in the turn's context - the agent for its owner, whoever asked as
/// initiator. Apart from reading, so that a policy can let a skill be read
/// but not used, or the other way round; granted as reading by default.
/// Whether its classification may flow into the channel is asked besides
/// (`may_publish`).
pub const USE: CustomVerb = CustomVerb {
    name: "Use",
    requires: Entitlement::Granted { grant: Grant::Read, to: Grantee::PrincipalOrCaller },
};
