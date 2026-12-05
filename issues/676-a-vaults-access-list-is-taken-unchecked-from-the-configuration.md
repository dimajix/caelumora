# 676 — A vault's access list is taken unchecked from the configuration

**Status:** open
**Type:** bug
**Priority:** low
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** The access list of a vault of secrets is taken from the configuration (`VaultConfig::acl`) without asking whether its entries name someone, or someone the policy lets be granted a right, so that an entry for an agent is ignored without a word instead of being refused as the configuration is read.

## The problem

- `Vault::new` (`caelumora-security/src/secret.rs`) makes a vault's attributes of
  `SecurityAttributes::systems()` and the entries `VaultConfig::acl`
  (`caelumora-domain/src/config.rs`) names. A vault is no stored entity, so neither
  `SecurityAttributes::validate` nor the store's question of `AccessPolicy::grantable` (issue
  [641](641-who-may-own-what-is-made-is-decided-in-twelve-places.md)) is ever asked of them.
- Using a secret asks `UseSecret`, an explicit grant (`Requirement::Explicit`, issue
  [310](310-secrets-have-no-owner.md)), matched against the principal alone: an entry for an
  agent admits nobody under the `OwnershipPolicy`. Whoever configured it believes the agent may
  use the vault's secrets; it may not, and nothing says so.
- `SecretManager::new` already refuses vaults that do not fit together - a vault named `user`, a
  fallback that is not configured, fallbacks in a circle - with `ConfigError::Invalid`, and holds
  the access policy.

## Why it matters

A configuration that cannot mean what it says is to be refused as it is read, with the entry
named, rather than leave the system running with a rule nobody applies.

## Considerations

- `SecretManager::new` asks of each entry naming an actor whether it names someone and whether
  the policy lets it be granted a right (`AccessPolicy::grantable`), and refuses the
  configuration with `ConfigError::Invalid` naming the vault and the entry otherwise.
- Alternatively `Vault::new` asks the structure and `SecretManager::new` the policy; one place is
  simpler, as the manager already checks the vaults together.

## Done when

- A vault whose access list names nobody, or one the policy lets be granted no right, is refused
  as the configuration is read; a test holds it.

## History

- **2026-12-05** — Opened from the review of issue 641, step 3: whom a right may be granted is
  asked by the store of what it stores, never of a vault's list from the configuration.
