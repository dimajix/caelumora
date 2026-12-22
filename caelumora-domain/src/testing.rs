//! What the tests of every crate wait by for what a task of its own brings about: `eventually`.
#![expect(clippy::panic, reason = "test code: what fails here fails the test that runs it")]

use std::time::Duration;
use tokio::time;

/// What `found` finds once it finds something, for what a task of its own brings about, such as a
/// controller that follows a change.
///
/// It asks every 5 ms. A condition that finds nothing but whether it holds answers
/// `….then_some(())`.
///
/// # Panics
/// If it finds nothing within `within`, saying `what` was waited for.
pub async fn eventually<T>(
    within: Duration,
    what: &str,
    mut found: impl AsyncFnMut() -> Option<T>,
) -> T {
    let waited = async {
        loop {
            if let Some(found) = found().await {
                return found;
            }
            time::sleep(Duration::from_millis(5)).await;
        }
    };
    match time::timeout(within, waited).await {
        Ok(found) => found,
        Err(_) => panic!("not in time: {what}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn it_answers_what_was_found_once_found() {
        let asked = AtomicUsize::new(0);
        let found = async || (asked.fetch_add(1, Ordering::SeqCst) == 2).then_some("third");
        assert_eq!(eventually(Duration::from_secs(1), "the third", found).await, "third");
    }

    #[tokio::test]
    #[should_panic(expected = "not in time: nothing")]
    async fn it_fails_saying_what_was_never_found() {
        eventually(Duration::from_millis(20), "nothing", async || None::<()>).await;
    }
}
