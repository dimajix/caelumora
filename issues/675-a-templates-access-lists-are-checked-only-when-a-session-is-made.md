# 675 — A template's access lists are checked only when a session is made of it

**Status:** open
**Type:** bug
**Priority:** low
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The access lists a session template holds for the sessions and channels made of it - `SessionTemplate::access`, `ChannelTemplate::access` - are stored without anybody asking whether their entries name someone, or someone the policy lets be granted a right, so that a template naming an agent or nobody is stored, and every session made of it fails as it is stored.

## The problem

- `SessionTemplate::access` and `ChannelTemplate::access` (`caelumora-domain/src/template.rs`)
  are entries a template grants every session and every channel made of it besides what each
  grants anyway - whom it lets join, for one (issue
  [221](221-adding-session-participants.md)).
- The store asks whom an entry may grant a right (`AccessPolicy::grantable`, issue
  [641](641-who-may-own-what-is-made-is-decided-in-twelve-places.md)) of the lists an entity keeps
  for access to itself (`Secured::access_lists`), and `SecurityAttributes::validate` asks that
  they name someone. A template's `access` is neither: it is copied into a session's and a
  channel's attributes as they are made (`Session::attributes_of`, `ChannelTemplate::instantiate`),
  and only then checked, as the session is stored.
- `SessionTemplate::validate` asks only where the template lies.
- So a template - a seed's, written by hand - naming an agent, the system or nobody is stored, and
  each attempt to make a session of it fails with `StoreError::Validation`, far from the template
  that is wrong.

## Why it matters

What is wrong in a template is to be refused as the template is stored, where who wrote it learns
of it, not every time a user picks the template.

## Considerations

- `SessionTemplate` overrides `Secured::access_lists` to yield its own `access` and those of its
  channel templates as well, and the store asks the structure (`is_someone`) of every list it
  yields, not of `security_attributes().acl` alone. This widens what `access_lists` means: from
  the lists that grant access to the entity to every list it keeps, also for what is made of it.
- `SessionTemplate::validate` checks the structure of the entries, and the store's question of
  `grantable` is extended by a second accessor for lists kept for what is made - one more concept.
- Seeds are written by the system (`create_unless_taken`), so the check must hold for the
  system's writes too, as `grantable` does.

## Done when

- A template whose access lists name nobody, or one the policy lets be granted no right, is
  refused as it is stored; a test holds it.

## History

- **2026-12-05** — Opened from the review of issue 641, step 3: the store asks whom an entry may
  grant a right of the lists that grant access to what it stores, not of those a template keeps
  for the sessions made of it.
