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

- The catalogue stays in the domain (decided 2026-12-22, [the plan](../work/2026-12-22-texts.md)):
  it is built on the domain's `Identifier`, `intern` and `parse_yaml`, and the domain's context
  renders it (`ContextResolver`, `ModelProfile`), so a crate of the texts' domain beneath the
  domain, as the design's section 8 has it, would be both above and beneath it. The service,
  `caelumora-prompts`, is the texts' own subject.
- The service is made before the kernel, which uses the catalogue: the texts of the kernel's
  plugins and libraries reach it only once those are plugins of the microkernel themselves, each
  offering its texts as an extension point, as a backend is offered. This issue waits for that
  step (696, *Considerations*). Rejected: a method `prompts()` on `Plugin` and `Library`, which
  would put one subject on the interface every extension is joined by.
- The pattern is that of the stores and the secrets
  ([713](713-the-backends-are-gathered-by-the-kernel-not-by-the-services-they-serve.md),
  [714](714-the-secrets-into-a-service-of-their-own.md)): a plugin of the microkernel registers the
  service, which gathers what others bring as an extension point.

## Done when

- `caelumora-prompts` registers the service of the texts by a plugin of its own, which gathers the
  texts the plugins bring and reads the variants the configuration names.
- The kernel's builder makes no catalogue and is handed it by the wiring.
- CRATES.md, ARCHITECTURE.md, PLUGINS.md and CONFIGURATION.md say where the texts lie.

## History

- **2026-12-22** — Opened as the texts' step of
  [696](696-the-subjects-into-crates-of-their-own.md), after the secrets'
  ([714](714-the-secrets-into-a-service-of-their-own.md)).
- **2026-12-22** — The maintainer decided that this issue moves the types into
  `caelumora-prompts-domain` alone, and the service follows once the plugins and libraries are
  plugins of the microkernel: a method `prompts()` on `Plugin` and `Library` would put one
  subject on the interface every extension is joined by. *Considerations* and *Done when* say so.
- **2026-12-22** — The maintainer decided that the catalogue stays in the domain, which it is built
  on and which renders it, so that no crate of the texts' domain comes: this issue is the
  service's step alone, after the plugins and libraries became plugins of the microkernel.
  *Considerations* and *Done when* are aligned.
