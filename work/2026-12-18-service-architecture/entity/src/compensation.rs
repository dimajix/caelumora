//! A change of several steps as part of a saga: each step returns what it did together with how
//! it is taken back (`Compensated`), and what it did comes out only into the `Compensation` that
//! keeps its undo, to be run the last first if a later step fails.
//!
//! What a step did is not handed out past the log:
//!
//! ```compile_fail,E0616
//! use entity::Compensated;
//!
//! fn value_past_the_log(step: Compensated<u32>) -> u32 {
//!     step.value
//! }
//! ```

/// How one step is undone.
type Undo = Box<dyn FnOnce() + Send>;

/// What a step did, with how it is taken back: whole or nothing by itself, it is returned only
/// where it succeeded, and what it did comes out only through `Compensation::keep`.
#[must_use = "what a step did comes out only through `Compensation::keep`, which keeps its undo"]
pub struct Compensated<T> {
    step: &'static str,
    value: T,
    undo: Undo,
}

impl<T> Compensated<T> {
    /// What the step of the name did, and how it is taken back.
    pub fn new(step: &'static str, value: T, undo: impl FnOnce() + Send + 'static) -> Self {
        Compensated { step, value, undo: Box::new(undo) }
    }
}

/// The undos of the steps carried out so far.
#[derive(Default)]
pub struct Compensation {
    undos: Vec<(&'static str, Undo)>,
}

impl Compensation {
    /// No step carried out yet.
    pub fn new() -> Compensation {
        Compensation::default()
    }

    /// Keeps the step's undo, to be run if the change fails, and hands out what it did.
    pub fn keep<T>(&mut self, step: Compensated<T>) -> T {
        self.undos.push((step.step, step.undo));
        step.value
    }

    /// Undoes every step, the last first, and answers their names in that order.
    pub fn undo(self) -> Vec<&'static str> {
        let mut undone = Vec::new();
        for (step, undo) in self.undos.into_iter().rev() {
            undo();
            undone.push(step);
        }
        undone
    }
}

/// Carries out `steps` whole or not at all: where one fails, the steps kept before it are undone,
/// and the failure is answered.
///
/// # Errors
/// Whatever `steps` fails with.
pub fn all_or_nothing<T, E>(steps: impl FnOnce(&mut Compensation) -> Result<T, E>) -> Result<T, E> {
    let mut log = Compensation::new();
    match steps(&mut log) {
        Ok(done) => Ok(done),
        Err(error) => {
            log.undo();
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Compensated, Compensation, all_or_nothing};
    use std::sync::{Arc, Mutex, PoisonError};

    #[test]
    fn the_steps_kept_are_undone_the_last_first() {
        let undone = Arc::new(Mutex::new(Vec::new()));
        let step = |name: &'static str| {
            let undone = Arc::clone(&undone);
            let undo = move || undone.lock().unwrap_or_else(PoisonError::into_inner).push(name);
            Compensated::new(name, name.len(), undo)
        };
        let mut log = Compensation::new();
        assert_eq!(log.keep(step("first")), 5);
        assert_eq!(log.keep(step("second")), 6);
        assert_eq!(log.undo(), ["second", "first"]);
        assert_eq!(*undone.lock().unwrap_or_else(PoisonError::into_inner), ["second", "first"]);
    }

    #[test]
    fn a_change_that_fails_undoes_what_it_kept_and_one_done_keeps_it() {
        let undone = Arc::new(Mutex::new(Vec::new()));
        let step = |name: &'static str| {
            let undone = Arc::clone(&undone);
            let undo = move || undone.lock().unwrap_or_else(PoisonError::into_inner).push(name);
            Compensated::new(name, (), undo)
        };
        let failed: Result<(), &str> = all_or_nothing(|log| {
            log.keep(step("first"));
            Err("second")
        });
        assert_eq!(failed, Err("second"));
        let done: Result<usize, &str> = all_or_nothing(|log| {
            log.keep(step("third"));
            Ok(3)
        });
        assert_eq!(done, Ok(3));
        assert_eq!(*undone.lock().unwrap_or_else(PoisonError::into_inner), ["first"]);
    }
}
