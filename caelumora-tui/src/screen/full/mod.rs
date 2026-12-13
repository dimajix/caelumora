//! The way of drawing `full`: the terminal's whole window, what was printed scrolled above and the
//! line typed below, as Claude Code draws it (issue 569). Tab completes what is typed from what can
//! be typed, showing what remains above the line (issue 579). A tool call stands with its result,
//! folded: a click on its head unfolds it and folds it again, Ctrl+O every call at once (issue
//! 586). Below the line typed, a footer tells where the user is and what goes on elsewhere (issue
//! 615); Shift+Tab goes to the next thread, Ctrl+Tab to the next channel - where the terminal
//! tells it from Tab (`Keyboard`) -, a click on a place in the footer to that place.
//!
//! Its parts style what they draw by a `Look` of `styled`, never by a colour or an attribute of
//! their own (issue 578).

mod call;
mod choosing;
mod clipboard;
mod input;
mod scrollback;
mod selection;
mod styled;

use super::{Screen, Typed};
use crate::activity::{next_place, Activity};
use crate::asking::Posed;
use crate::printed::Printed;
use crate::typeable::Typeable;
use async_trait::async_trait;
use choosing::{Choosing, Taken};
use clipboard::Clipboard;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, KeyboardEnhancementFlags,
    MouseButton, MouseEvent, MouseEventKind, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::{execute, terminal};
use futures::StreamExt;
use input::InputLine;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Position, Rect, Size};
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};
use scrollback::Scrollback;
use selection::Selection;
use std::env;
use std::io;
use std::mem;
use std::panic;
use std::sync::Arc;
use std::time::{Duration, Instant};
use styled::{
    footer_place_at, footer_rows, kept, live_lines, status_line, typed_line, typing_lines,
    Colouring, Kept, Look, Voices,
};
use tokio::time::{self, Interval, MissedTickBehavior};
use tracing::warn;

/// The prompt the line is typed after.
const PROMPT: &str = "> ";

/// How many rows the line typed takes at most; what is typed beyond scrolls within them.
const INPUT_ROWS: u16 = 6;

/// How often the window is drawn at most, and the status line of an answer under way anew.
const FRAME: Duration = Duration::from_millis(50);

/// How many rows the mouse wheel scrolls by.
const WHEEL_ROWS: usize = 3;

/// How many rows the candidates of a completion take at most, above the line typed.
const CANDIDATE_ROWS: u16 = 3;

/// What sets the candidates of a completion apart from each other in a row.
const SPACING: &str = "   ";

/// How many rows the window has at least to show the footer below the line typed (issue 615).
const FOOTER_HEIGHT: u16 = 10;

/// How many rows `line` takes at `width` columns, broken at words as it is drawn - which
/// ratatui's `Paragraph::line_count` counts, under its feature `unstable-rendered-line-info`.
fn wrapped_rows(line: &Line<'static>, width: u16) -> usize {
    Paragraph::new(line.clone()).wrap(Wrap { trim: false }).line_count(width.max(1))
}

/// The way of drawing `full`: the terminal taken over until it is dropped, its window drawn as
/// `Window` stands, at most once a frame, and what the user marked in it copied as it was drawn.
pub(crate) struct FullScreen {
    /// The terminal drawn on, in its alternate screen.
    terminal: DefaultTerminal,
    /// What the terminal tells of the keys pressed, the mouse and the window.
    events: EventStream,
    /// What the window shows.
    window: Window,
    /// Where what the user marks is copied to.
    clipboard: Clipboard,
    /// What wakes the window to be drawn anew while answers are under way, and what was drawn too
    /// early to be drawn at once.
    frames: Interval,
    /// Whether something changed since the window was drawn.
    changed: bool,
    /// When the window was drawn last.
    drawn: Instant,
}

/// What the full-screen window shows, and how keys, the mouse and pasted text change it: what was
/// printed and what streams, scrolled by the user alone, its tool calls unfolded and folded by a
/// click on their heads or Ctrl+O; what is asked of the user; the status line of the answers under
/// way; the candidates of a completion; the line typed, which Tab completes; the footer of where
/// the user is, whose places Shift+Tab, Ctrl+Tab and a click go to; and what the user marks with
/// the mouse, and the choice they click. All of it in colour, or without where the user asks for
/// none.
#[derive(Debug, Default)]
struct Window {
    /// What was printed, and what streams after it.
    scrollback: Scrollback,
    /// What goes on in the session followed (issues 572, 615).
    activity: Activity,
    /// What is asked of the user, as it is chosen among; told on the rule only, where it is put
    /// aside.
    choosing: Option<Choosing>,
    /// Where what is asked was drawn last, which a click there chooses among.
    asked_area: Rect,
    /// Where what was printed was drawn last, where a click on a tool call's head unfolds it.
    printed_area: Rect,
    /// Where the footer was drawn last, where a click on a place goes to it.
    footer_area: Rect,
    /// The line being typed.
    input: InputLine,
    /// What the user marks with the mouse, until a key or the left button is pressed, text pasted,
    /// the wheel turned or the window resized - each of which may move other text under its cells.
    selection: Option<Selection>,
    /// What can be typed, as last offered, which Tab completes the line from.
    typeable: Arc<Typeable>,
    /// The candidates of the last completion where there were several, shown above the line typed
    /// until another key is pressed or text pasted.
    candidates: Vec<String>,
    /// The voices of the participants drawn so far.
    voices: Voices,
    /// Whether it is drawn in colour.
    colouring: Colouring,
    /// How the terminal tells the keys pressed.
    keyboard: Keyboard,
    /// Whether the last key was Ctrl-C, with nothing pasted since: the next Ctrl-C follows it in a
    /// row (issue 627).
    after_interrupt: bool,
}

/// How the terminal tells the keys pressed (issue 615): as terminals always have, Ctrl+Tab as Tab;
/// or each apart, as the kitty keyboard protocol does where the terminal speaks it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Keyboard {
    #[default]
    Legacy,
    Disambiguated,
}

impl Keyboard {
    /// How the terminal can tell the keys, as it answers when asked - before anything else reads
    /// what it sends.
    fn of_terminal() -> Self {
        match terminal::supports_keyboard_enhancement() {
            Ok(true) => Self::Disambiguated,
            Ok(false) | Err(_) => Self::Legacy,
        }
    }

    /// Asks the terminal to tell the keys apart, where it can.
    ///
    /// # Errors
    /// If it cannot be asked.
    fn take_over(self) -> io::Result<()> {
        match self {
            Self::Legacy => Ok(()),
            Self::Disambiguated => execute!(
                io::stdout(),
                PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
            ),
        }
    }

    /// Lets the terminal tell the keys as it did before `take_over`.
    fn give_back(self) {
        if self == Self::Disambiguated {
            let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
        }
    }
}

impl FullScreen {
    /// Takes the window over: raw input, the alternate screen, the mouse, pasted text and how
    /// keys are told (`Keyboard`) - given back as it is dropped, or as the program panics.
    ///
    /// # Errors
    /// If the terminal cannot be taken over; what was taken over by then is given back.
    pub(crate) fn new() -> io::Result<Self> {
        let keyboard = Keyboard::of_terminal();
        // Before ratatui's own hook, which gives the terminal back and then calls this one: the
        // keys are given back after the alternate screen is left, where a terminal that keeps
        // their flags per screen has dropped them already, and one that does not still needs it.
        let hook = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            keyboard.give_back();
            let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
            hook(info);
        }));
        let terminal = ratatui::try_init()?;
        let taken = execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste)
            .and_then(|()| keyboard.take_over());
        if let Err(error) = taken {
            keyboard.give_back();
            let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
            ratatui::restore();
            return Err(error);
        }
        let mut frames = time::interval(FRAME);
        frames.set_missed_tick_behavior(MissedTickBehavior::Skip);
        Ok(Self {
            terminal,
            events: EventStream::new(),
            window: Window {
                colouring: Colouring::of(env::var_os("NO_COLOR")),
                keyboard,
                ..Window::default()
            },
            clipboard: Clipboard::new(),
            frames,
            changed: true,
            drawn: Instant::now(),
        })
    }

    /// Draws the window, if something changed since it was drawn and it was not drawn too short a
    /// time ago - then the next frame does; and copies what the user marked, as it was drawn, once
    /// they released it.
    fn draw(&mut self) {
        if !self.changed || self.drawn.elapsed() < FRAME {
            return;
        }
        let window = &mut self.window;
        match self.terminal.draw(|frame| window.draw(frame, Instant::now())) {
            Ok(drawn) => {
                if let Some(text) = window.take_selected(drawn.buffer) {
                    self.clipboard.copy(&text);
                }
            }
            Err(error) => warn!("The terminal could not draw its window: {error}"),
        }
        self.changed = false;
        self.drawn = Instant::now();
    }
}

impl Drop for FullScreen {
    fn drop(&mut self) {
        self.window.keyboard.give_back();
        let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
        ratatui::restore();
    }
}

#[async_trait]
impl Screen for FullScreen {
    fn print(&mut self, printed: Vec<Printed>) {
        for printed in &printed {
            self.window.print(printed);
        }
        self.changed = true;
    }

    fn show_activity(&mut self, activity: &Activity) {
        self.window.show_activity(activity);
        self.changed = true;
    }

    /// Completes from `typeable` at the next Tab.
    fn offer(&mut self, typeable: Arc<Typeable>) {
        self.window.offer(typeable);
    }

    fn ask(&mut self, posed: Option<&Posed>) {
        self.changed |= self.window.ask(posed);
    }

    fn clear_input(&mut self) {
        self.window.clear_input();
        self.changed = true;
    }

    async fn next_input(&mut self) -> Typed {
        loop {
            self.draw();
            tokio::select! {
                event = self.events.next() => match event {
                    Some(Ok(event)) => {
                        self.changed = true;
                        let size = self.terminal.size().unwrap_or(Size::new(80, 20));
                        if let Some(typed) = self.window.take_event(event, size) {
                            self.draw();
                            return typed;
                        }
                    }
                    Some(Err(error)) => return Typed::Failed(error.to_string()),
                    None => return Typed::Ended,
                },
                _ = self.frames.tick() => {
                    // The status line tells for how long an answer is under way.
                    self.changed |= !self.window.activity.here.is_empty();
                }
            }
        }
    }
}

impl Window {
    /// Shows `printed` as the view keeps it (`kept`): lines, a tool call as an entry of its own,
    /// or how one ended - joining its call where that is shown.
    fn print(&mut self, printed: &Printed) {
        match kept(printed, None, &mut self.voices) {
            Kept::Lines(lines) => self.scrollback.push(lines),
            Kept::Call(call) => self.scrollback.push_call(*call),
            Kept::Ending { channel_id, result, alone } => {
                if !self.scrollback.end_call(channel_id, &result) {
                    self.scrollback.push(alone);
                }
            }
        }
    }

    /// Completes the line typed from `typeable` at the next Tab.
    fn offer(&mut self, typeable: Arc<Typeable>) {
        self.typeable = typeable;
    }

    /// Clears the line typed, kept among those typed before, so that Up brings it back (issue 627).
    fn clear_input(&mut self) {
        self.input.take();
    }

    /// Shows what goes on, `activity`: what the answers of the thread followed streamed after what
    /// was printed, in the status line where they stand, and in the footer where the user is and
    /// where else agents are at work or something waits for them (issues 572, 615).
    fn show_activity(&mut self, activity: &Activity) {
        self.scrollback.set_live(live_lines(&activity.here, &mut self.voices));
        self.activity = activity.clone();
    }

    /// Shows what is asked, `posed` - waiting only where it is put aside -, chosen among anew where
    /// something else is asked; answers whether that changed what is shown.
    fn ask(&mut self, posed: Option<&Posed>) -> bool {
        let showing = self.choosing.as_ref().map(Choosing::posed);
        if showing == posed {
            return false;
        }
        let same = showing.map(Posed::asking) == posed.map(Posed::asking);
        match (self.choosing.as_mut(), posed) {
            (Some(choosing), Some(posed)) if same => choosing.show_as(posed.clone()),
            _ => self.choosing = posed.cloned().map(Choosing::new),
        }
        true
    }

    /// Takes in `event`, the window being of `size`, and answers what the user typed if it ends a
    /// line or the input.
    fn take_event(&mut self, event: Event, size: Size) -> Option<Typed> {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                self.selection = None;
                self.take_key(&key, size)
            }
            Event::Mouse(mouse) => self.take_mouse(&mouse),
            Event::Paste(text) => {
                self.selection = None;
                self.candidates.clear();
                self.after_interrupt = false;
                self.input.paste(&text);
                None
            }
            Event::Resize(..) => {
                self.selection = None;
                None
            }
            _ => None,
        }
    }

    /// Takes in `mouse`: the wheel scrolls, and drops what is marked; the left button marks what it
    /// is dragged over, and a click with it unfolds, chooses or goes to what it is on
    /// (`Window::take_click`) - answered where that ends what is asked, or goes to a place.
    fn take_mouse(&mut self, mouse: &MouseEvent) -> Option<Typed> {
        let at = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                self.selection = None;
                self.scrollback.scroll_up(WHEEL_ROWS);
            }
            MouseEventKind::ScrollDown => {
                self.selection = None;
                self.scrollback.scroll_down(WHEEL_ROWS);
            }
            MouseEventKind::Down(MouseButton::Left) => self.selection = Some(Selection::new(at)),
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(selection) = &mut self.selection {
                    selection.drag_to(at);
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let selection = self.selection.as_mut()?;
                if !selection.release(at) {
                    self.selection = None;
                    return self.take_click(at);
                }
            }
            _ => {}
        }
        None
    }

    /// Takes in a click at `at`: one on the head of a tool call unfolds or folds it
    /// (`Scrollback::unfold_at`), one on a choice of what is asked chooses it
    /// (`Choosing::take_click`) - answered where that ends what is asked -, one on a place in the
    /// footer goes there (`footer_place_at`). Unlike a digit, which is typed where something is, a
    /// click chooses also then: it is no text.
    fn take_click(&mut self, at: Position) -> Option<Typed> {
        let footer = self.footer_area;
        if footer.contains(at) && at.y == footer.y {
            return footer_place_at(&self.activity, footer.width, at.x - footer.x)
                .map(Typed::Moved);
        }
        let printed = self.printed_area;
        if printed.contains(at) {
            self.scrollback.unfold_at(at.y - printed.y);
            return None;
        }
        let area = self.asked_area;
        let choosing = self.choosing.as_mut().filter(|_| area.contains(at))?;
        match choosing.take_click(at.y - area.y, area.width) {
            Taken::Typed(typed) => Some(typed),
            Taken::Passed | Taken::Kept => None,
        }
    }

    /// Once the user released what they marked, its text as `buffer`, the window drawn, shows it;
    /// answered once.
    fn take_selected(&mut self, buffer: &Buffer) -> Option<String> {
        self.selection.as_mut()?.take_released(buffer)
    }

    /// Takes in `key`, the window being of `size` and a page half its height: Ctrl-C - telling
    /// whether a line is typed and whether it follows the Ctrl-C before in a row - and Esc where
    /// nothing is asked and no candidates of a completion are shown, which the talk takes to end
    /// what is under way (issue 627); what ends the input, scrolls, goes to the next thread
    /// (Shift+Tab) or channel (Ctrl+Tab, `next_place`), chooses among what is asked while nothing
    /// is typed (`Choosing::take_key`), completes the line typed (Tab, `InputLine::complete`) -
    /// showing the candidates where there are several, until another key is pressed -, or edits
    /// it - and answers the line where it ends it, shown as sent and the end of what was printed
    /// followed.
    fn take_key(&mut self, key: &KeyEvent, size: Size) -> Option<Typed> {
        let in_a_row = mem::take(&mut self.after_interrupt);
        let page = usize::from(size.height / 2);
        if key.code == KeyCode::Tab && key.modifiers.is_empty() {
            self.candidates = self.input.complete(&self.typeable);
            return None;
        }
        // Esc puts away the candidates of a completion first, as it does what is asked.
        let completing = !self.candidates.is_empty();
        self.candidates.clear();
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        // Shift and the arrows scroll, also while something is asked.
        let plain = key.modifiers.is_empty();
        if let Some(choosing) = self.choosing.as_mut().filter(|_| plain && self.input.is_empty()) {
            match choosing.take_key(key) {
                Taken::Passed => {}
                Taken::Kept => return None,
                Taken::Typed(typed) => return Some(typed),
            }
        }
        match key.code {
            // The line typed is left for the talk to decide on (issue 627).
            KeyCode::Char('c') if control => {
                self.after_interrupt = true;
                return Some(Typed::Interrupted { typed: !self.input.is_empty(), in_a_row });
            }
            // Where something is asked, Esc puts it aside or takes it up, as above - with a line
            // typed too, where it does nothing (issue 627).
            KeyCode::Esc if self.choosing.is_none() && !completing => {
                return Some(Typed::Cancelled);
            }
            KeyCode::Char('d') if control && self.input.is_empty() => return Some(Typed::Ended),
            KeyCode::PageUp => self.scrollback.scroll_up(page),
            KeyCode::PageDown => self.scrollback.scroll_down(page),
            KeyCode::Up if shift => self.scrollback.scroll_up(1),
            KeyCode::Down if shift => self.scrollback.scroll_down(1),
            KeyCode::End if control => self.scrollback.follow_end(),
            KeyCode::Char('o') if control => self.scrollback.unfold_all(),
            KeyCode::BackTab if !control => {
                return next_place(&self.activity.threads).map(Typed::Moved);
            }
            KeyCode::Tab if control => {
                return next_place(&self.activity.channels).map(Typed::Moved)
            }
            _ => {
                let line = self.input.take_key(key, size.width)?;
                self.scrollback.push(typed_line(&line));
                self.scrollback.follow_end();
                return Some(Typed::Line(line));
            }
        }
        None
    }

    /// Draws the window on `frame` at `now`: what was printed and what streams; what is asked; the
    /// status line where answers are under way; the candidates of a completion, in the room left
    /// (`candidate_rows`); a rule, which tells where the user scrolled up; the line typed, with
    /// the cursor in it; below a rule of its own the footer, with the keys the terminal tells
    /// (`keyboard`), in a window of `FOOTER_HEIGHT` rows at least, where everything else still
    /// fits; and over all, what the user marks - in colour, or without as its `colouring` asks.
    fn draw(&mut self, frame: &mut Frame, now: Instant) {
        let area = frame.area();
        let (rows, cursor) = self.input.rows(area.width);
        let input_rows = u16::try_from(rows.len()).unwrap_or(u16::MAX).min(INPUT_ROWS);
        let status_rows = u16::from(!self.activity.here.is_empty());
        let asked_rows = self.choosing.as_ref().map_or(0, |choosing| choosing.height(area.width));
        let asked_rows = u16::try_from(asked_rows).unwrap_or(u16::MAX).min(area.height / 2);
        // The line typed, its rule, what is asked, the status line and a row of what was printed.
        let taken = input_rows + 1 + asked_rows + status_rows + 1;
        // The footer gives way where it would push any of them out of the window.
        let footer = footer_rows(&self.activity, area.width, self.keyboard);
        let footer_taken = u16::try_from(footer.len() + 1).unwrap_or(u16::MAX);
        let fits = area.height >= FOOTER_HEIGHT && taken + footer_taken <= area.height;
        let footer = if fits { footer } else { Vec::new() };
        let footer_rows = u16::try_from(footer.len()).unwrap_or(u16::MAX);
        let footer_rule = u16::from(!footer.is_empty());
        // What is left: the candidates never push the line typed out of the window.
        let room = area.height.saturating_sub(taken + footer_rule + footer_rows);
        let candidates =
            candidate_rows(&self.candidates, area.width, usize::from(CANDIDATE_ROWS.min(room)));
        let candidate_rows = u16::try_from(candidates.len()).unwrap_or(u16::MAX);
        let [printed, asking, status, offered, rule, typed, below, footed] = Layout::vertical([
            Constraint::Min(1),
            Constraint::Length(asked_rows),
            Constraint::Length(status_rows),
            Constraint::Length(candidate_rows),
            Constraint::Length(1),
            Constraint::Length(input_rows),
            Constraint::Length(footer_rule),
            Constraint::Length(footer_rows),
        ])
        .areas(area);
        self.asked_area = asking;
        self.printed_area = printed;
        self.footer_area = footed;

        let (seen, above) = self.scrollback.visible(printed.width, printed.height);
        let seen = Paragraph::new(seen).wrap(Wrap { trim: false }).scroll((above, 0));
        frame.render_widget(seen, printed);
        if let Some(choosing) = &self.choosing {
            frame.render_widget(Paragraph::new(choosing.rows()).wrap(Wrap { trim: false }), asking);
        }
        let status_line = status_line(&self.activity.here, now, &mut self.voices);
        frame.render_widget(status_line, status);
        frame.render_widget(Paragraph::new(candidates), offered);
        // What Esc does: take up what waits, put aside, or end the answers under way (issue 627).
        let esc = match &self.choosing {
            Some(choosing) => choosing.waiting(),
            None => match self.activity.here.len() {
                0 => None,
                1 => Some("Esc ends the turn".to_string()),
                _ => Some("Esc ends the turns".to_string()),
            },
        };
        frame.render_widget(rule_line(self.scrollback.below(), esc, rule), rule);
        frame.render_widget(rule_line(0, None, below), below);
        frame.render_widget(Paragraph::new(footer), footed);

        // The rows about the cursor, where the line takes more than are shown.
        let first = cursor.y.saturating_sub(input_rows.saturating_sub(1));
        let typing = typing_lines(rows, usize::from(first), &self.input.text());
        frame.render_widget(Paragraph::new(typing), typed);
        frame.set_cursor_position(Position::new(typed.x + cursor.x, typed.y + cursor.y - first));
        if let Some(selection) = &self.selection {
            selection.highlight(frame.buffer_mut());
        }
        self.colouring.apply(frame.buffer_mut());
    }
}

/// The rows `candidates` of a completion are shown in above the line typed, as `Look::Secondary`:
/// as many whole ones a row as fit in `width` columns, set apart from each other, in at most `most`
/// rows - the last telling how many more there are, where they do not all fit.
fn candidate_rows(candidates: &[String], width: u16, most: usize) -> Vec<Line<'static>> {
    let width = usize::from(width);
    let taken =
        |row: &[String]| -> usize { row.iter().map(|c| c.chars().count() + SPACING.len()).sum() };
    let mut rows: Vec<Vec<String>> = Vec::new();
    for candidate in candidates {
        let fits = rows.last().is_some_and(|row| taken(row) + candidate.chars().count() <= width);
        match rows.last_mut() {
            Some(row) if fits => row.push(candidate.clone()),
            _ => rows.push(vec![candidate.clone()]),
        }
    }
    if rows.len() > most {
        rows.truncate(most);
        let before: usize = rows.iter().rev().skip(1).map(Vec::len).sum();
        if let Some(row) = rows.last_mut() {
            // The last row shortened until it holds how many more there are.
            let more = |row: &[String]| format!("+{} more", candidates.len() - before - row.len());
            while !row.is_empty() && taken(row) + more(row).chars().count() > width {
                row.pop();
            }
            let told = more(row);
            row.push(told);
        }
    }
    rows.into_iter().map(|row| Line::styled(row.join(SPACING), Look::Secondary)).collect()
}

/// The rule between what was printed and the line typed, across `area`: how many rows lie
/// `below` where the user scrolled up, and how to follow the end again; and what Esc does, `esc`.
fn rule_line(below: usize, esc: Option<String>, area: Rect) -> Line<'static> {
    let scrolled = (below > 0).then(|| format!("↓ {below} rows below · Ctrl+End follows the end"));
    let told: Vec<String> = scrolled.into_iter().chain(esc).collect();
    let told = match told.is_empty() {
        true => String::new(),
        false => format!(" {} ", told.join(" · ")),
    };
    let width = usize::from(area.width);
    let lead = 2.min(width);
    let rest = width.saturating_sub(lead + told.chars().count());
    let rule = format!("{}{told}{}", "─".repeat(lead), "─".repeat(rest));
    Line::styled(rule, Look::Secondary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::{Place, PlaceId};
    use crate::asking::Asking;
    use crate::printed::Sender;
    use crate::under_way::UnderWay;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::{ChannelId, ThreadId};
    use caelumora_domain::inquiry::testing::make_asked_approval;
    use caelumora_domain::inquiry::testing::make_asked_questions;
    use caelumora_domain::inquiry::Asked;
    use caelumora_domain::operation::ParameterKind;
    use caelumora_domain::question::testing::make_questions;
    use caelumora_domain::question::{Choice, Question, Questions};
    use caelumora_domain::session::SessionId;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolResultStatus};
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::Name;
    use caelumora_domain::work::TurnId;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use serde_json::json;

    /// The window keys and events are taken in, its page five rows.
    const SIZE: Size = Size::new(80, 10);

    /// `window` drawn on a terminal of `width` and `height`: its rows, and where the cursor
    /// stands.
    fn drawn(window: &mut Window, width: u16, height: u16) -> (Vec<String>, Position) {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("a test terminal");
        terminal.draw(|frame| window.draw(frame, Instant::now())).expect("drawn");
        let buffer = terminal.backend().buffer();
        let rows = (0..height)
            .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .map(|row| row.trim_end().to_string())
            .collect();
        (rows, terminal.get_cursor_position().expect("a cursor"))
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn typed(window: &mut Window, text: &str) -> Option<Typed> {
        for c in text.chars() {
            window.take_key(&key(KeyCode::Char(c)), SIZE);
        }
        window.take_key(&key(KeyCode::Enter), SIZE)
    }

    /// Issue 629: Up moves in the line typed by the rows it is drawn in at the window's width -
    /// where it is one row in a wider window, it would go back to the line sent before.
    #[test]
    fn up_moves_by_the_rows_of_the_window_s_width() {
        let mut window = Window::default();
        typed(&mut window, "earlier");
        for c in "abcdefghijkl".chars() {
            window.take_key(&key(KeyCode::Char(c)), SIZE);
        }
        window.take_key(&key(KeyCode::Up), Size::new(10, 10));
        let (rows, cursor) = drawn(&mut window, 10, 10);
        assert_eq!(rows[usize::from(cursor.y)], "> abcdefgh", "{rows:?}");
        assert_eq!(cursor.x, 4);
    }

    /// Issue 579: Tab completes the line typed from what was offered; where several candidates
    /// remain, they are shown above the line, until another key is pressed or text pasted.
    #[test]
    fn tab_completes_the_line_and_shows_the_candidates_left_until_another_key() {
        let mut window = Window::default();
        let mut typeable = Typeable::default();
        typeable.add_named(ParameterKind::Participant, ["@alice", "@bob"].map(String::from));
        window.offer(Arc::new(typeable));
        for c in "hi @".chars() {
            window.take_key(&key(KeyCode::Char(c)), SIZE);
        }
        window.take_key(&key(KeyCode::Tab), SIZE);
        let (rows, _) = drawn(&mut window, 40, 5);
        assert_eq!(rows[2], "@alice   @all   @bob   @channel", "{rows:?}");
        assert_eq!(rows[3], "─".repeat(40));
        assert_eq!(rows[4], "> hi @");
        window.take_key(&key(KeyCode::Char('b')), SIZE);
        let (rows, _) = drawn(&mut window, 40, 5);
        assert_eq!(rows[2], "", "another key ends them: {rows:?}");
        window.take_key(&key(KeyCode::Tab), SIZE);
        let (rows, cursor) = drawn(&mut window, 40, 5);
        assert_eq!(rows[3], "─".repeat(40), "none shown for one: {rows:?}");
        assert_eq!(rows[4], "> hi @bob");
        assert_eq!(cursor, Position::new(9, 4));
        window.take_key(&key(KeyCode::Char(' ')), SIZE);
        window.take_key(&key(KeyCode::Char('@')), SIZE);
        window.take_key(&key(KeyCode::Tab), SIZE);
        window.take_event(Event::Paste("x".to_string()), SIZE);
        assert!(window.candidates.is_empty(), "text pasted ends them");
    }

    /// Issue 579: the candidates are shown whole, as many a row as fit, in at most so many rows as
    /// there is room for, the last telling how many more there are.
    #[test]
    fn the_candidates_are_shown_whole_and_how_many_more_there_are() {
        let shown = |candidates: &[&str], width, most| -> Vec<String> {
            let candidates: Vec<String> = candidates.iter().map(|c| c.to_string()).collect();
            let rows = candidate_rows(&candidates, width, most);
            rows.iter().map(|row| row.spans.iter().map(|s| s.content.as_ref()).collect()).collect()
        };
        assert_eq!(shown(&["session new", "session list"], 20, 3), ["session new", "session list"]);
        assert_eq!(shown(&["ab", "cd", "ef"], 20, 3), ["ab   cd   ef"]);
        assert_eq!(shown(&["abcd", "efgh", "ijkl", "mnop"], 11, 2), ["abcd   efgh", "ijkl   mnop"]);
        assert_eq!(
            shown(&["abcd", "efgh", "ijkl", "mnop", "qrst"], 11, 2),
            ["abcd   efgh", "+3 more"]
        );
        assert_eq!(shown(&["ab", "cd", "ef", "gh"], 12, 1), ["ab   +3 more"]);
        assert!(shown(&["ab", "cd"], 20, 0).is_empty(), "no room, none shown");
        let mut window = Window::default();
        let mut typeable = Typeable::default();
        typeable.add_named(ParameterKind::Participant, ["@alice", "@bob"].map(String::from));
        window.offer(Arc::new(typeable));
        window.take_key(&key(KeyCode::Char('@')), SIZE);
        window.take_key(&key(KeyCode::Tab), SIZE);
        let (rows, cursor) = drawn(&mut window, 8, 4);
        assert_eq!(rows[3], "> @", "the line typed keeps its row: {rows:?}");
        assert_eq!(cursor, Position::new(3, 3));
    }

    /// The window shows what was printed above, the status line of an answer under way, the rule -
    /// telling that Esc ends the turn, where nothing is asked (issue 627) -, and the line typed
    /// with the cursor after it.
    #[test]
    fn the_window_shows_what_was_printed_the_status_and_the_line_typed() {
        let mut window = Window::default();
        window.print(&Printed::Notice("Talking in main now".to_string()));
        let agent = ActorId::Agent(AgentId::new());
        let thread = ThreadId::line(ChannelId::new());
        let answer = UnderWay::began(agent, "helper".to_string(), thread, TurnId::new(), None);
        window.show_activity(&Activity { here: vec![answer], ..Activity::default() });
        for c in "hi".chars() {
            window.take_key(&key(KeyCode::Char(c)), SIZE);
        }
        let (rows, cursor) = drawn(&mut window, 30, 6);
        assert_eq!(rows[0], "Talking in main now");
        assert!(rows[3].ends_with("helper is answering · 0s"), "{rows:?}");
        assert_eq!(rows[4], format!("── Esc ends the turn {}", "─".repeat(9)));
        assert_eq!(rows[5], "> hi");
        assert_eq!(cursor, Position::new(4, 5));
        window.ask(Some(&Posed::Shown(approval())));
        let (rows, _) = drawn(&mut window, 30, 8);
        assert!(!rows.concat().contains("Esc ends"), "Esc puts what is asked aside: {rows:?}");
    }

    /// Issue 578: where the user asks for no colour, the window is drawn without, its attributes
    /// kept: a participant mentioned, in colour and bold, stays bold.
    #[test]
    fn without_colour_the_window_keeps_its_attributes() {
        use crate::printed::{Said, Saying, Words};
        use ratatui::buffer::{Buffer, Cell};
        use ratatui::style::{Color, Style};

        // "@lou" stands at the columns 11 to 14 of "helper: hi @lou @kaya".
        let words = Words { text: "hi @lou @kaya".to_string(), mentions: vec![3..7, 8..13] };
        let said = Printed::Said {
            sender: Sender { name: "helper".to_string(), user: false },
            said: Said { words: Some(words), attachments: Vec::new() },
            saying: Saying::Complete,
        };
        let draw = |colouring| -> Buffer {
            let mut window = Window { colouring, ..Window::default() };
            window.print(&said);
            let mut terminal = Terminal::new(TestBackend::new(30, 5)).expect("a test terminal");
            terminal.draw(|frame| window.draw(frame, Instant::now())).expect("drawn");
            terminal.backend().buffer().clone()
        };
        let uncoloured = |cell: &Cell| cell.fg == Color::Reset && cell.bg == Color::Reset;
        let coloured = draw(Colouring::Coloured);
        assert!(Look::Mention.shown_in(coloured[(11, 1)].style()), "{coloured:?}");
        assert!(!uncoloured(&coloured[(11, 1)]), "a mention has a colour");
        let colourless = draw(Colouring::Colourless);
        assert!(colourless.content.iter().all(uncoloured), "{colourless:?}");
        let attributes = Style::from(Look::Mention).add_modifier;
        assert!(colourless[(11, 1)].modifier.contains(attributes), "{colourless:?}");
    }

    /// Issue 578: the window keeps one voice per participant - in what was printed and on the
    /// status line alike -, and draws the prompt in the user's.
    #[test]
    fn the_window_keeps_each_participants_voice() {
        use crate::printed::{Said, Saying, Words};
        use styled::Voice;

        let mut window = Window::default();
        for name in ["helper", "researcher"] {
            window.print(&Printed::Said {
                sender: Sender { name: name.to_string(), user: false },
                said: Said {
                    words: Some(Words { text: "hi".to_string(), mentions: Vec::new() }),
                    attachments: Vec::new(),
                },
                saying: Saying::Complete,
            });
        }
        let agent = ActorId::Agent(AgentId::new());
        let thread = ThreadId::line(ChannelId::new());
        let answer = UnderWay::began(agent, "researcher".to_string(), thread, TurnId::new(), None);
        window.show_activity(&Activity { here: vec![answer], ..Activity::default() });
        let mut terminal = Terminal::new(TestBackend::new(40, 8)).expect("a test terminal");
        let drawn = terminal.draw(|frame| window.draw(frame, Instant::now())).expect("drawn");
        let buffer = drawn.buffer;
        let row = |y: u16| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>();
        // The row that holds `text`, and the column it begins at.
        let at = |text: &str| -> (u16, u16) {
            let found = (0..8).find_map(|y| {
                let cells: Vec<char> = row(y).chars().collect();
                let text: Vec<char> = text.chars().collect();
                let x = cells.windows(text.len()).position(|cells| cells == text.as_slice())?;
                Some((u16::try_from(x).ok()?, y))
            });
            found.unwrap_or_else(|| panic!("a row with {text}: {buffer:?}"))
        };
        let in_voice = |at: (u16, u16), voice| Look::Sender(voice).shown_in(buffer[at].style());
        assert!(in_voice(at("helper:"), Voice::Other(0)), "{buffer:?}");
        assert!(in_voice(at("researcher:"), Voice::Other(1)), "{buffer:?}");
        assert!(in_voice(at("researcher is"), Voice::Other(1)), "the status line: {buffer:?}");
        assert!(in_voice((0, 7), Voice::User), "the prompt of the line typed: {buffer:?}");
    }

    /// Issue 615: below the line typed, set apart by a rule, the footer tells where the user is,
    /// what goes on elsewhere and the session; nothing under way in the thread followed, there is
    /// no status line. A window too low for it shows none.
    #[test]
    fn the_window_shows_the_footer_below_the_line_typed() {
        let mut window = Window::default();
        window.print(&Printed::Notice("Talking in main now".to_string()));
        let place = |name: &str, current, at_work| Place {
            id: PlaceId::Channel(ChannelId::new()),
            name: name.to_string(),
            current,
            at_work,
            waits: false,
        };
        window.show_activity(&Activity {
            session: "here".to_string(),
            here: Vec::new(),
            channels: vec![place("main", true, false), place("side", false, true)],
            threads: vec![place("line", true, false)],
        });
        let (rows, cursor) = drawn(&mut window, 30, FOOTER_HEIGHT);
        assert_eq!(rows[0], "Talking in main now");
        assert_eq!(rows[5], "─".repeat(30), "the rule above the line typed: {rows:?}");
        assert_eq!(rows[6], ">", "the line typed, empty");
        assert_eq!(rows[7], "─".repeat(30), "the rule below it");
        assert_eq!(rows[8], " main · ●side  │  line");
        assert_eq!(rows[9], " session here");
        assert_eq!(cursor, Position::new(2, 6));

        let (rows, cursor) = drawn(&mut window, 30, FOOTER_HEIGHT - 1);
        assert_eq!(rows[usize::from(FOOTER_HEIGHT) - 2], ">", "the line typed last: {rows:?}");
        assert_eq!(cursor, Position::new(2, FOOTER_HEIGHT - 2));

        // What is asked takes the room: the footer gives way, the line typed keeps its row.
        window.ask(Some(&Posed::Shown(several(&["a", "b", "c", "d"]))));
        let (rows, cursor) = drawn(&mut window, 60, FOOTER_HEIGHT);
        let last = usize::from(FOOTER_HEIGHT) - 1;
        assert_eq!(rows[last], ">", "the line typed last: {rows:?}");
        assert!(!rows.iter().any(|row| row.contains("session here")), "{rows:?}");
        assert_eq!(cursor, Position::new(2, FOOTER_HEIGHT - 1));
    }

    /// Issue 615: Shift+Tab goes to the next thread of the channel talked in, Ctrl+Tab to the next
    /// channel - the first after the last -, the line typed kept; a click on a place in the
    /// footer goes there, one beside the places nowhere. Where there is no other place, the keys
    /// go nowhere.
    #[test]
    fn the_keys_and_a_click_on_the_footer_go_to_another_place() {
        let [main, side] = [(); 2].map(|()| PlaceId::Channel(ChannelId::new()));
        let [line, helper] = [(); 2].map(|()| PlaceId::Thread(ThreadId::new()));
        let place = |id, name: &str, current| Place {
            id,
            name: name.to_string(),
            current,
            at_work: false,
            waits: false,
        };
        let mut window = Window::default();
        window.show_activity(&Activity {
            session: "here".to_string(),
            here: Vec::new(),
            channels: vec![place(main, "main", false), place(side, "side", true)],
            threads: vec![place(line, "line", true), place(helper, "helper", false)],
        });
        window.take_key(&key(KeyCode::Char('h')), SIZE);
        let shift_tab = KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT);
        assert_eq!(window.take_key(&shift_tab, SIZE), Some(Typed::Moved(helper)));
        let ctrl_tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::CONTROL);
        assert_eq!(window.take_key(&ctrl_tab, SIZE), Some(Typed::Moved(main)), "after the last");

        let (rows, _) = drawn(&mut window, 40, FOOTER_HEIGHT);
        assert_eq!(rows[6], "> h", "the line typed kept: {rows:?}");
        assert_eq!(rows[8], " main · side  │  line · helper");
        let left = MouseButton::Left;
        let mut click = |column, row| {
            window.take_event(mouse(MouseEventKind::Down(left), column, row), SIZE);
            window.take_event(mouse(MouseEventKind::Up(left), column, row), SIZE)
        };
        assert_eq!(click(26, 8), Some(Typed::Moved(helper)), "on its name");
        assert_eq!(click(1, 8), Some(Typed::Moved(main)));
        assert_eq!(click(10, 8), None, "where the user is already");
        assert_eq!(click(14, 8), None, "between the lists");
        assert_eq!(click(10, 9), None, "the session's row");

        window.show_activity(&Activity {
            session: "here".to_string(),
            here: Vec::new(),
            channels: vec![place(main, "main", true)],
            threads: vec![place(line, "line", true)],
        });
        assert_eq!(window.take_key(&shift_tab, SIZE), None, "no other thread");
        assert_eq!(window.take_key(&ctrl_tab, SIZE), None, "no other channel");
    }

    /// A line typed is answered as it ends, and shown as sent; scrolled up, the rule tells how
    /// far, and sending a line follows the end again.
    #[test]
    fn a_line_sent_is_shown_and_follows_the_end() {
        let mut window = Window::default();
        let printed = (0..10).map(|n| Printed::Plain(format!("line {n}")));
        printed.for_each(|printed| window.print(&printed));
        window.take_key(&key(KeyCode::PageUp), SIZE);
        let (rows, _) = drawn(&mut window, 40, 6);
        assert_eq!(rows[3], "line 4", "five rows up from line 9: {rows:?}");
        assert!(rows[4].contains("5 rows below"), "{rows:?}");

        assert_eq!(typed(&mut window, "hello"), Some(Typed::Line("hello".to_string())));
        let (rows, _) = drawn(&mut window, 40, 6);
        assert_eq!(rows[3], "> hello", "shown as sent, the end followed: {rows:?}");
        assert_eq!(rows[4], "─".repeat(40));
    }

    /// An approval waiting for the user.
    fn approval() -> Asking {
        let approval = make_asked_approval(SessionId::new(), ChannelId::new(), AgentId::new());
        let tool_call = ToolCall { description: Some("Run ls".to_string()), ..approval.tool_call };
        Asking::Approval(Asked { tool_call, ..approval })
    }

    /// What is asked is shown above the status line, its choices below it, the cursor on the
    /// first; the arrows move it, Enter or a digit chooses, while nothing is typed - else the line
    /// typed takes the keys.
    #[test]
    fn what_is_asked_is_chosen_among_by_keys() {
        let mut window = Window::default();
        let asking = approval();
        assert!(window.ask(Some(&Posed::Shown(asking.clone()))));
        assert!(!window.ask(Some(&Posed::Shown(asking.clone()))), "nothing changed");
        let (rows, _) = drawn(&mut window, 60, 8);
        assert_eq!(&rows[2..6], ["Approve? Run ls", "❯ 1. Yes", "  2. No", rows[5].as_str()]);
        assert!(rows[5].starts_with("↑↓ choose · Enter answers · Esc puts it aside"), "{rows:?}");

        assert_eq!(window.take_key(&key(KeyCode::Down), SIZE), None);
        assert_eq!(window.take_key(&key(KeyCode::Enter), SIZE), Some(Typed::Chosen(vec![1])));
        assert_eq!(window.take_key(&key(KeyCode::Char('1')), SIZE), Some(Typed::Chosen(vec![0])));
        window.take_key(&key(KeyCode::Char('x')), SIZE);
        assert_eq!(typed(&mut window, "1"), Some(Typed::Line("x1".to_string())), "typed on");
    }

    /// Esc puts what is asked aside: the rule tells that it waits, and Esc takes it up again.
    #[test]
    fn what_is_put_aside_waits_on_the_rule() {
        let mut window = Window::default();
        let asking = approval();
        window.ask(Some(&Posed::Shown(asking.clone())));
        assert_eq!(window.take_key(&key(KeyCode::Esc), SIZE), Some(Typed::PutAside));
        window.ask(Some(&Posed::Aside(asking.clone())));
        let (rows, _) = drawn(&mut window, 60, 4);
        assert!(rows[2].contains("an approval waits · Esc shows it"), "{rows:?}");
        assert_eq!(window.take_key(&key(KeyCode::Char('1')), SIZE), None, "typed, not chosen");
        window.take_key(&key(KeyCode::Backspace), SIZE);
        assert_eq!(window.take_key(&key(KeyCode::Esc), SIZE), Some(Typed::TakenUp));
    }

    /// A question of which several of the choices `labels` may be taken, the choice `b`
    /// recommended.
    fn several(labels: &[&str]) -> Asking {
        let me = ActorId::User(UserId::new());
        let asked = make_asked_questions(SessionId::new(), ChannelId::new(), AgentId::new(), me);
        let choice = |label: &&str| Choice {
            label: label.to_string(),
            description: None,
            recommended: *label == "b",
        };
        let question = Question {
            header: "Pick".to_string(),
            question: "Which?".to_string(),
            choices: labels.iter().map(choice).collect(),
            multi_select: true,
        };
        let questions = Questions { questions: vec![question], ..make_questions(me) };
        Asking::questions(Asked { asks: questions, ..asked })
    }

    /// Where several choices may be taken, digits and Space check them, and Enter takes those
    /// checked.
    #[test]
    fn several_choices_are_checked_and_taken_together() {
        let mut window = Window::default();
        window.ask(Some(&Posed::Shown(several(&["a", "b", "c"]))));
        let (rows, _) = drawn(&mut window, 60, 10);
        assert!(rows.contains(&"❯ [ ] 2. b (recommended)".to_string()), "{rows:?}");
        window.take_key(&key(KeyCode::Char('3')), SIZE);
        window.take_key(&key(KeyCode::Up), SIZE);
        window.take_key(&key(KeyCode::Up), SIZE);
        window.take_key(&key(KeyCode::Char(' ')), SIZE);
        let (rows, _) = drawn(&mut window, 60, 10);
        assert!(rows.contains(&"❯ [x] 1. a".to_string()), "{rows:?}");
        assert_eq!(window.take_key(&key(KeyCode::Enter), SIZE), Some(Typed::Chosen(vec![0, 2])));
    }

    /// Ctrl+C interrupts, telling whether a line is typed, which it leaves for the talk to decide
    /// on, and whether it follows the Ctrl+C before with no key pressed or text pasted between
    /// (issue 627); Ctrl+D ends the input where nothing is typed.
    #[test]
    fn control_keys_interrupt_or_end_the_input() {
        let mut window = Window::default();
        let control = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
        let interrupted = |typed, in_a_row| Some(Typed::Interrupted { typed, in_a_row });
        assert_eq!(window.take_key(&control('c'), SIZE), interrupted(false, false));
        assert_eq!(window.take_key(&control('c'), SIZE), interrupted(false, true));
        window.take_key(&key(KeyCode::Char('x')), SIZE);
        assert_eq!(window.take_key(&control('c'), SIZE), interrupted(true, false), "a key between");
        window.take_event(Event::Paste("y".to_string()), SIZE);
        assert_eq!(window.take_key(&control('c'), SIZE), interrupted(true, false), "text pasted");
        assert_eq!(window.take_key(&control('d'), SIZE), None, "something typed, left as it is");
        window.take_key(&key(KeyCode::Backspace), SIZE);
        window.take_key(&key(KeyCode::Backspace), SIZE);
        assert_eq!(window.take_key(&control('d'), SIZE), Some(Typed::Ended));
    }

    /// Issue 627: the line typed is cleared and kept among those typed before, so that Up brings
    /// it back.
    #[test]
    fn a_line_cleared_is_brought_back_by_up() {
        let mut window = Window::default();
        window.take_key(&key(KeyCode::Char('x')), SIZE);
        window.clear_input();
        assert_eq!(typed(&mut window, ""), Some(Typed::Line(String::new())), "cleared");
        window.take_key(&key(KeyCode::Up), SIZE);
        assert_eq!(typed(&mut window, ""), Some(Typed::Line("x".to_string())), "brought back");
    }

    /// Issue 627: Esc ends the turns under way where nothing is asked - a line typed kept -; where
    /// something is asked, shown or put aside, it puts it aside or takes it up, and with a line
    /// typed it does nothing; where the candidates of a completion are shown, it puts them away.
    #[test]
    fn esc_cancels_where_nothing_is_asked() {
        let mut window = Window::default();
        assert_eq!(window.take_key(&key(KeyCode::Esc), SIZE), Some(Typed::Cancelled));
        window.take_key(&key(KeyCode::Char('x')), SIZE);
        assert_eq!(window.take_key(&key(KeyCode::Esc), SIZE), Some(Typed::Cancelled), "typed");
        assert_eq!(typed(&mut window, ""), Some(Typed::Line("x".to_string())), "kept");

        let mut typeable = Typeable::default();
        typeable.add_named(ParameterKind::Participant, ["@alice", "@bob"].map(String::from));
        window.offer(Arc::new(typeable));
        window.take_key(&key(KeyCode::Char('@')), SIZE);
        window.take_key(&key(KeyCode::Tab), SIZE);
        assert_eq!(window.take_key(&key(KeyCode::Esc), SIZE), None, "the candidates put away");
        assert_eq!(window.take_key(&key(KeyCode::Esc), SIZE), Some(Typed::Cancelled), "then");

        for posed in [Posed::Shown(approval()), Posed::Aside(approval())] {
            window.ask(Some(&posed));
            assert_eq!(window.take_key(&key(KeyCode::Esc), SIZE), None, "{posed:?}, typed");
        }
        window.take_key(&key(KeyCode::Backspace), SIZE);
        assert_eq!(window.take_key(&key(KeyCode::Esc), SIZE), Some(Typed::TakenUp), "put aside");
    }

    /// `window` drawn on `terminal` as `FullScreen` draws it: whether a cell shows a marking, and
    /// what is copied of it.
    fn drawn_marking(
        terminal: &mut Terminal<TestBackend>,
        window: &mut Window,
    ) -> (bool, Option<String>) {
        let drawn = terminal.draw(|frame| window.draw(frame, Instant::now())).expect("drawn");
        let shown = drawn.buffer.content.iter().any(|cell| Look::Selected.shown_in(cell.style()));
        (shown, window.take_selected(drawn.buffer))
    }

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> Event {
        Event::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE })
    }

    /// Dragging over what was printed marks it, shown as marked, and once released its text is
    /// answered as drawn, once; a key drops the marking, as the wheel does, and a click marks
    /// nothing.
    #[test]
    fn what_is_dragged_over_is_marked_and_answered_as_drawn() {
        let mut window = Window::default();
        let printed = ["first line", "second line"].map(|text| Printed::Plain(text.to_string()));
        printed.iter().for_each(|printed| window.print(printed));
        let mut terminal = Terminal::new(TestBackend::new(20, 5)).expect("a test terminal");
        let left = MouseButton::Left;
        window.take_event(mouse(MouseEventKind::Down(left), 6, 0), SIZE);
        window.take_event(mouse(MouseEventKind::Drag(left), 2, 1), SIZE);
        window.take_event(mouse(MouseEventKind::Up(left), 5, 1), SIZE);
        let drawn = terminal.draw(|frame| window.draw(frame, Instant::now())).expect("drawn");
        assert!(Look::Selected.shown_in(drawn.buffer[(6, 0)].style()));
        assert!(!Look::Selected.shown_in(drawn.buffer[(5, 0)].style()));
        let text = window.take_selected(drawn.buffer);
        assert_eq!(text.as_deref(), Some("line\nsecond"));
        assert_eq!(window.take_selected(drawn.buffer), None, "answered once");

        let mut marks = |window: &mut Window| drawn_marking(&mut terminal, window);
        assert!(marks(&mut window).0, "shown until dropped");
        window.take_event(Event::Key(key(KeyCode::Char('x'))), SIZE);
        assert!(!marks(&mut window).0, "a key drops it");

        window.take_event(mouse(MouseEventKind::Down(left), 0, 0), SIZE);
        window.take_event(mouse(MouseEventKind::Up(left), 4, 0), SIZE);
        assert!(marks(&mut window).0, "marked again");
        window.take_event(mouse(MouseEventKind::Down(left), 2, 1), SIZE);
        assert!(!marks(&mut window).0, "a new press drops it, and marks nothing until dragged");
        window.take_event(mouse(MouseEventKind::Up(left), 2, 1), SIZE);
        assert_eq!(marks(&mut window), (false, None), "a click copies nothing");

        window.take_event(mouse(MouseEventKind::Down(left), 0, 0), SIZE);
        window.take_event(mouse(MouseEventKind::Drag(left), 4, 0), SIZE);
        assert!(marks(&mut window).0, "shown while dragged");
        window.take_event(mouse(MouseEventKind::ScrollUp, 4, 0), SIZE);
        assert!(!marks(&mut window).0, "the wheel drops it");
        window.take_event(mouse(MouseEventKind::Down(left), 3, 0), SIZE);
        window.take_event(mouse(MouseEventKind::Up(left), 3, 0), SIZE);
        assert!(!marks(&mut window).0, "a click marks nothing");
    }

    /// The left button pressed and released at `column` and `row` of `window`: what that answered.
    fn clicked(window: &mut Window, column: u16, row: u16) -> Option<Typed> {
        let left = MouseButton::Left;
        window.take_event(mouse(MouseEventKind::Down(left), column, row), SIZE);
        window.take_event(mouse(MouseEventKind::Up(left), column, row), SIZE)
    }

    /// A click on a choice chooses it, also while something is typed; one on the question or the
    /// keys chooses nothing, and dragging over the choices marks them.
    #[test]
    fn a_click_chooses_what_it_is_on() {
        let mut window = Window::default();
        window.ask(Some(&Posed::Shown(approval())));
        let (rows, _) = drawn(&mut window, 60, 8);
        assert_eq!(&rows[3..5], ["❯ 1. Yes", "  2. No"]);
        assert_eq!(clicked(&mut window, 4, 4), Some(Typed::Chosen(vec![1])));
        assert_eq!(clicked(&mut window, 4, 2), None, "the question");
        assert_eq!(clicked(&mut window, 4, 5), None, "the keys");
        assert_eq!(clicked(&mut window, 30, 0), None, "what was printed");
        window.take_key(&key(KeyCode::Char('x')), SIZE);
        assert_eq!(clicked(&mut window, 40, 3), Some(Typed::Chosen(vec![0])), "beside its words");

        let left = MouseButton::Left;
        window.take_event(mouse(MouseEventKind::Down(left), 2, 3), SIZE);
        window.take_event(mouse(MouseEventKind::Drag(left), 5, 4), SIZE);
        assert_eq!(window.take_event(mouse(MouseEventKind::Up(left), 5, 4), SIZE), None);
        let mut terminal = Terminal::new(TestBackend::new(60, 8)).expect("a test terminal");
        let marking = drawn_marking(&mut terminal, &mut window);
        assert_eq!(marking, (true, Some("1. Yes\n  2. N".to_string())), "marked, not chosen");
    }

    /// Where several choices may be taken, a click checks the choice it is on, the cursor moved
    /// to it, or takes its check away - also on the second row of a choice wrapped.
    #[test]
    fn a_click_checks_where_several_may_be_chosen() {
        let mut window = Window::default();
        window.ask(Some(&Posed::Shown(several(&["a", "a long choice that wraps"]))));
        let (rows, _) = drawn(&mut window, 30, 20);
        let long = rows.iter().position(|row| row.contains("2. a long")).expect("shown");
        let long = u16::try_from(long).expect("a row");
        assert_eq!(clicked(&mut window, 2, long + 1), None);
        let (rows, _) = drawn(&mut window, 30, 20);
        assert!(rows[usize::from(long)].starts_with("❯ [x] 2. a long"), "{rows:?}");
        assert_eq!(clicked(&mut window, 2, long - 1), None);
        assert_eq!(clicked(&mut window, 2, long), None);
        let (rows, _) = drawn(&mut window, 30, 20);
        assert!(rows[usize::from(long)].starts_with("❯ [ ] 2. a long"), "{rows:?}");
        assert_eq!(window.take_key(&key(KeyCode::Enter), SIZE), Some(Typed::Chosen(vec![0])));
    }

    /// A tool call stands with its result, folded - also one told of another channel, whose
    /// result comes once the user talks there no more -; a click on its head unfolds it and folds
    /// it again, Ctrl+O every call at once (issue 586).
    #[test]
    fn a_tool_call_is_unfolded_and_folded_by_a_click_or_ctrl_o() {
        let mut window = Window::default();
        let channel_id = ChannelId::new();
        let call = ToolCall { arguments: json!({ "command": "ls" }), ..make_tool_call("run") };
        let called = Printed::ToolCall {
            channel_id,
            sender: Sender { name: "helper".to_string(), user: false },
            on_word_of: None,
            call: Box::new(call.clone()),
        };
        window.print(&called);
        let result =
            ToolCallResult::of(&call, ToolResultStatus::Ok, "a\nb".to_string(), Default::default());
        let side = Name::new("side").unwrap();
        let ended = Printed::ToolResult { channel_id, result: Box::new(result) };
        let elsewhere = Printed::Elsewhere { channel: side, printed: Box::new(ended) };
        window.print(&elsewhere);
        let (rows, _) = drawn(&mut window, 60, 12);
        assert_eq!(
            rows[..2],
            [r#"▸ helper → run {"command":"ls"}"#, "    ⎿ run answered: a (and 1 line more)"],
            "joined by its result, folded"
        );

        assert_eq!(clicked(&mut window, 3, 0), None);
        let (rows, _) = drawn(&mut window, 60, 12);
        assert_eq!(rows[0], r#"▾ helper → run {"command":"ls"}"#, "unfolded: {rows:?}");
        assert_eq!(rows[4..6], ["      a", "      b"]);
        clicked(&mut window, 3, 0);
        let (rows, _) = drawn(&mut window, 60, 12);
        assert!(rows[0].starts_with('▸'), "folded again: {rows:?}");

        let control = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);
        assert_eq!(window.take_event(Event::Key(control), SIZE), None);
        let (rows, _) = drawn(&mut window, 60, 12);
        assert!(rows[0].starts_with('▾'), "every call unfolded: {rows:?}");
        window.take_event(Event::Key(control), SIZE);
        let (rows, _) = drawn(&mut window, 60, 12);
        assert!(rows[0].starts_with('▸'), "every call folded: {rows:?}");

        let left = MouseButton::Left;
        window.take_event(mouse(MouseEventKind::Down(left), 2, 0), SIZE);
        window.take_event(mouse(MouseEventKind::Drag(left), 9, 0), SIZE);
        window.take_event(mouse(MouseEventKind::Up(left), 9, 0), SIZE);
        let (rows, _) = drawn(&mut window, 60, 12);
        assert!(rows[0].starts_with('▸'), "dragged over, its head is marked, not unfolded");
        assert!(window.selection.is_some(), "marked");
    }
}
