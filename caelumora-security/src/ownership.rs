//! The access policy of a process (issues 11, 23), deciding by who owns
//! an entity and whom its access list names.

use crate::access::check_one_by_one;
use crate::{
    AccessPolicy, ActionType, Admission, Entitlement, Grantee, Memberships, NoMemberships,
    SecurityContext, Verb, APPROVE, RECLASSIFY,
};
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::Agent;
use caelumora_domain::group::{Group, GroupId};
use caelumora_domain::security::{Grant, SecurityAttributes};
use caelumora_domain::store::{EntityKind, Stored};
use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The ownership policy (issues 11, 23): what is yours you may do
/// everything with, what an access list grants you you may read and use,
/// what belongs to the system everybody may read and use - but for what a
/// verb grants the principal alone (`Grantee::Principal`), a secret (issue
/// 310) - and nobody acts in someone else's name.
///
/// - The system itself (`SecurityContext::is_system`) may do everything; the system acting on
///   someone's behalf is judged as them (issue 477).
/// - Reading - which also covers using, e.g. starting a session from a template, or working on a
///   workspace outside a session - is allowed to the owner, to whom an entry of the access list
///   grants it, and to everybody for entities owned by the system. An agent reads what its owner
///   may read, and what it takes part in itself - a participant as the caller (issue 264); what
///   it may do in the place it takes part in - acting in the conversation, joining, writing, using
///   a skill -, it does as itself too, and everything else as its owner (issue 642).
/// - Being told of a deletion is allowed to whom reading it was until then;
///   a deleted group grants nothing else.
/// - Creating is allowed only with the owner whoever makes it gives what they make
///   (`AccessPolicy::owner_of_new`, issue 641): a person themselves, or what their agent makes;
///   the system only a kind of configuration.
/// - Changing, deleting and stopping are the owner's alone, and so is reading what an
///   agent saw: its context holds more than the conversation - its system
///   prompt, internal steps, tool results.
/// - Cancelling or waking a channel, opening a thread in it, asking an agent there to answer again
///   and answering its questions is allowed to whoever may read it, a participant as itself.
/// - Leaving a channel or a session (`LeaveChannel`, `LeaveSession`) is allowed to everybody,
///   asked in the context of the one who leaves: whether they are the caller's own is the
///   kernel's to ask.
/// - Joining a session or channel (`JOIN`) is allowed to whom an entry
///   grants `Join`, asked in the context of the one who joins.
/// - What may flow where, and who is cleared for what, is not its to decide:
///   the `ConfidentialityPolicy` decides it beside it (issue 304, reversing
///   issue 138).
/// - A channel may be reclassified by its owner, a message or a note by its
///   author or the channel's owner; an entry of an agent's memory by the
///   memory's owner, as the memory plugin asks it (issue 518).
/// - A tool call of an agent is approved by the agent's owner and whom its
///   access list lets read it (issue 14).
/// - Using a secret (`UseSecret`) is allowed to whom an entry of its vault's access list grants
///   it - an agent by its owner -, and to nobody else but the system (issue 310).
/// - Searching and listing are allowed; their results are narrowed to what
///   the caller may read. Tool calls and commands are governed elsewhere for
///   now (issues 12 and 23).
///
/// What it decides of an entity, it decides by the `Admission` it gives for
/// the verb (issue 332), which a store narrows a list by; the other actions
/// are decided by an admission as well, reading or owning.
///
/// Who "you" are is the context's principal: the person whose rights its
/// caller exercises - a user themselves, an agent its owner, whoever asked
/// it (issue 255). An agent is its owner's delegate: the owner checks the
/// request where a call is admitted, and the asker lends it nothing.
#[derive(Debug)]
pub struct OwnershipPolicy {
    memberships: Arc<dyn Memberships>,
}

impl Default for OwnershipPolicy {
    fn default() -> Self {
        Self { memberships: Arc::new(NoMemberships) }
    }
}

impl OwnershipPolicy {
    /// The policy knowing of no memberships.
    pub fn new() -> Self {
        Self::default()
    }

    /// The policy, learning who belongs to a group from `memberships`.
    pub fn with_memberships(memberships: Arc<dyn Memberships>) -> Self {
        Self { memberships }
    }

    /// Whether the context answers for the agent with `agent` attributes - runs the commands that
    /// are its owners' (issue 269): who may approve its calls (`APPROVE`, issue 14), its owner or
    /// whom its access list lets read it, by their own right, also in someone else's channel.
    async fn answers_for(&self, agent: &SecurityAttributes, context: &SecurityContext) -> bool {
        self.admission_for(context, Agent::KIND, Verb::Custom(&APPROVE))
            .admits(agent, self.memberships.as_ref())
            .await
    }

    /// Whether the principal, or the caller itself, may read an entity with `attributes`
    /// (`granting_as_caller`): who may invoke what is not for the owners alone - an agent's
    /// operation, a command of the session -, as who reads the channel (issues 304, 645).
    async fn reads_as_caller(
        &self,
        attributes: &SecurityAttributes,
        context: &SecurityContext,
    ) -> bool {
        self.granting_as_caller(context, Grant::Read)
            .admits(attributes, self.memberships.as_ref())
            .await
    }

    /// Whether the principal owns an entity with `attributes`.
    async fn owns(&self, attributes: &SecurityAttributes, context: &SecurityContext) -> bool {
        Self::owning(context).admits(attributes, self.memberships.as_ref()).await
    }

    /// Whether the principal may do with an entity with `attributes` what
    /// `needed` asks for, as `granting` admits.
    async fn granted(
        &self,
        attributes: &SecurityAttributes,
        needed: Grant,
        context: &SecurityContext,
    ) -> bool {
        self.granting(context, needed, &[context.principal_id])
            .admits(attributes, self.memberships.as_ref())
            .await
    }

    /// The admission for `verb` on an entity of `kind` of a context other than the system's,
    /// which may do everything.
    fn admission_for(&self, context: &SecurityContext, kind: EntityKind, verb: Verb) -> Admission {
        match verb {
            // Reading: what the principal may read, or the caller itself - an agent what it takes
            // part in (issue 264).
            Verb::Get => self.granting_as_caller(context, Grant::Read),
            // Told of a deletion: whom reading admitted until then, also by
            // the groups that went with it.
            Verb::HearDeleted => {
                Admission { deleted_groups: true, ..self.granting_as_caller(context, Grant::Read) }
            }
            // Creating only with the owner whoever makes it gives what they make (issue 641);
            // changing, deleting, and what was deleted, only for the owner.
            Verb::Create => Admission {
                actors: self.owner_of_new(context, kind).into_iter().collect(),
                ..Admission::default()
            },
            Verb::Update | Verb::Delete | Verb::ReadDeleted | Verb::Restore => {
                Self::owning(context)
            }
            // Until there is an administrator (issue 125): the system
            // alone, as the retention policy (issue 07) acts.
            Verb::Purge => Admission::default(),
            // What entitles one to a kind's own verb (issues 323, 642): using a skill is granted
            // as reading it - what the owner may read the agent may follow (issue 22) -, changing
            // a workspace's files or adding an artifact's version as writing (issue 23); to whom
            // its `Grantee` names.
            Verb::Custom(custom) => match custom.requires {
                // The principal, or an agent taking part itself.
                Entitlement::Granted { grant, to: Grantee::PrincipalOrCaller } => {
                    self.granting_as_caller(context, grant)
                }
                // The principal's own right - approving an agent's calls (issue 14), using a
                // secret (issue 310): what the system owns is not everyone's, and an agent is
                // granted it by its owner alone, not as the caller.
                Entitlement::Granted { grant, to: Grantee::Principal } => Admission {
                    systems: false,
                    ..self.granting(context, grant, &[context.principal_id])
                },
                Entitlement::Ownership => Self::owning(context),
            },
        }
    }

    /// What the principal owns - nobody's for an empty context.
    fn owning(context: &SecurityContext) -> Admission {
        Admission { actors: Self::named(&[context.principal_id]), ..Admission::default() }
    }

    /// What grants `needed` to the principal or to the caller itself - an
    /// agent for what it takes part in (issue 264).
    fn granting_as_caller(&self, context: &SecurityContext, needed: Grant) -> Admission {
        self.granting(context, needed, &[context.principal_id, context.caller_id])
    }

    /// What is the system's, what one of `actors` owns, or what an entry of its access list grants
    /// `needed` - to one of them, by the owner's roles and the caller's limit (issue 605), and, if
    /// one of them may be granted a right (`grantable`, issue 641), to everyone.
    fn granting(&self, context: &SecurityContext, needed: Grant, actors: &[ActorId]) -> Admission {
        let actors = Self::named(actors);
        Admission {
            everyone: actors.iter().any(|actor| self.grantable(*actor)),
            actors,
            systems: true,
            grant: Some(needed),
            roles: context.roles.clone(),
            limiting_roles: context.limiting_roles.clone(),
            deleted_groups: false,
        }
    }

    /// The actors an owner or an entry may name of `actors`: each once, and
    /// nobody for `ActorId::None`.
    fn named(actors: &[ActorId]) -> Vec<ActorId> {
        let mut named: Vec<ActorId> = Vec::new();
        for actor in actors {
            if *actor != ActorId::None && !named.contains(actor) {
                named.push(*actor);
            }
        }
        named
    }
}

#[async_trait]
impl AccessPolicy for OwnershipPolicy {
    async fn check(&self, context: &SecurityContext, action: ActionType<'_>) -> bool {
        if context.is_system() {
            return true;
        }
        match action {
            ActionType::Entity { kind, verb, attributes: a } => {
                self.admission_for(context, kind, verb).admits(a, self.memberships.as_ref()).await
            }
            ActionType::List(_) => true,
            // What an agent can do is read by whoever reads the agent, and by
            // every participant of the channel it works in with them.
            ActionType::ReadAgentTools { agent, channel } => {
                self.granted(agent, Grant::Read, context).await
                    || self.granted(channel, Grant::Read, context).await
            }
            // An agent's operation is invoked by whoever takes part in the channel - who reads
            // it -, its principal or the participant who acts itself (issue 645, 642's rule), as
            // what is read is; unless it is for the agent's owners alone, as approving its calls
            // is (issue 269).
            ActionType::InvokeOperation { operation, agent, channel } => {
                if operation.owners_only {
                    self.answers_for(agent, context).await
                } else {
                    self.reads_as_caller(channel, context).await
                }
            }
            // A command of the session alike (issues 304, 645): who reads the channel, as an
            // agent's operation is invoked, or for the owners alone, whoever may change the
            // channel.
            ActionType::ShowCommand { command, channel }
            | ActionType::ExecuteCommand { command, channel } => {
                if command.owners_only {
                    self.owns(channel, context).await
                } else {
                    self.reads_as_caller(channel, context).await
                }
            }
            // What someone wrote is its author's: who said it, not whom they acted for. Its
            // classification is the holder's owner's besides, as what is in the holder is.
            ActionType::Authored { verb, author, holder, .. } => {
                (author == context.caller_id && author != ActorId::None)
                    || (verb == Verb::Custom(&RECLASSIFY) && self.owns(holder, context).await)
            }
            // Leaving takes nothing from anyone: who may not leave would be held in a
            // conversation. Whose participant it is the kernel asks before.
            ActionType::LeaveChannel(_) | ActionType::LeaveSession(_) => true,
            // A hook for another policy (issue 24): what decides a call
            // today is the tools offered and the place's rules.
            ActionType::CallTool(_) => true,
        }
    }

    /// A verb on entities decided for every context by its admission, as
    /// `check` decides it, over memberships read once for the question
    /// (`ReadOnce`): a group named in the attributes is read once, however
    /// many contexts ask (issue 503). Any other action is asked context by
    /// context.
    async fn check_each(&self, contexts: &[SecurityContext], action: ActionType<'_>) -> Vec<bool> {
        let ActionType::Entity { kind, verb, attributes } = action else {
            return check_one_by_one(self, contexts, action).await;
        };
        let memberships = ReadOnce::new(self.memberships.as_ref());
        let mut allowed = Vec::with_capacity(contexts.len());
        for context in contexts {
            allowed.push(
                context.is_system()
                    || self
                        .admission_for(context, kind, verb)
                        .admits(attributes, &memberships)
                        .await,
            );
        }
        allowed
    }

    /// Nothing narrowed for the system itself, which may do everything; the
    /// admission it decides `check` by for everybody else.
    fn admission(
        &self,
        context: &SecurityContext,
        kind: EntityKind,
        verb: Verb,
    ) -> Option<Admission> {
        (!context.is_system()).then(|| self.admission_for(context, kind, verb))
    }
}

/// The memberships of one question asked of several contexts
/// (`OwnershipPolicy::check_each`): each group read at its first need and
/// answered as read from then on. It lives for that question alone, so that
/// it cannot go stale.
#[derive(Debug)]
struct ReadOnce<'a> {
    memberships: &'a dyn Memberships,
    read: Mutex<HashMap<GroupId, Option<Group>>>,
}

impl<'a> ReadOnce<'a> {
    fn new(memberships: &'a dyn Memberships) -> Self {
        Self { memberships, read: Mutex::new(HashMap::new()) }
    }

    /// The groups read so far; held only between the reads, never across
    /// one.
    fn read(&self) -> MutexGuard<'_, HashMap<GroupId, Option<Group>>> {
        self.read.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl Memberships for ReadOnce<'_> {
    async fn group(&self, id: GroupId) -> Option<Group> {
        if let Some(read) = self.read().get(&id).cloned() {
            return read;
        }
        let group = self.memberships.group(id).await;
        self.read().insert(id, group.clone());
        group
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secret;
    use crate::testing::*;
    use crate::{
        AllowAllPolicy, CustomVerb, ANSWER, APPROVE, CANCEL, JOIN, OPEN_THREAD, READ_COMPONENTS,
        READ_CONTEXT, RECLASSIFY, RETRY, WAKE, WRITE,
    };
    use caelumora_domain::agent::{Agent, AgentId};
    use caelumora_domain::channel::{Channel, ChannelId};
    use caelumora_domain::group::{Group, GroupId};
    use caelumora_domain::operation::OperationDescription;
    use caelumora_domain::role::RoleId;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::Subject;
    use caelumora_domain::session::{Session, SessionId};
    use caelumora_domain::store::{EntityKind, Stored};
    use caelumora_domain::template::SessionTemplate;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_domain::value::operation_name::OperationName;
    use caelumora_domain::value::secret_ref::SecretRef;
    use caelumora_domain::workspace::Workspace;

    /// A plugin's kind (issue 323), as skills are.
    const SKILL: EntityKind = EntityKind::new("skill");

    /// A plugin's verb granted as reading, as using a skill is (issue 22).
    const USE: CustomVerb = CustomVerb {
        name: "Use",
        requires: Entitlement::Granted { grant: Grant::Read, to: Grantee::PrincipalOrCaller },
    };

    fn knowing(known: Known) -> OwnershipPolicy {
        OwnershipPolicy::with_memberships(Arc::new(known))
    }

    /// What `author` wrote in what has `holder` attributes, done with `verb`: a message.
    fn authored(verb: Verb, author: ActorId, holder: &SecurityAttributes) -> ActionType<'_> {
        ActionType::Authored { what: "message", verb, author, holder }
    }

    #[tokio::test]
    async fn a_message_is_its_authors_to_modify_and_take_back() {
        let (alice, bob) = (user(), user());
        let bobs = shared(bob, &[alice]);
        for (author, who, allowed) in [(alice, alice, true), (alice, bob, false)] {
            assert_eq!(
                allows(who, authored(Verb::Update, author, &bobs)).await,
                allowed,
                "modified by {who}: the author's, not the channel owner's"
            );
            assert_eq!(
                allows(who, authored(Verb::Delete, author, &bobs)).await,
                allowed,
                "taken back by {who}"
            );
        }
        let agent = ActorId::Agent(AgentId::new());
        let for_alice = context(alice).next(agent, alice, alice);
        let access_policy = OwnershipPolicy::new();
        assert!(
            access_policy.check(&for_alice, authored(Verb::Delete, agent, &bobs)).await,
            "an agent its own, acting for alice"
        );
        assert!(
            !access_policy.check(&for_alice, authored(Verb::Delete, alice, &bobs)).await,
            "but not alice's: who said it, not whom it acts for"
        );
    }

    #[tokio::test]
    async fn an_agent_is_judged_by_its_owner_not_by_whoever_asked_it() {
        let (alice, bob) = (user(), user());
        let agent = ActorId::Agent(AgentId::new());
        let hers = SecurityAttributes::owned_by(alice);
        let access_policy = OwnershipPolicy::new();
        let asked_by_bob = context(bob).next(agent, alice, alice);
        assert!(
            access_policy.check(&asked_by_bob, ActionType::get(Session::KIND, &hers)).await,
            "with alice's rights, whoever asked"
        );
        assert!(
            access_policy.check(&asked_by_bob, ActionType::update(Session::KIND, &hers)).await,
            "all of them"
        );
        let asked_by_alice = context(alice).next(agent, bob, bob);
        assert!(
            !access_policy.check(&asked_by_alice, ActionType::get(Session::KIND, &hers)).await,
            "asking lends nothing, not even the owner's own rights to another's agent"
        );
    }

    /// Issue 477: only the system itself has the system's rights. Whoever else acts in its name
    /// is judged as any principal is, and the system acting for someone as them.
    #[tokio::test]
    async fn only_the_system_itself_may_do_everything() {
        let (alice, bob) = (user(), user());
        let (hers, his) = (SecurityAttributes::owned_by(alice), SecurityAttributes::owned_by(bob));
        let access_policy = OwnershipPolicy::new();
        let system = SecurityContext::system();
        assert!(access_policy.check(&system, ActionType::delete(Session::KIND, &hers)).await);
        let agent = ActorId::Agent(AgentId::new());
        let in_its_name = system.next(agent, ActorId::System, ActorId::System);
        assert!(
            !access_policy.check(&in_its_name, ActionType::get(Session::KIND, &hers)).await,
            "an agent in the system's name: no right of the system's"
        );
        assert!(
            access_policy.admission(&in_its_name, Session::KIND, Verb::Get).is_some(),
            "and its lists narrowed"
        );
        let for_alice = system.next(ActorId::System, ActorId::System, alice);
        assert!(
            access_policy.check(&for_alice, ActionType::update(Session::KIND, &hers)).await,
            "the system acting for alice: with her rights"
        );
        assert!(
            !access_policy.check(&for_alice, ActionType::get(Session::KIND, &his)).await,
            "and hers alone"
        );
    }

    /// Issue 557: a thread is opened in a channel by whoever reads it, and by nobody else.
    #[tokio::test]
    async fn whoever_reads_a_channel_opens_a_thread_in_it() {
        let (alice, bob, carol) = (user(), user(), user());
        let hers = shared(alice, &[bob]);
        assert!(
            allows(alice, ActionType::custom(Channel::KIND, &OPEN_THREAD, &hers)).await,
            "its owner"
        );
        assert!(
            allows(bob, ActionType::custom(Channel::KIND, &OPEN_THREAD, &hers)).await,
            "whom it is shared with"
        );
        assert!(
            !allows(carol, ActionType::custom(Channel::KIND, &OPEN_THREAD, &hers)).await,
            "not who does not read it"
        );
    }

    #[tokio::test]
    async fn owners_do_everything_whom_the_list_grants_read_strangers_nothing() {
        let (alice, bob, carol) = (user(), user(), user());
        let hers = shared(alice, &[bob]);

        for action in [
            ActionType::get(Session::KIND, &hers),
            ActionType::update(Session::KIND, &hers),
            ActionType::delete(Session::KIND, &hers),
        ] {
            assert!(allows(alice, action).await, "{action:?}");
            assert!(!allows(carol, action).await, "{action:?}");
        }
        assert!(allows(bob, ActionType::get(Session::KIND, &hers)).await);
        assert!(
            allows(bob, ActionType::custom(Channel::KIND, &CANCEL, &hers)).await,
            "a reader acts in it"
        );
        assert!(allows(carol, ActionType::LeaveChannel(&hers)).await, "leaving takes nothing");
        assert!(allows(carol, ActionType::LeaveSession(&hers)).await, "nor leaving a session");
        assert!(allows(alice, ActionType::custom(Agent::KIND, &READ_CONTEXT, &hers)).await);
        assert!(
            !allows(bob, ActionType::custom(Agent::KIND, &READ_CONTEXT, &hers)).await,
            "what an agent saw is its owner's alone"
        );
        assert!(allows(alice, ActionType::custom(Agent::KIND, &READ_COMPONENTS, &hers)).await);
        assert!(
            !allows(bob, ActionType::custom(Agent::KIND, &READ_COMPONENTS, &hers)).await,
            "and what it was built from, which may have been shared with its owner alone"
        );
        let theirs = SecurityAttributes::owned_by(carol);
        let tools = |agent, channel| ActionType::ReadAgentTools { agent, channel };
        assert!(
            allows(bob, tools(&hers, &theirs)).await,
            "who reads the agent sees what it can do"
        );
        assert!(allows(carol, tools(&hers, &theirs)).await, "and whoever reads the channel");
        assert!(!allows(carol, tools(&hers, &hers)).await, "but nobody else");
        let approve = |agent| ActionType::custom(Agent::KIND, &APPROVE, agent);
        assert!(allows(alice, approve(&hers)).await, "the agent's owner approves its calls");
        assert!(allows(bob, approve(&hers)).await, "and so do its readers");
        assert!(!allows(carol, approve(&hers)).await, "nobody else");
        let command = |owners_only| OperationDescription {
            owners_only,
            ..OperationDescription::new(OperationName::fixed("x"))
        };
        let (for_everyone, owners) = (command(false), command(true));
        let invoke =
            |operation, agent, channel| ActionType::InvokeOperation { operation, agent, channel };
        assert!(
            allows(carol, invoke(&for_everyone, &hers, &theirs)).await,
            "an operation for everyone: whoever takes part in the channel"
        );
        assert!(
            !allows(bob, invoke(&for_everyone, &hers, &theirs)).await,
            "not the agent's reader outside the channel"
        );
        assert!(
            allows(alice, invoke(&owners, &hers, &theirs)).await,
            "an operation for the owners: the agent's owner"
        );
        assert!(allows(bob, invoke(&owners, &hers, &theirs)).await, "and its readers");
        assert!(!allows(carol, invoke(&owners, &hers, &theirs)).await, "not whose channel it is");
        // A command of the session is decided alike (issue 304), by the
        // channel alone.
        let run = |command, channel| ActionType::ExecuteCommand { command, channel };
        let show = |command, channel| ActionType::ShowCommand { command, channel };
        assert!(
            allows(carol, run(&for_everyone, &theirs)).await
                && allows(carol, show(&for_everyone, &theirs)).await,
            "a command for everyone: whoever reads the channel"
        );
        assert!(!allows(bob, run(&for_everyone, &theirs)).await, "nobody else");
        assert!(
            allows(carol, run(&owners, &theirs)).await,
            "a command for the owners: whose channel it is"
        );
        assert!(
            !allows(alice, run(&owners, &theirs)).await
                && !allows(alice, show(&owners, &theirs)).await,
            "not who reads it without owning it"
        );
        assert!(!allows(bob, ActionType::update(Session::KIND, &hers)).await);
        assert!(!allows(bob, ActionType::delete(Session::KIND, &hers)).await);
        // A plugin's verb that requires reading - using a skill, issue 22 -
        // is granted as reading; changing stays the owner's.
        assert!(allows(bob, ActionType::custom(SKILL, &USE, &hers)).await, "a reader uses it");
        assert!(!allows(carol, ActionType::custom(SKILL, &USE, &hers)).await, "nobody else");
        assert!(
            allows(carol, ActionType::custom(SKILL, &USE, &SecurityAttributes::systems())).await,
            "the system's, everybody"
        );
        assert!(
            allows(bob, ActionType::get(SKILL, &hers)).await
                && !allows(bob, ActionType::update(SKILL, &hers)).await,
            "read, not changed"
        );
    }

    /// Issue 310: using a secret keeps what the system owns from everyone, which a verb that
    /// requires reading grants them, and an agent is granted it by its owner alone.
    #[tokio::test]
    async fn what_the_system_owns_is_not_everyones_to_use_as_a_secret() {
        let (alice, bob, carol) = (user(), user(), user());
        let using = |attributes| ActionType::custom(SecretRef::KIND, &secret::USE, attributes);
        let systems = SecurityAttributes::systems();
        let granted = SecurityAttributes::systems().granting(Subject::Actor(bob), Grant::Read);
        assert!(!allows(carol, using(&systems)).await, "the system's, nobody else");
        assert!(allows(bob, using(&granted)).await, "granted");
        assert!(!allows(carol, using(&granted)).await, "not granted");
        let hers = shared(alice, &[]);
        assert!(allows(alice, using(&hers)).await, "its owner");
        let agent = ActorId::Agent(AgentId::new());
        let to_the_agent =
            SecurityAttributes::systems().granting(Subject::Actor(agent), Grant::Read);
        let as_agent = SecurityContext { caller_id: agent, ..context(carol) };
        let policy = OwnershipPolicy::new();
        assert!(!policy.check(&as_agent, using(&to_the_agent)).await, "not as the caller");
    }

    #[tokio::test]
    async fn an_agent_reads_and_acts_where_it_takes_part_as_itself_and_changes_as_its_owner() {
        let (alice, bob) = (user(), user());
        let hers = ActorId::Agent(AgentId::new());
        let his = ActorId::Agent(AgentId::new());
        let taking_part = ActorId::Agent(AgentId::new());
        let place = GroupId::of_channel(ChannelId::new());
        let alices =
            SecurityAttributes::owned_by(alice).granting(Subject::Group(place), Grant::Read);
        let access_policy =
            knowing(Known { members: vec![(taking_part, place)], ..Known::default() });
        assert!(
            access_policy
                .check(
                    &context(bob).next(hers, alice, alice),
                    ActionType::get(Channel::KIND, &alices)
                )
                .await,
            "her agent, whoever asked"
        );
        assert!(
            !access_policy
                .check(&context(bob).next(his, bob, bob), ActionType::get(Channel::KIND, &alices))
                .await,
            "not his: he may not read it"
        );
        assert!(
            access_policy
                .check(
                    &context(bob).next(taking_part, bob, bob),
                    ActionType::get(Channel::KIND, &alices)
                )
                .await,
            "but an agent taking part in it"
        );
        assert!(
            access_policy
                .check(
                    &context(bob).next(taking_part, bob, bob),
                    ActionType::get(Session::KIND, &alices)
                )
                .await,
            "so for every read"
        );
        assert!(
            !access_policy
                .check(
                    &context(bob).next(taking_part, bob, bob),
                    ActionType::update(Channel::KIND, &alices)
                )
                .await,
            "changing stays its owner's"
        );
        // What it may do in the place it takes part in, it does as itself (issue 642).
        for acting in [
            ActionType::custom(Channel::KIND, &CANCEL, &alices),
            ActionType::custom(Channel::KIND, &WAKE, &alices),
            ActionType::custom(Channel::KIND, &OPEN_THREAD, &alices),
            ActionType::custom(Channel::KIND, &RETRY, &alices),
            ActionType::custom(Channel::KIND, &ANSWER, &alices),
        ] {
            let in_it = context(bob).next(taking_part, bob, bob);
            assert!(access_policy.check(&in_it, acting).await, "acting in it: {acting:?}");
            let elsewhere = context(bob).next(his, bob, bob);
            assert!(!access_policy.check(&elsewhere, acting).await, "not his: {acting:?}");
        }
        // Invoking an operation of an agent there alike (issue 645): an agent taking part in
        // the channel invokes as itself, whose owner does not read it; one elsewhere does not.
        let operation = OperationDescription::new(OperationName::fixed("x"));
        let agents = SecurityAttributes::owned_by(bob);
        let invoking =
            ActionType::InvokeOperation { operation: &operation, agent: &agents, channel: &alices };
        let in_it = context(bob).next(taking_part, bob, bob);
        assert!(access_policy.check(&in_it, invoking).await, "invoking as itself");
        let elsewhere = context(bob).next(his, bob, bob);
        assert!(!access_policy.check(&elsewhere, invoking).await, "not where it takes no part");
        // What one does as the one who answers for an agent needs the principal's own right.
        let approving = ActionType::custom(Agent::KIND, &APPROVE, &alices);
        let in_it = context(bob).next(taking_part, bob, bob);
        assert!(!access_policy.check(&in_it, approving).await, "approving is not acting in it");
    }

    #[tokio::test]
    async fn a_channel_is_reclassified_by_its_owner_what_is_written_also_by_its_author() {
        let (owner, author, stranger) = (user(), user(), user());
        let attributes = shared(owner, &[author, stranger]);
        let channel_itself = ActionType::custom(Channel::KIND, &RECLASSIFY, &attributes);
        assert!(allows(owner, channel_itself).await, "the owner reclassifies the channel");
        assert!(!allows(author, channel_itself).await, "a participant does not");

        let message = authored(Verb::Custom(&RECLASSIFY), author, &attributes);
        assert!(allows(author, message).await, "the author their message");
        assert!(allows(owner, message).await, "so does the channel's owner");
        assert!(!allows(stranger, message).await, "nobody else");

        let agent = ActorId::Agent(AgentId::new());
        let verb = Verb::Custom(&RECLASSIFY);
        let note = ActionType::Authored { what: "note", verb, author: agent, holder: &attributes };
        assert!(allows(agent, note).await, "an agent what it wrote");
        assert!(allows(owner, note).await, "and the channel's owner, as a message (issue 642)");
        assert!(!allows(stranger, note).await, "nobody else");
        let changed = authored(Verb::Update, author, &attributes);
        assert!(!allows(owner, changed).await, "changing it stays the author's");
    }

    #[tokio::test]
    async fn what_belongs_to_the_system_everybody_uses_and_only_the_system_changes() {
        let alice = user();
        let systems = SecurityAttributes::systems();
        assert!(allows(alice, ActionType::get(SessionTemplate::KIND, &systems)).await);
        assert!(!allows(alice, ActionType::update(SessionTemplate::KIND, &systems)).await);
        assert!(allows(ActorId::System, ActionType::update(SessionTemplate::KIND, &systems)).await);
    }

    #[tokio::test]
    async fn nobody_creates_in_someone_elses_name_and_no_one_at_all_creates() {
        let (alice, bob) = (user(), user());
        assert!(
            allows(alice, ActionType::create(Session::KIND, &SecurityAttributes::owned_by(alice)))
                .await
        );
        assert!(
            !allows(bob, ActionType::create(Session::KIND, &SecurityAttributes::owned_by(alice)))
                .await
        );
        assert!(
            !allows(
                ActorId::None,
                ActionType::create(Session::KIND, &SecurityAttributes::owned_by(ActorId::None))
            )
            .await,
            "an empty context has no rights"
        );
        assert!(
            !allows(
                ActorId::None,
                ActionType::update(Session::KIND, &SecurityAttributes::owned_by(ActorId::None))
            )
            .await
        );
    }

    /// Issue 641: what is made is its principal's where that is a person - what an agent makes,
    /// its owner's -, the system's for a kind of configuration the system makes, and nobody's
    /// else; making admits that owner alone.
    #[tokio::test]
    async fn what_is_made_is_a_persons_or_the_systems_configuration() {
        let policy = OwnershipPolicy::new();
        let alice = user();
        let her_agent = context(alice).next(ActorId::Agent(AgentId::new()), alice, alice);
        let system = SecurityContext::system();
        assert_eq!(policy.owner_of_new(&context(alice), Workspace::KIND), Some(alice));
        assert_eq!(policy.owner_of_new(&her_agent, Workspace::KIND), Some(alice), "its owner's");
        assert_eq!(
            policy.owner_of_new(&system, SessionTemplate::KIND),
            Some(ActorId::System),
            "configuration"
        );
        assert_eq!(policy.owner_of_new(&system, Workspace::KIND), None, "nothing else");
        let agents = context(ActorId::Agent(AgentId::new()));
        assert_eq!(policy.owner_of_new(&agents, Workspace::KIND), None, "an agent owns nothing");
        assert_eq!(policy.owner_of_new(&context(ActorId::None), Workspace::KIND), None);
        let systems = SecurityAttributes::systems();
        assert!(
            !allows(alice, ActionType::create(SessionTemplate::KIND, &systems)).await,
            "a person makes nothing the system's"
        );
        let hers = SecurityAttributes::owned_by(alice);
        assert!(allows(alice, ActionType::create(SessionTemplate::KIND, &hers)).await);
    }

    /// Issue 641: a right of its own is granted to a person alone - and an entry for everyone
    /// admits who may be granted one, an agent as its owner.
    #[tokio::test]
    async fn rights_are_granted_to_persons_alone() {
        let policy = OwnershipPolicy::new();
        let alice = user();
        assert!(policy.grantable(alice));
        for nobody in [ActorId::Agent(AgentId::new()), ActorId::System, ActorId::None] {
            assert!(!policy.grantable(nobody), "{nobody}");
        }
        let everyones =
            SecurityAttributes::owned_by(user()).granting(Subject::Everyone, Grant::Read);
        let her_agent = context(alice).next(ActorId::Agent(AgentId::new()), alice, alice);
        let reading = ActionType::get(Session::KIND, &everyones);
        assert!(policy.check(&her_agent, reading).await, "as its owner");
        assert!(!allows(ActorId::Agent(AgentId::new()), reading).await, "an agent of nobody's");
    }

    #[tokio::test]
    async fn members_of_a_group_read_while_they_are_members_wherever_they_stand() {
        let (alice, bob, carol) = (user(), user(), user());
        let place = GroupId::new();
        let hers = SecurityAttributes::owned_by(alice).granting(Subject::Group(place), Grant::Read);
        let access_policy = knowing(Known { members: vec![(bob, place)], ..Known::default() });
        let elsewhere = SecurityContext::new(bob, SessionId::new(), ChannelId::new());
        assert!(
            access_policy.check(&elsewhere, ActionType::get(Session::KIND, &hers)).await,
            "a member, though he acts somewhere else"
        );
        assert!(
            !access_policy.check(&context(carol), ActionType::get(Session::KIND, &hers)).await,
            "not who is no member"
        );
        assert!(
            !access_policy.check(&context(bob), ActionType::update(Session::KIND, &hers)).await,
            "reading, not changing"
        );
        let other = SecurityAttributes::owned_by(alice)
            .granting(Subject::Group(GroupId::new()), Grant::Read);
        assert!(
            !access_policy.check(&context(bob), ActionType::get(Session::KIND, &other)).await,
            "a member of the group named, not of any"
        );
    }

    #[tokio::test]
    async fn a_deleted_group_grants_nothing_but_its_members_hear_of_what_went_with_it() {
        let (alice, bob) = (user(), user());
        let place = GroupId::new();
        let hers = SecurityAttributes::owned_by(alice).granting(Subject::Group(place), Grant::Read);
        let access_policy = knowing(Known { members: vec![(bob, place)], deleted: vec![place] });
        assert!(
            !access_policy.check(&context(bob), ActionType::get(Session::KIND, &hers)).await,
            "read by nobody through it"
        );
        assert!(
            access_policy
                .check(&context(bob), ActionType::hear_deleted(Session::KIND, &hers))
                .await,
            "but told of the deletion"
        );
        assert!(
            !access_policy
                .check(&context(user()), ActionType::hear_deleted(Session::KIND, &hers))
                .await,
            "who was no member is not"
        );
        assert!(
            allows(alice, ActionType::hear_deleted(Session::KIND, &hers)).await,
            "its owner is"
        );
    }

    /// Issue 503: asked of several contexts at once, each is answered as
    /// `check` answers it alone, and a group the attributes name is read once
    /// for all of them.
    #[tokio::test]
    async fn asked_of_many_at_once_each_is_answered_as_alone_and_a_group_read_once() {
        let (alice, bob, carol) = (user(), user(), user());
        let (place, gone) = (GroupId::new(), GroupId::new());
        let hr = RoleId::new();
        let known = Known { members: vec![(bob, place), (carol, gone)], deleted: vec![gone] };
        let counted = Arc::new(Counted::new(known));
        let access_policy = OwnershipPolicy::with_memberships(Arc::<Counted>::clone(&counted));
        let hers = SecurityAttributes::owned_by(alice)
            .granting(Subject::Group(place), Grant::Read)
            .granting(Subject::Group(gone), Grant::Read)
            .granting(Subject::Role(hr), Grant::Read);
        let his_agent = context(bob).next(ActorId::Agent(AgentId::new()), bob, bob);
        let contexts = [
            context(alice),
            context(bob),
            context(carol),
            context(user()).with_roles(vec![hr], None),
            his_agent,
            context(user()),
            SecurityContext::system(),
        ];

        for action in [
            ActionType::get(Session::KIND, &hers),
            ActionType::hear_deleted(Session::KIND, &hers),
            ActionType::update(Session::KIND, &hers),
        ] {
            let mut alone = Vec::new();
            for context in &contexts {
                alone.push(access_policy.check(context, action).await);
            }
            let before = counted.asked();
            let at_once = access_policy.check_each(&contexts, action).await;
            assert_eq!(at_once, alone, "{action:?}");
            assert!(counted.asked() - before <= 2, "each of the two groups read once: {action:?}");
        }
        assert_eq!(
            access_policy.check_each(&contexts, ActionType::get(Session::KIND, &hers)).await,
            [true, true, false, true, true, false, true],
            "the owner, a member, not a member of a deleted group, a role, a member's agent, \
             not a stranger, the system"
        );
    }

    /// Issue 332: the admission a store narrows a list by is what `check`
    /// decides an entity by - for whom, by which entries.
    #[tokio::test]
    async fn the_admission_of_a_verb_names_who_and_what_admits() {
        let alice = user();
        let role = RoleId::new();
        let agent = ActorId::Agent(AgentId::new());
        let policy = OwnershipPolicy::new();
        let hers = context(alice).with_roles(vec![role], None);
        let admission = |context: &SecurityContext, verb| {
            policy.admission(context, Session::KIND, verb).expect("an admission")
        };
        let reading = Admission {
            actors: vec![alice],
            systems: true,
            grant: Some(Grant::Read),
            roles: vec![role],
            limiting_roles: None,
            everyone: true,
            deleted_groups: false,
        };
        assert_eq!(
            admission(&hers, Verb::Get),
            reading,
            "reading: owned, the system's, or an entry covering it"
        );
        assert_eq!(
            admission(&hers, Verb::HearDeleted),
            Admission { deleted_groups: true, ..reading.clone() },
            "told of a deletion: by deleted groups as well"
        );
        let as_agent = context(alice).next(agent, alice, alice);
        assert_eq!(
            admission(&as_agent, Verb::Get).actors,
            [alice, agent],
            "an agent reads as its owner and as itself"
        );
        assert!(
            admission(&as_agent, Verb::Get).everyone,
            "an entry for everyone admits it by its owner"
        );
        assert_eq!(
            admission(&as_agent, Verb::Update),
            Admission { actors: vec![alice], ..Admission::default() },
            "changing: the principal's own"
        );
        assert_eq!(
            admission(&context(ActorId::None), Verb::Update),
            Admission::default(),
            "nobody's for an empty context"
        );
        assert_eq!(admission(&hers, Verb::Purge), Admission::default(), "purging: nobody");
        assert_eq!(
            admission(&hers, Verb::Custom(&WRITE)).grant,
            Some(Grant::Write),
            "a kind's verb by what it requires"
        );
        assert_eq!(
            policy.admission(&SecurityContext::system(), Session::KIND, Verb::Get),
            None,
            "nothing narrowed for the system"
        );
        assert_eq!(
            AllowAllPolicy.admission(&hers, Session::KIND, Verb::Get),
            None,
            "nor by a policy that does not narrow"
        );
    }

    #[tokio::test]
    async fn a_group_is_read_by_its_owner_and_its_members_and_changed_by_its_owner() {
        let (alice, bob, carol) = (user(), user(), user());
        let team = Group::team(ScopedName::new("project", Scope::GlobalScope).unwrap(), alice);
        let access_policy = knowing(Known { members: vec![(bob, team.id)], ..Known::default() });
        let theirs = &team.security_attributes;
        assert!(
            access_policy.check(&context(alice), ActionType::get(Group::KIND, theirs)).await,
            "its owner"
        );
        assert!(
            access_policy.check(&context(bob), ActionType::get(Group::KIND, theirs)).await,
            "a member, by the group's own list"
        );
        assert!(
            !access_policy.check(&context(carol), ActionType::get(Group::KIND, theirs)).await,
            "not a stranger"
        );
        assert!(
            access_policy.check(&context(alice), ActionType::update(Group::KIND, theirs)).await
                && access_policy
                    .check(&context(alice), ActionType::delete(Group::KIND, theirs))
                    .await
        );
        assert!(
            !access_policy.check(&context(bob), ActionType::update(Group::KIND, theirs)).await,
            "a member does not change it"
        );
    }

    #[tokio::test]
    async fn a_role_grants_to_whoever_holds_it_an_agent_narrowed_by_its_personality() {
        let (alice, bob) = (user(), user());
        let (hr, staff) = (RoleId::new(), RoleId::new());
        let agent = ActorId::Agent(AgentId::new());
        let hers = SecurityAttributes::owned_by(alice).granting(Subject::Role(hr), Grant::Read);
        // Bob holds hr; his agent is limited to staff, which is asked beside his roles (issue
        // 605) - and no entry names staff.
        let access_policy = OwnershipPolicy::new();
        let his_context = context(bob).with_roles(vec![hr, staff], None);
        let his_agents =
            context(bob).next(agent, bob, bob).with_roles(vec![hr, staff], Some(vec![staff]));
        assert!(
            access_policy.check(&his_context, ActionType::get(SKILL, &hers)).await,
            "who holds the role"
        );
        assert!(
            !access_policy.check(&his_agents, ActionType::get(SKILL, &hers)).await,
            "not his agent, limited below it"
        );
        assert!(
            !access_policy
                .check(&context(bob).next(agent, bob, bob), ActionType::get(SKILL, &hers))
                .await,
            "nor a context continued without roles: the initiator lends none"
        );
        let his = SecurityAttributes::owned_by(alice).granting(Subject::Actor(bob), Grant::Read);
        assert!(
            access_policy.check(&his_agents, ActionType::get(SKILL, &his)).await,
            "what he is granted as a person, his agent is too"
        );
        // Issue 605: the limit is asked beside his roles - an entry for one of his and one for
        // one of the limit's admit together, though he does not hold the limit's.
        let accountant = RoleId::new();
        let for_accountants =
            context(bob).next(agent, bob, bob).with_roles(vec![hr], Some(vec![accountant]));
        let both = hers.clone().granting(Subject::Role(accountant), Grant::Read);
        assert!(
            access_policy.check(&for_accountants, ActionType::get(SKILL, &both)).await,
            "his role and his agent's limit, each by an entry"
        );
        assert!(
            !access_policy.check(&for_accountants, ActionType::get(SKILL, &hers)).await,
            "not his role alone"
        );
        let theirs =
            SecurityAttributes::owned_by(alice).granting(Subject::Role(accountant), Grant::Read);
        assert!(
            !access_policy.check(&for_accountants, ActionType::get(SKILL, &theirs)).await,
            "nor the limit's alone, which he does not hold"
        );
    }

    #[tokio::test]
    async fn a_grant_to_read_is_not_one_to_write_and_the_owner_needs_none() {
        let (alice, bob) = (user(), user());
        assert!(Grant::Write.covers(Grant::Read) && Grant::Write.covers(Grant::Write));
        assert!(Grant::Read.covers(Grant::Read) && !Grant::Read.covers(Grant::Write));
        let access_policy = OwnershipPolicy::new();
        let hers = shared(alice, &[]);
        assert!(
            access_policy.granted(&hers, Grant::Write, &context(alice)).await,
            "the owner, without an entry"
        );
        let readable = shared(alice, &[bob]);
        assert!(access_policy.granted(&readable, Grant::Read, &context(bob)).await);
        assert!(
            !access_policy.granted(&readable, Grant::Write, &context(bob)).await,
            "read, not write"
        );
        let writable =
            SecurityAttributes::owned_by(alice).granting(Subject::Actor(bob), Grant::Write);
        assert!(
            access_policy.granted(&writable, Grant::Read, &context(bob)).await,
            "who may write may read"
        );
    }

    #[tokio::test]
    async fn a_workspaces_files_are_read_and_changed_as_its_list_grants() {
        let (alice, bob, carol) = (user(), user(), user());
        let theirs = SecurityAttributes::owned_by(alice)
            .granting(Subject::Actor(bob), Grant::Read)
            .granting(Subject::Actor(carol), Grant::Write);
        assert!(
            allows(alice, ActionType::custom(Workspace::KIND, &WRITE, &theirs)).await,
            "its owner"
        );
        assert!(
            allows(bob, ActionType::get(Workspace::KIND, &theirs)).await
                && !allows(bob, ActionType::custom(Workspace::KIND, &WRITE, &theirs)).await,
            "a reader reads"
        );
        assert!(
            allows(carol, ActionType::get(Workspace::KIND, &theirs)).await
                && allows(carol, ActionType::custom(Workspace::KIND, &WRITE, &theirs)).await,
            "a writer both"
        );
        assert!(
            !allows(carol, ActionType::update(Workspace::KIND, &theirs)).await,
            "changing the workspace itself stays the owner's"
        );
    }

    #[tokio::test]
    async fn who_may_join_reads_nothing_and_who_reads_may_not_join() {
        let (alice, bob, carol) = (user(), user(), user());
        let join = |attributes| ActionType::custom(Session::KIND, &JOIN, attributes);
        let invited =
            SecurityAttributes::owned_by(alice).granting(Subject::Actor(bob), Grant::Join);
        assert!(allows(bob, join(&invited)).await, "whom an entry lets join");
        assert!(
            !allows(bob, ActionType::get(Session::KIND, &invited)).await,
            "reads nothing of it before they did"
        );
        assert!(!allows(carol, join(&invited)).await, "nobody else");
        let read = shared(alice, &[bob]);
        assert!(!allows(bob, join(&read)).await, "reading lets nobody join");
        let written =
            SecurityAttributes::owned_by(alice).granting(Subject::Actor(bob), Grant::Write);
        assert!(!allows(bob, join(&written)).await, "nor writing");
        let open = SecurityAttributes::owned_by(alice).granting(Subject::Everyone, Grant::Join);
        assert!(allows(carol, join(&open)).await, "an entry for everyone lets every user join");
        let agent = ActorId::Agent(AgentId::new());
        assert!(
            OwnershipPolicy::new()
                .check(&context(carol).next(agent, carol, carol), join(&open))
                .await,
            "an agent by its owner"
        );
        assert!(
            !allows(carol, ActionType::get(Session::KIND, &open)).await,
            "and reading it is another entry"
        );
        assert!(
            allows(
                carol,
                ActionType::get(
                    Session::KIND,
                    &SecurityAttributes::owned_by(alice).granting(Subject::Everyone, Grant::Read)
                )
            )
            .await,
            "which may be for everyone, too"
        );
    }
}
