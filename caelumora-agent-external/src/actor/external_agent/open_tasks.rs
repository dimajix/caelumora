//! The open tasks an external agent follows between requests (issue 591): what it keeps of them
//! (`OpenTasks`); what it does with them is its machine's (`ExternalMachine`), and the streams it
//! follows them by are its effects (`Effect::Follow`).

use crate::actor::external_agent::exchange::Answer;
use crate::actor::external_agent::machine::Brought;
use caelumora_domain::external_agent::TaskId;
use caelumora_domain::work::TurnId;
use std::collections::{HashMap, VecDeque};
use std::mem;
use std::time::Duration;
use tokio::time::Instant;

/// The first pause before an open task is followed again whose following broke off or failed
/// (issue 591); each further try in a row waits twice as long, up to `FOLLOW_AGAIN_MOST`.
const FOLLOW_AGAIN_FIRST: Duration = Duration::from_secs(1);

/// The longest pause before an open task is followed again.
const FOLLOW_AGAIN_MOST: Duration = Duration::from_secs(300);

/// What an external agent keeps of the open tasks it follows (issue 591): what came of each
/// followed so far, and of each lost - whose stream ended or broke before the task did, or that
/// could not be followed - when it is followed again: after a pause that doubles with each try in
/// a row, from `FOLLOW_AGAIN_FIRST` up to `FOLLOW_AGAIN_MOST`, so that a remote side that keeps
/// breaking off does not keep the actor busy. It keeps only tasks still working (`keep_working`).
/// Beside it, what a cancel asked to end, and what the tasks brought while the agent worked on
/// something else.
#[derive(Default)]
pub(super) struct OpenTasks {
    /// Where each task followed or lost stands.
    tasks: HashMap<TaskId, Following>,
    /// The turns of the open tasks a cancel asked to end, as they went on when it came (issue
    /// 591): ended once no answer is under way.
    asked: Vec<TurnId>,
    /// What the open tasks brought while the agent worked on something else, in its order - as
    /// the machine's effects bring it -: taken once it is done.
    held: VecDeque<(TaskId, Brought)>,
}

/// Where an open task an actor follows stands.
enum Following {
    /// It is followed: what came of it so far, and how many tries in a row failed before.
    Followed { answer: Answer, tries: u32 },
    /// Following it failed `tries` times in a row; it is followed again from `due` on.
    Lost { tries: u32, due: Instant },
}

impl OpenTasks {
    /// Follows `task`, `unsaid` having come of it before and not been said (issue 195).
    pub(super) fn follow(&mut self, task: TaskId, unsaid: Option<String>) {
        let tries = self.tries(&task);
        let followed = Following::Followed { answer: Answer::after(unsaid), tries };
        self.tasks.insert(task, followed);
    }

    /// How many tries in a row at following `task` failed.
    fn tries(&self, task: &TaskId) -> u32 {
        match self.tasks.get(task) {
            Some(Following::Followed { tries, .. } | Following::Lost { tries, .. }) => *tries,
            None => 0,
        }
    }

    /// Whether `task` is to be followed at `now`: neither followed nor lost, or due again.
    pub(super) fn is_due(&self, task: &TaskId, now: Instant) -> bool {
        match self.tasks.get(task) {
            None => true,
            Some(Following::Followed { .. }) => false,
            Some(Following::Lost { due, .. }) => *due <= now,
        }
    }

    /// What came so far of `task`, if it is followed.
    pub(super) fn answer(&mut self, task: &TaskId) -> Option<&mut Answer> {
        match self.tasks.get_mut(task) {
            Some(Following::Followed { answer, .. }) => Some(answer),
            _ => None,
        }
    }

    /// Something of the work of `task`, which is followed, was heard: a try that worked, so that
    /// the next pause begins anew.
    pub(super) fn heard_of(&mut self, task: &TaskId) {
        if let Some(Following::Followed { tries, .. }) = self.tasks.get_mut(task) {
            *tries = 0;
        }
    }

    /// Following `task` broke off or failed at `now`: what came of it is dropped, and it is
    /// followed again after a pause twice as long as the one before.
    pub(super) fn lost(&mut self, task: &TaskId, now: Instant) {
        let tries = self.tries(task);
        let pause = FOLLOW_AGAIN_FIRST.saturating_mul(2u32.saturating_pow(tries));
        let due = now + pause.min(FOLLOW_AGAIN_MOST);
        self.tasks.insert(task.clone(), Following::Lost { tries: tries + 1, due });
    }

    /// `task` is followed no longer - it ended, asks back, or was given up -; what came of it, if
    /// it was followed.
    pub(super) fn forget(&mut self, task: &TaskId) -> Option<Answer> {
        match self.tasks.remove(task) {
            Some(Following::Followed { answer, .. }) => Some(answer),
            _ => None,
        }
    }

    /// Keeps the tasks of `working` alone: one no longer working is followed no longer. Returns
    /// those it no longer keeps.
    pub(super) fn keep_working(&mut self, working: &[TaskId]) -> Vec<TaskId> {
        let gone: Vec<TaskId> =
            self.tasks.keys().filter(|task| !working.contains(task)).cloned().collect();
        self.tasks.retain(|task, _| working.contains(task));
        gone
    }

    /// A cancel asked the turns `turns` of the tasks going on to end, as they went on when it came.
    pub(super) fn ask(&mut self, turns: impl IntoIterator<Item = TurnId>) {
        self.asked.extend(turns);
    }

    /// The turns a cancel asked to end, taken.
    pub(super) fn take_asked(&mut self) -> Vec<TurnId> {
        mem::take(&mut self.asked)
    }

    /// Holds what `task` brought while the agent worked on something else, in its order.
    pub(super) fn hold(&mut self, task: TaskId, brought: Brought) {
        self.held.push_back((task, brought));
    }

    /// What was held, in its order, taken.
    pub(super) fn take_held(&mut self) -> VecDeque<(TaskId, Brought)> {
        mem::take(&mut self.held)
    }

    /// When the next task lost is due to be followed again, if one is lost.
    pub(super) fn next_due(&self) -> Option<Instant> {
        let lost = self.tasks.values().filter_map(|followed| match followed {
            Following::Lost { due, .. } => Some(*due),
            Following::Followed { .. } => None,
        });
        lost.min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue 591: a task lost is due again after a pause that doubles with each try in a row, up
    /// to the longest, and begins anew once something of its work was heard; a task followed is
    /// not due, nor is one followed again after it was lost; one no longer working is kept no
    /// longer.
    #[test]
    fn a_task_lost_is_followed_again_after_a_pause_that_grows() {
        let mut followed = OpenTasks::default();
        let task = TaskId("t-1".to_string());
        let now = Instant::now();
        assert!(followed.is_due(&task, now), "never followed");
        followed.follow(task.clone(), None);
        assert!(!followed.is_due(&task, now), "followed");
        let pauses: Vec<u64> = (0..11)
            .map(|_| {
                followed.lost(&task, now);
                followed.next_due().map_or(0, |due| (due - now).as_secs())
            })
            .collect();
        assert_eq!(pauses, [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300], "doubling, bounded");
        assert!(!followed.is_due(&task, now) && followed.is_due(&task, now + FOLLOW_AGAIN_MOST));

        followed.follow(task.clone(), None);
        assert_eq!(followed.next_due(), None, "followed again: nothing due");
        followed.lost(&task, now);
        assert_eq!(followed.next_due(), Some(now + FOLLOW_AGAIN_MOST), "the tries kept");
        followed.follow(task.clone(), None);
        followed.heard_of(&task);
        followed.lost(&task, now);
        assert_eq!(followed.next_due(), Some(now + FOLLOW_AGAIN_FIRST), "anew once heard of");

        followed.keep_working(&[]);
        assert!(followed.next_due().is_none() && followed.is_due(&task, now), "not working");
        followed.follow(task.clone(), Some("so far".to_string()));
        let answer = followed.forget(&task).and_then(Answer::finish);
        assert_eq!(answer.as_deref(), Some("so far"), "what came of it before");
        assert!(followed.answer(&task).is_none(), "forgotten");
    }

    /// Issue 591: what a cancel asked to end and what was held are kept until taken.
    #[test]
    fn what_was_asked_and_held_is_kept_until_taken() {
        let mut open = OpenTasks::default();
        let (first, second) = (TurnId::new(), TurnId::new());
        open.ask([first]);
        open.ask([second]);
        assert_eq!(open.take_asked(), [first, second], "in order");
        assert!(open.take_asked().is_empty(), "taken once");
        let task = TaskId("t-1".to_string());
        open.hold(task.clone(), Brought::Reached);
        open.hold(task.clone(), Brought::Ended);
        let held: Vec<bool> =
            open.take_held().into_iter().map(|(_, b)| matches!(b, Brought::Ended)).collect();
        assert_eq!(held, [false, true], "in the order brought");
        assert!(open.take_held().is_empty(), "taken once");
    }
}
