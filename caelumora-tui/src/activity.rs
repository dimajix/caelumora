//! What goes on in the session followed, as the screen shows it: the answers of the thread
//! followed, and every place the user can be (issues 572, 615).

use crate::under_way::UnderWay;
use caelumora_domain::channel::{ChannelId, ThreadId};

/// What goes on in the session followed: its name, the answers of the thread followed, and every
/// place the user can be - each channel followed, each thread of the channel talked in - with
/// where agents are at work or something waits for the user.
#[derive(Debug, Clone, Default)]
pub(crate) struct Activity {
    /// The session, by name.
    pub(crate) session: String,
    /// The answers under way in the thread followed of the channel talked in, with what they
    /// streamed.
    pub(crate) here: Vec<UnderWay>,
    /// The channels followed, in the order of the session.
    pub(crate) channels: Vec<Place>,
    /// The line and the open threads of the channel talked in, the line first; none where no
    /// channel is talked in.
    pub(crate) threads: Vec<Place>,
}

/// A place the user can be - a channel followed, a thread of the channel talked in - and what goes
/// on there. Where the user is, nothing is marked: the status line shows the answers of the thread
/// followed, and the channel talked in asks what waits there itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    /// Which place it is, where the user goes there.
    pub(crate) id: PlaceId,
    /// Its name: the channel's; `line` for the line, the agent a thread was delegated to, else
    /// `thread`.
    pub(crate) name: String,
    /// Whether the user is there: the channel talked in, the thread followed.
    pub(crate) current: bool,
    /// Whether an agent is at work there.
    pub(crate) at_work: bool,
    /// Whether an approval or questions wait for the user there.
    pub(crate) waits: bool,
}

/// Which place the user can be at: a channel followed, or a thread of the channel talked in - its
/// line too (issue 615).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaceId {
    Channel(ChannelId),
    Thread(ThreadId),
}

impl Place {
    /// Whether something is marked there: an agent at work, or something waiting for the user.
    pub(crate) fn is_marked(&self) -> bool {
        self.at_work || self.waits
    }
}

/// The place of `places` after the one the user is at - the first after the last, or where they
/// are at none -, where the user goes to the next one (issue 615); `None` where there is no other.
pub(crate) fn next_place(places: &[Place]) -> Option<PlaceId> {
    if places.iter().all(|place| place.current) {
        return None;
    }
    let after = places.iter().position(|place| place.current).map_or(0, |at| at + 1);
    places.get(after % places.len()).map(|place| place.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue 615: the next place is the one after where the user is, the first after the last or
    /// where they are at none; there is none where there is no other.
    #[test]
    fn the_next_place_follows_where_the_user_is() {
        let ids: Vec<PlaceId> = (0..3).map(|_| PlaceId::Thread(ThreadId::new())).collect();
        let places = |current: Option<usize>| -> Vec<Place> {
            let place = |(at, id): (usize, &PlaceId)| Place {
                id: *id,
                name: format!("place {at}"),
                current: current == Some(at),
                at_work: false,
                waits: false,
            };
            ids.iter().enumerate().map(place).collect()
        };
        assert_eq!(next_place(&places(Some(0))), Some(ids[1]));
        assert_eq!(next_place(&places(Some(2))), Some(ids[0]), "the first after the last");
        assert_eq!(next_place(&places(None)), Some(ids[0]), "at none");
        assert_eq!(next_place(&places(Some(0))[..1]), None, "no other");
        assert_eq!(next_place(&[]), None);
    }
}
