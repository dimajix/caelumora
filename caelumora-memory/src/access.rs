//! What an agent's memory is asked about beside what every kind is (issues 133, 518, 640): the
//! memory's own verb, which `AccessQuestions::may` asks like the verbs every kind has.

use caelumora_security::{CustomVerb, Entitlement};

/// Reclassifying an entry of an agent's memory: released, or raised. The memory's owner's, the
/// agent's owner - for whom the agent acts. Whether the new classification may be given there is
/// asked besides (`may_publish`).
pub const RECLASSIFY: CustomVerb =
    CustomVerb { name: "Reclassify", requires: Entitlement::Ownership };
