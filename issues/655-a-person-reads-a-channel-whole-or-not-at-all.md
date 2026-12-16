# 655 — A person reads a channel whole or not at all, while an agent reads what of it was released

**Status:** done
**Type:** question
**Priority:** medium
**Area:** Identity and access management
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** An agent reads the entries of a channel that were released to the level of its place, even where it may not read the channel whole, while a person who may read a channel but is not cleared for it reads nothing of it - not even what was released to a level they are cleared for, which reaches them only through an agent.

## The problem

`channel_reading` (`caelumora-kernel/src/view/mod.rs:974`): both need `GetChannel`; then an agent
reading from its place reads the channel whole if what is there may be copied into its place, and
otherwise what of it may (`Reading::Released`, entry by entry, issue
[421](421-history-filter-as-data.md)); a person reads it whole if cleared for its classification,
and not at all otherwise - "a channel they are not cleared for is not found, and not listed - even
for its owner" (CONFIDENTIALITY.md). A summary released from a `strictly_confidential` channel to
`internal` is read by an agent of an `internal` channel and repeated there, where the person reads
it.

## Why it matters

Releasing means that something may reach that level; whether it reaches a person directly or
through an agent should not differ.

## Decided

With the maintainer on 2026-11-29 (answer 5c of the architecture review): **a release holds for
every reader** - a person reads the released entries of a channel they may read but are not cleared
for, as an agent does. With [654](654-a-clearance-is-not-the-flow-rule.md) a person's bound is
their clearance as an agent's is its place; `ReadingBasis` reduces to choosing the bound.

## To decide before it is built

- **Which channels are listed, and as what.** A proposal: listed for whoever `GetChannel` admits
  and reads at least one released entry, with its name; entries not released are invisible.
- **Gaps in the positions.** The positions of a history page may reveal how many entries are left
  out; whether the pages agents read reveal it today, and whether it matters, is to be checked.
- How the REST API and the web UI show a channel read in part.

## Done when

- The questions above are decided with the maintainer; then a person reads the released entries of
  such a channel by the same rule as an agent, and CONFIDENTIALITY.md says so.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T9), with
  the maintainer's answer to its question 5c, which left the listing and the gaps to this issue.
- **2026-12-16** — Planned with the maintainer in two steps. A person's bound is not one
  classification but what their clearances see, and for a caller limited to roles what the limit's
  see as well; what flows into two classifications flows into one, `Classification::fitted_into`,
  so the bound stays a set of classifications. Decided: the bound is `Clearances` - a set of
  classifications, `public` among them - for a person and an agent alike, `Reading::Released`
  holds it, and `ConfidentialityPolicy::cleared` answers how far someone is cleared (`Reading`) as
  `copyable` does (issue 421). Step 1, without changing who reads what: `Clearances::up_to` and
  `within`, `Reading::within`, `ConfidentialityQuestions::cleared_reading`, `channel_reading`
  choosing only the bound by its basis. The security suite records a question that answers data
  by its answer - `whole` or the bound - instead of `yes`. Step 2, still to decide in its details
  (listing, gaps in the positions, acting, REST and web UI): a person reads a channel in part.
- **2026-12-16** — Step 2a, decided with the maintainer: a person reads a channel in part as an
  agent does, and one rule holds for both. A channel read in part is reached - listed, by its id
  or name, as gone - only if something of its history was released to the reader; reached, it
  answers as any channel, an empty page or a message not found. It shows its name, its
  classification, its configuration and the released entries, nothing else it holds: no summary,
  briefing, participants, threads, workspace or what is new in it (`ChannelView::whole`), which
  closes the same leak to agents. Acting needs the whole (`reaches`, the workspace in a channel).
  The gaps in the positions are accepted and documented. `SessionView::channels` lists every
  channel reached, `all_channels` is gone. The notes board of a channel read in part names only
  the authors of released notes (`ChannelView::active_participants`); notes released in a channel
  with no released message are not reached. Reaching costs a history read for one released item,
  documented in STORAGE.md. A deleted agent keeps resting in its channels with its name, as
  before. Step 2b, the REST API and the web UI, follows.
- **2026-12-16** — Step 2b; done. The channel resource tells how far the user reads it
  (`reading`: `whole` or `released`). The web UI marks a channel read in part in the sidebar and
  in its panel, shows its released history alone, offers no input, commands or read marks there,
  and offers reclassifying a message only to who takes part. Left to the maintainer, as accepted:
  a reader in part hears no events of the channel, since they carry its classification - new
  released messages, renames and its deletion reach them at the next fetch only.

