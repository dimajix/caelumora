# 641 — Who may own what is made is decided in twelve places, which disagree

**Status:** done
**Type:** refactoring
**Priority:** high
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The rule that rights belong to whoever answers for them - who may own what is made, and to whom rights may be granted - is written in about twelve places of the domain, the managers and the policy, which disagree: the domain admits an agent as owner while the managers refuse it, skills may belong to the system and artifacts may not.

## The problem

| Place | What it demands |
|---|---|
| `SecurityAttributes::validate` (`caelumora-domain/src/security/attributes.rs:78`) | owner a user, an agent or the system; an access list names users alone |
| creating a session (`caelumora-kernel/src/procedure/session.rs:167`), moving it (`:1158`) | the principal a user |
| `ProjectManager`, `WorkspaceManager`, `GroupManager` (`project/manager.rs:65`, `workspace/manager.rs:98`, `group/manager.rs:67`) | the principal a user |
| `SkillManager` (`caelumora-skills/src/manager.rs:110`) | the principal a user or the system |
| `ArtifactManager` (`caelumora-artifacts/src/manager.rs:206`) | the principal a user, not the system |
| `Group::validate` (`caelumora-domain/src/group.rs:301-335`) | four variants: participants users and agents, project members users, a team's owner a user, its members users |
| `Agent::validate` | the principal the owner |
| `OwnershipPolicy::granting` (`caelumora-security/src/ownership.rs:168`) | `Everyone` counts only where an actor is a user |

Every manager reads `context.principal_id` as the owner of what it makes. An agent's principal is
its owner (`SecurityContext::of_agent`), so what an agent makes already belongs to its owner; the
checks refuse a principal that is no person.

## Why it matters

One rule written twelve times changes in twelve places, and has drifted already. Issue
[340](340-teams-as-owners.md) (teams as owners) would have to change all of them.

## Decided

With the maintainer on 2026-11-29 (answer 1 of the architecture review):

- **Invariant: whoever answers for something is a person** - later an organisation (340). An agent
  owns nothing; the difference between users and agents is made smaller through 340, not through
  agents owning.
- **The rule is the `AccessPolicy`'s**, decided in one place. The domain checks structure alone:
  an owner is someone - not nobody, an approver or a delegate.
- **One question answers whether something of a kind may be made in a context and whom it belongs
  to**, and another to whom rights may be granted. `OwnershipPolicy` answers: the principal where
  it is a person - not the caller (an agent would own), not the initiator (what is made with one's
  rights would pass to whoever asked) -; the system for kinds of configuration (personalities,
  templates, bundles, skills); refused otherwise. Artifacts always have a maker.
- Another rule is another policy, through the extension point that exists; no setting until
  someone needs one.

## Considerations

- A sketch: `fn owner_of_new(&self, context: &SecurityContext, kind: EntityKind) -> Result<ActorId,
  Refused>`, and a question for the subjects an access list, a team or a project's members may
  name. To be put before the maintainer as an interface first.
- Approving and answering questions in person stay persons' for another reason - a person decides -,
  and are not part of this rule.

## Done when

- No manager and no domain type decides who may own what is made or who may be granted a right;
  the `AccessPolicy` does, in one place, with the default above; SECURITY.md states the invariant.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T9.8),
  found while answering its question 1, with the maintainer's answer.
- **2026-12-05** — Planned with the maintainer in three steps. The rule is a question of the
  `AccessPolicy`, `owner_of_new(context, kind)`, answered by default as decided - the principal
  where it is a person, the system for a kind of configuration, which the kind says itself
  (`EntityKind::configuration`) -, asked ahead by the managers through their store
  (`EntityStore::owner_of_new`) and asked again by the store, whose `Create` the policy decides by
  it, so that the two cannot come apart; who may make none is refused as `PermissionDenied`, in
  place of six `OwnerNotAUser`. The domain checks structure alone: an owner is someone, an agent
  among them - issue 491 named an agent a possible owner of a subagent, which nothing uses; the
  policy refuses it now, and SECURITY.md is to say so. The store refuses a change of an owner,
  which nothing does today and nothing checked. Whom a right may be granted is a second question,
  `AccessPolicy::grantable(actor)`, asked by the store for an access list's entries, by the
  policy for whom `Everyone` admits and by the views; a team's and a project's members stay typed
  as users. Besides, as the maintainer asked: an agent's memory and notes belong to the agent's
  owner, derived as other owners are, and the check that new members exist is written once.
  Step 1, without a change of behaviour, implemented, not committed yet: the constructors take
  the owner as an `ActorId` - `Project::new`, `own_of`, `Workspace::new`, `Group::team`,
  `Artifact::new`, `Session::attributes_of`, `SessionTemplate::build`,
  `ChannelTemplate::instantiate` -, as those of agents, channels and skills do; the rules of
  owners stay where they are until step 2.
- **2026-12-05** — Step 1 committed. Step 2 implemented, not committed yet: who owns what is made
  is decided in one place. A kind says itself whether it is of configuration
  (`EntityKind::configuration`: personalities, session templates, component bundles, skills); a
  kind is one by its name alone, and one read back from its name does not know it.
  `AccessPolicy::owner_of_new(context, kind)` answers by default the principal where it is a user,
  the system for a kind of configuration it makes, and nobody else; `OwnershipPolicy` admits
  `Create` for that owner alone, and `EntityStore::owner_of_new` asks it for the managers, refused
  `PermissionDenied`. The managers of projects, workspaces, teams, skills, artifacts and agents
  and the making of a session ask it in place of their own rules; the six `OwnerNotAUser` are
  gone, and the REST API answers 403 where it answered 500. The domain keeps where a kind lies:
  the rules that a project, a workspace, an artifact or a team is a user's are gone, a user's
  scope is still its owner's; a template's "user" and a user's scope ask a user themselves
  (`ParticipantTemplate::request`, `ScopeTemplate::instantiate`), and a session's own project can
  no longer fail to be made (`Session::new_own_project`). `Agent::validate` still refuses the
  system as an agent's owner: it would act in the system's name (issue 477), which is more than
  owning. The store refuses a change of an owner but the system's. An agent's memory and notes
  are made their agent's owner's, read in the kernel's name, whoever's work makes them: whose work
  is another's is refused as it makes them (`PermissionDenied`), where before it was taken for a
  conflict. SECURITY.md states the invariant and corrects that an agent may own; PERMISSION-CHECKS
  names the rule of `Create`. Tests hold the policy's answers, the store's refusals and that the
  system makes no project, workspace or team. After its review: the system is given configuration
  as itself alone (`is_system`), not where a context names it its principal; `Skill::validate` no
  longer refuses an owner, only where a skill of no user lies; a template whose owner is no user
  says so (`TemplateError::OwnerNotAUser`); the owner of an agent's memory and notes is derived
  once, as the empty document is read - nobody's for an agent that is gone, which nobody makes -,
  and tests store their agents as the others do (`stored_agent`) and hold the conflict of a
  document that may be made but not read; SECURITY.md says that what the kernel makes in its own
  name gets the owner it derives and is not asked again, and that an agent is never the system's;
  PERMISSION-CHECKS.md, CHANNELS.md and the store's docs say what changed. Decided with the
  maintainer: what the kernel makes in its own name is not asked again, with no backstop in the
  domain, and `Agent::validate` keeps the system from owning an agent.
- **2026-12-05** — Step 2 committed. Step 3 implemented, not committed yet: whom a right may be
  granted is decided in one place. `AccessPolicy::grantable(actor)` answers by default whether the
  actor is a user. The store asks it of every entry naming an actor in every access list it
  stores - an artifact's versions' too (`Secured::access_lists`) -, whoever writes, in place of
  the rule of `SecurityAttributes::validate`, which keeps that an owner and an entry name
  someone; `OwnershipPolicy` admits by an entry for everyone whoever may be granted a right, and
  the views name the viewer by one alike, in place of two copies of "a user". A team's and a
  project's members stay typed as users; that each exists is asked once (`existing_users`), in
  place of the two loops of `GroupManager::update` and `ProjectController::update_members`.
  SECURITY.md says whose the rule is; tests hold the default and a policy that would grant agents.
  After its review: `owner_of_new` takes the principal where it is `grantable`, so that "a
  person" is written once; a test holds that the store refuses a version of an artifact naming an
  agent, and the tests name the refusal they expect; the docs of `Subject`, the store's module,
  `existing_users`, PERMISSION-CHECKS (who an entry for everyone admits) and the REST API's
  entries say what is now the policy's. Step 3 committed, and with it the issue done: no manager
  and no domain type decides who may own what is made or be granted a right, but the two rules
  decided to stay - the system owns no agent, a team's and a project's members are users. The
  access lists of templates and of vaults, which nobody checks, are new issues of their own.
