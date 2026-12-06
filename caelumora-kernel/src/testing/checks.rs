//! What the policy of the security suite was asked while an action ran (issue 633): its checks,
//! in order, each with the context it was asked in and the answer - the questions in order
//! (`Checks::lines`), the permissions the action needs (`Checks::permissions`), and the order every
//! action keeps, checked over all of them (`Checks::assert_in_order`).

use caelumora_domain::actor::ActorId;
use std::collections::BTreeSet;
use std::fmt;

/// What a check asked, as far as the order of SECURITY.md (*The order*) tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Asking {
    /// Reading an entity, a listing or what was deleted, or being told of a deletion, which is
    /// allowed as reading is: reaching it.
    Read,
    /// Whether this participant is cleared: of others, for another than whoever acts; for an agent,
    /// cleared as its owner, its own, though no reach (`Check::reaches`).
    Clearance(ActorId),
    /// The flow of what is asked for (`Publish`, `CopyInformation`): the actor's own request.
    Flow,
    /// Any other permission.
    Permission,
}

/// One question the policy was asked, in a context, and its answer.
#[derive(Debug, Clone)]
pub(super) struct Check {
    pub(super) principal: ActorId,
    pub(super) caller: ActorId,
    pub(super) owner: ActorId,
    pub(super) initiator: ActorId,
    pub(super) asking: Asking,
    /// As the recorder writes it: who, what of whose, and the answer.
    pub(super) line: String,
    pub(super) allowed: bool,
}

impl Check {
    /// Who acts: the caller, or the principal where there is none.
    fn acting(&self) -> ActorId {
        match self.caller {
            ActorId::None => self.principal,
            caller => caller,
        }
    }

    /// On whose word it was asked: the initiator, or whoever acts where there is none.
    fn on_word_of(&self) -> ActorId {
        match self.initiator {
            ActorId::None => self.acting(),
            initiator => initiator,
        }
    }

    /// Whether `participant` is whoever acts, as a clearance counts them: themselves, or, for an
    /// agent, its owner, whose clearance it acts with (`cleared_for`).
    fn is_acting(&self, participant: ActorId) -> bool {
        participant == self.acting() || participant == self.owner
    }

    /// Whether it reaches something for one who acts for themselves, on their own word: reading it,
    /// or being cleared oneself. An agent acts with another's rights, so what it reads - whether it
    /// may run, too - is never a reach of its own.
    fn reaches(&self) -> bool {
        let reaching = match self.asking {
            Asking::Read => true,
            Asking::Clearance(participant) => self.is_acting(participant),
            Asking::Flow | Asking::Permission => false,
        };
        let for_themselves = self.acting() == self.principal && self.on_word_of() == self.principal;
        reaching && for_themselves
    }

    /// Whether it asks something of others on the word of whoever asked: someone else acting on
    /// it - an agent, or another on their word -, or whether another participant is cleared.
    fn asks_of_others(&self) -> bool {
        let of_another = matches!(self.asking, Asking::Clearance(p) if !self.is_acting(p));
        self.acting() != self.on_word_of() || of_another
    }

    /// Whether the system itself asked it, in its own name, which may do everything.
    pub(super) fn of_the_system(&self) -> bool {
        let system = ActorId::System;
        self.principal == system && self.acting() == system && self.on_word_of() == system
    }

    /// Whether the kernel asked it on its own, with someone else acting and in their name.
    fn asked_by_the_system(&self) -> bool {
        let system = ActorId::System;
        self.initiator == system && self.principal != system && self.caller != system
    }

    /// Whether it refuses whoever asked, acting themselves, a permission of their own.
    fn refuses_own_permission(&self) -> bool {
        self.asking == Asking::Permission && !self.allowed && self.acting() == self.on_word_of()
    }
}

/// What the policy was asked in someone's name while an action ran, in order (`World::asked`).
pub struct Checks {
    checks: Vec<Check>,
}

impl Checks {
    pub(super) fn new(checks: Vec<Check>) -> Self {
        Self { checks }
    }

    /// Without what the kernel asked on its own, in someone's name.
    pub(super) fn without_the_systems(self) -> Self {
        let checks = self.checks.into_iter().filter(|check| !check.asked_by_the_system());
        Self { checks: checks.collect() }
    }

    /// The questions in order, as recorded: for a test whose point is the order.
    pub fn lines(&self) -> Vec<String> {
        self.checks.iter().map(|check| check.line.clone()).collect()
    }

    /// Each question once, but the reaches answered yes - what one who acts for themselves reads on
    /// their own word, and their own clearance: the permissions the action needs. A reach that
    /// every allowed actor passes tells nothing of them; who may not reach is refused by it, so it
    /// stays where it is answered no.
    pub fn permissions(&self) -> BTreeSet<String> {
        let needed = self.checks.iter().filter(|check| !(check.reaches() && check.allowed));
        needed.map(|check| check.line.clone()).collect()
    }

    /// Panics where someone was refused a permission of their own after something was asked of
    /// others on their word (SECURITY.md, *The order*, rule 3): who may not do something learns
    /// nothing of the others on the way.
    pub(super) fn assert_in_order(&self) {
        if let Some((refused, asked)) = self.out_of_order() {
            panic!(
                "{:?} was refused after {:?} was asked of others on their word: {self:#?}",
                self.checks[refused], self.checks[asked]
            );
        }
    }

    /// The first refusal of a permission of one's own and what was asked of others on the same
    /// word before it, if any.
    fn out_of_order(&self) -> Option<(usize, usize)> {
        self.checks.iter().enumerate().filter(|(_, check)| check.refuses_own_permission()).find_map(
            |(refused, check)| {
                let word = check.on_word_of();
                let before = &self.checks[..refused];
                let asked =
                    before.iter().position(|c| c.on_word_of() == word && c.asks_of_others());
                asked.map(|asked| (refused, asked))
            },
        )
    }
}

impl fmt::Debug for Checks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.checks.iter().map(|check| &check.line)).finish()
    }
}

/// `lines`, as `Checks::lines` gives them.
pub fn lines(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| line.to_string()).collect()
}

/// `lines`, as `Checks::permissions` gives them.
pub fn permissions(lines: &[&str]) -> BTreeSet<String> {
    lines.iter().map(|line| line.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::user::UserId;

    /// A check asked by `caller`, with the rights of `principal`, its owner, on the word of
    /// `initiator`.
    fn asked(
        (principal, caller, initiator): (ActorId, ActorId, ActorId),
        asking: Asking,
        line: &str,
        allowed: bool,
    ) -> Check {
        Check {
            principal,
            caller,
            owner: principal,
            initiator,
            asking,
            line: line.to_string(),
            allowed,
        }
    }

    /// A check asked in `who`'s own name.
    fn own(who: ActorId, asking: Asking, line: &str, allowed: bool) -> Check {
        asked((who, who, who), asking, line, allowed)
    }

    fn user() -> ActorId {
        ActorId::User(UserId::new())
    }

    fn agent() -> ActorId {
        ActorId::Agent(AgentId::new())
    }

    /// Issue 198, F2, as the suite recorded it before: bob, who may not change alice's session, was
    /// refused creating a channel in it only after carol's clearance had been asked.
    #[test]
    #[should_panic(expected = "bob: UpdateSession(alice's) no")]
    fn a_refusal_after_a_clearance_of_another_is_out_of_order() {
        let (bob, carol) = (user(), user());
        Checks::new(vec![
            own(bob, Asking::Clearance(bob), "bob: Cleared(bob) yes", true),
            own(bob, Asking::Clearance(carol), "bob: Cleared(carol) yes", true),
            own(bob, Asking::Permission, "bob: UpdateSession(alice's) no", false),
        ])
        .assert_in_order();
    }

    /// Issue 312, item 1: adding an agent asked its personality in its name before whether the
    /// actor may change the channel.
    #[test]
    #[should_panic(expected = "bob: UpdateChannel(alice's) no")]
    fn a_refusal_after_a_question_in_an_agents_name_on_ones_word_is_out_of_order() {
        let (alice, bob) = (user(), user());
        let line = "alice as helper, asked by bob: GetPersonality(alice's) yes";
        Checks::new(vec![
            asked((alice, agent(), bob), Asking::Read, line, true),
            own(bob, Asking::Permission, "bob: UpdateChannel(alice's) no", false),
        ])
        .assert_in_order();
    }

    /// What is asked of others on someone else's word, and what one reads in one's own name, comes
    /// before a refusal of one's own without breaking the order; so does a refusal of others.
    #[test]
    fn what_is_asked_on_another_word_or_of_ones_own_keeps_the_order() {
        let (alice, bob, helper) = (user(), user(), agent());
        Checks::new(vec![
            asked((alice, helper, alice), Asking::Flow, "alice as helper: Publish yes", true),
            own(bob, Asking::Read, "bob: GetUser(system's) yes", true),
            own(bob, Asking::Permission, "bob: ReadContextAgent(alice's) no", false),
            own(alice, Asking::Permission, "alice: UpdateChannel(alice's) yes", true),
            asked(
                (alice, helper, alice),
                Asking::Read,
                "alice as helper: GetPersonality no",
                false,
            ),
        ])
        .assert_in_order();
    }

    /// An agent acting on its own is cleared as its owner, which asks nothing of others before a
    /// refusal of its own; acting with its owner's rights, its clearance is among the permissions.
    #[test]
    fn an_agent_cleared_as_its_owner_asks_nothing_of_others() {
        let (alice, helper) = (user(), agent());
        let on_its_own = (alice, helper, helper);
        let cleared = "alice as helper: Cleared(alice) yes";
        let refused = "alice as helper: WriteWorkspace no";
        let checks = Checks::new(vec![
            asked(on_its_own, Asking::Clearance(alice), cleared, true),
            asked(on_its_own, Asking::Permission, refused, false),
        ]);
        checks.assert_in_order();
        assert_eq!(checks.permissions(), permissions(&[cleared, refused]));
    }

    /// What an agent reads stays among the permissions, on its own word as on its owner's.
    #[test]
    fn what_an_agent_reads_is_a_permission() {
        let (alice, helper) = (user(), agent());
        let its_own = "alice as helper: GetPersonality(bob's) yes";
        let on_her_word = "alice as helper: GetSession(alice's) yes";
        let checks = Checks::new(vec![
            asked((alice, helper, helper), Asking::Read, its_own, true),
            asked((alice, helper, alice), Asking::Read, on_her_word, true),
        ]);
        assert_eq!(checks.permissions(), permissions(&[its_own, on_her_word]));
    }

    /// What one reads on another's word is no reach of one's own, and stays among the permissions.
    #[test]
    fn what_one_reads_on_anothers_word_is_a_permission() {
        let (alice, bob) = (user(), user());
        let line = "alice, asked by bob: GetSession(alice's) yes";
        let checks = Checks::new(vec![asked((alice, alice, bob), Asking::Read, line, true)]);
        assert_eq!(checks.permissions(), permissions(&[line]));
    }

    /// The permissions are each question once, without the reaches answered yes - one's own reading
    /// and clearance -, but with a reach refused and the clearance of another.
    #[test]
    fn the_permissions_leave_out_the_reaches_answered_yes() {
        let (alice, bob) = (user(), user());
        let checks = Checks::new(vec![
            own(alice, Asking::Read, "alice: GetSession(alice's) yes", true),
            own(alice, Asking::Clearance(alice), "alice: Cleared(alice) yes", true),
            own(alice, Asking::Clearance(bob), "alice: Cleared(bob) yes", true),
            own(alice, Asking::Permission, "alice: UpdateSession(alice's) yes", true),
            own(alice, Asking::Read, "alice: GetSession(alice's) yes", true),
            own(alice, Asking::Permission, "alice: UpdateSession(alice's) yes", true),
            own(bob, Asking::Read, "bob: GetChannel(alice's) no", false),
        ]);
        assert_eq!(
            checks.permissions(),
            permissions(&[
                "alice: Cleared(bob) yes",
                "alice: UpdateSession(alice's) yes",
                "bob: GetChannel(alice's) no",
            ])
        );
        assert_eq!(checks.lines().len(), 7, "in order, as asked");
    }

    /// The system itself is no one's permission; what the kernel asks on its own in someone's name
    /// is left out of what an action asks, but the system acting on someone's behalf is theirs.
    #[test]
    fn what_the_system_asks_is_told_apart_from_what_it_asks_for_someone() {
        let (alice, helper, system) = (user(), agent(), ActorId::System);
        assert!(own(system, Asking::Read, "system: GetSession(alice's) yes", true).of_the_system());
        let for_alice = asked((alice, system, system), Asking::Read, "alice as system", true);
        assert!(!for_alice.of_the_system(), "with alice's rights");
        let checks = Checks::new(vec![
            asked((alice, alice, system), Asking::Read, "alice, asked by system", true),
            asked((system, helper, system), Asking::Read, "system as helper", true),
            for_alice,
            own(alice, Asking::Read, "alice", true),
        ]);
        assert_eq!(
            checks.without_the_systems().lines(),
            lines(&["system as helper", "alice as system", "alice"])
        );
    }
}
