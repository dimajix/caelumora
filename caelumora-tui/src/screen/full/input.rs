//! The line the user types in the full-screen terminal, as keys edit it: its text, where the
//! cursor stands in it, what was deleted and the changes to undo, and the lines typed before
//! (issues 569, 629).

use super::PROMPT;
use crate::typeable::Typeable;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Position;
use std::ops::Range;
use unicode_width::UnicodeWidthChar;

/// The line being typed, edited by the keys of a shell's line - those of Emacs, as `rustyline`
/// has them in `line` (issue 629) -, with the lines typed before to go back to.
#[derive(Debug, Default)]
pub(super) struct InputLine {
    /// What is typed, by character; a line break where one was typed with Alt+Enter or
    /// Shift+Enter, or pasted.
    chars: Vec<char>,
    /// Where the cursor stands, as the number of characters before it.
    cursor: usize,
    /// What the last key that deletes more than a character deleted, for Ctrl+Y to put back.
    killed: Vec<char>,
    /// The changes of the line shown, for Ctrl+_ to undo.
    changes: Changes,
    /// The column the cursor moved up or down from, with where it moved to: while the next key
    /// moves it up or down from there, it keeps to that column, also past a shorter row.
    goal: Option<(usize, u16)>,
    /// The lines typed before, the last last.
    history: Vec<String>,
    /// Where in `history` the line typed is taken from while the user goes back, with what they
    /// typed before they did; `None` while they type a line of their own.
    browsing: Option<(usize, String)>,
}

impl InputLine {
    /// Takes in `key`, the line drawn at `width` columns, and answers the line typed if it ends it
    /// (Enter); keys that edit nothing are passed over. A word is letters and digits, as Emacs
    /// takes it - but for Ctrl+W, which deletes up to the whitespace before, as a shell does. Up
    /// and Down move by the rows the line is drawn in, and to the lines typed before from its
    /// first and its last row; the keys of the start and the end act on the line between the line
    /// breaks typed (issue 629).
    pub(super) fn take_key(&mut self, key: &KeyEvent, width: u16) -> Option<String> {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let plain = !control && !alt;
        let goal = self.goal.take();
        // Where the cursor goes to: by a character or by a word, to the left and to the right,
        // and to the start and the end of the line between the line breaks.
        let left = self.cursor.saturating_sub(1);
        let right = (self.cursor + 1).min(self.chars.len());
        let word_left = self.word_start(char::is_alphanumeric);
        let word_right = self.word_end(char::is_alphanumeric);
        let line_start = self.line_start();
        let line_end = self.line_end();
        match key.code {
            KeyCode::Enter if alt || shift => self.insert(&['\n']),
            KeyCode::Enter => return Some(self.take()),
            KeyCode::Char(c) if plain => {
                self.edit(Change::Typing, self.cursor..self.cursor, &[c]);
            }
            KeyCode::Char('a') if control => self.cursor = line_start,
            KeyCode::Home if plain => self.cursor = line_start,
            KeyCode::Char('e') if control => self.cursor = line_end,
            KeyCode::End if plain => self.cursor = line_end,
            KeyCode::Char('b') if control => self.cursor = left,
            KeyCode::Left if plain => self.cursor = left,
            KeyCode::Char('f') if control => self.cursor = right,
            KeyCode::Right if plain => self.cursor = right,
            KeyCode::Char('b' | 'B') if alt => self.cursor = word_left,
            KeyCode::Left if !plain => self.cursor = word_left,
            KeyCode::Char('f' | 'F') if alt => self.cursor = word_right,
            KeyCode::Right if !plain => self.cursor = word_right,
            KeyCode::Char('h') if control => {
                self.edit(Change::DeletingBefore, left..self.cursor, &[])
            }
            KeyCode::Backspace if plain => {
                self.edit(Change::DeletingBefore, left..self.cursor, &[])
            }
            KeyCode::Char('d') if control => {
                self.edit(Change::DeletingAfter, self.cursor..right, &[])
            }
            KeyCode::Delete if plain => self.edit(Change::DeletingAfter, self.cursor..right, &[]),
            KeyCode::Backspace if !plain => self.kill(word_left..self.cursor),
            KeyCode::Char('d' | 'D') if alt => self.kill(self.cursor..word_right),
            KeyCode::Delete if !plain => self.kill(self.cursor..word_right),
            KeyCode::Char('w') if control => {
                self.kill(self.word_start(|c| !c.is_whitespace())..self.cursor);
            }
            KeyCode::Char('u') if control => self.kill(line_start..self.cursor),
            // At the end of a line, Ctrl+K deletes its line break, as in Emacs.
            KeyCode::Char('k') if control => self.kill(self.cursor..line_end.max(right)),
            KeyCode::Char('y') if control => self.insert(&self.killed.clone()),
            KeyCode::Char('t') if control => self.transpose(),
            // Ctrl+_ comes as Ctrl+7 from a terminal that sends its control character, as Ctrl+-
            // with Shift from one that speaks the kitty keyboard protocol; Ctrl+- alone undoes
            // too, as it means nothing else here.
            KeyCode::Char('_' | '7' | '-') if control => self.undo(),
            KeyCode::Up if plain => self.up(width, goal),
            KeyCode::Char('p') if control => self.back(),
            KeyCode::Down if plain => self.down(width, goal),
            KeyCode::Char('n') if control => self.forth(),
            _ => {}
        }
        None
    }

    /// Inserts `text` where the cursor stands, as pasted.
    pub(super) fn paste(&mut self, text: &str) {
        let pasted: Vec<char> = text.chars().filter(|c| *c != '\r').collect();
        self.insert(&pasted);
    }

    /// Completes what is typed up to the cursor from `typeable` (issue 579), as rustyline does in
    /// `line`: with the one candidate there is, or with what all candidates begin with where that
    /// is longer than what is typed; answers the candidates where there are several, for the user
    /// to see.
    pub(super) fn complete(&mut self, typeable: &Typeable) -> Vec<String> {
        let text = self.text();
        let cursor: usize = self.chars[..self.cursor].iter().map(|c| c.len_utf8()).sum();
        let completion = typeable.complete(&text, cursor);
        let replaced = text[completion.start..cursor].chars().count();
        let with = match completion.candidates.as_slice() {
            [] => return Vec::new(),
            [only] => Some(only.clone()),
            several => Some(common_beginning(several)).filter(|c| c.chars().count() > replaced),
        };
        if let Some(with) = with {
            let with: Vec<char> = with.chars().collect();
            self.edit(Change::Alone, self.cursor - replaced..self.cursor, &with);
        }
        match completion.candidates.len() {
            1 => Vec::new(),
            _ => completion.candidates,
        }
    }

    /// What is typed, as it was typed.
    pub(super) fn text(&self) -> String {
        self.chars.iter().collect()
    }

    /// Whether nothing is typed.
    pub(super) fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    /// The rows the prompt and the line typed after it take at `width` columns, broken where a row
    /// is full and where a line break was typed, with where the cursor stands among them - in an
    /// empty row of its own after a full one it stands at the end of, before a line break or the
    /// end of the line.
    pub(super) fn rows(&self, width: u16) -> (Vec<String>, Position) {
        let (mut rows, places) = self.layout(width);
        let cursor = places[self.cursor];
        if cursor.x < width.max(1) {
            return (rows, cursor);
        }
        let below = usize::from(cursor.y) + 1;
        rows.insert(below, String::new());
        (rows, Position::new(0, to_u16(below)))
    }

    /// The rows the prompt and the line typed after it take at `width` columns, broken where a row
    /// is full and where a line break was typed, with the place of each position of the cursor:
    /// on each character typed, and after the last. A line break or the end after a full row is
    /// placed at its end, past its last column, so that moving up and down takes it as part of
    /// that row.
    fn layout(&self, width: u16) -> (Vec<String>, Vec<Position>) {
        let width = usize::from(width.max(1));
        let mut rows = vec![String::new()];
        let mut column = 0;
        let mut places = Vec::with_capacity(self.chars.len() + 1);
        let typed = self.chars.iter().map(|c| (true, *c));
        for (is_typed, c) in PROMPT.chars().map(|c| (false, c)).chain(typed) {
            let c_width = c.width().unwrap_or(0);
            if c != '\n' && column + c_width > width {
                rows.push(String::new());
                column = 0;
            }
            if is_typed {
                places.push(Position::new(to_u16(column), to_u16(rows.len() - 1)));
            }
            if c == '\n' {
                rows.push(String::new());
                column = 0;
            } else if let Some(row) = rows.last_mut() {
                row.push(c);
                column += c_width;
            }
        }
        places.push(Position::new(to_u16(column), to_u16(rows.len() - 1)));
        (rows, places)
    }

    /// Moves the cursor a row up, the line drawn at `width` columns, keeping to `goal`
    /// (`move_to_row`); from the first row, back to the line typed before.
    fn up(&mut self, width: u16, goal: Option<(usize, u16)>) {
        let places = self.layout(width).1;
        match places[self.cursor].y.checked_sub(1) {
            Some(row) => self.move_to_row(&places, row, goal),
            None => self.back(),
        }
    }

    /// Moves the cursor a row down, the line drawn at `width` columns, keeping to `goal`
    /// (`move_to_row`); from the last row, forth to the line typed after the one shown.
    fn down(&mut self, width: u16, goal: Option<(usize, u16)>) {
        let places = self.layout(width).1;
        let row = places[self.cursor].y + 1;
        match places.last().is_some_and(|last| last.y >= row) {
            true => self.move_to_row(&places, row, goal),
            false => self.forth(),
        }
    }

    /// Moves the cursor to `row` of `places`: to the last place in it not right of the column the
    /// cursor stands in - or of the column of `goal`, where the cursor moved up or down to where
    /// it stands -, and where there is none, to the row's first.
    fn move_to_row(&mut self, places: &[Position], row: u16, goal: Option<(usize, u16)>) {
        let column = match goal {
            Some((at, column)) if at == self.cursor => column,
            _ => places[self.cursor].x,
        };
        let in_row = || places.iter().enumerate().filter(|(_, place)| place.y == row);
        let target =
            in_row().rev().find(|(_, place)| place.x <= column).or_else(|| in_row().next());
        if let Some((at, _)) = target {
            self.cursor = at;
            self.goal = Some((at, column));
        }
    }

    /// Where the line the cursor stands in begins: after the line break before the cursor, or at
    /// the start.
    fn line_start(&self) -> usize {
        self.chars[..self.cursor].iter().rposition(|c| *c == '\n').map_or(0, |at| at + 1)
    }

    /// Where the line the cursor stands in ends: at the line break after the cursor, or at the
    /// end.
    fn line_end(&self) -> usize {
        let after = &self.chars[self.cursor..];
        self.cursor + after.iter().position(|c| *c == '\n').unwrap_or(after.len())
    }

    /// Puts `with` in place of the characters in `range`, the cursor after it, as a change of the
    /// kind `change` for Ctrl+_ to undo; where it changes nothing, it is none, the cursor moved
    /// all the same.
    fn edit(&mut self, change: Change, range: Range<usize>, with: &[char]) {
        let after = range.start + with.len();
        if self.chars[range.clone()] != *with {
            self.changes.begin(change, &self.chars, self.cursor, after);
            self.chars.splice(range, with.iter().copied());
        }
        self.cursor = after;
    }

    /// Inserts `chars` where the cursor stands, as a change of its own.
    fn insert(&mut self, chars: &[char]) {
        self.edit(Change::Alone, self.cursor..self.cursor, chars);
    }

    /// Deletes the characters in `range` and keeps them for Ctrl+Y; where it goes on the kills
    /// right before, it keeps them with what those deleted - after it where it deletes forward,
    /// before it where it deletes backward -, so that Ctrl+Y puts back the text as it stood.
    fn kill(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let killed = self.chars[range.clone()].to_vec();
        let backward = range.end == self.cursor;
        let goes_on = self.changes.goes_on(Change::Killing, self.cursor);
        self.edit(Change::Killing, range, &[]);
        match (goes_on, backward) {
            (false, _) => self.killed = killed,
            (true, true) => {
                self.killed.splice(0..0, killed);
            }
            (true, false) => self.killed.extend(killed),
        }
    }

    /// Swaps the character before the cursor with the one under it, and moves the cursor past
    /// both; at the end of the line, the two before it.
    fn transpose(&mut self) {
        let at = self.cursor.min(self.chars.len().saturating_sub(1));
        if at > 0 {
            let swapped = [self.chars[at], self.chars[at - 1]];
            self.edit(Change::Alone, at - 1..at + 1, &swapped);
        }
    }

    /// Goes back to the line as it stood before the last change.
    fn undo(&mut self) {
        if let Some((chars, cursor)) = self.changes.undo() {
            self.chars = chars;
            self.cursor = cursor;
        }
    }

    /// Where the word before the cursor begins, a word being the characters `in_word` takes, with
    /// what stands between it and the cursor.
    fn word_start(&self, in_word: impl Fn(char) -> bool) -> usize {
        let before = &self.chars[..self.cursor];
        let end = before.iter().rposition(|c| in_word(*c)).map_or(0, |at| at + 1);
        before[..end].iter().rposition(|c| !in_word(*c)).map_or(0, |at| at + 1)
    }

    /// Where the word after the cursor ends, a word being the characters `in_word` takes, with
    /// what stands between the cursor and it.
    fn word_end(&self, in_word: impl Fn(char) -> bool) -> usize {
        let after = &self.chars[self.cursor..];
        let start = after.iter().position(|c| in_word(*c)).unwrap_or(after.len());
        let end =
            after[start..].iter().position(|c| !in_word(*c)).map_or(after.len(), |at| start + at);
        self.cursor + end
    }

    /// Ends the line typed: answers it, keeps it among those typed before unless it is empty or
    /// the last again, and begins a new one.
    pub(super) fn take(&mut self) -> String {
        let line = self.text();
        self.show("");
        self.browsing = None;
        if !line.trim().is_empty() && self.history.last() != Some(&line) {
            self.history.push(line.clone());
        }
        line
    }

    /// Goes back to the line typed before the one shown, keeping what was typed before going back.
    fn back(&mut self) {
        let at = match &self.browsing {
            Some((0, _)) => return,
            Some((at, _)) => at - 1,
            None if self.history.is_empty() => return,
            None => {
                let draft = self.text();
                self.browsing = Some((self.history.len(), draft));
                self.history.len() - 1
            }
        };
        if let Some((browsed, _)) = &mut self.browsing {
            *browsed = at;
        }
        let line = self.history[at].clone();
        self.show(&line);
    }

    /// Goes forth to the line typed after the one shown, and past the last to what was typed
    /// before going back.
    fn forth(&mut self) {
        let Some((at, draft)) = &mut self.browsing else { return };
        *at += 1;
        let line = match self.history.get(*at) {
            Some(line) => line.clone(),
            None => {
                let draft = draft.clone();
                self.browsing = None;
                draft
            }
        };
        self.show(&line);
    }

    /// Shows `line` as the line typed, the cursor at its end, its changes and the column kept for
    /// moving up and down begun anew.
    fn show(&mut self, line: &str) {
        self.chars = line.chars().collect();
        self.cursor = self.chars.len();
        self.changes = Changes::default();
        self.goal = None;
    }
}

/// The changes of a line typed, for Ctrl+_ to undo: the line as it stood before each, with its
/// cursor. Changes of one kind in a row are one change, as `rustyline` takes them.
#[derive(Debug, Default)]
struct Changes {
    /// The line before each change, with its cursor, the last last.
    before: Vec<(Vec<char>, usize)>,
    /// The kind of the last change and where it left the cursor, while nothing else changed the
    /// line; a change of that kind there goes on it.
    last: Option<(Change, usize)>,
}

impl Changes {
    /// Whether a change of the kind `change`, the cursor at `cursor`, goes on the change before.
    fn goes_on(&self, change: Change, cursor: usize) -> bool {
        change != Change::Alone && self.last == Some((change, cursor))
    }

    /// Keeps `chars`, the cursor at `cursor`, as a change of the kind `change` begins that leaves
    /// the cursor at `after` - unless it goes on the change before.
    fn begin(&mut self, change: Change, chars: &[char], cursor: usize, after: usize) {
        if !self.goes_on(change, cursor) {
            self.before.push((chars.to_vec(), cursor));
        }
        self.last = Some((change, after));
    }

    /// Takes back the last change: answers the line as it stood before it, with its cursor.
    fn undo(&mut self) -> Option<(Vec<char>, usize)> {
        self.last = None;
        self.before.pop()
    }
}

/// What a change of the line typed does, so that changes of one kind in a row are one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// A character typed.
    Typing,
    /// The character before the cursor deleted (Backspace, Ctrl+H).
    DeletingBefore,
    /// The character under the cursor deleted (Delete, Ctrl+D).
    DeletingAfter,
    /// More than a character deleted, and kept for Ctrl+Y (`InputLine::kill`).
    Killing,
    /// A change that goes on none: what is pasted, completed, put back or swapped, a line break.
    Alone,
}

/// What all of `candidates` begin with, character by character.
fn common_beginning(candidates: &[String]) -> String {
    let mut common: Vec<char> = candidates.first().map(|c| c.chars().collect()).unwrap_or_default();
    for candidate in candidates.iter().skip(1) {
        let shared = common.iter().zip(candidate.chars()).take_while(|(a, b)| **a == *b).count();
        common.truncate(shared);
    }
    common.into_iter().collect()
}

/// `value` as a column or row of the terminal, which has no more than `u16::MAX` of them.
fn to_u16(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::operation::ParameterKind;

    /// The columns the line is drawn at, where it is not about its rows.
    const WIDTH: u16 = 80;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn control(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    fn typed(input: &mut InputLine, text: &str) {
        for c in text.chars() {
            input.take_key(&key(KeyCode::Char(c)), WIDTH);
        }
    }

    /// Issue 579: what is typed is completed up to the cursor - with the one candidate, or with
    /// what several begin with, which are answered -, the cursor after what completed it.
    #[test]
    fn what_is_typed_is_completed_up_to_the_cursor() {
        let mut typeable = Typeable::default();
        let handles = ["@alice", "@all", "@bob"].map(String::from);
        typeable.add_named(ParameterKind::Participant, handles);
        let mut input = InputLine::default();
        typed(&mut input, "ä @b");
        assert!(input.complete(&typeable).is_empty(), "one candidate, none to show");
        assert_eq!(input.text(), "ä @bob");
        input.take_key(&key(KeyCode::Char(' ')), WIDTH);
        typed(&mut input, "@A");
        assert_eq!(input.complete(&typeable), ["@alice", "@all"]);
        assert_eq!(input.text(), "ä @bob @al", "what they begin with");
        assert_eq!(input.complete(&typeable), ["@alice", "@all"], "shown again, the line kept");
        assert_eq!(input.text(), "ä @bob @al");
        input.take_key(&key(KeyCode::Home), WIDTH);
        assert!(input.complete(&typeable).is_empty(), "nothing before the cursor");
        assert_eq!(input.text(), "ä @bob @al");
        for _ in 0..4 {
            input.take_key(&key(KeyCode::Right), WIDTH);
        }
        input.take_key(&key(KeyCode::Delete), WIDTH);
        input.take_key(&key(KeyCode::Delete), WIDTH);
        assert_eq!(input.text(), "ä @b @al");
        input.complete(&typeable);
        input.take_key(&key(KeyCode::Char('!')), WIDTH);
        assert_eq!(input.text(), "ä @bob! @al", "where the cursor stands, and after it");
    }

    /// Keys edit the line as a shell's are, and Enter ends it.
    #[test]
    fn keys_edit_the_line_and_enter_ends_it() {
        let mut input = InputLine::default();
        typed(&mut input, "hello world");
        input.take_key(&control('w'), WIDTH);
        assert_eq!(input.text(), "hello ");
        input.take_key(&control('a'), WIDTH);
        typed(&mut input, ">");
        input.take_key(&key(KeyCode::Delete), WIDTH);
        assert_eq!(input.text(), ">ello ");
        input.take_key(&control('e'), WIDTH);
        input.take_key(&key(KeyCode::Backspace), WIDTH);
        input.take_key(&key(KeyCode::Left), WIDTH);
        input.take_key(&control('k'), WIDTH);
        assert_eq!(input.text(), ">ell");
        input.take_key(&control('u'), WIDTH);
        assert!(input.is_empty());
        typed(&mut input, "ü");
        input.paste("ber\r\nall");
        assert_eq!(input.take_key(&key(KeyCode::Enter), WIDTH).as_deref(), Some("über\nall"));
        assert!(input.is_empty(), "a new line begun");
    }

    fn alt(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::ALT)
    }

    fn with_control(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::CONTROL)
    }

    /// The rows of the line typed at `width` columns, the prompt before it, with `|` where the
    /// cursor stands.
    fn drawn(input: &InputLine, width: u16) -> Vec<String> {
        let (mut rows, cursor) = input.rows(width);
        let row = &mut rows[usize::from(cursor.y)];
        let mut column = 0;
        let at = row.char_indices().find(|(_, c)| {
            let reached = column >= usize::from(cursor.x);
            column += c.width().unwrap_or(0);
            reached
        });
        row.insert(at.map_or(row.len(), |(at, _)| at), '|');
        rows
    }

    /// The line typed as it stands, with `|` where the cursor stands - as it is drawn in a window
    /// wide enough that only its line breaks break it.
    fn shown(input: &InputLine) -> String {
        let rows = drawn(input, u16::MAX).join("\n");
        rows.strip_prefix(PROMPT).unwrap_or_default().to_string()
    }

    /// Issue 629: Ctrl and Alt with the arrows, and Alt+B and Alt+F, move by word - letters and
    /// digits -, where the arrows alone move by character.
    #[test]
    fn the_cursor_moves_by_word() {
        let mut input = InputLine::default();
        typed(&mut input, "/agent cancel@bob  now");
        input.take_key(&with_control(KeyCode::Left), WIDTH);
        assert_eq!(shown(&input), "/agent cancel@bob  |now");
        let alt_shift_b =
            KeyEvent::new(KeyCode::Char('B'), KeyModifiers::ALT | KeyModifiers::SHIFT);
        input.take_key(&alt_shift_b, WIDTH);
        assert_eq!(shown(&input), "/agent cancel@|bob  now", "Alt+B with Shift as without");
        input.take_key(&alt(KeyCode::Left), WIDTH);
        assert_eq!(shown(&input), "/agent |cancel@bob  now");
        input.take_key(&with_control(KeyCode::Left), WIDTH);
        assert_eq!(shown(&input), "/|agent cancel@bob  now", "a word only of letters");
        input.take_key(&with_control(KeyCode::Left), WIDTH);
        assert_eq!(shown(&input), "|/agent cancel@bob  now", "the start of the line");
        input.take_key(&with_control(KeyCode::Right), WIDTH);
        assert_eq!(shown(&input), "/agent| cancel@bob  now");
        input.take_key(&alt(KeyCode::Char('f')), WIDTH);
        input.take_key(&alt(KeyCode::Right), WIDTH);
        assert_eq!(shown(&input), "/agent cancel@bob|  now");
        input.take_key(&key(KeyCode::Right), WIDTH);
        assert_eq!(shown(&input), "/agent cancel@bob | now", "the arrow alone, by character");
        input.take_key(&with_control(KeyCode::Right), WIDTH);
        input.take_key(&with_control(KeyCode::Right), WIDTH);
        assert_eq!(shown(&input), "/agent cancel@bob  now|", "the end of the line");
    }

    /// Issue 629: Alt+Backspace and Ctrl+Backspace delete the word before the cursor, Alt+D and
    /// Ctrl+Delete the one after it, Ctrl+W up to the whitespace before, Ctrl+K and Ctrl+U to the
    /// end and the start; Ctrl+Y puts back what they deleted in a row, as it stood, and what a
    /// kill after another change deleted alone.
    #[test]
    fn words_are_deleted_and_put_back() {
        let mut input = InputLine::default();
        typed(&mut input, "ask @bob-the-builder now");
        input.take_key(&alt(KeyCode::Backspace), WIDTH);
        assert_eq!(shown(&input), "ask @bob-the-builder |");
        input.take_key(&with_control(KeyCode::Backspace), WIDTH);
        assert_eq!(shown(&input), "ask @bob-the-|");
        input.take_key(&control('w'), WIDTH);
        assert_eq!(shown(&input), "ask |", "up to the whitespace");
        input.take_key(&control('y'), WIDTH);
        assert_eq!(shown(&input), "ask @bob-the-builder now|", "deleted backward in a row");
        input.take_key(&control('a'), WIDTH);
        input.take_key(&alt(KeyCode::Char('d')), WIDTH);
        assert_eq!(shown(&input), "| @bob-the-builder now");
        input.take_key(&with_control(KeyCode::Delete), WIDTH);
        assert_eq!(shown(&input), "|-the-builder now");
        input.take_key(&control('k'), WIDTH);
        assert!(input.is_empty());
        input.take_key(&control('y'), WIDTH);
        assert_eq!(shown(&input), "ask @bob-the-builder now|", "deleted forward in a row");
        input.take_key(&control('w'), WIDTH);
        input.take_key(&control('u'), WIDTH);
        input.take_key(&control('y'), WIDTH);
        assert_eq!(shown(&input), "ask @bob-the-builder now|", "Ctrl+U after Ctrl+W");
        input.take_key(&control('w'), WIDTH);
        input.take_key(&control('a'), WIDTH);
        input.take_key(&control('y'), WIDTH);
        assert_eq!(shown(&input), "now|ask @bob-the-builder ", "a kill after Ctrl+Y alone");
        input.take_key(&control('e'), WIDTH);
        input.take_key(&control('k'), WIDTH);
        input.take_key(&control('y'), WIDTH);
        assert_eq!(shown(&input), "nowask @bob-the-builder now|", "nothing deleted, nothing kept");
    }

    /// Issue 629: the keys of Emacs that move and delete by character, swap two characters and
    /// go through the lines typed before.
    #[test]
    fn the_keys_of_emacs_edit_by_character() {
        let mut input = InputLine::default();
        typed(&mut input, "first");
        input.take_key(&key(KeyCode::Enter), WIDTH);
        typed(&mut input, "teh");
        input.take_key(&control('t'), WIDTH);
        assert_eq!(shown(&input), "the|", "the two before the end");
        input.take_key(&control('b'), WIDTH);
        input.take_key(&control('b'), WIDTH);
        input.take_key(&control('t'), WIDTH);
        assert_eq!(shown(&input), "ht|e", "before and under the cursor, passed");
        input.take_key(&control('b'), WIDTH);
        input.take_key(&control('d'), WIDTH);
        assert_eq!(shown(&input), "h|e", "under the cursor");
        input.take_key(&control('f'), WIDTH);
        input.take_key(&control('h'), WIDTH);
        assert_eq!(shown(&input), "h|");
        input.take_key(&control('p'), WIDTH);
        assert_eq!(shown(&input), "first|");
        input.take_key(&control('n'), WIDTH);
        assert_eq!(shown(&input), "h|");
    }

    /// Issue 629: Ctrl+_ undoes the changes of the line one by one - what was typed or deleted
    /// by character in a row at once -, and a new line begins without them.
    #[test]
    fn changes_are_undone() {
        let undo = with_control(KeyCode::Char('_'));
        let mut input = InputLine::default();
        typed(&mut input, "hello");
        input.paste(" world");
        typed(&mut input, "!!");
        input.take_key(&control('a'), WIDTH);
        input.take_key(&alt(KeyCode::Char('d')), WIDTH);
        assert_eq!(shown(&input), "| world!!");
        input.take_key(&undo, WIDTH);
        assert_eq!(shown(&input), "|hello world!!", "the word deleted, the cursor where it was");
        input.take_key(&undo, WIDTH);
        assert_eq!(shown(&input), "hello world|", "what was typed after the paste");
        input.take_key(&undo, WIDTH);
        assert_eq!(shown(&input), "hello|");
        input.take_key(&undo, WIDTH);
        input.take_key(&undo, WIDTH);
        assert!(input.is_empty());
        typed(&mut input, "sent");
        input.take_key(&key(KeyCode::Enter), WIDTH);
        input.take_key(&undo, WIDTH);
        assert!(input.is_empty(), "nothing of the line sent");
        typed(&mut input, "hello");
        input.take_key(&key(KeyCode::Backspace), WIDTH);
        input.take_key(&control('h'), WIDTH);
        input.take_key(&key(KeyCode::Left), WIDTH);
        input.take_key(&key(KeyCode::Left), WIDTH);
        input.take_key(&key(KeyCode::Delete), WIDTH);
        input.take_key(&control('d'), WIDTH);
        assert_eq!(shown(&input), "h|");
        input.take_key(&undo, WIDTH);
        assert_eq!(shown(&input), "h|el", "deleted forward in a row");
        input.take_key(&undo, WIDTH);
        assert_eq!(shown(&input), "hello|", "deleted backward in a row");
        input.take();
        typed(&mut input, "cleared");
        input.take();
        typed(&mut input, "typed");
        input.take_key(&undo, WIDTH);
        assert!(input.is_empty(), "what was typed after the line was taken, as by Ctrl-C");
    }

    /// Issue 629: Ctrl+_ comes as Ctrl+7 from a terminal that sends its control character, as
    /// Ctrl+Shift+- from one that speaks the kitty keyboard protocol; what changes nothing - a
    /// completion done already, two characters alike swapped - is no change to undo.
    #[test]
    fn ctrl_underscore_undoes_as_terminals_send_it_and_only_what_changed() {
        let ctrl_shift_minus =
            KeyEvent::new(KeyCode::Char('-'), KeyModifiers::CONTROL | KeyModifiers::SHIFT);
        let mut typeable = Typeable::default();
        typeable.add_named(ParameterKind::Participant, ["@bob".to_string()]);
        let mut input = InputLine::default();
        typed(&mut input, "all");
        input.paste(" @bob");
        input.complete(&typeable);
        input.take_key(&control('a'), WIDTH);
        input.take_key(&control('f'), WIDTH);
        input.take_key(&control('f'), WIDTH);
        input.take_key(&control('t'), WIDTH);
        assert_eq!(shown(&input), "all| @bob", "the cursor passed the two");
        input.take_key(&control('7'), WIDTH);
        assert_eq!(shown(&input), "all|", "the paste, nothing after it");
        input.take_key(&ctrl_shift_minus, WIDTH);
        assert!(input.is_empty());
    }

    /// Issue 629: Shift+Enter breaks the line as Alt+Enter does; Ctrl with a key edits nothing
    /// where it means nothing.
    #[test]
    fn shift_enter_breaks_the_line() {
        let mut input = InputLine::default();
        typed(&mut input, "one");
        input.take_key(&KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT), WIDTH);
        input.take_key(&alt(KeyCode::Enter), WIDTH);
        input.take_key(&with_control(KeyCode::Home), WIDTH);
        input.take_key(&control('x'), WIDTH);
        typed(&mut input, "two");
        assert_eq!(input.take_key(&key(KeyCode::Enter), WIDTH).as_deref(), Some("one\n\ntwo"));
    }

    /// Up and Down go through the lines typed before, and back to what was being typed.
    #[test]
    fn the_lines_typed_before_are_gone_through() {
        let mut input = InputLine::default();
        for line in ["one", "two", "two"] {
            typed(&mut input, line);
            input.take_key(&key(KeyCode::Enter), WIDTH);
        }
        typed(&mut input, "dra");
        input.take_key(&key(KeyCode::Up), WIDTH);
        assert_eq!(input.text(), "two");
        input.take_key(&key(KeyCode::Up), WIDTH);
        assert_eq!(input.text(), "one", "the same line kept once");
        input.take_key(&key(KeyCode::Up), WIDTH);
        assert_eq!(input.text(), "one", "the first");
        input.take_key(&key(KeyCode::Down), WIDTH);
        input.take_key(&key(KeyCode::Down), WIDTH);
        assert_eq!(input.text(), "dra", "what was being typed");
        input.take_key(&key(KeyCode::Down), WIDTH);
        assert_eq!(input.text(), "dra");
    }

    /// The prompt and the line take rows of the width given, broken where a row is full or a line
    /// break was typed, wide characters counted by their width; the cursor stands where it is,
    /// also on a character that begins a row.
    #[test]
    fn the_line_takes_rows_of_the_width_with_the_cursor_where_it_stands() {
        let mut input = InputLine::default();
        assert_eq!(input.rows(10), (vec!["> ".to_string()], Position::new(2, 0)));
        typed(&mut input, "abcdefgh");
        let rows = vec!["> abcdefgh".to_string(), String::new()];
        assert_eq!(input.rows(10), (rows, Position::new(0, 1)), "at the end, a row full");
        input.take_key(&key(KeyCode::Home), WIDTH);
        assert_eq!(input.rows(10), (vec!["> abcdefgh".to_string()], Position::new(2, 0)));
        input.take_key(&key(KeyCode::End), WIDTH);
        typed(&mut input, "i");
        input.take_key(&key(KeyCode::Left), WIDTH);
        assert_eq!(
            input.rows(10),
            (vec!["> abcdefgh".to_string(), "i".to_string()], Position::new(0, 1)),
            "on the i, which begins a row"
        );
        let mut wide = InputLine::default();
        typed(&mut wide, "日本語");
        let (rows, cursor) = wide.rows(7);
        assert_eq!(rows, ["> 日本", "語"]);
        assert_eq!(cursor, Position::new(2, 1));
        wide.paste("\nx");
        assert_eq!(wide.rows(7).0, ["> 日本", "語", "x"]);
    }

    /// Issue 629: Up and Down move by the rows the line is drawn in - a row broken where it is
    /// full as one broken by a line break -, keeping to the column they began to move from past a
    /// shorter row while they move on, and only then; from the first row Up goes back to the line
    /// typed before, from the last Down forth to what was being typed.
    #[test]
    fn up_and_down_move_by_rows() {
        let up = key(KeyCode::Up);
        let down = key(KeyCode::Down);
        let mut input = InputLine::default();
        typed(&mut input, "earlier");
        input.take_key(&key(KeyCode::Enter), 12);
        typed(&mut input, "one two three\nfour\nfive six seven");
        input.take_key(&up, 12);
        assert_eq!(drawn(&input, 12), ["> one two th", "ree", "four", "fi|ve six sev", "en"]);
        input.take_key(&up, 12);
        assert_eq!(drawn(&input, 12)[2], "fo|ur");
        input.take_key(&down, 12);
        input.take_key(&down, 12);
        assert_eq!(drawn(&input, 12)[4], "en|", "the end, by the column kept");
        input.take_key(&control('a'), 12);
        input.take_key(&with_control(KeyCode::Right), 12);
        input.take_key(&with_control(KeyCode::Right), 12);
        input.take_key(&up, 12);
        assert_eq!(drawn(&input, 12)[2], "four|");
        input.take_key(&up, 12);
        assert_eq!(drawn(&input, 12)[1], "ree|");
        input.take_key(&up, 12);
        assert_eq!(drawn(&input, 12)[0], "> one tw|o th", "the column begun with");
        input.take_key(&up, 12);
        assert_eq!(input.text(), "earlier", "back from the first row");
        input.take_key(&down, 12);
        assert_eq!(input.text(), "one two three\nfour\nfive six seven", "forth from the last");
        let mut joined = InputLine::default();
        typed(&mut joined, "ab\nxyz\nabcdef");
        joined.take_key(&up, WIDTH);
        assert_eq!(shown(&joined), "ab\nxyz|\nabcdef");
        joined.take_key(&control('k'), WIDTH);
        joined.take_key(&up, WIDTH);
        assert_eq!(shown(&joined), "a|b\nxyzabcdef", "the column after another key, not kept");
    }

    /// Issue 629: the column of a wide character is where it begins, and one in it goes to it.
    #[test]
    fn up_and_down_count_wide_characters_by_their_width() {
        let mut input = InputLine::default();
        typed(&mut input, "日本語\nabcdef");
        input.take_key(&control('a'), 7);
        for _ in 0..3 {
            input.take_key(&key(KeyCode::Right), 7);
        }
        input.take_key(&key(KeyCode::Up), 7);
        assert_eq!(drawn(&input, 7), ["> 日本", "語|", "abcdef"], "a row short by its width");
        input.take_key(&key(KeyCode::Up), 7);
        assert_eq!(drawn(&input, 7)[0], "> |日本", "in the 日");
    }

    /// Issue 629: a line break or the end after a full row is drawn in a row of its own, but taken
    /// as part of the full row by Up and Down.
    #[test]
    fn the_end_of_a_full_row_belongs_to_it() {
        let mut input = InputLine::default();
        typed(&mut input, "first");
        input.take_key(&key(KeyCode::Enter), 10);
        typed(&mut input, "abcdefgh\nx");
        input.take_key(&key(KeyCode::Up), 10);
        input.take_key(&control('e'), 10);
        assert_eq!(drawn(&input, 10), ["> abcdefgh", "|", "x"], "before the line break");
        input.take_key(&key(KeyCode::Down), 10);
        assert_eq!(drawn(&input, 10), ["> abcdefgh", "x|"]);
        input.take_key(&key(KeyCode::Up), 10);
        input.take_key(&control('e'), 10);
        input.take_key(&control('k'), 10);
        input.take_key(&control('k'), 10);
        assert_eq!(drawn(&input, 10), ["> abcdefgh", "|"], "at the end");
        input.take_key(&key(KeyCode::Up), 10);
        assert_eq!(input.text(), "first", "from the full row, which is the first");
    }

    /// Issue 629: Ctrl+P and Ctrl+N go to the lines typed before and after at once, from any row.
    #[test]
    fn ctrl_p_and_n_go_through_the_lines_from_any_row() {
        let mut input = InputLine::default();
        typed(&mut input, "one\ntwo\nthree");
        input.take_key(&key(KeyCode::Enter), WIDTH);
        typed(&mut input, "draft\nmore");
        input.take_key(&control('p'), WIDTH);
        assert_eq!(shown(&input), "one\ntwo\nthree|", "from the last row");
        input.take_key(&key(KeyCode::Up), WIDTH);
        input.take_key(&control('n'), WIDTH);
        assert_eq!(shown(&input), "draft\nmore|", "from a row in between");
    }

    /// Issue 629: the keys of the start and the end act on the line between the line breaks, and
    /// Ctrl+K at its end deletes its line break.
    #[test]
    fn the_keys_of_a_line_keep_to_it() {
        let mut input = InputLine::default();
        typed(&mut input, "first line\nsecond line");
        input.take_key(&control('a'), WIDTH);
        assert_eq!(shown(&input), "first line\n|second line");
        input.take_key(&key(KeyCode::End), WIDTH);
        assert_eq!(shown(&input), "first line\nsecond line|");
        input.take_key(&key(KeyCode::Up), WIDTH);
        input.take_key(&key(KeyCode::Home), WIDTH);
        assert_eq!(shown(&input), "|first line\nsecond line");
        input.take_key(&control('e'), WIDTH);
        assert_eq!(shown(&input), "first line|\nsecond line");
        input.take_key(&control('k'), WIDTH);
        assert_eq!(shown(&input), "first line|second line", "the line break");
        input.take_key(&control('u'), WIDTH);
        assert_eq!(shown(&input), "|second line");
        input.take_key(&control('y'), WIDTH);
        assert_eq!(shown(&input), "first line\n|second line", "both, as they stood");
        input.take_key(&control('k'), WIDTH);
        input.take_key(&key(KeyCode::Left), WIDTH);
        input.take_key(&control('u'), WIDTH);
        assert_eq!(input.text(), "\n", "to the start and the end of the line");
    }
}
