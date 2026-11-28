# 578 — The full-screen terminal is drawn in few colours

**Status:** done
**Type:** feature
**Priority:** low
**Area:** User interaction
**Summary:** `caelumora-tui`'s full-screen view draws nearly everything in the terminal's own colour - senders bold, the rest dimmed or plain, colour only for mentions, approvals and errors -, so who said what, the user's own lines, tool calls and the status line are hard to tell apart at a glance.

## The problem

`styled.rs` (`caelumora-tui/src/screen/full/`, issue
[569](569-the-terminal-mixes-its-output-into-the-line-typed.md)) styles what is printed: a sender
bold, a step of a plan, notices, tool calls and results dimmed, mentions cyan, an approval's and
questions' headers yellow, errors red, the spinner cyan. Everything else - the messages of every
agent and person alike, the user's own lines, the rule, the status line, the line typed - is in
the terminal's foreground colour.

## Considerations

*   **What gets colour.** A colour per participant, kept for the session, so that two agents' lines
    differ; the user's own lines in one of their own; tool calls and results apart from what was
    said; the status line and the rule on a background of their own; the prompt.
*   **Which colours.** The terminal's sixteen, which follow its theme - light or dark -, rather than
    fixed ones that may vanish on one of them. `NO_COLOR` turns colour off, as other programs do.
*   **Where it is kept.** Within `styled.rs`, the one place that styles; a theme of its own only
    where a second set is asked for.
*   `line`, meant for screen readers, keeps writing without colour (issue 569, step 6).

## Done when

- The full-screen view sets apart by colour who said what, the user's own lines, tools, and its
  status line, in colours that hold on light and dark terminals.

## Decision

*   **D1 - One place decides how something looks.** No code of the full-screen view decides a
    colour or an attribute: it names what a piece tells as a `Look` of `styled.rs`, which alone
    turns it into a style - so that a second set of styles can be offered later in one place.
*   **D2 - A colour per participant, by first appearance.** A participant is given the next colour
    of the palette when it first appears in the session, kept by the full-screen view by its
    name: the one thing what was said, a tool call and an answer under way share. Not derived from
    the name, where two of few colours often fall together.
*   **D3 - The palette.** Green for the user alone - the prompt, their name -; blue and magenta for
    the others, repeated where there are more: cyan, yellow and red carry meanings already, the
    light colours vanish on light terminals. Only the name is coloured, never the words; the name
    stays bold, so that colour is never the only mark.
*   **D4 - No background.** Neither the status line nor the rule get a background of their own,
    as the footer has none (issue 615, D7): the names in the status line take their colours.
*   **D5 - The user's own lines.** `Printed::Said` tells whether the user said it, so that their
    lines read from the history look as the line they type.
*   **D6 - `NO_COLOR`.** crossterm writes an empty colour sequence where `NO_COLOR` is set, which
    the terminal takes for a reset of every attribute: whatever is bold or dimmed loses it at the
    next change of colour. The view drops the colours itself, in one place, before they are drawn.

## Plan

Each step a commit of its own, reviewed before the next.

1.  **The looks.** `Look` in `styled.rs`, by which every part of the full-screen view styles what
    it draws (D1). No change of behaviour.
2.  **`NO_COLOR`.** The view draws without colours where it is set, keeping the attributes (D6);
    documented in README.md.
3.  **The colours.** The participants', the user's own and the prompt's, the caller's of a tool
    call, the status line's (D2 to D5).

## History

**2026-11-14** - Opened from the maintainer's use of the terminal.

**2026-11-27** - Issue 615 (D7) gives the full-screen view's footer its colours, with the meanings
`styled.rs` has already - cyan at work, yellow waiting for the user, dimmed what is secondary -,
never as the only mark. The status line and the rest stay this issue's.

**2026-11-28** - Decided as above, from the maintainer's review of the plan. Step 1: every part
of the full-screen view styles what it draws by a `Look` of `styled.rs`.

**2026-11-28** - Step 2: the full-screen view draws without colours where `NO_COLOR` is set and
not empty, its attributes kept (`Colouring` of `styled.rs`, D6); documented in README.md.

**2026-11-28** - Step 3: each participant's name in a voice of their own (`Voice`, `Voices` of
`styled.rs`), the user's and the prompt's in theirs, in what they say, the tools they call, what
they stream and the status line; `Printed::Said` and `Printed::ToolCall` tell by their `Sender`
whether the user is theirs - a tool call too, as the user's own calls carry their name (D5).
`Look::Prompt` gave way to the user's voice. Documented in README.md. Every step of the issue
is done.

**2026-11-28** - From the maintainer's review of step 3, after the issue was done, a step of its
own for commands: what the user types as a command stands out in light sky blue - the line typed
and sent, whole, where the terminal reads it as a command (`read_input`), and the commands `/help`
tells of, set in backticks there (`Printed::Help`), their backticks kept as the mark without
colour. The rest of the help, and what other commands answer (`Printed::Output`), is grey, a look
of its own (`Look::Output`): between what is said and what is secondary, dimmed, which read too
dark, while the terminal's own grey read as bright as what is said. What other commands answer is
grey whole: it quotes what others wrote - notes, the beginnings of messages -, whose backticks
mark no command. The sky blue and the grey are the colours of the 256 the view draws in, apart
from D3's sixteen, which hold neither a colour of its own for a command beside the participants'
and the meanings', nor a grey between the text and the dimmed: orange, tried first, looked too
harsh, a light violet too dark.
