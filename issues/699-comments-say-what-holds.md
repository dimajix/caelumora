# 699 — Comments say what holds

**Status:** open
**Type:** refactoring
**Priority:** medium
**Area:** Code structure
**Epic:** [698](698-epic-the-code-follows-the-revised-rules.md)
**Summary:** Comments hold about 5,460 issue references, many tell how the code came to be or who calls it, and doc comments run longer than their code in asides between dashes, so that a reader has to dig the rule out of the history.

## The problem

CODING-GUIDELINES.md ("Comments and documentation") now asks that comments say what holds, with
the first sentence standing alone and plain sentences after it. The code has about 5,460 issue
references in comments (in October 2026 there were 670), history ("no longer", "now"), callers
named in doc comments, and asides between dashes. The `reason` of every
`#[expect(clippy::too_many_lines)]` names its issue instead of what is to be simplified.

## Considerations

*   **One sweep** strips the issue numbers mechanically. It is cheap, but leaves the history and the
    form of the sentences, and a reason the number stood for is lost where nobody rewrites it.
*   **Per subject, as it moves into its service (epic 692):** each module's comments are rewritten
    once, by someone reading the code. More work, but the result is what the rule asks.

Recommended: per subject within epic 692; a sweep only for what 692 does not touch.

## Done when

`scripts/comment-issues.sh` finds no issue number in a comment of the workspace, and the `reason`
of every `#[expect]` names what is to be simplified.

## History

*   2026-12-19: opened.
*   2026-12-19: the comments of `caelumora-entity` brought in line as it moved, within step 3 of
    epic [692](692-epic-a-service-architecture.md) (issue
    [694](694-the-entity-machinery-into-a-library.md)), with those the step adds in other crates.
*   2026-12-23: within issue [718](718-an-agent-finds-its-way-by-reading-the-code.md), the
    maintainer decided that this issue also sharpens the first sentences of the module docs. Each
    is the module's line in the generated module map (`docs/MODULES.md`), so it stands alone, says
    the concept in the documents' words, names the module's main type if it has one, and fits in
    two lines of `//!` (CODING-GUIDELINES.md, *Module docs*). In the map of 2026-12-23, 183 run
    over 250 characters.
