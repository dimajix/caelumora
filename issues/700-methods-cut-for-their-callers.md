# 700 — Methods cut for their callers

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [698](698-epic-the-code-follows-the-revised-rules.md)
**Summary:** Methods are named and cut for the one caller that needed them (a verb per method, a fixed argument, a choice between alternatives), so that every new caller gets a method of its own instead of composing a generic one.

## The problem

A sample of 40 public methods with one or two callers found 6 cut for their caller
([work/2026-12-19-rules/caelumora-konzepte.md](../work/2026-12-19-rules/caelumora-konzepte.md),
§4). Names that describe a case have 2.4 callers on average, one-word names 8.5. The cases found:

| Today | Generic, the caller composes |
|---|---|
| `ParticipantView::may_retry`, `may_read_components`, `may_read_context` | `may(Verb::…)` |
| `CommandContext::channel_view_or_named` | the caller matches on the name it has |
| `ChannelView::unread` beside `unread_in` | `unread_in(line)` |
| `SessionController::set_project` beside `update` | `update` with the project |
| `Lifecycle::restore_deleted` beside `restore` | one `restore` |
| `ActorEvent::is_waited_for` (named for what a frontend shows) | named for the concept |
| `ToolError::reason` (doc names its one caller) | doc for the concept |

The families of methods by situation (`ChannelController::announce_*`, `follow_*` of
`ChannelState`, see issue [661](661-delegation-is-followed-twice.md)) are the same pattern on a
larger scale.

## Considerations

A method that is a grant at a trust boundary stays specific: `SessionView::channels_taken_part_in`
reads in the kernel's name what its caller may not. The sample covers about 6 % of the methods
with few callers; `scripts/type-size.sh` and a review of each type over 25 methods (issue
[704](704-types-with-many-methods.md)) find more.

## Done when

The methods of the table are generalised or justified as grants, and the review of the types of
issue 704 found no further case.

## History

*   2026-12-19: opened.
