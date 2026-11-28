# 627 — No key of the terminal ends an agent's turn

**Status:** done
**Type:** feature
**Priority:** medium
**Area:** User interaction
**Summary:** An agent's turn can be ended in the terminal only by typing `/cancel`, while Ctrl+C there ends the whole program where no command runs in the workspace, and Esc does nothing to a turn, so the key a user reaches for to stop an agent closes the terminal instead.

## The problem

Issue [611](611-the-terminal-cannot-cancel-a-turn.md) gave the terminal `/agent cancel`, short
`/cancel`: without an agent it ends the turns of the thread followed - in the line, of the whole
channel -, with one that agent's turn. It left a key open (its option 3), "if a command turns out
too slow to type". In use, it does: an agent that goes astray is to be stopped at once, and the
keys a user reaches for do something else:

- **Ctrl+C** ends a command run in the workspace by `!`, where one is under way (issue
  [587](587-a-person-cannot-run-a-command-in-the-workspace.md)), and else the program
  (`caelumora-tui/src/main.rs`, `Typed::Interrupted`) - also when something is typed, and at the
  first press. The agents are not stopped by it: they keep their turn and resume it when the
  session runs again.
- **Esc** puts a question or an approval aside and takes it up again (issue
  [571](571-approvals-and-questions-in-the-terminal.md),
  `caelumora-tui/src/screen/full/choosing.rs`), and only in the full screen. Where nothing is
  asked, it does nothing.

Claude Code, which users of the terminal know, binds both (docs, "Interactive mode"):

- **Esc** "Interrupt Claude, or close a dialog": it stops the current response or tool call
  mid-turn; the work done so far is kept, and the draft typed stays unsent. Where a dialog is
  open, Esc closes it; on a permission prompt it declines. Esc Esc clears the draft, or with
  nothing typed opens the rewind menu.
- **Ctrl+C** "Interrupt, or clear input": it interrupts a running operation; if nothing runs, the
  first press clears the input and a second press exits.

So the two differ only where nothing runs: Esc then closes a dialog, Ctrl+C clears the input and,
pressed again, exits. Ctrl+D, with nothing typed, exits only at a second press within 800 ms.

## Considerations

Both keys do what `/cancel` does, in the thread followed, through the same channel command: the
kernel and its check of `CancelChannel` stay as they are, the channel is told whose turn was ended,
and an approval the turn waited for is withdrawn. Nothing else needs to change outside
`caelumora-tui`.

1. **Ctrl+C as a sequence of stages.** Each press ends the first of:
   1. the command under way in the workspace (as today, issue 587);
   2. the turns under way in the thread followed (`/cancel`), as far as the terminal knows of them
      (`Followed::under_way`, of that thread) - the answers its status line shows;
   3. what is typed, which is cleared;
   4. the program - only at a second press in a row, after the terminal said so ("Ctrl+C again
      ends the terminal"), as Claude Code does.

   Stage 4 guards against the risk the sequence brings: a user pressing Ctrl+C twice to stop an
   agent, as one does, would else end the terminal with the second press. With it, a press that
   finds nothing to end only warns. It works in both screens: the line-by-line screen gets Ctrl+C
   from `rustyline` as `ReadlineError::Interrupted` already.

   A turn the terminal does not know of - one that shows no answer under way - is not ended by
   Ctrl+C; the press goes on to the next stage. `/cancel` remains for it.

2. **Esc ends the turns, where nothing is asked.** Esc already belongs to what is asked: it puts a
   question or an approval aside and, with nothing typed, takes it up again. Claude Code too
   gives a dialog that is open the first claim on Esc. So Esc ends the turns of the thread followed
   only where nothing is asked - neither shown nor put aside -, whether something is typed or not,
   and what is typed stays, as in Claude Code. Where something is asked, Esc keeps its meaning,
   and Ctrl+C ends the turn - which is the case issue 611 began with, an agent waiting for an
   approval nobody gives. Esc is the full screen's alone, as putting aside is; the line-by-line
   screen, where `rustyline` reads the keys, has Ctrl+C and `/cancel`.

   - *2a: Esc ends the turns before it takes up what was put aside.* Esc would stop an agent also
     while a question waits put aside; but a turn waiting for an approval put aside is always under
     way, so Esc could never take that approval up again, and taking up would need a key of its
     own. Changes what issue 571 settled; not recommended.
   - *2b: Esc on an approval shown declines it, as in Claude Code.* Declining is an answer that the
     approval card gives already; putting aside lets the user read on and decide later, which
     Claude Code, with one conversation, does not need. Not recommended.

3. **Only Ctrl+C, Esc left as it is.** One key less to learn and nothing to weigh against what is
   asked, but Esc is the key Claude Code users press first, and pressing it would do nothing.

Recommended: options 1 and 2 together.

The keys are taken where they are today - `Window::take_key` of the full screen, the input of the
line-by-line screen - and the decision which stage a press reaches belongs to `Talk`, which knows
the command in the workspace (`end_shell_command`) and the channels followed; `main.rs` only
prints what it answers and ends the program at stage 4.

## Done when

- In both screens, Ctrl+C ends the command under way in the workspace, else the turns under way in
  the thread followed, else clears what is typed, else warns, and only a second press in a row
  after the warning ends the terminal.
- In the full screen, Esc ends the turns under way in the thread followed where nothing is asked,
  and keeps what is typed; where something is asked, it puts it aside and takes it up as before.
- A turn ended by a key is told to the channel as one ended by `/cancel`, and its approval is
  withdrawn.
- Tests hold each stage of Ctrl+C, Esc with and without something asked, and the warning before
  the program ends.
- `docs/COMMANDS.md` describes the keys beside `/agent cancel`.

## History

- **2026-11-28** — Opened after `/cancel` (issue 611) turned out too slow to type to stop an agent
  at once, while Ctrl+C ends the terminal and Esc does nothing to a turn. The maintainer asked for
  Ctrl+C as a sequence of stages and for Esc to end the turn, as in Claude Code.
- **2026-11-28** — Done by options 1 and 2, as the maintainer decided, with two differences the code
  called for and the maintainer agreed to before it was built. "A second press in a row" is one with
  no key pressed and nothing pasted since the press before, with no time limit: each press of a
  series goes on after the stage the one before reached (`Stage`, `Talk::interrupt`), so that no
  stage is reached twice in a row and a cancel refused, or an answer still shown as under way,
  cannot hold the user from the end; the full screen tells whether a press is in a row
  (`Typed::Interrupted { in_a_row }`), any other input ends the series. And the line-by-line screen
  has no stage for the line typed: `rustyline` drops the line itself as Ctrl-C is pressed, so that
  it tells no line typed, and nothing of the keys before. Both keys issue `/agent cancel` - its name
  now exported by the kernel as `CANCEL_COMMAND_NAME`, as `RUN_COMMAND_NAME` is - only where an
  answer is under way in the thread followed (`Followed::under_way_here`, which the status line's
  answers are read by too), since the command issued without one is announced all the same and keeps
  the channel quiet. Esc is taken by `Window::take_key` only where nothing is asked, shown or put
  aside, also with a line typed, and where no candidates of a completion are shown, which it puts
  away first; the line clearing of the full screen keeps it among the lines typed before, so that Up
  brings it back. The tests of the talk hold the stages against an agent that hangs in its turn, the
  turn ended, and that nothing is issued where no answer is under way; those of the window, Esc with
  and without something asked, a press in a row, and the line cleared and brought back.
- **2026-11-28** — After trying it, the maintainer asked that the full screen tell what Esc does.
  The rule above the line typed tells "Esc ends the turn" - "the turns", for several - while an
  answer is under way in the thread followed and nothing is asked, as it tells "Esc shows it" of
  what is put aside; the status line keeps the answers alone (issue 615, D2).
