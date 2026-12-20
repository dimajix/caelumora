# 698 — Epic: the code follows the revised rules

**Status:** open
**Type:** epic
**Priority:** medium
**Area:** Code structure
**Summary:** Epic for bringing the code in line with the rulebook revised on 2026-12-19: comments carry history and issue numbers, methods are cut for their callers, concepts and layers repeat one another, and public methods serve tests alone.

## The problem

The rulebook was revised on 2026-12-19 (AGENTS.md, CODING-GUIDELINES.md, PATTERNS.md,
ARCHITECTURE.md). The analysis behind it is in
[work/2026-12-19-rules/](../work/2026-12-19-rules/): a comparison with the maintainer's own
project, an inventory of the concepts, and a test of the claim that methods named for their use
case make for specialised code. New code follows the new rules; this epic brackets bringing the
existing code in line.

## The decision

The rules, decided with the maintainer on 2026-12-19:

*   Comments say what holds: no issue numbers, no history, no callers.
*   Doc comments: the first sentence stands alone, then only what the signature does not say, in
    plain sentences.
*   Names follow concepts; methods are generic, callers specialise.
*   Reachability is decided: at a trust boundary the API is the list of grants.
*   A new concept needs a reason; a type over about 25 methods is looked at.
*   A test is no user.
*   New type names are nouns, not participles or prepositions; existing ones are renamed when
    their code is changed anyway.

The work is carried out within epic [692](692-epic-a-service-architecture.md) where it touches the
same code: a subject moved into its service is brought in line as it moves, rather than twice.

## Steps

*   [699](699-comments-say-what-holds.md): comments say what holds.
*   [700](700-methods-cut-for-their-callers.md): methods cut for their callers.
*   [701](701-the-agent-side-is-granted-what-it-can-derive.md): the agent side is granted what it
    can derive.
*   [702](702-public-methods-only-tests-call.md): public methods only tests call.
*   [703](703-what-goes-with-an-entity-is-one-concept.md): what goes with an entity is one
    concept.
*   [704](704-types-with-many-methods.md): types with many methods.
*   [705](705-concepts-to-merge.md): concepts to merge.
*   [706](706-a-members-reach-is-its-types.md): a member's reach is its type's.

Related open issues: [661](661-delegation-is-followed-twice.md) and
[662](662-participation-is-written-per-place.md), whose findings the inventory confirms.

## Done when

The steps are done or rejected, and `scripts/comment-issues.sh` against the first commit of the
revision finds no issue number in a comment.

## History

*   2026-12-19: opened with the revision of the rules.
