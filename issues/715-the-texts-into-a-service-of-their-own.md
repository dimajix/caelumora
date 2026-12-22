# 715 — The texts into a service of their own

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [692](692-epic-a-service-architecture.md)
**Summary:** The catalogue of the texts given to models lies in the domain and is built by the kernel's builder, which the plugins and libraries add their texts to as they register, so that the texts are no service the other services are wired with, and the kernel's builder carries a subject that is not the kernel's.

## The problem

Issue [696](696-the-subjects-into-crates-of-their-own.md) moves the kernel's subjects into crates
of their own, in its order the texts after the events, the locks, the stores and the secrets.
Today:

- The catalogue (`PromptCatalogue`), the texts of one variant (`PromptTexts`), the variants
  (`PromptVariant`) and the rendering lie in the domain
  (`caelumora-domain/src/prompt_catalogue.rs`), beside the kernel's own texts (`KERNEL_PROMPTS`),
  which the domain's `ContextResolver` renders.
- The `KernelBuilder` makes the catalogue: it adds the kernel's texts, each plugin adds its own as
  it registers (`KernelBuilder::prompts`), each library through its builder
  (`LibraryBuilder::add_prompts`), and once all registered it reads the variants the
  configuration names (`prompts`) and offers the catalogue to the components.

## Why it matters

The texts are used by the kernel, the components of the platform and of the agent side, and the
domain's resolver. As long as the kernel's builder makes them, the catalogue exists only inside the
kernel's making, and no other service can be wired with it.

## Considerations

- The design (section 8) cuts the texts into two crates: `caelumora-prompts`, the service, the
  catalogue built of the texts and variants the plugins bring; `caelumora-prompts-domain`, the
  catalogue and its rendering, which the domain and the agent side use.
- The domain uses the catalogue (`ContextResolver`, `ModelProfile::prompt_texts`): it links the
  texts' domain, which the rule that the domain links no crate of Caelumora but the factory has to
  admit (CRATES.md, `scripts/library-deps.sh`).
- The service is made before the kernel, which uses the catalogue: the texts of the kernel's
  plugins and libraries reach it before they register. How they are declared is the plan's to
  decide.
- The pattern is that of the stores and the secrets
  ([713](713-the-backends-are-gathered-by-the-kernel-not-by-the-services-they-serve.md),
  [714](714-the-secrets-into-a-service-of-their-own.md)): a plugin of the microkernel registers the
  service, which gathers what others bring as an extension point.

## Done when

- `caelumora-prompts` registers the service of the texts by a plugin of its own, and
  `caelumora-prompts-domain` holds the catalogue; the domain has no module `prompt_catalogue`.
- The kernel's builder makes no catalogue and is handed it by the wiring.
- CRATES.md, ARCHITECTURE.md, PLUGINS.md and CONFIGURATION.md say where the texts lie.

## History

- **2026-12-22** — Opened as the texts' step of
  [696](696-the-subjects-into-crates-of-their-own.md), after the secrets'
  ([714](714-the-secrets-into-a-service-of-their-own.md)).
