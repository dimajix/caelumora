# 672 — Reclassifying asks a verb of its own for some kinds only

**Status:** open
**Type:** question
**Priority:** low
**Area:** Identity and access management
**Summary:** Reclassifying an entry of an agent's memory asks a verb of its own (`ReclassifyMemory`), which admits the same people as changing the memory, while reclassifying a workspace or a skill asks the kind's update verb, so that a policy can decide releasing apart from changing for one owner-only kind and not for the others.

## The problem

Who may reclassify what is asked in two ways:

- **A verb of its own.** A channel, a message and a note are reclassified under
  `ActionType::Reclassify` (`Reclassified::Channel`, `Message`, `Note`). There the verb admits
  others than the update verb: the author of a message or a note reclassifies their own part, the
  channel's owner the channel and every message in it. An entry of an agent's memory is reclassified
  under the memory plugin's custom verb `ReclassifyMemory` (`caelumora-memory/src/access.rs`,
  `RECLASSIFY`, `Requirement::Owner`), asked as a commit of the memory is checked
  (`MemoryUse::require_reclassify`) and by the tool ahead (`MemoryWriter::may_reclassify`).
- **The kind's update verb.** A workspace is reclassified under `UpdateWorkspace`
  (`WorkspaceController::update_classification`), a skill under `UpdateSkill`
  (`SkillManager::update`).

Under the ownership policy `ReclassifyMemory` admits exactly whom `UpdateMemory` admits: the
principal who owns the memory (`Requirement::Owner`, `Verb::Update` → `owning`). A memory has no
authors who would reclassify their own part. So the memory's own verb decides the same as its
update verb today. The difference matters only to another policy, which can refuse releasing a
memory entry while it allows changing the memory - and cannot do the same for a workspace or a
skill. CONFIDENTIALITY.md, as step 9g of issue 659 writes it, explains a channel's own verb by the
authors of what is said in it; it says nothing of the memory's.

## Why it matters

- **Follow the pattern, or change it** (AGENTS.md): two owner-only kinds are reclassified in two
  ways, and no document names a reason for the difference.
- Lowering a classification is a release - what was confidential becomes readable to a wider
  circle. Whether a policy should be able to decide it apart from changing is a question for every
  classified kind alike, not for one.

## Considerations

- **(a) A reclassify verb for every classified kind.** Reclassifying a workspace, a skill (and
  whatever else is classified and reclassified) asks a verb of its own, as the memory does. A policy
  can then decide releasing apart from changing everywhere. Costs a verb per kind, which the
  ownership policy admits as it admits the update verb.
- **(b) The update verb where nobody but the owner reclassifies.** `ReclassifyMemory` goes, the
  memory is reclassified under `UpdateMemory`, as a workspace and a skill are; `Reclassify` stays
  for the channel and its contents, whose authors need it. Fewer verbs; a policy decides releasing
  with changing.
- **(c) Keep it, with the reason written down.** If the memory's verb is deliberate - because the
  agent writes its memory in a turn and reclassifying there is to be decided apart -, its doc
  comment and MEMORY.md say so, and CONFIDENTIALITY.md names both criteria.

## Done when

- Every classified kind is reclassified by one rule - its own verb, or its update verb - or the
  difference is named with its reason in CONFIDENTIALITY.md and at the verb, and a test holds what
  the ownership policy admits for each.

## History

- **2026-12-04** — Opened from the review of issue 659, step 9g, which found that a workspace and a
  skill have no reclassify verb of their own and the memory has one that admits the same people as
  its update verb.
- **2026-12-06** — Step 3 of issue 642 made reclassifying a kernel verb, `RECLASSIFY` (exported by
  `caelumora-security`), which every kind may use, the kernel's or a plugin's. The memory plugin's
  `access.rs` and `Reclassified::Channel` are gone, and `Requirement` is now called `Entitlement`:
  a channel is reclassified under `ReclassifyChannel`, a memory entry under `ReclassifyMemory`,
  both asking the same `RECLASSIFY` with `Entitlement::Ownership`. Under the ownership policy
  `ReclassifyChannel` admits exactly whom `UpdateChannel` admits. Option (a) thus no longer costs a
  verb per kind, only the question asked where a workspace or a skill is reclassified. Undecided.
