//! `Key`: what a procedure locks, an object of the logical graph named by its path from the top.

use crate::actor::ActorId;
use crate::channel::{ChannelId, ThreadId};
use crate::project::ProjectId;
use crate::session::SessionId;
use std::fmt;

/// An object of the logical graph a procedure locks, named by its path from the top: locking it
/// locks its parents shared (`Key::parent`). A project stands apart from the path, since a session
/// is put into a shared project and taken out again: a procedure locks it where it matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// A session, with everything in it.
    Session(SessionId),
    /// A project.
    Project(ProjectId),
    /// A channel of a session.
    Channel(SessionId, ChannelId),
    /// A thread of a channel.
    Thread(SessionId, ChannelId, ThreadId),
    /// The part of an actor in a session and in every channel of it.
    Participant(SessionId, ActorId),
}

impl Key {
    /// The key it hangs under; `None` for a session or a project.
    pub fn parent(&self) -> Option<Key> {
        match *self {
            Key::Session(_) | Key::Project(_) => None,
            Key::Channel(session, _) | Key::Participant(session, _) => Some(Key::Session(session)),
            Key::Thread(session, channel, _) => Some(Key::Channel(session, channel)),
        }
    }

    /// Its parents and itself, from the top down.
    pub fn path(&self) -> Vec<Key> {
        let mut path = vec![*self];
        while let Some(parent) = path.last().and_then(Key::parent) {
            path.push(parent);
        }
        path.reverse();
        path
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Session(session) => write!(f, "session {session}"),
            Key::Project(project) => write!(f, "project {project}"),
            Key::Channel(session, channel) => write!(f, "channel {session}/{channel}"),
            Key::Thread(session, channel, thread) => {
                write!(f, "thread {session}/{channel}/{thread}")
            }
            Key::Participant(session, actor) => write!(f, "participant {actor} of {session}"),
        }
    }
}
