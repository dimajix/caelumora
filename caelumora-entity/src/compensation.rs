//! What can be taken back (`Compensation`), the log of the steps a change of several steps did,
//! undone the last first if a later one fails (`CompensationLog`), and what a step did with how it
//! is taken back (`Compensated`).
//!
//! A procedure's log is undone by the executor. A part's or a building block's is undone at once
//! (`all_or_nothing`), as a lifecycle's with its dependent parts is. A log is itself a
//! compensation: recorded in another, it is taken back as a whole, in its place among the others.
//! A part that a step answers with its undo is carried out so (`as_one`): undone at once if it
//! fails, taken back as a whole by whoever keeps it otherwise.
//!
//! It is no rollback: an event announced or an actor started can be balanced, not taken back, and
//! what is no procedure sees the states in between. What cannot be undone is logged and stays.

use async_trait::async_trait;
use std::future::Future;
use std::ops::AsyncFnOnce;
use tracing::warn;

/// What can be taken back: the undo of a step, or the undos of a change together.
#[async_trait]
pub trait Compensation: Send {
    /// Takes it back.
    ///
    /// # Errors
    /// If it could not be taken back, or not all of it.
    async fn undo(self: Box<Self>) -> anyhow::Result<()>;
}

/// A future that takes something back is a compensation of its own, run only if it is undone.
#[async_trait]
impl<F: Future<Output = anyhow::Result<()>> + Send + 'static> Compensation for F {
    async fn undo(self: Box<Self>) -> anyhow::Result<()> {
        (*self).await
    }
}

/// The steps a change of several steps did, undone the last first if a later one fails.
#[derive(Default)]
pub struct CompensationLog {
    steps: Vec<(&'static str, Box<dyn Compensation>)>,
}

impl CompensationLog {
    /// Records how to undo the step just done.
    ///
    /// `undo` runs only if the step is undone, and answers whether it could be. `what` names the
    /// step in the log if it cannot be.
    pub fn record(&mut self, what: &'static str, undo: impl Compensation + 'static) {
        self.steps.push((what, Box::new(undo)));
    }

    /// Records how to undo `step`, which a step did and answered, and hands out what it did. `what`
    /// names the step in the log if it cannot be undone.
    pub fn keep<T>(&mut self, what: &'static str, step: Compensated<T>) -> T {
        let Compensated { value, undo } = step;
        self.steps.push((what, undo));
        value
    }

    /// Undoes the steps recorded, the last first, and answers those that could not be undone, each
    /// with what it was and why.
    async fn undone(self) -> Vec<(&'static str, anyhow::Error)> {
        let mut failed = Vec::new();
        for (what, undo) in self.steps.into_iter().rev() {
            if let Err(error) = undo.undo().await {
                failed.push((what, error));
            }
        }
        failed
    }
}

#[async_trait]
impl Compensation for CompensationLog {
    /// Undoes the steps recorded, the last first, also past one that cannot be undone.
    ///
    /// # Errors
    /// Naming each step that could not be undone, with why.
    async fn undo(self: Box<Self>) -> anyhow::Result<()> {
        let failed = self.undone().await;
        if failed.is_empty() {
            return Ok(());
        }
        let failed: Vec<String> =
            failed.iter().map(|(what, error)| format!("{what}: {error:#}")).collect();
        Err(anyhow::anyhow!("not undone: {}", failed.join("; ")))
    }
}

/// What a step did, with how it is taken back: its value comes out by `CompensationLog::keep`
/// alone, which records the undo.
#[must_use = "its value comes out by CompensationLog::keep, which records its undo"]
pub struct Compensated<T> {
    value: T,
    undo: Box<dyn Compensation>,
}

impl<T> Compensated<T> {
    /// What a step did, `value`, taken back by `undo`.
    pub fn new(value: T, undo: impl Compensation + 'static) -> Self {
        Self { value, undo: Box::new(undo) }
    }
}

/// Carries `part` out with a log of its own, undone at once if it fails.
///
/// The part is kept or undone as a whole, whatever becomes of the rest of the procedure: what it
/// recorded is let go once it is done, so that a later step that fails leaves it as it is. `what`
/// names it in the log of what cannot be undone.
///
/// # Errors
/// What `part` fails with, once what it did is undone.
pub async fn all_or_nothing<T, E>(
    what: &str,
    part: impl AsyncFnOnce(&mut CompensationLog) -> Result<T, E>,
) -> Result<T, E> {
    let Compensated { value, undo: _ } = as_one(what, part).await?;
    Ok(value)
}

/// Carries `part` out with a log of its own, undone at once if it fails, and answers what it did,
/// taken back as a whole by that log: a log within the log of whoever keeps it.
///
/// `what` names it in the log of what cannot be undone, as it fails.
///
/// # Errors
/// What `part` fails with, once what it did is undone.
pub async fn as_one<T, E>(
    what: &str,
    part: impl AsyncFnOnce(&mut CompensationLog) -> Result<T, E>,
) -> Result<Compensated<T>, E> {
    let mut log = CompensationLog::default();
    match part(&mut log).await {
        Ok(value) => Ok(Compensated::new(value, log)),
        Err(error) => {
            for (step, error) in log.undone().await {
                warn!("{what} failed, and {step} could not be undone: {error:#}");
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use std::sync::{Arc, Mutex};

    /// What the undoes of a test record, in the order they ran.
    type Log = Arc<Mutex<Vec<&'static str>>>;

    /// An undo that records `entry` in `log`.
    fn undoing(
        log: &Log,
        entry: &'static str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send + 'static {
        let log = Arc::clone(log);
        async move {
            log.lock().unwrap().push(entry);
            Ok(())
        }
    }

    /// A part that is done has nothing of it undone and answers what it answered.
    #[tokio::test]
    async fn a_part_that_is_done_is_kept() {
        let log = Log::default();

        let done = all_or_nothing("a part done", async |part: &mut CompensationLog| {
            part.record("its step", undoing(&log, "its step undone"));
            Ok::<_, anyhow::Error>("done")
        })
        .await;

        assert_eq!(done.unwrap(), "done");
        assert!(log.lock().unwrap().is_empty(), "nothing undone");
    }

    /// A part that fails has what it recorded undone, the last first, also past an undo that fails,
    /// and fails as it failed.
    #[tokio::test]
    async fn a_part_that_fails_is_undone_the_last_first() {
        let log = Log::default();

        let failed = all_or_nothing("a part failing", async |part: &mut CompensationLog| {
            part.record("the first step", undoing(&log, "the first undone"));
            part.record("the second step", async { Err(anyhow!("it cannot be undone")) });
            part.record("the third step", undoing(&log, "the third undone"));
            Err::<(), _>(anyhow!("the part fails"))
        })
        .await;

        assert_eq!(failed.unwrap_err().to_string(), "the part fails");
        assert_eq!(
            *log.lock().unwrap(),
            ["the third undone", "the first undone"],
            "the last first"
        );
    }

    /// A log recorded in another is taken back as a whole, in its place among the other steps, the
    /// last of its own first.
    #[tokio::test]
    async fn a_log_within_a_log_is_undone_in_its_place() {
        let log = Log::default();

        let failed = all_or_nothing("a change failing", async |outer: &mut CompensationLog| {
            outer.record("the first step", undoing(&log, "the first undone"));
            let mut inner = CompensationLog::default();
            inner.record("the inner first", undoing(&log, "the inner first undone"));
            inner.record("the inner second", undoing(&log, "the inner second undone"));
            outer.record("the inner steps", inner);
            outer.record("the last step", undoing(&log, "the last undone"));
            Err::<(), _>(anyhow!("the change fails"))
        })
        .await;

        assert!(failed.is_err(), "it fails as the change failed");
        assert_eq!(
            *log.lock().unwrap(),
            [
                "the last undone",
                "the inner second undone",
                "the inner first undone",
                "the first undone"
            ],
            "the inner log in its place, the last of its own first"
        );
    }

    /// A log that cannot undo all its steps undoes the others and names those it could not.
    #[tokio::test]
    async fn a_log_names_the_steps_it_could_not_undo() {
        let log = Log::default();
        let mut inner = CompensationLog::default();
        inner.record("the first step", undoing(&log, "the first undone"));
        inner.record("the stuck step", async { Err(anyhow!("it sticks")) });

        let undone = Box::new(inner).undo().await;

        let error = undone.expect_err("one step could not be undone").to_string();
        assert!(error.contains("the stuck step: it sticks"), "named with why: {error}");
        assert_eq!(*log.lock().unwrap(), ["the first undone"], "the others undone");
    }

    /// A part carried out as one answers what it did, taken back as a whole, the last of its steps
    /// first, by whoever keeps it.
    #[tokio::test]
    async fn a_part_done_as_one_is_taken_back_as_a_whole() {
        let log = Log::default();

        let done = as_one("a part done", async |part: &mut CompensationLog| {
            part.record("its first step", undoing(&log, "the first undone"));
            part.record("its second step", undoing(&log, "the second undone"));
            Ok::<_, anyhow::Error>("done")
        })
        .await
        .expect("done");
        let mut outer = CompensationLog::default();
        let value = outer.keep("the part", done);

        assert_eq!(value, "done", "what it did");
        assert!(log.lock().unwrap().is_empty(), "nothing undone while it is kept");
        Box::new(outer).undo().await.expect("undone");
        assert_eq!(
            *log.lock().unwrap(),
            ["the second undone", "the first undone"],
            "as a whole, the last first"
        );
    }

    /// A part carried out as one that fails is undone at once, and fails as it failed.
    #[tokio::test]
    async fn a_part_failing_as_one_is_undone_at_once() {
        let log = Log::default();

        let failed = as_one("a part failing", async |part: &mut CompensationLog| {
            part.record("its step", undoing(&log, "its step undone"));
            Err::<(), _>(anyhow!("the part fails"))
        })
        .await;

        let error = failed.err().expect("it fails").to_string();
        assert_eq!(error, "the part fails", "as it failed");
        assert_eq!(*log.lock().unwrap(), ["its step undone"], "undone at once");
    }

    /// A step's own undo, kept by `keep`, hands its value out and runs as a recorded one does.
    #[tokio::test]
    async fn a_step_kept_hands_out_its_value_and_is_undone_as_recorded() {
        let log = Log::default();

        let failed = all_or_nothing("a change failing", async |outer: &mut CompensationLog| {
            let value =
                outer.keep("the step", Compensated::new(7, undoing(&log, "the step undone")));
            assert_eq!(value, 7, "the value the step did");
            outer.record("the next step", undoing(&log, "the next undone"));
            Err::<(), _>(anyhow!("the change fails"))
        })
        .await;

        assert!(failed.is_err(), "it fails as the change failed");
        assert_eq!(
            *log.lock().unwrap(),
            ["the next undone", "the step undone"],
            "the kept step undone in its place"
        );
    }
}
