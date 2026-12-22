# 714 — The secrets into a service of their own

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The service `secrets` is registered by the kernel's plugin, and its own backends, `env` and `file`, lie in the kernel, so that a plugin that uses one of them links the kernel, and the secrets cannot be a service without the kernel.

## The problem

Issue [696](696-the-subjects-into-crates-of-their-own.md) moves the kernel's subjects into crates
of their own, in its order the secrets after the events, the locks and the stores. Today:

- `KernelPlugin` registers the service `secrets` (`caelumora-kernel/src/kernel/plugin.rs`), which
  gathers the backends of the secrets (`dyn SecretBackend`) after its own, makes the vaults the
  configuration names (`secret::vaults`) and provides the `SecretManager`.
- Its own backends, `env` and `file`, and the making of the vaults lie in the kernel
  (`caelumora-kernel/src/secret/`), though the `SecretManager`, the `SecretBackend` and the `Vault`
  lie in `caelumora-security`.
- `caelumora-open-terminal` links the kernel for `FileSecretBackend` among others, the tests of
  `caelumora-store-postgres` for `EnvSecretBackend`.

## Why it matters

The secrets are used by the stores (a backend may ask for them), the kernel and the plugins of the
platform. As long as the kernel registers them, no service is made of the secrets without the
kernel, and the kernel's plugin carries a subject that is not the kernel's.

## Considerations

- **The secrets are a crate of their own, `caelumora-secrets`** (decided with the maintainer on
  2026-12-22): the `SecretManager`, the `SecretBackend` and the `Vault` out of
  `caelumora-security`, the backends `env` and `file` and the making of the vaults out of the
  kernel, and the plugin of the service. `caelumora-security` keeps who may do what and what may
  flow where; the secrets use its access policy. Rejected: the service in `caelumora-security`,
  which would then link the microkernel and the factory, and read files and the environment.
- **The pattern is the stores'**
  ([713](713-the-backends-are-gathered-by-the-kernel-not-by-the-services-they-serve.md)): a plugin
  of the microkernel registers the service, which gathers its backends after its own
  (`ServiceDecl::needs`, `Wiring::all`) and uses the `Policies`; a test gives its secrets as it
  gives its stores.
- The service uses the `Policies`, the access policy for the `SecretManager` and both for the
  backends it makes. Between the services the policies become two interfaces (696,
  *Considerations*); until then it uses `Policies`, as today.

## Done when

- `caelumora-secrets` registers the service `secrets` by a plugin of its own, with its backends
  `env` and `file`, and `caelumora-security` has no module `secret`.
- No crate links the kernel for a backend of the secrets.
- CRATES.md, PLUGINS.md, SECURITY.md and CONFIGURATION.md say where the secrets lie.

## History

- **2026-12-22** — Opened as the secrets' step of
  [696](696-the-subjects-into-crates-of-their-own.md), after the stores'
  ([713](713-the-backends-are-gathered-by-the-kernel-not-by-the-services-they-serve.md)).
- **2026-12-22** — Done: the secrets are the crate `caelumora-secrets`, whose `SecretsPlugin`
  registers the service `secrets` over its own backends, `env` and `file`, and those the plugins
  bring; `caelumora-security` keeps the policies alone, the kernel has no module `secret`, and no
  crate links the kernel for a backend of the secrets.
