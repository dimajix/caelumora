# 674 — A session's and a channel's purpose is named their description

**Status:** done
**Type:** refactoring
**Priority:** low
**Area:** Code structure
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** What a session or a channel is for - its `summary` and `briefing` (issue 245) - is changed as `DescriptionChanged`, `update_description`, `describe` and a route `…/description`, though issue 245 decided that it is not called a description, and issue 638 makes a description a change of its own, alike for every kind that has one.

## The problem

- Issue [245](245-session-and-channel-descriptions.md) gave sessions and channels a `summary` and
  a `briefing` and decided that "neither should be called `description`": a description is the
  catalogue line of a template or a personality, what a session or a channel is for is something
  else.
- Its names say otherwise: `SessionUpdateEvent::DescriptionChanged { summary, briefing }` and
  `ChannelUpdateEvent::DescriptionChanged` (`caelumora-domain/src/session.rs`,
  `caelumora-domain/src/channel/mod.rs`), `Session::describe` and `Channel::describe`,
  `SessionController::update_description` and `ChannelController::update_description`, the routes
  `PUT /sessions/{id}/description` and `PUT /sessions/{id}/channels/{cid}/description`, and the web
  UI's `setSessionDescription`, `setChannelDescription` and the type `Description`
  (`caelumora-web-ui/src/api/index.ts`, `globalEvents.ts`).
- Issue [638](638-attributes-are-changed-by-copies-per-kind.md), step 5c, makes the description of
  a workspace, a project, an artifact and a skill one concept: the domain's `Described`, changed by
  `describe` and announced as `EntityChange::Described`. Beside it, a session's
  `DescriptionChanged` and `describe` read as the same concept, which they are not.

## Why it matters

One concept has one name (AGENTS.md, *Concepts are named*). A reader who meets `describe` on a
session and `Described` on a project takes them for one thing, and a later change that makes every
`describe` alike would take the purpose with it.

## Considerations

- A name for the pair: "purpose" says what both are - what the session or the channel is for, in a
  line and at length -: `PurposeChanged { summary, briefing }`, `update_purpose`, `set_purpose`, a
  route `…/purpose`, the web UI's `setSessionPurpose` and a type `Purpose`.
- The route changes, and with it the web UI and anything else that calls it; the event's wire form
  changes, which the web UI reads (`globalEvents.ts`).
- The commands `/summary` and `/briefing` keep their names, which are the fields'.

## Done when

- Nothing about a session's or a channel's summary and briefing is named a description.

## History

- **2026-12-05** — Opened from the plan of issue 638, step 5c, with the maintainer: the generic
  description leaves the purpose of sessions and channels theirs, and its names are to say so.
- **2026-12-05** — Done as the considerations propose: `PurposeChanged { summary, briefing }` of
  sessions and channels, `Session::set_purpose` and `Channel::set_purpose`,
  `SessionController::update_purpose` and `ChannelController::update_purpose`, `PurposeRequest`
  and the routes `PUT /sessions/{id}/purpose` and `PUT /sessions/{id}/channels/{cid}/purpose`; in
  the web UI the type `Purpose`, `setSessionPurpose`, `setChannelPurpose`,
  `purposeChangedChannel`, `PurposeDialog`, `ChannelPurpose` and the session menu's entry
  "Purpose". `set_purpose` rather than a verb: none says it, `repurpose` means something else. The
  command `/channel describe` keeps its name: it tells more of a channel than its purpose.
