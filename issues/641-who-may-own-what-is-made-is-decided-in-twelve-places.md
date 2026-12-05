# 641 — Who may own what is made is decided in twelve places, which disagree

**Status:** in progress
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
