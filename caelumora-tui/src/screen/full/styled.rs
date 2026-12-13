//! How the full-screen terminal draws what it prints and what goes on: in lines styled by what
//! they tell (issues 569, 572, 615).
//!
//! What each piece of the window tells is named as a [`Look`], which this module alone turns into
//! colours and attributes (issue 578): nothing else in the full-screen view decides how something
//! looks, so that what it tells keeps one look wherever it is drawn, and a way of styling it
//! changes in one place. Where the user asks for no colour, the view is drawn without, its
//! attributes kept (`Colouring`).
//!
//! Each participant's name is drawn in a colour of their own, their `Voice`: the user's in one
//! kept for them, the others' in the colours left, given in the order they appear and kept for as
//! long as the view runs (`Voices`). Only the name is coloured; it is bold where they speak, so
//! that no colour is the only mark.
//!
//! What the user types as a command stands out in a colour of its own: the line typed and sent,
//! where it is a command, and the commands `/help` tells of - set in backticks there -, the rest
//! of the help as what other commands answer is (`Look::Output`).

use super::call::{ending_line, ShownCall};
use super::{Keyboard, PROMPT};
use crate::activity::{next_place, Activity, Place, PlaceId};
use crate::printed::{Printed, Said, Saying, Sender, Words};
use crate::screen::words::{
    attachment, error_word, how_to_answer, how_to_approve, missed, operation, question_rows,
    requester_words, to_decide, EXPLICIT,
};
use crate::typeable::read_input;
use crate::under_way::UnderWay;
use caelumora_domain::actor::ActorState;
use caelumora_domain::approval::Approval;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::command::UserInput;
use caelumora_domain::inquiry::Asked;
use caelumora_domain::question::Questions;
use caelumora_domain::tool::ToolCallResult;
use caelumora_domain::value::name::Name;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use std::ffi::OsString;
use std::ops::Range;
use std::time::Instant;

/// The frames the status of an answer under way turns through, one each tenth of a second.
const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

/// The colour of the user's name: one no other participant is drawn in.
const USER_COLOUR: Color = Color::Green;

/// The colours of the other participants' names, given in turn: those of the terminal's sixteen
/// that carry no meaning already - cyan, yellow and red do - and hold on light terminals as on
/// dark ones.
const OTHERS_COLOURS: [Color; 2] = [Color::Blue, Color::Magenta];

/// The colour of a command: a light sky blue, which stands out softly, apart from the blue and
/// magenta of the participants and the cyan of mentions - which the sixteen colours that follow
/// the terminal's theme do not hold, so that it is one of the 256 (issue 578).
const COMMAND_COLOUR: Color = Color::Indexed(117);

/// The colour of what a command answered: a grey between the text of what is said and what is
/// dimmed - one of the 256 colours too, as the sixteen hold no grey between them (issue 578).
const OUTPUT_COLOUR: Color = Color::Indexed(248);

/// How a piece of the full-screen view looks, named by what it tells; the one thing its callers
/// style by, which only this module turns into a `Style`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    /// Text as it is.
    Plain,
    /// What ranks below what is around it, such as which channel a line is of, how long an answer
    /// takes, what was left out, how to answer, what leads a tool call and how it ended, the rules
    /// and separators.
    Secondary,
    /// Who said something, leading what they said, and who answers, in their voice; the user by
    /// the prompt too.
    Sender(Voice),
    /// Who works at something besides what they say - who calls a tool, takes a step of a plan,
    /// thinks -, in their voice.
    Worker(Voice),
    /// What an agent thinks while it answers.
    Thinking,
    /// A step of a plan under way.
    Step,
    /// What the terminal tells of itself.
    Notice,
    /// A participant mentioned.
    Mention,
    /// The head of what is asked of the user, as it is printed: an approval, questions.
    Request,
    /// What the terminal asks the user to decide, above the choices that answer it.
    Asking,
    /// The choice the cursor stands on.
    AtCursor,
    /// That something waits for the user.
    Waiting,
    /// That an agent is at work.
    AtWork,
    /// What went wrong: an error, a tool call that failed.
    Failed,
    /// What went amiss without failing: events the terminal missed.
    Warning,
    /// The tool a call calls.
    Tool,
    /// What the user types as a command: a line typed or sent, the commands help tells of.
    Command,
    /// What a command answered, and what help tells beside the commands: quieter than what is
    /// said, brighter than what is secondary.
    Output,
    /// Where the user is, among the places they can be.
    Here,
    /// What the user marked with the mouse.
    Selected,
}

impl From<Look> for Style {
    fn from(look: Look) -> Self {
        let style = Style::new();
        match look {
            Look::Plain => style,
            Look::Secondary | Look::Step => style.add_modifier(Modifier::DIM),
            Look::Sender(voice) => style.fg(voice.colour()).add_modifier(Modifier::BOLD),
            Look::Worker(voice) => style.fg(voice.colour()).add_modifier(Modifier::DIM),
            Look::Asking | Look::Tool | Look::Here => style.add_modifier(Modifier::BOLD),
            Look::Thinking | Look::Notice => style.add_modifier(Modifier::DIM | Modifier::ITALIC),
            Look::Mention => style.fg(Color::Cyan).add_modifier(Modifier::BOLD),
            Look::Request => style.fg(Color::Yellow).add_modifier(Modifier::BOLD),
            Look::AtCursor | Look::AtWork => style.fg(Color::Cyan),
            Look::Waiting | Look::Warning => style.fg(Color::Yellow),
            Look::Failed => style.fg(Color::Red),
            Look::Command => style.fg(COMMAND_COLOUR),
            Look::Output => style.fg(OUTPUT_COLOUR),
            Look::Selected => style.add_modifier(Modifier::REVERSED),
        }
    }
}

/// Whose colour a participant's name is drawn in: the user's, or that of the participant who
/// appeared as the given one among the others, counted from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Voice {
    User,
    Other(usize),
}

impl Voice {
    /// The colour of its names.
    fn colour(self) -> Color {
        match self {
            Self::User => USER_COLOUR,
            Self::Other(at) => OTHERS_COLOURS[at % OTHERS_COLOURS.len()],
        }
    }
}

/// The voices given so far to the participants other than the user, by their names, kept for as
/// long as the view runs (issue 578, D2).
///
/// A name is matched as it is written, not as a `Name`: it only chooses a colour, and a name
/// written otherwise - a participant renamed, one known by its id where it has no name - costs no
/// more than a second voice.
#[derive(Debug, Default)]
pub(super) struct Voices {
    /// The names of the participants given a voice, in the order they appeared.
    names: Vec<String>,
}

impl Voices {
    /// The voice of `sender`: the user's, else that of another participant by their name
    /// (`of_named`).
    pub(super) fn of(&mut self, sender: &Sender) -> Voice {
        match sender.user {
            true => Voice::User,
            false => self.of_named(&sender.name),
        }
    }

    /// The voice of the participant `name`, not the user: the one given to them, or the next one
    /// where they appear for the first time.
    pub(super) fn of_named(&mut self, name: &str) -> Voice {
        let at = match self.names.iter().position(|known| known == name) {
            Some(at) => at,
            None => {
                self.names.push(name.to_string());
                self.names.len() - 1
            }
        };
        Voice::Other(at)
    }
}

/// Whether the view is drawn in colour - not where the user asks for none, by `NO_COLOR`
/// (<https://no-color.org>).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Colouring {
    /// In the colours of the looks.
    #[default]
    Coloured,
    /// Without colours, the attributes of the looks kept.
    Colourless,
}

impl Colouring {
    /// As the value of `NO_COLOR`, `no_color`, asks: colourless where it is set and not empty.
    pub(super) fn of(no_color: Option<OsString>) -> Self {
        match no_color.is_some_and(|value| !value.is_empty()) {
            true => Self::Colourless,
            false => Self::Coloured,
        }
    }

    /// Applies it to what was drawn, `buffer`: takes its colours away where it is colourless.
    ///
    /// The view does so itself, rather than leaving `NO_COLOR` to crossterm: where it is set,
    /// crossterm writes every change of colour as an empty sequence, which the terminal takes for a
    /// reset of all attributes - what is bold or dimmed would lose it at the next change of colour.
    /// A buffer without colours asks crossterm for none.
    pub(super) fn apply(self, buffer: &mut Buffer) {
        if self == Self::Coloured {
            return;
        }
        for cell in &mut buffer.content {
            cell.set_fg(Color::Reset).set_bg(Color::Reset);
        }
    }
}

/// What tests do with a look past what the view does with it: tell whether a cell drawn shows it.
#[cfg(test)]
impl Look {
    /// Whether what was drawn in the style `drawn` - a cell's - shows this look: in its colours,
    /// where it has any, and with its attributes.
    pub(super) fn shown_in(self, drawn: Style) -> bool {
        let look = Style::from(self);
        look.fg.is_none_or(|fg| drawn.fg == Some(fg))
            && look.bg.is_none_or(|bg| drawn.bg == Some(bg))
            && drawn.add_modifier.contains(look.add_modifier)
    }
}

/// What the full-screen view keeps of a thing printed: lines, a tool call - an entry of its own -,
/// or how a call ended, which joins its call where that is shown.
pub(super) enum Kept {
    /// Lines; none for what the status line shows instead.
    Lines(Vec<Line<'static>>),
    /// A tool call.
    Call(Box<ShownCall>),
    /// How the call of `result` ended, in the channel `channel_id`: `alone` where its call is not
    /// shown.
    Ending { channel_id: ChannelId, result: Box<ToolCallResult>, alone: Vec<Line<'static>> },
}

/// What the full-screen view keeps of `printed`, told of the channel `elsewhere` where the user
/// talks in another, its participants in their `voices`.
pub(super) fn kept(printed: &Printed, elsewhere: Option<&Name>, voices: &mut Voices) -> Kept {
    let lines = match printed {
        Printed::Said { sender, said, saying } => {
            said_lines(&sender.name, voices.of(sender), said, *saying)
        }
        // The status line shows it as long as the answer is under way.
        Printed::Answering { .. } => Vec::new(),
        Printed::ToolCall { channel_id, sender, on_word_of, call } => {
            let channel = elsewhere.cloned();
            let (name, voice) = (sender.name.clone(), voices.of(sender));
            let call = ShownCall::new(*channel_id, channel, name, voice, (**call).clone())
                .on_word_of(on_word_of.clone());
            return Kept::Call(Box::new(call));
        }
        Printed::ToolResult { channel_id, result } => {
            let alone = told_of(elsewhere, vec![ending_line(result)]);
            let (channel_id, result) = (*channel_id, result.clone());
            return Kept::Ending { channel_id, result, alone };
        }
        Printed::Approval { approval, requester } => approval_lines(approval, requester.as_deref()),
        Printed::Questions { asked, put_to_user, requester } => {
            questions_lines(asked, *put_to_user, requester.as_deref())
        }
        Printed::Notice(notice) => text_lines(notice, Look::Notice),
        Printed::Error { kind, message } => {
            text_lines(&format!("{}: {message}", error_word(*kind)), Look::Failed)
        }
        Printed::Missed { events } => vec![Line::styled(missed(*events), Look::Warning)],
        Printed::Output(text) => text_lines(text, Look::Output),
        Printed::Help(text) => text.split('\n').map(help_line).collect(),
        Printed::Plain(text) => text_lines(text, Look::Plain),
        Printed::Elsewhere { channel, printed } => return kept(printed, Some(channel), voices),
    };
    Kept::Lines(told_of(elsewhere, lines))
}

/// `lines`, told of the channel `elsewhere` where there is one.
fn told_of(elsewhere: Option<&Name>, lines: Vec<Line<'static>>) -> Vec<Line<'static>> {
    match elsewhere {
        Some(channel) => of_channel(channel, lines),
        None => lines,
    }
}

/// `lines` told of the channel `channel`, while the user talks in another.
pub(super) fn of_channel(channel: &Name, lines: Vec<Line<'static>>) -> Vec<Line<'static>> {
    let told = |line: Line<'static>| {
        let mut spans = vec![Span::styled(format!("[{channel}] "), Look::Secondary)];
        spans.extend(line.spans);
        Line::from(spans).style(line.style)
    };
    lines.into_iter().map(told).collect()
}

/// The line typed by the user, as it is drawn once sent: led by the prompt, in their voice, and as
/// a command where it is one (`typed_look`).
pub(super) fn typed_line(line: &str) -> Vec<Line<'static>> {
    let look = typed_look(line);
    let mut lines = vec![Line::default()];
    for (index, row) in line.split('\n').enumerate() {
        let lead = match index {
            0 => PROMPT.to_string(),
            _ => " ".repeat(PROMPT.chars().count()),
        };
        lines.push(Line::from(vec![prompt(lead), Span::styled(row.to_string(), look)]));
    }
    lines
}

/// The lines the rows `rows` of the line being typed, `typed`, are drawn as from the row `first`
/// on: the prompt the first row begins with in the user's voice, and what is typed as a command
/// where it is one (`typed_look`), as once the line is sent.
pub(super) fn typing_lines(rows: Vec<String>, first: usize, typed: &str) -> Vec<Line<'static>> {
    let look = typed_look(typed);
    let line = |(index, row): (usize, String)| match (index, row.strip_prefix(PROMPT)) {
        (0, Some(rest)) => {
            Line::from(vec![prompt(PROMPT.to_string()), Span::styled(rest.to_string(), look)])
        }
        _ => Line::styled(row, look),
    };
    rows.into_iter().enumerate().skip(first).map(line).collect()
}

/// How what the user typed, `typed`, looks: as a command where the terminal reads it as one
/// (`read_input`), else plain.
fn typed_look(typed: &str) -> Look {
    match read_input(typed) {
        UserInput::Command(_) => Look::Command,
        UserInput::Message(_) => Look::Plain,
    }
}

/// `lead`, standing for the user before a line they type, in their voice.
fn prompt(lead: String) -> Span<'static> {
    Span::styled(lead, Look::Sender(Voice::User))
}

/// The lines the answers `under_way` are drawn as at the end of what was printed, each agent in
/// its voice of `voices`: what each streamed so far of the message it writes - its reasoning as
/// `Look::Thinking`, told where it is the owner's (issue 630), then its words.
pub(super) fn live_lines(under_way: &[UnderWay], voices: &mut Voices) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for answer in under_way {
        if answer.reasoning.is_empty() && answer.content.is_empty() {
            continue;
        }
        let voice = voices.of_named(&answer.name);
        let thinks = match answer.owner_reasoning {
            true => " thinks (owner only): ",
            false => " thinks: ",
        };
        lines.push(Line::default());
        for (index, row) in answer.reasoning.split('\n').enumerate() {
            if answer.reasoning.is_empty() {
                break;
            }
            let lead = match index {
                0 => vec![
                    Span::styled(answer.name.clone(), Look::Worker(voice)),
                    Span::styled(thinks, Look::Thinking),
                ],
                _ => vec![Span::styled("  ", Look::Thinking)],
            };
            let row = Span::styled(row.to_string(), Look::Thinking);
            lines.push(Line::from([lead, vec![row]].concat()));
        }
        for (index, row) in answer.content.split('\n').enumerate() {
            if answer.content.is_empty() {
                break;
            }
            let lead = match index {
                0 => Span::styled(format!("{}: ", answer.name), Look::Sender(voice)),
                _ => Span::raw("  "),
            };
            lines.push(Line::from(vec![lead, Span::raw(row.to_string())]));
        }
    }
    lines
}

/// The status line of the answers under way in the thread followed, `here`, at `now`: of each,
/// who answers - in its voice of `voices` -, where they stand, and for how long; empty where none
/// is.
pub(super) fn status_line(here: &[UnderWay], now: Instant, voices: &mut Voices) -> Line<'static> {
    let mut spans = Vec::new();
    for answer in here {
        if !spans.is_empty() {
            spans.push(Span::raw("  "));
        }
        let elapsed = now.saturating_duration_since(answer.since);
        let tenths = usize::try_from(elapsed.as_millis() / 100).unwrap_or(0);
        let spinner = SPINNER[tenths % SPINNER.len()];
        spans.push(Span::styled(format!("{spinner} "), Look::AtWork));
        spans.push(Span::styled(answer.name.clone(), Look::Sender(voices.of_named(&answer.name))));
        let state = state_words(answer.state);
        spans.push(Span::styled(format!(" {state} · {}s", elapsed.as_secs()), Look::Secondary));
    }
    Line::from(spans)
}

/// The rows of the footer below the line typed, of `activity`, in `width` columns (issue 615):
/// the places the user can be (`fitted`), and the session with the keys that go to the next place
/// (`session_row`), as the terminal tells them, `keyboard`.
pub(super) fn footer_rows(
    activity: &Activity,
    width: u16,
    keyboard: Keyboard,
) -> Vec<Line<'static>> {
    let width = usize::from(width);
    let lists = [activity.channels.as_slice(), activity.threads.as_slice()];
    let places = places_spans(lists, &fitted(lists, width)).into_iter().map(|(span, _)| span);
    vec![Line::from(places.collect::<Vec<_>>()), session_row(activity, width, keyboard)]
}

/// The place the footer of `activity`, in `width` columns, draws at `column` of its first row,
/// which a click there goes to (issue 615); `None` where it draws none there, or where the user is
/// already - going there again would print what was said there anew, and forget what streams.
pub(super) fn footer_place_at(activity: &Activity, width: u16, column: u16) -> Option<PlaceId> {
    let lists = [activity.channels.as_slice(), activity.threads.as_slice()];
    let column = usize::from(column);
    let mut from = 0;
    for (span, place) in places_spans(lists, &fitted(lists, usize::from(width))) {
        let to = from + span.width();
        if (from..to).contains(&column) {
            return place.filter(|place| !place.current).map(|place| place.id);
        }
        from = to;
    }
    None
}

/// Which of the places the user can be, `lists` - the channels followed, then the line and the
/// threads of the channel talked in -, are shown in `width` columns: as many as fit, where the
/// user is first, then the places marked, then the rest, each list in its order.
fn fitted(lists: [&[Place]; 2], width: usize) -> [Vec<bool>; 2] {
    let mut shown = lists.map(|list| vec![false; list.len()]);
    for standing in [Standing::Here, Standing::Marked, Standing::Quiet] {
        for (of, list) in lists.iter().enumerate() {
            for (at, place) in list.iter().enumerate() {
                if Standing::of(place) != standing {
                    continue;
                }
                shown[of][at] = true;
                // Where the user is stands even where it does not fit.
                let drawn: usize =
                    places_spans(lists, &shown).iter().map(|(span, _)| span.width()).sum();
                if standing != Standing::Here && drawn > width {
                    shown[of][at] = false;
                }
            }
        }
    }
    shown
}

/// The row below the places: the session of `activity`, and after it, as many as fit in `width`
/// columns, the keys that go to the next place of a list where there is another - Shift+Tab to
/// the next thread, Ctrl+Tab to the next channel where the terminal tells it from Tab, `keyboard`.
fn session_row(activity: &Activity, width: usize, keyboard: Keyboard) -> Line<'static> {
    let keys = [
        (next_place(&activity.threads).is_some(), "Shift+Tab next thread"),
        (
            keyboard == Keyboard::Disambiguated && next_place(&activity.channels).is_some(),
            "Ctrl+Tab next channel",
        ),
    ];
    let mut told = format!(" session {}", activity.session);
    for (offered, key) in keys {
        let more = format!(" · {key}");
        if offered && Span::raw(format!("{told}{more}")).width() <= width {
            told.push_str(&more);
        }
    }
    Line::styled(told, Look::Secondary)
}

/// How a place stands in the footer, which says how early it is given room and how it is drawn:
/// where the user is, marked, or where nothing goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Here,
    Marked,
    Quiet,
}

impl Standing {
    /// How `place` stands: where the user is - nothing is marked there -, else marked or quiet.
    fn of(place: &Place) -> Self {
        match (place.current, place.is_marked()) {
            (true, _) => Self::Here,
            (false, true) => Self::Marked,
            (false, false) => Self::Quiet,
        }
    }
}

/// The spans of the places of `lists` that are `shown`, each list's set apart from the other's,
/// and of each list how many were left out; each with the place it draws, if any.
fn places_spans<'a>(
    lists: [&'a [Place]; 2],
    shown: &[Vec<bool>; 2],
) -> Vec<(Span<'static>, Option<&'a Place>)> {
    let mut spans = vec![(Span::raw(" "), None)];
    for (list, shown) in lists.iter().zip(shown).filter(|(list, _)| !list.is_empty()) {
        if spans.len() > 1 {
            spans.push((Span::styled("  │  ", Look::Secondary), None));
        }
        let places = list.iter().zip(shown).filter(|(_, shown)| **shown);
        for (at, (place, _)) in places.enumerate() {
            if at > 0 {
                spans.push((Span::styled(" · ", Look::Secondary), None));
            }
            spans.extend(place_spans(place).into_iter().map(|span| (span, Some(place))));
        }
        let left_out = shown.iter().filter(|shown| !**shown).count();
        if left_out > 0 {
            spans.push((Span::styled(format!(" +{left_out}"), Look::Secondary), None));
        }
    }
    spans
}

/// `place` as the footer shows it (issue 615, D7): a `!` where something waits for the user, a `●`
/// where an agent is at work, then its name - as `Look::Here` where the user is, as
/// `Look::Secondary` where nothing goes on. The colour of a look is never the only mark.
fn place_spans(place: &Place) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    if place.waits {
        spans.push(Span::styled("!", Look::Waiting));
    }
    if place.at_work {
        spans.push(Span::styled("●", Look::AtWork));
    }
    let look = match Standing::of(place) {
        Standing::Here => Look::Here,
        Standing::Marked => Look::Plain,
        Standing::Quiet => Look::Secondary,
    };
    spans.push(Span::styled(place.name.clone(), look));
    spans
}

/// The words that tell where an agent stands in its answer, `state`.
fn state_words(state: Option<ActorState>) -> &'static str {
    match state {
        None | Some(ActorState::Idle) => "is answering",
        Some(ActorState::Planning) => "is thinking",
        Some(ActorState::ExecutingTools) => "is running tools",
        Some(ActorState::WaitingForUser) => "is waiting for you",
        Some(ActorState::Sleeping) => "is asleep",
        Some(ActorState::Busy) => "is busy",
    }
}

/// The lines of what `sender` said in a message of the kind `saying`, in their `voice`: a message
/// complete set apart and led by its sender, a step of a plan as `Look::Step`, a change marked;
/// what it carries after its words.
fn said_lines(sender: &str, voice: Voice, said: &Said, saying: Saying) -> Vec<Line<'static>> {
    let text_look = match saying {
        Saying::Step => Look::Step,
        Saying::Complete | Saying::Edited => Look::Plain,
    };
    let mut rows = said.words.as_ref().map(|words| word_rows(words, text_look)).unwrap_or_default();
    let carried = said
        .attachments
        .iter()
        .map(|carried| Span::styled(format!(" [{}]", attachment(carried)), Look::Secondary));
    if rows.is_empty() {
        rows.push(Vec::new());
    }
    if let Some(last) = rows.last_mut() {
        last.extend(carried);
        if saying == Saying::Edited {
            last.push(Span::styled(" (edited)", Look::Secondary));
        }
    }
    let lead = match saying {
        Saying::Step => vec![
            Span::styled(sender.to_string(), Look::Worker(voice)),
            Span::styled(" (working): ", Look::Step),
        ],
        Saying::Complete | Saying::Edited => {
            vec![Span::styled(format!("{sender}: "), Look::Sender(voice))]
        }
    };
    let mut lines = match saying {
        Saying::Complete => vec![Line::default()],
        Saying::Step | Saying::Edited => Vec::new(),
    };
    for (index, row) in rows.into_iter().enumerate() {
        let first = if index == 0 { lead.clone() } else { vec![Span::raw("  ")] };
        lines.push(Line::from([first, row].concat()));
    }
    lines
}

/// The rows of `words`, broken where a line break was said, in `look`, the participants they
/// mention highlighted.
fn word_rows(words: &Words, look: Look) -> Vec<Vec<Span<'static>>> {
    let mut rows = vec![Vec::new()];
    for (part, mentions) in marked_parts(&words.text, &words.mentions) {
        let look = if mentions { Look::Mention } else { look };
        for (index, piece) in part.split('\n').enumerate() {
            if index > 0 {
                rows.push(Vec::new());
            }
            if let (false, Some(row)) = (piece.is_empty(), rows.last_mut()) {
                row.push(Span::styled(piece.to_string(), look));
            }
        }
    }
    rows
}

/// The parts of `text`, in order, each with whether it is one of the parts `marked` - which stand
/// in order and do not overlap -, empty ones left out.
fn marked_parts<'a>(text: &'a str, marked: &[Range<usize>]) -> Vec<(&'a str, bool)> {
    let mut parts = Vec::new();
    let mut pos = 0;
    for part in marked {
        parts.push((&text[pos..part.start], false));
        parts.push((&text[part.clone()], true));
        pos = part.end;
    }
    parts.push((&text[pos..], false));
    parts.retain(|(part, _)| !part.is_empty());
    parts
}

/// The lines that show `approval` to be decided - on request of `requester`, if another than its
/// agent caused its call -, and how to answer it: what is decided whole, a line each of its own.
fn approval_lines(approval: &Asked<Approval>, requester: Option<&str>) -> Vec<Line<'static>> {
    let mut lines = vec![Line::default()];
    let decided = to_decide(&approval.tool_call);
    for (index, row) in decided.split('\n').enumerate() {
        let lead = match index {
            0 => Span::styled("Approval requested: ", Look::Request),
            _ => Span::raw("  "),
        };
        lines.push(Line::from(vec![lead, Span::raw(row.to_string())]));
    }
    lines.extend(requester.map(|name| Line::styled(requester_words(name), Look::Secondary)));
    if approval.asks.explicit {
        lines.push(Line::styled(EXPLICIT, Look::Secondary));
    }
    lines.push(Line::styled(how_to_approve(approval), Look::Secondary));
    lines
}

/// The lines that show the questions `asked` - on request of `requester`, if another than their
/// agent caused their call -, and how to answer them if they are `put_to_user`.
fn questions_lines(
    asked: &Asked<Questions>,
    put_to_user: bool,
    requester: Option<&str>,
) -> Vec<Line<'static>> {
    let header = format!("Questions of {}:", operation(&asked.tool_call.function_name));
    let mut lines = vec![Line::default(), Line::styled(header, Look::Request)];
    lines.extend(requester.map(|name| Line::styled(requester_words(name), Look::Secondary)));
    lines.extend(question_rows(asked).into_iter().map(Line::from));
    let how = how_to_answer(asked, put_to_user);
    lines.extend(how.into_iter().map(|how| Line::styled(how, Look::Secondary)));
    lines
}

/// The line `row` of help is drawn as: as what a command answered, the commands it tells of - set
/// in backticks - as commands, the backticks kept, so that they stand out without colour too.
fn help_line(row: &str) -> Line<'static> {
    let look = |(part, command): (&str, bool)| match command {
        true => Span::styled(part.to_string(), Look::Command),
        false => Span::styled(part.to_string(), Look::Output),
    };
    Line::from(marked_parts(row, &quoted(row)).into_iter().map(look).collect::<Vec<_>>())
}

/// Where `row` sets something in backticks, the backticks with it; a backtick left open sets
/// nothing.
fn quoted(row: &str) -> Vec<Range<usize>> {
    let ticks: Vec<usize> = row.match_indices('`').map(|(at, _)| at).collect();
    let (pairs, _) = ticks.as_chunks::<2>();
    pairs.iter().map(|[opened, closed]| *opened..*closed + 1).collect()
}

/// The lines of `text`, broken where it has line breaks, in `look`.
fn text_lines(text: &str, look: Look) -> Vec<Line<'static>> {
    text.split('\n').map(|row| Line::styled(row.to_string(), look)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::printed::ErrorKind;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::{ChannelId, ThreadId};
    use caelumora_domain::confidentiality::Visibility;
    use caelumora_domain::inquiry::testing::{make_asked_approval, make_asked_questions};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{Message, MessageId};
    use caelumora_domain::session::SessionId;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolResultStatus};
    use caelumora_domain::user::UserId;
    use caelumora_domain::work::TurnId;
    use std::time::Duration;

    fn texts(lines: &[Line<'static>]) -> Vec<String> {
        lines.iter().map(|line| line.to_string()).collect()
    }

    /// The lines `printed` is drawn as, whatever the view keeps it as, its participants in their
    /// `voices`.
    fn drawn(printed: &Printed, voices: &mut Voices) -> Vec<Line<'static>> {
        match kept(printed, None, voices) {
            Kept::Lines(lines) => lines,
            Kept::Call(call) => call.lines().to_vec(),
            Kept::Ending { alone, .. } => alone,
        }
    }

    /// The lines `printed` is drawn as, the first it is drawn.
    fn styled(printed: &Printed) -> Vec<Line<'static>> {
        drawn(printed, &mut Voices::default())
    }

    /// The style of the span `text` of `line`.
    fn style_in(line: &Line<'static>, text: &str) -> Style {
        let span = line.spans.iter().find(|span| span.content == text);
        span.map(|span| span.style).unwrap_or_else(|| panic!("{text} in {line:?}"))
    }

    fn helper() -> Sender {
        Sender { name: "helper".to_string(), user: false }
    }

    /// A message complete is set apart and led by its sender, broken where it has line breaks; a
    /// step of a plan is marked so, a change so.
    #[test]
    fn what_was_said_is_led_by_its_sender() {
        // Both mentions stand on the first line: "hi @kaya @lou".
        let said = |text: &str, saying| Printed::Said {
            sender: helper(),
            said: Said {
                words: Some(Words { text: text.to_string(), mentions: vec![3..8, 9..13] }),
                attachments: Vec::new(),
            },
            saying,
        };
        assert_eq!(
            texts(&styled(&said("hi @kaya @lou\nbye", Saying::Complete))),
            ["", "helper: hi @kaya @lou", "  bye"]
        );
        let step = styled(&said("hi @kaya @lou", Saying::Step));
        assert_eq!(texts(&step), ["helper (working): hi @kaya @lou"]);
        assert_eq!(
            texts(&styled(&said("hi @kaya @lou", Saying::Edited))),
            ["helper: hi @kaya @lou (edited)"]
        );
        let mentions = step[0].spans.iter().filter(|span| span.content.starts_with('@'));
        let highlighted = mentions.filter(|span| span.style == Look::Mention.into());
        assert_eq!(highlighted.count(), 2, "{step:?}");
    }

    /// Tool calls and how they ended are drawn indented under what was said, an answer begun not
    /// at all, what went wrong with its kind.
    #[test]
    fn tools_errors_and_beginnings_are_drawn_by_what_they_tell() {
        let call = make_tool_call("terminal");
        let channel_id = ChannelId::new();
        let printed = |call: &ToolCall| Printed::ToolCall {
            channel_id,
            sender: helper(),
            on_word_of: None,
            call: Box::new(call.clone()),
        };
        let called = printed(&call);
        assert_eq!(texts(&styled(&called)), ["  helper → terminal (arguments not shown)"]);
        let described =
            ToolCall { description: Some("Run in the workspace:\nls".to_string()), ..call.clone() };
        assert_eq!(
            texts(&styled(&printed(&described))),
            ["▸ helper → terminal Run in the workspace:⏎ls"],
            "by what its tool says it does, on one line, folded"
        );
        let result =
            ToolCallResult::of(&call, ToolResultStatus::Ok, "done".to_string(), Default::default());
        assert_eq!(
            texts(&styled(&Printed::ToolResult { channel_id, result: Box::new(result) })),
            ["    ⎿ terminal answered: done"]
        );
        assert!(styled(&Printed::Answering { sender: "helper".to_string() }).is_empty());
        let error = Printed::Error { kind: ErrorKind::Refused, message: "no".to_string() };
        assert_eq!(texts(&styled(&error)), ["Refused: no"]);
        assert_eq!(
            texts(&styled(&Printed::Notice("Talking in main now".to_string()))),
            ["Talking in main now"]
        );
    }

    /// An approval is drawn with what is decided whole, a line each of its own, on whose request
    /// its call was made, and how to answer it (issues 586, 648); questions with on whose request
    /// below their heading.
    #[test]
    fn an_approval_is_drawn_with_what_is_decided_whole() {
        let approval = make_asked_approval(SessionId::new(), ChannelId::new(), AgentId::new());
        let tool_call = ToolCall {
            description: Some("Run in the workspace:\nls -la".to_string()),
            ..approval.tool_call
        };
        let approval = Box::new(Asked { tool_call, ..approval });
        let requester = Some("Alice".to_string());
        let lines = texts(&styled(&Printed::Approval { approval, requester: requester.clone() }));
        assert_eq!(
            lines[..4],
            ["", "Approval requested: Run in the workspace:", "  ls -la", "On request of Alice."]
        );
        let me = ActorId::User(UserId::new());
        let mut asked =
            make_asked_questions(SessionId::new(), ChannelId::new(), AgentId::new(), me);
        asked.tool_call.function_name = "ask_user".to_string();
        let asked = Box::new(asked);
        let lines = texts(&styled(&Printed::Questions { asked, put_to_user: true, requester }));
        let questions = ["", "Questions of ask user:", "On request of Alice."];
        assert_eq!(lines[..3], questions, "and questions, of the operation in its words");
    }

    /// What an answer under way streamed is drawn by its agent, reasoning before words - told
    /// where it is the owner's (issue 630) -; one that streamed nothing is not drawn.
    #[test]
    fn what_answers_under_way_streamed_is_drawn() {
        let thread = ThreadId::new();
        let began = |name: &str| {
            let agent = ActorId::Agent(AgentId::new());
            UnderWay::began(agent, name.to_string(), thread, TurnId::new(), None)
        };
        let mut helper = began("helper");
        let quiet = began("quiet");
        helper.reasoning = "hm".to_string();
        helper.content = "one\ntwo".to_string();
        assert_eq!(
            texts(&live_lines(&[quiet, helper], &mut Voices::default())),
            ["", "helper thinks: hm", "helper: one", "  two"]
        );
        let mut owners = began("owners");
        owners.stream(&Message {
            content: None,
            reasoning: Some("secret".to_string()),
            reasoning_visibility: Visibility::Owner,
            ..make_message(MessageId::new())
        });
        assert_eq!(
            texts(&live_lines(&[owners], &mut Voices::default())),
            ["", "owners thinks (owner only): secret"]
        );
    }

    /// The status line tells who answers, where they stand and for how long - nothing else
    /// (issue 615).
    #[test]
    fn the_status_line_tells_who_answers_where_and_how_long() {
        let now = Instant::now();
        let since = now.checked_sub(Duration::from_secs(12)).unwrap_or(now);
        let agent = ActorId::Agent(AgentId::new());
        let state = Some(ActorState::ExecutingTools);
        let (thread, turn) = (ThreadId::new(), TurnId::new());
        let answer = UnderWay::began(agent, "helper".to_string(), thread, turn, state);
        let voices = &mut Voices::default();
        let told = status_line(&[UnderWay { since, ..answer }], now, voices).to_string();
        assert!(told.ends_with("helper is running tools · 12s"), "{told}");
        assert!(status_line(&[], now, voices).to_string().is_empty());
    }

    /// Issue 578: each participant's name is drawn in a voice of their own, given as they appear
    /// and kept wherever they are drawn - in what they say, the tools they call, what they stream
    /// and the status line -; the user's in theirs, the prompt too. Where there are more
    /// participants than colours, the colours are given again.
    #[test]
    fn participants_are_drawn_in_voices_of_their_own() {
        let voices = &mut Voices::default();
        let researcher = Sender { name: "researcher".to_string(), user: false };
        let me = Sender { name: "kaya".to_string(), user: true };
        let said = |sender: &Sender| Printed::Said {
            sender: sender.clone(),
            said: Said {
                words: Some(Words { text: "hi".to_string(), mentions: Vec::new() }),
                attachments: Vec::new(),
            },
            saying: Saying::Complete,
        };
        let called = |sender: &Sender| Printed::ToolCall {
            channel_id: ChannelId::new(),
            sender: sender.clone(),
            on_word_of: None,
            call: Box::new(make_tool_call("terminal")),
        };
        let helper_said = drawn(&said(&helper()), voices);
        assert_eq!(style_in(&helper_said[1], "helper: "), Look::Sender(Voice::Other(0)).into());
        let researcher_called = drawn(&called(&researcher), voices);
        let researcher_look = Look::Worker(Voice::Other(1)).into();
        assert_eq!(style_in(&researcher_called[0], "researcher"), researcher_look);
        let mine = drawn(&said(&me), voices);
        assert_eq!(style_in(&mine[1], "kaya: "), Look::Sender(Voice::User).into());
        let my_call = drawn(&called(&me), voices);
        assert_eq!(style_in(&my_call[0], "kaya"), Look::Worker(Voice::User).into());

        let agent = ActorId::Agent(AgentId::new());
        let (thread, turn) = (ThreadId::new(), TurnId::new());
        let mut answer = UnderWay::began(agent, "helper".to_string(), thread, turn, None);
        answer.content = "one".to_string();
        let streamed = live_lines(&[answer.clone()], voices);
        assert_eq!(style_in(&streamed[1], "helper: "), Look::Sender(Voice::Other(0)).into());
        let status = status_line(&[answer], Instant::now(), voices);
        assert_eq!(style_in(&status, "helper"), Look::Sender(Voice::Other(0)).into());

        let user = Style::from(Look::Sender(Voice::User));
        assert_eq!(style_in(&typed_line("hi")[1], PROMPT), user, "the prompt, sent");
        let typing = typing_lines(vec!["> hi".to_string(), "> on".to_string()], 0, "hi\n> on");
        assert_eq!(style_in(&typing[0], PROMPT), user, "the prompt, typed");
        assert_eq!(typing[1].spans.len(), 1, "what is typed alike, not: {typing:?}");
        let scrolled = typing_lines(vec!["> hi".to_string(), "> on".to_string()], 1, "hi\n> on");
        assert_eq!(texts(&scrolled), ["> on"], "the first row scrolled away");
        assert_eq!(scrolled[0].spans.len(), 1, "no prompt: {scrolled:?}");

        let third = voices.of_named("third");
        assert_eq!(third, Voice::Other(2));
        let colour = |voice| Style::from(Look::Sender(voice));
        assert_ne!(colour(Voice::Other(0)), colour(Voice::Other(1)));
        assert_eq!(colour(third), colour(Voice::Other(0)), "the colours given again");
        assert!([Voice::Other(0), Voice::Other(1)].iter().all(|other| colour(*other) != user));
    }

    /// Issue 615: the footer shows the channels and, set apart, the threads of the channel talked
    /// in - where the user is as `Look::Here`, a place where something waits led by a `!`, one
    /// where an agent is at work by a `●`, one where nothing goes on as `Look::Secondary` -, and
    /// the session below; where they do not all fit, where the user is first, then what is marked,
    /// and how many of each list were left out.
    #[test]
    fn the_footer_shows_where_the_user_is_and_marks_the_other_places() {
        let place = |name: &str, current, at_work, waits| Place {
            id: PlaceId::Channel(ChannelId::new()),
            name: name.to_string(),
            current,
            at_work,
            waits,
        };
        let activity = Activity {
            session: "here-3f2a91c0".to_string(),
            here: Vec::new(),
            channels: vec![
                place("main", true, false, false),
                place("side", false, true, false),
                place("ops", false, false, true),
                place("dev", false, false, false),
            ],
            threads: vec![
                place("line", true, false, false),
                place("researcher", false, true, false),
            ],
        };
        let rows = footer_rows(&activity, 80, Keyboard::Legacy);
        assert_eq!(
            texts(&rows),
            [
                " main · ●side · !ops · dev  │  line · ●researcher",
                " session here-3f2a91c0 · Shift+Tab next thread"
            ]
        );
        let style_of = |text: &str| -> Style {
            let span = rows[0].spans.iter().find(|span| span.content == text);
            span.map(|span| span.style).unwrap_or_else(|| panic!("{text} in {:?}", rows[0]))
        };
        assert_eq!(style_of("main"), Look::Here.into(), "where the user is");
        assert_eq!(style_of("●"), Look::AtWork.into());
        assert_eq!(style_of("!"), Look::Waiting.into());
        assert_eq!(style_of("side"), Look::Plain.into(), "something goes on there");
        assert_eq!(style_of("dev"), Look::Secondary.into(), "nothing goes on there");
        assert_eq!(rows[1].style, Look::Secondary.into(), "the session");

        let narrow = texts(&footer_rows(&activity, 36, Keyboard::Legacy));
        assert_eq!(narrow[0], " main · ●side · !ops +1  │  line +1", "the marked first");
        let narrower = texts(&footer_rows(&activity, 20, Keyboard::Legacy));
        assert_eq!(narrower[0], " main +3  │  line +1");
        let narrowest = texts(&footer_rows(&activity, 12, Keyboard::Legacy));
        assert_eq!(
            narrowest[0], " main +3  │  line +1",
            "where the user is, even where it does not fit"
        );
        let alone = Activity { threads: Vec::new(), ..activity };
        let alone = texts(&footer_rows(&alone, 80, Keyboard::Legacy));
        assert_eq!(alone[0], " main · ●side · !ops · dev", "no channel talked in, no threads");
    }

    /// Issue 615: after the session, the footer tells the keys that go to the next place of a list
    /// where there is another - Ctrl+Tab only where the terminal tells it from Tab -, as many as
    /// fit; a click goes to the place drawn where it is, its mark included, but where the user is
    /// already.
    #[test]
    fn the_footer_tells_the_keys_to_the_next_place_and_where_a_click_goes() {
        let place = |id, name: &str, current| Place {
            id,
            name: name.to_string(),
            current,
            at_work: name == "researcher",
            waits: false,
        };
        let [main, side] = [(); 2].map(|()| PlaceId::Channel(ChannelId::new()));
        let line = PlaceId::Thread(ThreadId::new());
        let activity = Activity {
            session: "here".to_string(),
            here: Vec::new(),
            channels: vec![place(main, "main", true), place(side, "side", false)],
            threads: vec![place(line, "line", true)],
        };
        let session_row = |activity: &Activity, width, keyboard| {
            texts(&footer_rows(activity, width, keyboard)).swap_remove(1)
        };
        assert_eq!(
            session_row(&activity, 80, Keyboard::Legacy),
            " session here",
            "no other thread"
        );
        assert_eq!(
            session_row(&activity, 80, Keyboard::Disambiguated),
            " session here · Ctrl+Tab next channel"
        );
        let researcher = PlaceId::Thread(ThreadId::new());
        let threads = vec![place(line, "line", true), place(researcher, "researcher", false)];
        let activity = Activity { threads, ..activity };
        assert_eq!(
            session_row(&activity, 80, Keyboard::Disambiguated),
            " session here · Shift+Tab next thread · Ctrl+Tab next channel"
        );
        assert_eq!(
            session_row(&activity, 40, Keyboard::Disambiguated),
            " session here · Shift+Tab next thread",
            "as many as fit"
        );
        assert_eq!(session_row(&activity, 10, Keyboard::Legacy), " session here", "the session");

        let drawn = texts(&footer_rows(&activity, 80, Keyboard::Legacy)).swap_remove(0);
        assert_eq!(drawn, " main · side  │  line · ●researcher");
        let at = |column| footer_place_at(&activity, 80, column);
        assert_eq!(at(0), None, "before the places");
        assert_eq!([at(1), at(4)], [None, None], "where the user is already");
        assert_eq!(at(5), None, "between them");
        assert_eq!([at(8), at(11)], [Some(side), Some(side)]);
        assert_eq!(at(14), None, "between the lists");
        assert_eq!(at(17), None, "the thread followed");
        assert_eq!([at(24), at(34)], [Some(researcher), Some(researcher)], "its mark included");
        assert_eq!(at(35), None, "after the places");
    }

    /// Colour is left out where `NO_COLOR` is set and not empty, as no-color.org asks.
    #[test]
    fn no_color_set_and_not_empty_leaves_colour_out() {
        assert_eq!(Colouring::of(None), Colouring::Coloured);
        assert_eq!(Colouring::of(Some(OsString::new())), Colouring::Coloured);
        assert_eq!(Colouring::of(Some(OsString::from("1"))), Colouring::Colourless);
    }

    /// Issue 578: a line typed as a command - `/`, or `!` for a shell command - is drawn as one
    /// while typed and once sent, a message beginning with `//` or `!!` not; help is drawn as what
    /// a command answered, the commands it tells of - in backticks - as commands, the backticks
    /// kept; what other commands answer is drawn so whole, what it quotes in backticks too.
    #[test]
    fn commands_stand_out_where_they_are_typed_and_told() {
        let typed = |line: &str| typed_line(line)[1].spans[1].style;
        let command = Style::from(Look::Command);
        assert_eq!(typed("/help approval"), command);
        assert_eq!(typed("!ls -la"), command, "a shell command");
        assert_eq!(typed("hello"), Look::Plain.into());
        assert_eq!(typed("//not a command"), Look::Plain.into());
        assert_eq!(typed("!!not one either"), Look::Plain.into());
        let typing =
            typing_lines(vec!["> /session".to_string(), " list".to_string()], 0, "/session list");
        assert_eq!(style_in(&typing[0], "/session"), command, "{typing:?}");
        assert_eq!(typing[1].style, command, "a row it runs on to");
        assert_eq!(style_in(&typing[0], PROMPT), Look::Sender(Voice::User).into());

        let help =
            "- `/participant add <name>` (also `/add`) — Brings someone in\nan unclosed `tick";
        let lines = styled(&Printed::Help(help.to_string()));
        let parts = |line: &Line<'static>| -> Vec<(String, Style)> {
            line.spans.iter().map(|span| (span.content.to_string(), span.style)).collect()
        };
        let output = Style::from(Look::Output);
        assert_eq!(
            parts(&lines[0]),
            [
                ("- ".to_string(), output),
                ("`/participant add <name>`".to_string(), command),
                (" (also ".to_string(), output),
                ("`/add`".to_string(), command),
                (") — Brings someone in".to_string(), output),
            ]
        );
        assert_eq!(parts(&lines[1]), [("an unclosed `tick".to_string(), output)]);
        let noted = styled(&Printed::Output("use `cargo test`".to_string()));
        assert_eq!(texts(&noted), ["use `cargo test`"]);
        assert_eq!(noted[0].style, output, "as what a command answered, whole");
        assert!(noted[0].spans.iter().all(|span| span.style == Style::new()), "{noted:?}");
    }

    /// The parts of words are told apart by whether they mention a participant, empty ones left
    /// out.
    #[test]
    fn words_are_parted_by_their_mentions() {
        let words = Words { text: "@kaya and @lou".to_string(), mentions: vec![0..5, 10..14] };
        let parts = marked_parts(&words.text, &words.mentions);
        assert_eq!(parts, [("@kaya", true), (" and ", false), ("@lou", true)]);
    }
}
