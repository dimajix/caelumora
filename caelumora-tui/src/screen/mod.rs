//! How the terminal shows what it prints and reads what the user types: one way of drawing per
//! implementation of [`Screen`] (issue 569).
//!
//! Both tell a tool call by what its tool says it does, else by its arguments, and how it ended
//! by its result's presentation - a command by where it stands and how much it printed - (`words`,
//! issue 586); `full` keeps a call with its result as one entry, folded, which unfolds to what the
//! presentation shows of it - for a command, what it printed -, and `line` prints no more than the
//! two lines.

mod full;
mod line;
mod words;

pub(crate) use full::FullScreen;
pub(crate) use line::LineScreen;
pub(crate) use words::sub_agent_told;

use crate::activity::{Activity, PlaceId};
use crate::asking::Posed;
use crate::printed::Printed;
use crate::typeable::Typeable;
use async_trait::async_trait;
use std::sync::Arc;

/// A way of drawing the terminal: it shows what is printed and the answers under way, and reads
/// what the user types.
#[async_trait]
pub(crate) trait Screen: Send {
    /// Shows `printed`, after what was shown before.
    fn print(&mut self, printed: Vec<Printed>);

    /// Shows what goes on in the session followed, `activity`, as it stands now (issues 572,
    /// 615).
    fn show_activity(&mut self, activity: &Activity);

    /// Shows what is asked of the user now, `posed` - as waiting only, where it is put aside
    /// (issue 571).
    fn ask(&mut self, posed: Option<&Posed>);

    /// Takes what the user can type now, `typeable`, to complete what they type from (issue 579).
    fn offer(&mut self, typeable: Arc<Typeable>);

    /// What the user typed next. Nothing is lost if it is dropped before it completes.
    async fn next_input(&mut self) -> Typed;

    /// Clears the line being typed: a Ctrl-C that found nothing else to end (issue 627).
    fn clear_input(&mut self);
}

/// What the user typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Typed {
    /// A line, as typed.
    Line(String),
    /// The choices of what is asked, by their indices.
    Chosen(Vec<usize>),
    /// What is asked put aside, to type on.
    PutAside,
    /// What was put aside taken up again.
    TakenUp,
    /// A place gone to, by a key or a click on the footer (issue 615).
    Moved(PlaceId),
    /// Ctrl-C (issue 627): whether a line was being typed then - never in a screen that drops the
    /// line itself as the key is pressed -, and whether it follows the press before in a row.
    Interrupted {
        /// Whether a line was being typed, which the press leaves for the talk to decide on.
        typed: bool,
        /// Whether no key was pressed and nothing pasted since the Ctrl-C before - always, in a
        /// screen that tells nothing of the keys before a line ends.
        in_a_row: bool,
    },
    /// Esc where nothing is asked of the user: the turns under way to end (issue 627).
    Cancelled,
    /// The input cannot be read any longer, for the reason given.
    Failed(String),
    /// The input ended.
    Ended,
}

#[cfg(test)]
pub(crate) mod testing {
    //! What the tests of the terminal compare what it prints by: the lines the way of drawing
    //! `line` shows of it.

    pub(crate) use super::line::testing::lines;
}
