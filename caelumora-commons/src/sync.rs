//! Locks taken also when a panic poisoned them, the value as the panic left it (`locked`,
//! `read_locked`, `write_locked`, `into_inner`).

use std::sync::{Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// Locks `mutex`, also when a panic poisoned it: the value is taken as the panic left it.
pub fn locked<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Locks `lock` for reading, also when a panic poisoned it.
pub fn read_locked<T: ?Sized>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

/// Locks `lock` for writing, also when a panic poisoned it.
pub fn write_locked<T: ?Sized>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

/// The value of `mutex`, also when a panic poisoned it.
pub fn into_inner<T>(mutex: Mutex<T>) -> T {
    mutex.into_inner().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    /// `value` behind a mutex that a panic poisoned while it held it.
    fn poisoned_mutex(value: u32) -> Mutex<u32> {
        let mutex = Mutex::new(value);
        let poisoning = catch_unwind(AssertUnwindSafe(|| {
            let _held = mutex.lock();
            panic!("the holder panics");
        }));
        assert!(poisoning.is_err(), "the holder panicked");
        assert!(mutex.is_poisoned(), "the panic poisoned the mutex");
        mutex
    }

    /// `value` behind a lock that a panic poisoned while it wrote.
    fn poisoned_lock(value: u32) -> RwLock<u32> {
        let lock = RwLock::new(value);
        let poisoning = catch_unwind(AssertUnwindSafe(|| {
            let _held = lock.write();
            panic!("the writer panics");
        }));
        assert!(poisoning.is_err(), "the writer panicked");
        assert!(lock.is_poisoned(), "the panic poisoned the lock");
        lock
    }

    #[test]
    fn a_poisoned_mutex_is_locked_and_keeps_its_value() {
        let mutex = poisoned_mutex(7);
        *locked(&mutex) += 1;
        assert_eq!(*locked(&mutex), 8, "the value is changed under the poisoned mutex");
    }

    #[test]
    fn a_poisoned_lock_is_read_and_written() {
        let lock = poisoned_lock(7);
        *write_locked(&lock) += 1;
        assert_eq!(*read_locked(&lock), 8, "the value is changed under the poisoned lock");
    }

    #[test]
    fn a_poisoned_mutex_gives_up_its_value() {
        assert_eq!(into_inner(poisoned_mutex(7)), 7, "the value is taken out of the mutex");
    }
}
