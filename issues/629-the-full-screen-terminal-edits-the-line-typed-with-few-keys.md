# 629 — The full-screen terminal edits the line typed with few keys

**Status:** done
**Type:** feature
**Priority:** medium
**Area:** User interaction
**Summary:** The line typed in `caelumora-tui`'s full-screen view moves only by character, to its start or its end, and knows neither Ctrl+Left and Ctrl+Right nor the other keys of a shell's line that the line-by-line view has from `rustyline` - moving and deleting by word, taking back what was deleted, searching the lines typed before -, so whoever edits a longer message there has to press an arrow key for every character.

## The problem

The two views of the terminal (issue
[569](569-the-terminal-mixes-its-output-into-the-line-typed.md)) read the line typed in two ways:

- **`line`** has `rustyline` read it (`caelumora-tui/src/screen/line.rs`), in its Emacs mode, so
  it knows the keys of a shell's line: Ctrl+Left and Ctrl+Right, Alt+B and Alt+F move by word,
  Alt+Backspace and Alt+D delete one, Ctrl+Y puts back what was deleted, Ctrl+R searches the lines
  typed before, Ctrl+_ undoes, and more (`rustyline` 19, `src/keymap.rs`).
- **`full`** edits it itself, in `InputLine::take_key` (`caelumora-tui/src/screen/full/input.rs`),
  with the keys it was given in issue 569: Enter, Alt+Enter for a line break, Ctrl+A and Ctrl+E,
  Home and End, Ctrl+U and Ctrl+K, Ctrl+W, the arrows, Backspace and Delete, Up and Down through
  the lines typed before, and Tab to complete (issue
  [579](579-commands-and-mentions-are-not-completed-in-the-terminal.md)).

So the view in which a longer message is written - with line breaks, Alt+Enter - is the one that
edits it with fewer keys. Above all, the cursor moves there only by character: to change a word in
the middle of a message, the arrow is pressed once for every character before it.

Worse than a key that does nothing is one that does something else: `InputLine::take_key` matches
`Left`, `Right`, `Backspace` and `Delete` whatever modifier is held, so Ctrl+Left moves by one
character, and Ctrl+Backspace - where the terminal tells it apart from Backspace, as terminals
speaking the kitty keyboard protocol do, which `full` asks for - deletes one character instead of a
word.

## Which keys are missing

Measured against `rustyline`'s Emacs mode, which `line` has, and against what users know from
bash and Claude Code. Keys the full screen gives a meaning of its own already - Ctrl+C, Esc,
Ctrl+D on an empty line, PageUp and PageDown, Shift+Up and Shift+Down, Ctrl+End, Ctrl+O,
Shift+Tab, Ctrl+Tab - keep it.

1. **Moving by word.** Ctrl+Left and Ctrl+Right, Alt+B and Alt+F, Alt+Left and Alt+Right.
2. **Deleting by word.** Alt+Backspace and Ctrl+Backspace before the cursor, Alt+D and Ctrl+Delete
   after it. Ctrl+W stays as it is: in bash and `rustyline` it deletes up to the whitespace before,
   the others up to the beginning of a word (`Word::Emacs`: letters and digits), so that `/agent
   cancel@bob` loses `bob` at Alt+Backspace, the whole of `cancel@bob` at Ctrl+W.
3. **The single keys of Emacs.** Ctrl+B and Ctrl+F move by one character, Ctrl+H deletes the one
   before, Ctrl+D the one under the cursor where something is typed - on an empty line it ends the
   program, as now -, Ctrl+P and Ctrl+N go through the lines typed before, Ctrl+T swaps the two
   characters at the cursor.
4. **Taking back what was deleted.** Ctrl+U, Ctrl+K, Ctrl+W and the keys of 2 keep what they
   deleted, and Ctrl+Y puts it back where the cursor stands - the "kill ring" of Emacs, here of one
   entry. Without it, Ctrl+U by mistake loses a long message.
5. **Undo.** Ctrl+_ undoes the last change of the line, as in bash and `rustyline`.
6. **Searching the lines typed before.** Ctrl+R searches backwards through them for what is typed
   after it, as bash does: it needs a prompt of its own in place of `>> ` while it searches.
7. **Rows of a line of several.** A line with breaks (Alt+Enter) or wider than the window has rows,
   but Up and Down always go to the lines typed before, and Ctrl+A, Ctrl+E, Home, End and Ctrl+U,
   Ctrl+K act on the whole text. Claude Code moves the cursor between the rows with Up and Down and
   goes to the lines typed before only from the first or the last row; Home and End, Ctrl+A and
   Ctrl+E there go to the start and end of the row.
8. **Shift+Enter for a line break**, beside Alt+Enter, as Claude Code offers it - only where the
   terminal tells it from Enter, as with the kitty keyboard protocol.

## Considerations

**A. Add the keys to `InputLine`.** `InputLine` is a small editor of its own (`chars` and `cursor`),
and each of 1 - 5 is a few lines on it: a function finding the start or the end of a word, a
`killed: String` for Ctrl+Y, a list of earlier states of the line for undo. The arms that match a
key without looking at its modifiers get their guards. 6 is larger: the search is a state of the
line of its own, which the window draws with its own prompt. 7 changes what Up and Down mean, which
the tests of the lines typed before hold today.

**B. An editor crate for ratatui** (`tui-textarea` or one alike) in place of `InputLine`. It would
bring most of 1 - 7, but it is to be checked whether one exists for ratatui 0.30, how it draws -
`InputLine::rows` breaks the line and places the cursor itself, as the window draws the prompt
before it, and wide characters by their width -, and whether completion (issue 579) and the
lines typed before fit onto it. A dependency of its own for what A does in some hundred lines;
not recommended unless the check shows one that fits without glue.

**C. `rustyline` in the full screen as well.** Not possible: `rustyline` reads the terminal itself
and draws the line where it stands, while `full` takes the terminal over with ratatui and draws
everything itself - the reason issue 569 gave `full` an `InputLine` of its own.

Recommended: A, with 1 - 5 and 8 in one step; 6 and 7 each as a step of its own, or an issue of its
own if the maintainer wants them later.

The keys go into the README beside those the full screen tells of already, and the keys in Alt+…
need the terminal to send Alt as Escape before the key, as most do and `full` already expects of
Alt+Enter.

## Done when

- Ctrl+Left and Ctrl+Right, and the other keys of 1 - 5 and 8, edit the line typed in `full` as they
  do in `line`, each held by a test of `InputLine`.
- No key with Ctrl or Alt held does what the same key without them does, unless it is meant to.
- The README tells the keys of the line typed in `full`.
- 6 and 7 are done, or decided to be left.

## History

- 2026-11-28: Opened. The maintainer asked for Ctrl+Left and Ctrl+Right in the line typed of the
  terminal, and which other usual keys are missing; the list above compares `InputLine::take_key`
  with `rustyline` 19's Emacs mode, which the line-by-line view uses.
- 2026-11-28: Decided: A, with 1 - 5, 7 and 8; 6, the search, is left. Two steps: first 1 - 5
  and 8, then 7, whose behaviour is settled with the maintainer before it is built.
- 2026-11-28: Step 1 done. `InputLine::take_key` matches each key with the modifiers it is meant
  for, so that Ctrl+Left no longer moves by a character nor Ctrl+Backspace deletes one. Every
  change of the line goes through `InputLine::edit`, which keeps the line as it stood in
  `Changes`, the changes for Ctrl+_ to undo - changes of one kind in a row (`Change`: characters
  typed, deleted by Backspace or by Delete, kills) are one, as `rustyline` takes them -, and what
  is deleted by more than a character through `InputLine::kill`, which keeps it for Ctrl+Y, with
  what the kills right before deleted, so that Ctrl+Y puts back what they deleted in a row. A
  word is letters and digits (`char::is_alphanumeric`), for Ctrl+W what is not whitespace, both
  found by `InputLine::word_start` and `word_end`. Where a terminal sends Ctrl+Backspace as Ctrl+H,
  as some do without the kitty keyboard protocol, it deletes a character, as Ctrl+H does in bash.
- 2026-11-28: Step 2 done, 7 as the maintainer settled it. Up and Down move by the rows the line
  is drawn in - broken where a row is full as where a line break was typed -, keeping to the column
  they began to move from past a shorter row while they move on (`InputLine::goal`), and go to the
  lines typed before only from the first and the last row; Ctrl+P and Ctrl+N go there from any
  row. A line break or the end after a full row is drawn in an empty row of its own while the
  cursor stands on it, but taken as part of the full row, so that Up from a line that fills its one
  row goes back to the line before. Home, End,
  Ctrl+A, Ctrl+E, Ctrl+U and Ctrl+K act on the line between the line breaks, and Ctrl+K at its end
  deletes the break, as in Emacs. Since the rows depend on the window's width,
  `InputLine::take_key` is given it, and the window's `take_event` and `take_key` take its size in
  place of the rows of a page; `InputLine::rows` and the moves up and down share
  `InputLine::layout`, which places each position of the cursor.
