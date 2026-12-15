# 654 — A clearance follows a rule of its own, which keeps from a person only what the flow rule hands them anyway

**Status:** done
**Type:** feature
**Priority:** medium
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** A clearance with a compartment does not see general information, while general information flows into every compartmented channel, so that a person cleared `confidential {hr}` alone may not read a general `confidential` channel but reads its messages once they are published into an `{hr}` channel - two rules, of which one promises more than it keeps.

## The problem

`Clearance::sees` (`caelumora-domain/src/confidentiality/clearance.rs:25`): a clearance without a
compartment sees what is general, one with a compartment only what has a compartment it may read.
`Classification::flows_to` (`classification.rs:187`): a source without compartments flows into any
destination of its level or above, with compartments or not. Issue
[133](133-classification-model.md) decided the asymmetry on 2026-09-30: "a person *belongs* to
compartments, while a channel is *published* to them, so this is not the flow rule". An agent in
the `{hr}` channel that may read the general channel copies from it as a whole.

## Why it matters

A rule that does not protect what it seems to protect is worse than none: whoever configures a
compartment-only clearance believes general information is kept from that person.

## Decided

With the maintainer on 2026-11-29 (answer 5a of the architecture review): **a clearance is the flow
rule** - whoever is cleared for X sees what may flow into X. "Only one's compartment" is configured
with a lower general level (cleared `internal` general and `confidential {hr}`). Reopens 133 on
this point.

## Considerations

- `Clearance` keeps its form (a level and at most one compartment); `sees` becomes `flows_to` into
  one of the clearances read as classifications.
- A configuration that gives compartment-only clearances now lets them see general information of
  their level; CONFIDENTIALITY.md and CONFIGURATION.md say how to configure what was meant.
- With it, a person's reading can be bounded by their clearance as an agent's by its place
  ([655](655-a-person-reads-a-channel-whole-or-not-at-all.md)).

## Done when

- Who is cleared for what is decided by the flow rule; the documents describe the configuration of
  a compartment-only audience; the suites hold it.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T9), with
  the maintainer's answer to its question 5a.
- **2026-12-15** — Done: `Clearance::sees` is the flow rule - what is classified is seen by a
  clearance it may flow into, read as a classification (`Classification::flows_to`), as a reader
  released to a classification reads (`Reading::Released`). A clearance for a compartment sees
  what is general of its level. The example of the decision does not hold under the flow rule:
  cleared `internal` general and `confidential {hr}`, a person sees general `confidential`
  information through the clearance for HR, since it flows into HR's channels. Decided with the
  maintainer: the flow rule as it is; an audience of one compartment alone cannot be had at a
  level general information also has, and whoever is not to see general `confidential`
  information is cleared below it, for the compartment too. CONFIDENTIALITY.md and CONFIGURATION.md
  say so, as does the example configuration, whose roles show it (`hr_assistant`). The rule has one
  place, which the domain's tests hold, and the security rules' test the issue's case; the kernel
  and the security rules ask it (`Clearances::admits`) and changed nothing. Read as a
  classification, a clearance is checked as one when it is read: `public` with a compartment is
  refused (`ClearanceFields`), as for a classification. A configuration that gives clearances for a
  compartment alone now lets them see general information of their level.
